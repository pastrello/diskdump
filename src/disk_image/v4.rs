use super::{DiskImage, BLOCK};
use crate::engine::Engine;
use anyhow::{ensure, Context, Result};
use std::{
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

pub(super) const MAGIC: &[u8; 8] = b"DDR00004";
const DONE: &[u8; 8] = b"DDR4DONE";
const END: &[u8; 8] = b"DDR4INDX";
type Entry = (u64, [u8; 32]);

pub struct Pending {
    pub(super) header: Vec<u8>,
    pub(super) index: Vec<Entry>,
    pub(super) digest: blake3::Hash,
}
fn begin(header: &[u8], digest: &[u8; 32]) -> blake3::Hasher {
    let mut h = blake3::Hasher::new();
    h.update(END).update(header).update(digest).update(DONE);
    h
}
impl Pending {
    pub fn finish(self, w: &mut impl Write) -> Result<()> {
        let mut hash = begin(&self.header, self.digest.as_bytes());
        w.write_all(self.digest.as_bytes())?;
        w.write_all(DONE)?;
        for (offset, digest) in self.index {
            let off = offset.to_le_bytes();
            w.write_all(&off)?;
            w.write_all(&digest)?;
            hash.update(&off).update(&digest);
        }
        w.write_all(hash.finalize().as_bytes())?;
        w.write_all(END)?;
        w.flush()?;
        Ok(())
    }
}
pub(super) fn check_commit(r: &mut impl Read) -> Result<()> {
    let mut tag = [0; 8];
    r.read_exact(&mut tag)?;
    ensure!(&tag == DONE, "missing DDR v4 data completion marker");
    Ok(())
}
fn entry(r: &mut impl Read, h: &mut blake3::Hasher) -> Result<Entry> {
    let mut off = [0; 8];
    let mut digest = [0; 32];
    r.read_exact(&mut off)?;
    r.read_exact(&mut digest)?;
    h.update(&off).update(&digest);
    Ok((u64::from_le_bytes(off), digest))
}
fn footer(r: &mut impl Read, h: blake3::Hasher) -> Result<bool> {
    let mut tail = [0; 40];
    r.read_exact(&mut tail)?;
    Ok(&tail[..32] == h.finalize().as_bytes() && &tail[32..] == END && r.read(&mut [0])? == 0)
}
// Only called after independent, sequential verification of the complete data region.
pub(super) fn check_tail(
    r: &mut (impl Read + Seek),
    header: &[u8],
    digest: &[u8; 32],
    index: &[Entry],
) -> Result<bool> {
    let start = r.stream_position()?;
    let bytes = r
        .seek(SeekFrom::End(0))?
        .checked_sub(start)
        .context("archive shortened")?;
    let expected = 40 * index.len() as u64 + 40;
    ensure!(bytes <= expected, "unexpected bytes beyond DDR v4 index");
    let mut valid = bytes == expected;
    if valid {
        r.seek(SeekFrom::Start(start))?;
        let mut hash = begin(header, digest);
        for item in index {
            valid &= entry(r, &mut hash)? == *item;
        }
        valid &= footer(r, hash)?;
    }
    if !valid {
        eprintln!("WARNING: missing or damaged DDR v4 index. All data verified sequentially. Using rebuilt in-memory index.");
    } else {
        eprintln!("DDR v4 data and index fully verified");
    }
    Ok(valid)
}
impl<R: Read + Seek + Send> DiskImage<R> {
    pub fn browse(mut r: R, engine: &Engine) -> Result<Self> {
        let mut header = [0; 24];
        r.read_exact(&mut header)?;
        if &header[..8] == MAGIC {
            match Self::quick(&mut r, &header) {
                Ok((index, records_end, digest, size)) => {
                    eprintln!("DDR v4 index verified. Checking accessed blocks only. Use verify for full integrity.");
                    return Ok(Self {
                        r,
                        indexed: true,
                        records_end,
                        size,
                        sector: 512,
                        digest,
                        index,
                        pos: 0,
                        cache: Vec::new(),
                        cached: u64::MAX,
                    });
                }
                Err(e) if e.is::<std::io::Error>() => return Err(e),
                Err(e) => eprintln!("WARNING: {e}. Requiring full sequential verification."),
            }
        }
        r.rewind()?;
        Self::open(r, engine)
    }
    fn quick(r: &mut R, header: &[u8; 24]) -> Result<(Vec<Entry>, u64, blake3::Hash, u64)> {
        let size = u64::from_le_bytes(header[8..16].try_into()?);
        let count = size.div_ceil(BLOCK);
        ensure!(
            header[16..] == 512u64.to_le_bytes()
                && size >= 65536
                && size % 512 == 0
                && count <= 4_000_000,
            "invalid v4 geometry"
        );
        let end = r
            .seek(SeekFrom::End(0))?
            .checked_sub(80 + 40 * count)
            .context("index absent")?;
        ensure!(end >= 24 + 36 * count, "short record region");
        r.seek(SeekFrom::Start(end))?;
        let mut digest = [0; 32];
        r.read_exact(&mut digest)?;
        check_commit(r)?;
        let mut h = begin(header, &digest);
        let mut index = Vec::new();
        index.try_reserve_exact(count as usize)?;
        let mut previous = 0;
        for i in 0..count {
            let item = entry(r, &mut h)?;
            ensure!(
                item.0 < end
                    && (if i == 0 {
                        item.0 == 24
                    } else {
                        valid_span(previous, item.0)
                    }),
                "invalid index offsets"
            );
            previous = item.0;
            index.push(item);
        }
        ensure!(
            valid_span(previous, end) && footer(r, h)?,
            "invalid index digest or footer"
        );
        Ok((index, end, digest.into(), size))
    }
}
fn valid_span(a: u64, b: u64) -> bool {
    b.checked_sub(a)
        .is_some_and(|n| (36..=36 + BLOCK + 65536).contains(&n))
}

pub fn reindex(source: &Path, out: &Path, engine: &Engine) -> Result<()> {
    ensure!(
        matches!(std::fs::symlink_metadata(out),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
        "destination exists or inaccessible"
    );
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure!(
        !out.file_name()
            .context("missing filename")?
            .to_string_lossy()
            .contains(':'),
        "alternate streams prohibited"
    );
    #[cfg(windows)]
    let _pin = crate::win_storage::archive_directory(parent)?;
    #[cfg(windows)]
    let source = &crate::win_storage::plain_path(source)?;
    #[cfg(unix)]
    for p in parent.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        ensure!(
            std::fs::symlink_metadata(p)?.is_dir(),
            "symlink parent prohibited"
        );
    }
    let reader = BufReader::new(crate::image_guard::open(source, false)?);
    let mut h = blake3::Hasher::new();
    let mut src = DiskImage::open_inner(reader, engine, false, Some(&mut h))?;
    let size = src.size;
    crate::clone::layout(&mut src, size, size, 512)?;
    let mut header = MAGIC.to_vec();
    header.extend(size.to_le_bytes());
    header.extend(512u64.to_le_bytes());
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let expected = h.finalize();
    {
        let mut w = BufWriter::new(tmp.as_file_mut());
        w.write_all(&header)?;
        src.r.seek(SeekFrom::Start(24))?;
        let bytes = src.records_end - 24;
        ensure!(
            std::io::copy(&mut src.r.by_ref().take(bytes), &mut w)? == bytes,
            "short record copy"
        );
        Pending {
            header,
            index: src.index,
            digest: expected,
        }
        .finish(&mut w)?;
    }
    tmp.as_file().sync_all()?;
    tmp.rewind()?;
    let mut check = DiskImage::open(BufReader::new(tmp.as_file_mut()), engine)?;
    ensure!(
        check.indexed && check.digest == expected,
        "output verification failed"
    );
    crate::clone::layout(&mut check, size, size, 512)?;
    drop(check);
    #[cfg(target_os = "linux")]
    crate::image_guard::publish(tmp.as_file(), tmp.path(), out)?;
    #[cfg(windows)]
    tmp.persist_noclobber(out)
        .context("publish verified v4 copy")?;
    println!("DDR v4 verified and published: {}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn redundant_tail_and_data_have_independent_failure_modes() -> Result<()> {
        let engine = Engine::new(3, 2)?;
        let mut bytes = vec![0; BLOCK as usize + 512];
        bytes[BLOCK as usize..].fill(9);
        let mut archive = Vec::new();
        let pending = super::super::write_pending(
            &mut Cursor::new(&bytes),
            &mut archive,
            bytes.len() as u64,
            512,
            &engine,
        )?;
        let data_end = archive.len();
        pending.finish(&mut archive)?;
        let start = data_end + 40;
        let mut fast = DiskImage::browse(Cursor::new(&archive), &engine)?;
        assert!(fast.indexed);
        fast.seek(SeekFrom::Start(BLOCK - 1))?;
        let mut pair = [0; 2];
        fast.read_exact(&mut pair)?;
        assert_eq!(pair, [0, 9]);
        for cut in [0, 23, data_end, data_end + 32, start - 1] {
            assert!(DiskImage::browse(Cursor::new(&archive[..cut]), &engine).is_err());
        }
        for cut in [start, start + 1, archive.len() - 1] {
            let mut rebuilt = DiskImage::browse(Cursor::new(&archive[..cut]), &engine)?;
            assert!(!rebuilt.indexed);
            let mut restored = Vec::new();
            rebuilt.read_to_end(&mut restored)?;
            assert_eq!(restored, bytes);
        }
        for i in [
            start,
            start + 8,
            start + 40,
            archive.len() - 40,
            archive.len() - 1,
        ] {
            let mut bad = archive.clone();
            bad[i] ^= 1;
            assert!(!DiskImage::browse(Cursor::new(&bad), &engine)?.indexed);
            bad[28] ^= 1;
            assert!(DiskImage::browse(Cursor::new(&bad), &engine).is_err());
        }
        for i in [data_end, start - 1] {
            let mut bad = archive.clone();
            bad[i] ^= 1;
            assert!(DiskImage::browse(Cursor::new(&bad), &engine).is_err());
        }
        // An unread damaged block must not be labeled fully verified.
        archive[60 + 4] ^= 1;
        let mut partial = DiskImage::browse(Cursor::new(&archive), &engine)?;
        assert!(partial.indexed);
        partial.read_exact(&mut pair)?;
        partial.seek(SeekFrom::Start(BLOCK))?;
        assert!(partial.read_exact(&mut pair).is_err());
        assert!(DiskImage::open(Cursor::new(&archive), &engine).is_err());
        Ok(())
    }
}
