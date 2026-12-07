use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use std::{fs::{File, OpenOptions}, io::{Read, Write, BufReader, BufWriter, Seek, SeekFrom}, path::{Path, PathBuf}};
const MAGIC: &[u8;8] = b"DDR00001";
const BLOCK: usize = 4 * 1024 * 1024;
#[derive(Parser)]
#[command(version, about="Experimental disk image archive; physical capture Linux only")]
struct Cli { #[command(subcommand)] cmd: Command }
#[derive(Subcommand)]
enum Command {
    Dump { source: PathBuf, image: PathBuf, #[arg(long)] offline: bool },
    List,
    Read { image: PathBuf, offset: u64, length: u64, destination: PathBuf },
    Verify { image: PathBuf },
    Info { image: PathBuf },
    Restore { image: PathBuf, destination: PathBuf },
}
fn input(p: &Path) -> Result<File> {
    ensure!(std::fs::symlink_metadata(p)?.file_type().is_file(), "regular files only");
    let f = File::open(p)?;
    ensure!(f.metadata()?.is_file(), "regular files only");
    Ok(f)
}
fn output(p: &Path) -> Result<File> {
    #[cfg(windows)]
    {
        let s = p.to_string_lossy();
        ensure!(!s.starts_with(r"\\") && (!s.contains(':') || (s.as_bytes().get(1)==Some(&b':') && !s[2..].contains(':'))), "device paths and streams prohibited");
    }
    Ok(OpenOptions::new().write(true).create_new(true).open(p)?)
}
fn u32read(r: &mut impl Read) -> Result<u32> { let mut b=[0;4]; r.read_exact(&mut b)?; Ok(u32::from_le_bytes(b)) }
fn u64read(r: &mut impl Read) -> Result<u64> { let mut b=[0;8]; r.read_exact(&mut b)?; Ok(u64::from_le_bytes(b)) }
fn dump(source: &Path, image: &Path, offline: bool) -> Result<()> {
    let (f,size,regular)=source_file(source,offline)?;
    let mut r=BufReader::new(f);
    let mut w=BufWriter::new(output(image)?);
    w.write_all(MAGIC)?;
    w.write_all(&size.to_le_bytes())?;
    let mut left=size;
    let mut data=vec![0;BLOCK];
    let mut total=blake3::Hasher::new();
    total.update(MAGIC); total.update(&size.to_le_bytes());
    while left>0 {
        let n=left.min(BLOCK as u64) as usize;
        let b=&mut data[..n]; r.read_exact(b)?;
        let hash=blake3::hash(b); total.update(b);
        let compressed=if b.iter().all(|&v|v==0) { Vec::new() } else { zstd::bulk::compress(b,3)? };
        w.write_all(&(compressed.len() as u32).to_le_bytes())?;
        w.write_all(hash.as_bytes())?;
        w.write_all(&compressed)?;
        left-=n as u64;
        eprint!("\r{} / {} bytes",size-left,size);
    }
    if regular { ensure!(r.read(&mut [0;1])?==0,"source grew during capture"); }
    w.write_all(total.finalize().as_bytes())?;
    w.flush()?; w.get_ref().sync_all()?;
    eprintln!("\nDump complete");
    Ok(())
}
fn scan(r: &mut impl Read, mut out: Option<&mut dyn Write>) -> Result<u64> {
    let mut magic=[0;8]; r.read_exact(&mut magic)?;
    ensure!(&magic==MAGIC,"invalid DDR signature");
    let size=u64read(r)?;
    let mut total=blake3::Hasher::new();
    total.update(MAGIC); total.update(&size.to_le_bytes());
    let mut left=size;
    while left>0 {
        let n=left.min(BLOCK as u64) as usize;
        let len=u32read(r)? as usize;
        ensure!(len<=BLOCK+65536,"invalid payload length");
        let mut hash=[0;32]; r.read_exact(&mut hash)?;
        let data=if len==0 { vec![0;n] } else {
            let mut payload=vec![0;len]; r.read_exact(&mut payload)?;
            zstd::bulk::decompress(&payload,n)?
        };
        ensure!(data.len()==n && blake3::hash(&data).as_bytes()==&hash,"block integrity failure");
        total.update(&data);
        if let Some(w)=out.as_deref_mut() { w.write_all(&data)?; }
        left-=n as u64;
    }
    let mut digest=[0;32]; r.read_exact(&mut digest)?;
    ensure!(total.finalize().as_bytes()==&digest,"global integrity failure");
    ensure!(r.read(&mut [0;1])?==0,"unexpected trailing bytes");
    Ok(size)
}
fn main() -> Result<()> {
    match Cli::parse().cmd {
        Command::List => list_disks(),
        Command::Read{image,offset,length,destination} => read_range(&image,offset,length,&destination),
        Command::Dump{source,image,offline}=>dump(&source,&image,offline).context("dump failed; incomplete output may remain"),
        Command::Verify{image}|Command::Info{image}=>{
            let f=input(&image)?; let stored=f.metadata()?.len();
            let size=scan(&mut BufReader::new(f),None)?;
            println!("DDR v1 experimental; logical bytes: {size}; archive bytes: {stored}; verified"); Ok(())
        }
        Command::Restore{image,destination}=>{
            let mut reader=BufReader::new(input(&image)?);
            scan(&mut reader,None)?;
            reader.seek(SeekFrom::Start(0))?;
            let mut w=BufWriter::new(output(&destination)?);
            let size=scan(&mut reader,Some(&mut w))?;
            w.flush()?; w.get_ref().sync_all()?;
            println!("Restored {size} bytes"); Ok(())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn rejects_truncated() { assert!(scan(&mut &MAGIC[..],None).is_err()); }
    #[test] fn zero_block_roundtrip() {
        let data=vec![0;123]; let mut image=MAGIC.to_vec();
        image.extend(123u64.to_le_bytes()); image.extend(0u32.to_le_bytes());
        image.extend(blake3::hash(&data).as_bytes());
        let mut h=blake3::Hasher::new(); h.update(MAGIC); h.update(&123u64.to_le_bytes()); h.update(&data);
        image.extend(h.finalize().as_bytes());
        let mut out=Vec::new(); assert_eq!(scan(&mut &image[..],Some(&mut out)).unwrap(),123); assert_eq!(out,data);
        image[20]^=1; assert!(scan(&mut &image[..],None).is_err());
    }
}

fn list_disks() -> Result<()> {
    #[cfg(target_os="linux")]
    {
        let status=std::process::Command::new("lsblk").args(["-o","NAME,PATH,SIZE,TYPE,RO,MOUNTPOINTS,MODEL,SERIAL"]).status()?;
        ensure!(status.success(),"lsblk failed");
    }
    #[cfg(windows)]
    {
        let status=std::process::Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command","Get-Disk | Format-Table Number,FriendlyName,SerialNumber,Size,IsOffline,IsBoot,IsSystem"]).status()?;
        ensure!(status.success(),"Get-Disk failed");
    }
    #[cfg(not(any(target_os="linux",windows)))]
    anyhow::bail!("disk enumeration unsupported");
    Ok(())
}
fn source_file(p: &Path, offline: bool) -> Result<(File,u64,bool)> {
    if let Ok(f)=input(p) { let size=f.metadata()?.len(); return Ok((f,size,true)); }
    #[cfg(target_os="linux")]
    {
        use std::os::unix::fs::{FileTypeExt,OpenOptionsExt,MetadataExt};
        ensure!(offline,"physical capture requires --offline and exclusive access");
        ensure!(std::fs::metadata(p)?.file_type().is_block_device(),"not a block device");
        // Linux block-device O_EXCL rejects mounted or otherwise claimed devices.
        let mut f=OpenOptions::new().read(true).custom_flags(libc::O_EXCL|libc::O_CLOEXEC|libc::O_NOFOLLOW).open(p)?;
        let m=f.metadata()?;
        ensure!(m.file_type().is_block_device(),"not a block device");
        let dev=m.rdev();
        let sys=std::fs::canonicalize(format!("/sys/dev/block/{}:{}",libc::major(dev),libc::minor(dev)))?;
        ensure!(!sys.join("partition").exists(),"whole disks only");
        ensure!(sys.join("holders").read_dir()?.next().is_none(),"device has holders");
        // Require kernel-enforced read-only status, not just a user assertion.
        let ro=std::fs::read_to_string(sys.join("ro"))?;
        ensure!(ro.trim()=="1","device must already be kernel read-only (use an offline lab disk)");
        let size=f.seek(SeekFrom::End(0))?;
        ensure!(size>0,"empty block device");
        f.seek(SeekFrom::Start(0))?;
        Ok((f,size,false))
    }
    #[cfg(not(target_os="linux"))]
    { let _=(p,offline); anyhow::bail!("physical capture not enabled on this platform") }
}
// Build a bounded in-memory index from the existing DDR v1 stream, without changing its format.
// Verify the complete archive before extracting a range; use the same open handle.
fn read_range(image:&Path,offset:u64,length:u64,destination:&Path)->Result<()> {
    let mut f=BufReader::new(input(image)?);
    let size=scan(&mut f,None)?;
    let end=offset.checked_add(length).context("range overflow")?;
    ensure!(end<=size,"range outside image");
    f.seek(SeekFrom::Start(16))?;
    let mut pos=0u64;
    let mut selected=Vec::new();
    while pos<size && pos<end {
        let n=(size-pos).min(BLOCK as u64);
        let record=f.stream_position()?;
        let len=u32read(&mut f)? as u64;
        ensure!(len<=BLOCK as u64+65536,"invalid payload length");
        if length>0 && pos+n>offset && pos<end {
            ensure!(selected.len()<1_000_000,"range index limit");
            selected.push((pos,n,record));
        }
        f.seek(SeekFrom::Current((32+len) as i64))?;
        pos+=n;
    }
    let mut w=BufWriter::new(output(destination)?);
    for (pos,n,record) in selected {
        f.seek(SeekFrom::Start(record))?;
        let len=u32read(&mut f)? as usize;
        ensure!(len<=BLOCK+65536,"invalid payload length");
        let mut hash=[0;32]; f.read_exact(&mut hash)?;
        let data=if len==0 {vec![0;n as usize]} else {let mut p=vec![0;len]; f.read_exact(&mut p)?; zstd::bulk::decompress(&p,n as usize)?};
        ensure!(data.len()==n as usize && blake3::hash(&data).as_bytes()==&hash,"block integrity failure");
        let start=offset.saturating_sub(pos) as usize;
        let stop=(end-pos).min(n) as usize;
        w.write_all(&data[start..stop])?;
    }
    w.flush()?; w.get_ref().sync_all()?;
    Ok(())
}
