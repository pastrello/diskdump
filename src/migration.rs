use anyhow::{ensure, Context, Result};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const MIB: u64 = 1 << 20;

#[derive(Debug, PartialEq)]
struct Geometry {
    partition: usize,
    current: u64,
    proposed: u64,
}

// Preserve starts and the source GPT's reserved suffix. No filesystem minimum
// can be inferred from this bound, even when the NTFS signature is present.
fn estimate(
    source: &mut (impl Read + Seek),
    size: u64,
    sector: u64,
    target: u64,
) -> Result<Geometry> {
    ensure!(
        sector == 512 && target < size && target.is_multiple_of(sector),
        "expected smaller sector-aligned target and 512-byte sectors"
    );
    let layout = crate::clone::layout(source, size, size, sector)?;
    ensure!(layout.kind == "GPT", "only GPT supported for planning");
    let &(partition, start, current) = layout
        .partitions
        .iter()
        .max_by_key(|p| p.1)
        .context("empty GPT")?;
    let usable = target
        .checked_sub(layout.source_gpt_tail)
        .context("target cannot hold GPT suffix")?;
    let limit = if start + current <= usable {
        usable
    } else {
        usable / MIB * MIB
    };
    ensure!(
        limit > start,
        "target would require moving or removing partitions"
    );
    let proposed = current.min(limit - start);
    if proposed < current {
        source.seek(SeekFrom::Start(start))?;
        let mut boot = [0; 512];
        source.read_exact(&mut boot)?;
        ensure!(&boot[3..11] == b"NTFS    " && boot[11..13] == [0,2] && boot[510..] == [0x55,0xaa],
            "last partition lacks a supported NTFS boot signature; relocation and encryption unsupported");
    }
    Ok(Geometry {
        partition,
        current,
        proposed,
    })
}

pub fn report(path: &Path, target: u64) -> Result<()> {
    ensure!(
        target > 0 && target.is_multiple_of(512),
        "invalid target size"
    );
    let engine = crate::engine::Engine::new(3, 0)?;
    let mut disk =
        crate::disk_image::DiskImage::open(BufReader::new(crate::input(path)?), &engine)?;
    let (size, sector) = (disk.size, disk.sector);
    let plan = estimate(&mut disk, size, sector, target)?;
    println!(
        "Verified source: {size} bytes; target: {target} bytes; staging logical size: {size} bytes"
    );
    println!(
        "Partition {}: {} -> {} bytes; required reduction: {} bytes",
        plan.partition,
        plan.current,
        plan.proposed,
        plan.current - plan.proposed
    );
    println!("UNPROVEN: geometry only. Filesystem minimum, free space and bootability unknown. No writes.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn existing_partition_fits_without_alignment_loss() {
        let mut data = Cursor::new(crate::clone::tests::gpt_fixture((4 * MIB) as usize, 4093));
        let plan = estimate(&mut data, 4 * MIB, 512, 2 * MIB).unwrap();
        assert_eq!(plan.current, plan.proposed);
        assert!(estimate(&mut data, 4 * MIB, 512, 2 * MIB - 512).is_err());
    }

    #[test]
    fn geometry_uses_verified_layout_and_preserves_input() {
        let size = 4 * MIB;
        let mut data = crate::clone::tests::gpt_fixture(size as usize, size / 512 - 3);
        let mut r = Cursor::new(&data);
        assert!(estimate(&mut r, size, 512, 2 * MIB).is_err());
        let start = 34 * 512;
        data[start + 3..start + 11].copy_from_slice(b"NTFS    ");
        data[start + 11..start + 13].copy_from_slice(&[0, 2]);
        data[start + 510..start + 512].copy_from_slice(&[0x55, 0xaa]);
        let mut r = Cursor::new(&data);
        let expected = estimate(&mut r, size, 512, 2 * MIB).unwrap();
        assert_eq!(expected.proposed, MIB - start as u64);
        for target in [0, MIB, size, size * 2, u64::MAX] {
            assert!(estimate(&mut r, size, 512, target).is_err());
        }
        let engine = crate::engine::Engine::new(3, 2).unwrap();
        let mut encoded = Vec::new();
        r.set_position(0);
        crate::disk_image::write_pending(&mut r, &mut encoded, size, 512, &engine)
            .unwrap()
            .finish(&mut encoded)
            .unwrap();
        let mut image = crate::disk_image::DiskImage::open(Cursor::new(encoded), &engine).unwrap();
        assert_eq!(estimate(&mut image, size, 512, 2 * MIB).unwrap(), expected);
        data[1024] ^= 1;
        assert!(estimate(&mut Cursor::new(data), size, 512, 2 * MIB).is_err());
    }
}
