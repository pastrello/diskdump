use anyhow::{ensure, Context, Result};
use ntfs::{indexes::NtfsFileNameIndex, structured_values::NtfsFileNamespace, Ntfs, NtfsReadSeek};
use std::{
    fs,
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

struct Volume<R> {
    disk: R,
    start: u64,
    len: u64,
    pos: u64,
}
impl<R: Read + Seek> Read for Volume<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = (self.len - self.pos).min(b.len() as u64) as usize;
        if n == 0 {
            return Ok(0);
        }
        self.disk.seek(SeekFrom::Start(
            self.start
                .checked_add(self.pos)
                .ok_or_else(|| io::Error::other("partition overflow"))?,
        ))?;
        let n = self.disk.read(&mut b[..n])?;
        self.pos += n as u64;
        Ok(n)
    }
}
impl<R> Seek for Volume<R> {
    fn seek(&mut self, s: SeekFrom) -> io::Result<u64> {
        let p = match s {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::Current(n) => self.pos as i128 + n as i128,
            SeekFrom::End(n) => self.len as i128 + n as i128,
        };
        if !(0..=self.len as i128).contains(&p) {
            return Err(io::Error::other("seek outside NTFS partition"));
        }
        self.pos = p as u64;
        Ok(self.pos)
    }
}
fn components(path: &str) -> Result<Vec<&str>> {
    ensure!(
        path.len() <= 4096 && !path.contains(':') && !path.chars().any(char::is_control),
        "invalid NTFS path or alternate stream"
    );
    let parts: Vec<_> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    ensure!(
        parts.len() <= 128
            && parts
                .iter()
                .all(|p| !matches!(*p, "." | "..") && p.encode_utf16().count() <= 255),
        "invalid NTFS path component"
    );
    Ok(parts)
}
pub fn run(
    image: &Path,
    partition: Option<usize>,
    path: Option<&str>,
    destination: Option<&Path>,
) -> Result<()> {
    let parts = components(path.unwrap_or("/"))?;
    if let Some(out) = destination {
        ensure!(!parts.is_empty(), "specify a source file");
        ensure!(
            matches!(fs::symlink_metadata(out),Err(e) if e.kind()==io::ErrorKind::NotFound),
            "destination exists or inaccessible"
        );
    }
    #[cfg(windows)]
    let image = &crate::win_storage::plain_path(image)?;
    let mut input = BufReader::new(crate::image_guard::open(image, false)?);
    let engine = crate::engine::Engine::new(3, 0)?;
    let whole = crate::disk_image::is_disk(&mut input)?;
    let mut disk = if whole {
        crate::disk_image::DiskImage::browse(input, &engine)?
    } else {
        ensure!(crate::is_v2(&mut input)?, "requires DDR v2, v3 or v4");
        crate::disk_image::DiskImage::open_volume(input, &engine)?
    };
    let size = disk.size;
    let sector = disk.sector;
    let volumes = if whole {
        crate::clone::layout(&mut disk, size, size, sector)?.partitions
    } else {
        vec![(1, 0, size)]
    };
    let mut candidates = Vec::new();
    for (id, start, len) in volumes {
        let mut boot = [0; 512];
        disk.seek(SeekFrom::Start(start))?;
        disk.read_exact(&mut boot)?;
        let ntfs = &boot[3..11] == b"NTFS    " && boot[510..] == [85, 170];
        if path.is_none() {
            println!("{id}\t{}\t{len} bytes", if ntfs { "NTFS" } else { "other" });
        }
        if ntfs && partition.is_none_or(|p| p == id) {
            candidates.push((start, len));
        }
    }
    if path.is_none() {
        return Ok(());
    }
    ensure!(
        candidates.len() == 1,
        "select exactly one NTFS partition with --partition N (see partitions)"
    );
    let (start, len) = candidates[0];
    let mut volume = Volume {
        disk,
        start,
        len,
        pos: 0,
    };
    let mut ntfs = Ntfs::new(&mut volume)?;
    ensure!(
        ntfs.size() <= len && ntfs.sector_size() as u64 == sector,
        "NTFS geometry mismatch"
    );
    ntfs.read_upcase_table(&mut volume)?;
    let mut file = ntfs.root_directory(&mut volume)?;
    for part in parts {
        let index = file.directory_index(&mut volume)?;
        let mut finder = index.finder();
        let entry = NtfsFileNameIndex::find(&mut finder, &ntfs, &mut volume, part)
            .context("NTFS entry not found")??;
        let next = entry.to_file(&ntfs, &mut volume)?;
        ensure!(
            next.sequence_number() == entry.file_reference().sequence_number(),
            "stale NTFS reference"
        );
        ensure!(
            next.file_record_number() >= 16 && next.info()?.file_attributes().bits() & 0x400 == 0,
            "NTFS metadata and reparse points are unsupported"
        );
        file = next;
    }
    let Some(out) = destination else {
        let index = file.directory_index(&mut volume)?;
        let mut iter = index.entries();
        let mut count = 0;
        while let Some(entry) = iter.next(&mut volume) {
            count += 1;
            ensure!(count <= 1_000_000, "directory limit exceeded");
            let entry = entry?;
            let name = entry.key().context("missing filename")??;
            if name.namespace() == NtfsFileNamespace::Dos
                || entry.file_reference().file_record_number() < 16
            {
                continue;
            }
            println!(
                "{}\t{:?}",
                if name.is_directory() { "DIR" } else { "FILE" },
                name.name().to_string()
            );
        }
        return Ok(());
    };
    ensure!(!file.is_directory(), "cp requires a single file");
    ensure!(
        file.info()?.file_attributes().bits() & 0x4e00 == 0,
        "compressed, encrypted, sparse or reparse files unsupported"
    );
    let item = file
        .data(&mut volume, "")
        .context("missing default data stream")??;
    let attr = item.to_attribute()?;
    ensure!(attr.flags().is_empty(), "unsupported NTFS data encoding");
    let mut data = attr.value(&mut volume)?;
    let size = data.len();
    ensure!(size <= len, "invalid data length");
    if !attr.is_resident() {
        // Non-resident initialized length at byte 56. Never expose uninitialized slack.
        let offset = attr
            .position()
            .value()
            .context("missing attribute position")?
            .get()
            .checked_add(56)
            .context("attribute overflow")?;
        ensure!(
            attr.attribute_length() >= 64 && offset % 512 + 8 <= 510,
            "unsupported attribute header fixup"
        );
        volume.seek(SeekFrom::Start(offset))?;
        let mut b = [0; 8];
        volume.read_exact(&mut b)?;
        ensure!(
            u64::from_le_bytes(b) == size,
            "partially initialized files unsupported"
        );
    }
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let leaf = out.file_name().context("missing output filename")?;
    ensure!(
        !leaf.to_string_lossy().contains(':'),
        "alternate streams prohibited"
    );
    #[cfg(windows)]
    let _pin = crate::win_storage::archive_directory(parent)?;
    #[cfg(unix)]
    for dir in parent.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        ensure!(
            fs::symlink_metadata(dir)?.is_dir(),
            "symlink parent prohibited"
        );
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let mut remaining = size;
    let mut buffer = vec![0; 256 * 1024];
    let mut hash = blake3::Hasher::new();
    while remaining > 0 {
        let n = data.read(
            &mut volume,
            &mut buffer[..remaining.min(256 * 1024) as usize],
        )?;
        ensure!(n > 0, "short NTFS stream");
        temp.write_all(&buffer[..n])?;
        hash.update(&buffer[..n]);
        remaining -= n as u64;
    }
    temp.as_file().sync_all()?;
    temp.seek(SeekFrom::Start(0))?;
    let mut check = blake3::Hasher::new();
    ensure!(
        io::copy(&mut temp, &mut check)? == size && check.finalize() == hash.finalize(),
        "extracted file readback failed"
    );
    #[cfg(target_os = "linux")]
    crate::image_guard::publish(temp.as_file(), temp.path(), out)?;
    #[cfg(windows)]
    temp.persist_noclobber(out)
        .context("publish extracted file without overwrite")?;
    println!("Extracted {size} bytes; BLAKE3 {}", hash.finalize());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn bounds_and_paths() {
        let mut v = Volume {
            disk: Cursor::new(b"0123456789"),
            start: 3,
            len: 3,
            pos: 0,
        };
        let mut b = [0; 5];
        assert_eq!(v.read(&mut b).unwrap(), 3);
        assert_eq!(&b[..3], b"345");
        assert_eq!(v.read(&mut b).unwrap(), 0);
        assert!(v.seek(SeekFrom::End(1)).is_err());
        for s in ["../file", "/nested/../x", "file:stream", r"C:\test"] {
            assert!(components(s).is_err());
        }
    }
    #[test]
    fn ntfs_archive_roundtrip() -> Result<()> {
        let Some(path) = std::env::var_os("DISKDUMP_NTFS_FIXTURE") else {
            return Ok(());
        };
        let bytes = fs::read(path)?;
        let dir = tempfile::tempdir()?;
        let engine = crate::engine::Engine::new(3, 1)?;
        for kind in 0..3 {
            let whole = kind != 0;
            let image = dir.path().join(if whole { "disk.ddr" } else { "vol.ddr" });
            let mut f = fs::File::create(&image)?;
            if kind == 2 {
                let size = bytes.len() + 1048576;
                let mut disk =
                    crate::clone::tests::gpt_fixture(size, 33 + bytes.len() as u64 / 512);
                disk[34 * 512..34 * 512 + bytes.len()].copy_from_slice(&bytes);
                crate::disk_image::write(
                    &mut Cursor::new(disk),
                    &mut f,
                    size as u64,
                    512,
                    &engine,
                )?;
            } else if whole {
                let mut disk = vec![0u8; 1048576];
                disk[450] = 7;
                disk[454..458].copy_from_slice(&2048u32.to_le_bytes());
                disk[458..462].copy_from_slice(&((bytes.len() / 512) as u32).to_le_bytes());
                disk[510..512].copy_from_slice(&[85, 170]);
                disk.extend_from_slice(&bytes);
                let size = disk.len() as u64;
                crate::disk_image::write(&mut Cursor::new(disk), &mut f, size, 512, &engine)?;
            } else {
                let size = bytes.len() as u64;
                let h = crate::smart::Header {
                    size,
                    cluster: 512,
                    count: size / 512,
                    map: vec![255; bytes.len() / 4096],
                };
                crate::smart::write_image(&mut Cursor::new(&bytes), &mut f, &h)?;
            }
            drop(f);
            run(&image, None, None, None)?;
            run(&image, None, Some("/"), None)?;
            let out = dir.path().join("copy");
            for (name, n) in [
                ("FILE-WITH-12345", 1),
                ("1000-bytes-file", 200),
                ("empty-file", 0),
            ] {
                run(&image, Some(1), Some(name), Some(&out))?;
                assert_eq!(fs::read(&out)?, b"12345".repeat(n));
                assert!(run(&image, None, Some(name), Some(&out)).is_err());
                fs::remove_file(&out)?;
            }
            assert!(run(&image, None, Some("sparse-file"), Some(&out)).is_err());
            assert!(!out.exists());
            if whole {
                let upgraded = image.with_extension(format!("{kind}.v4"));
                let before = fs::read(&image)?;
                crate::disk_image::reindex(&image, &upgraded, &engine)?;
                assert_eq!(fs::read(&image)?, before);
                let mut v4 = fs::read(&upgraded)?;
                assert_eq!(&before[24..before.len() - 32], &v4[24..before.len() - 32]);
                assert!(crate::disk_image::reindex(&image, &upgraded, &engine).is_err());
                for broken in [false, true] {
                    if broken {
                        *v4.last_mut().unwrap() ^= 1;
                        fs::write(&upgraded, &v4)?;
                    }
                    run(&upgraded, None, Some("1000-bytes-file"), Some(&out))?;
                    assert_eq!(fs::read(&out)?, b"12345".repeat(200));
                    fs::remove_file(&out)?;
                }
                let repaired = image.with_extension(format!("{kind}.repaired"));
                crate::disk_image::reindex(&upgraded, &repaired, &engine)?;
                *v4.last_mut().unwrap() ^= 1;
                assert_eq!(fs::read(repaired)?, v4);
            }
            let mut corrupted = fs::read(&image)?;
            *corrupted.last_mut().unwrap() ^= 1;
            fs::write(&image, corrupted)?;
            assert!(run(&image, None, Some("file-with-12345"), Some(&out)).is_err());
            assert!(!out.exists());
        }
        Ok(())
    }
}
