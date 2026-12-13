//! Compare the bytes supplied to QEMU across passes, independent of NBD request sizes.
use std::io::{self, Read, Seek, SeekFrom};
const UNIT: u64 = 1024 * 1024;

pub struct Checked<'a, R> {
    source: &'a mut R,
    size: u64,
    pos: u64,
    hashes: Vec<Option<blake3::Hash>>,
    cache: Vec<u8>,
    cached: Option<usize>,
    comparing: bool,
}

impl<'a, R> Checked<'a, R> {
    pub fn new(source: &'a mut R, size: u64) -> io::Result<Self> {
        let count = size.div_ceil(UNIT);
        if count == 0 || count > 4_000_000 {
            return Err(io::Error::other(
                "live comparison index outside supported range",
            ));
        }
        let mut hashes = Vec::new();
        hashes
            .try_reserve_exact(count as usize)
            .map_err(io::Error::other)?;
        hashes.resize(count as usize, None);
        Ok(Self {
            source,
            size,
            pos: 0,
            hashes,
            cache: Vec::new(),
            cached: None,
            comparing: false,
        })
    }
    pub fn compare(&mut self) -> io::Result<()> {
        if self.hashes.iter().any(Option::is_none) {
            return Err(io::Error::other(
                "conversion did not read every source block",
            ));
        }
        self.cached = None;
        self.pos = 0;
        self.comparing = true;
        Ok(())
    }
}
impl<R> Seek for Checked<'_, R> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let p = match from {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::Current(n) => self.pos as i128 + n as i128,
            SeekFrom::End(n) => self.size as i128 + n as i128,
        };
        if !(0..=self.size as i128).contains(&p) {
            return Err(io::Error::other("source seek outside image"));
        }
        self.pos = p as u64;
        Ok(self.pos)
    }
}
impl<R: Read + Seek> Read for Checked<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.pos == self.size {
            return Ok(0);
        }
        let index = (self.pos / UNIT) as usize;
        let start = index as u64 * UNIT;
        if self.cached != Some(index) {
            self.cached = None;
            self.cache.resize((self.size - start).min(UNIT) as usize, 0);
            self.source.seek(SeekFrom::Start(start))?;
            self.source.read_exact(&mut self.cache)?;
            let hash = blake3::hash(&self.cache);
            if let Some(previous) = self.hashes[index] {
                if previous != hash {
                    let phase = if self.comparing {
                        "comparison"
                    } else {
                        "conversion"
                    };
                    return Err(io::Error::other(format!("SOURCE BYTES CHANGED during {phase}: disk offset {start}, length {}, previous {previous}, current {hash}",self.cache.len())));
                }
            } else {
                self.hashes[index] = Some(hash);
            }
            self.cached = Some(index);
        }
        let offset = (self.pos - start) as usize;
        let n = out.len().min(self.cache.len() - offset);
        out[..n].copy_from_slice(&self.cache[offset..offset + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_reordered_reads_and_reloads_last_block() {
        let size = UNIT + 512;
        let mut cursor = io::Cursor::new(vec![7; size as usize]);
        let mut reader = Checked::new(&mut cursor, size).unwrap();
        assert!(reader.compare().is_err());
        let mut bytes = [0; 1024];
        reader.seek(SeekFrom::Start(UNIT - 512)).unwrap();
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, [7; 1024]);
        reader.source.get_mut()[UNIT as usize] = 9;
        reader.compare().unwrap();
        reader.seek(SeekFrom::End(-512)).unwrap();
        assert!(reader
            .read(&mut bytes)
            .unwrap_err()
            .to_string()
            .contains("SOURCE BYTES CHANGED"));
    }
}
