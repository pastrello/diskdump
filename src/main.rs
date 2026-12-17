mod recover;
mod pass_check;
mod image_guard;
mod qemu_command;
mod system_command;
mod analysis;
mod vss;
mod smart;
mod engine;
mod sparse;
mod clone;
mod migration;
mod disk_image;
mod virtual_disk;
mod cli_help;
mod nbd_protocol;
mod stream_nbd;
#[cfg(target_os="linux")]
mod native_nbd;
#[cfg(any(windows, test))]
mod win_storage;
use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use std::{fs::{File, OpenOptions}, io::{Read, Write, BufReader, BufWriter, Seek, SeekFrom}, path::{Path, PathBuf}};
const MAGIC: &[u8;8] = b"DDR00001";
const BLOCK: usize = 4 * 1024 * 1024;
#[derive(Parser)]
#[command(version, about="DiskDump - disk backup, cloning and recovery", after_help=cli_help::TOP)]
struct Cli { #[command(subcommand)] cmd: Command }
#[derive(Subcommand)]
enum Command {
    /// Copy verified DDR v3/v4 into a new indexed v4 without recompression
    #[command(visible_alias="upgrade")]
    Reindex { image:PathBuf, destination:PathBuf, #[arg(long,default_value_t=0)] threads:usize },
    /// List DDR partitions (v4 checks index and accessed blocks)
    Partitions { image:PathBuf },
    /// Verify a whole-disk DDR and estimate smaller GPT geometry only (no writes)
    PlanDdr {
        image: PathBuf,
        /// Proposed capacity, e.g. 75GiB
        #[arg(long)]
        size: String,
    },
    /// List an NTFS directory without mounting (v4 checks accessed blocks)
    Ls { image:PathBuf, #[arg(default_value="/")] path:String, #[arg(long)] partition:Option<usize> },
    /// Extract one NTFS file without overwriting (v4 checks accessed blocks)
    Cp { image:PathBuf, path:String, destination:PathBuf, #[arg(long)] partition:Option<usize> },
    /// Create a DDR backup or a virtual disk image
    #[command(after_help=r#"Examples:
  diskdump dump source.img backup.ddr
  diskdump dump disk0 E:\windows.ddr --online --smart
  diskdump dump C: E:\volume.ddr --online --smart
  diskdump dump disk0 E:\windows.vhdx --online --smart
  diskdump dump disk0 E:\azure.vhd --online --smart --fixed
  Linux offline lab: diskdump dump /dev/sdb backup.ddr --offline
Windows online capture requires elevation and a separate local backup disk.
Virtual output streams via qemu-img. Use --stage-raw for legacy staging. See help qemu."#)]
    Dump {
        /// Source file, Windows diskN/NTFS drive, or offline Linux whole disk
        source: PathBuf,
        /// New output file (.ddr, or .vhd/.vhdx for online whole-disk capture)
        image: PathBuf,
        /// Fixed virtual disk allocation (VHD is always fixed; VHDX defaults dynamic)
        #[arg(long)] fixed:bool,
        /// Use temporary sparse RAW staging for live VHD/VHDX instead of streaming
        #[arg(long)] stage_raw:bool,
        /// Capture an already offline, read-only physical source
        #[arg(long)] offline:bool,
        /// Capture a supported running Windows system via VSS
        #[arg(long)] online:bool,
        /// Skip free NTFS clusters; required with --online
        #[arg(long)] smart:bool,
        /// DDR ZSTD compression level (1-19)
        #[arg(long,default_value_t=3)] level:i32,
        /// DDR workers (0=auto, up to 8; explicit 1-16)
        #[arg(long,default_value_t=0)] threads:usize
    },
    /// List disks and their basic identity/state
    List,
    /// Export a verified DDR v2 volume or v3 disk to VHD/VHDX
    #[command(after_help="Examples:\n  diskdump export backup.ddr backup.vhdx\n  diskdump export backup.ddr azure.vhd --fixed\nDDR v2 exports a data-only NTFS partition, not a bootable system.\nRequires qemu-img. Default: stream verified DDR directly, no RAW file. Use --staging-dir or --keep-raw for legacy staging. See help qemu.")]
    Export {
        /// Input DDR v2/v3/v4 archive
        image:PathBuf,
        /// New .vhd or .vhdx file; never overwrites
        destination:PathBuf,
        /// Fixed virtual capacity (VHD always fixed, VHDX optional)
        #[arg(long)] fixed:bool,
        /// Opt into legacy RAW staging in this existing directory
        #[arg(long)] staging_dir:Option<PathBuf>,
        /// Opt into legacy staging; retain completed RAW on failure (plaintext)
        #[arg(long)] keep_raw:bool,
        /// Archive verification workers (0=auto; 1-16)
        #[arg(long,default_value_t=0)] threads:usize
    },
    /// Mount a virtual image read-only (Windows), or serve DDR via NBD (Linux)
    #[command(after_help=r#"Examples (elevated PowerShell):
  diskdump mount E:\windows.vhdx --readonly
  diskdump mount E:\backup.ddr --readonly --output E:\inspect.vhdx
  diskdump unmount E:\inspect.vhdx
DDR conversion requires qemu-img; native VHD/VHDX mounting does not.
Windows assigns eligible drive letters by default; use --no-drive-letter for inspection.
Linux direct DDR: diskdump mount backup.ddr --readonly --socket-dir /tmp/ddr-session
Connect nbd-client from another terminal; disconnect before stopping. No QEMU needed.
If Windows reports a duplicate disk ID, use an isolated VM; never force online."#)]
    Mount {
        /// VHD/VHDX file, DDR v2/v3/v4 with --output, or Linux DDR with --socket-dir
        image:PathBuf,
        /// Explicitly request read-only attachment (required)
        #[arg(long)] readonly:bool,
        /// Suppress automatic drive letters for inspection (default: assign eligible letters)
        #[arg(long)] no_drive_letter:bool,
        /// New VHD/VHDX file for DDR conversion; retained after unmount
        #[arg(long)] output:Option<PathBuf>,
        /// Linux only: create a new private directory for foreground read-only NBD
        #[arg(long,conflicts_with_all=["output","no_drive_letter"])] socket_dir:Option<PathBuf>,
        /// Opt into legacy RAW staging in this directory (with --output)
        #[arg(long,requires="output")] staging_dir:Option<PathBuf>,
        /// Retain completed RAW if conversion fails (contains unencrypted data)
        #[arg(long,requires="output")] keep_raw:bool,
        /// DDR verification workers (0=auto; 1-16)
        #[arg(long,default_value_t=0)] threads:usize
    },
    /// Detach the specified VHD/VHDX (Windows); does not delete the file
    #[command(after_help=r"Example: diskdump unmount E:\inspect.vhdx")]
    Unmount { #[arg(help="Exact mounted VHD/VHDX path")] image:PathBuf },
    /// Clone a disk to an equal or larger disposable Windows virtual disk
    #[command(after_help="Examples (elevated, lab only):\n  diskdump clone disk0 disk3 --online --smart --overwrite --prepare-target --dry-run\n  Repeat without --dry-run and add --confirm TOKEN from that plan.\nWARNING: confirmed writes destroy destination data. Keep original disconnected when booting clone.")]
    Clone {
        #[arg(help="Source diskN")] source:String,
        #[arg(help="Disposable destination diskN")] target:String,
        #[arg(long,help="Check prerequisites and print confirmation token without writing")] dry_run:bool,
        #[arg(long,help="Use an already offline/read-only source")] offline:bool,
        #[arg(long,help="Capture supported running Windows system via VSS")] online:bool,
        #[arg(long,help="Permit erasure of existing destination partitions/data")] overwrite:bool,
        #[arg(long,help="Allow offlining the confirmed destination")] prepare_target:bool,
        #[arg(long,help="Read only needed NTFS clusters (online)")] smart:bool,
        #[arg(long,help="Plan expansion only; actual resize deferred to isolated boot")] resize:bool,
        #[arg(long,help="Exact confirmation token from matching dry-run")] confirm:Option<String>
    },
    /// Inspect VSS services or test snapshot creation (Windows)
    Vss { #[command(subcommand)] action: vss::Action },
    /// Report NTFS allocation bitmap statistics (Windows)
    Bitmap { #[arg(help="NTFS drive letter, e.g. C:")] volume: String },
    /// Estimate minimum destination capacity; does not resize (Windows)
    Plan { #[arg(help="Source diskN")] disk: String, #[arg(long,help="Candidate capacity, e.g. 75GiB")] size: Option<String> },
    /// Inspect volume filesystem and partition geometry (Windows)
    Inspect { #[arg(default_value="C:",help="Windows volume drive letter")] volume: String },
    /// Extract a byte range from a DDR archive
    #[command(after_help="Example: diskdump read backup.ddr 0 4096 sector.bin")]
    Read {
        #[arg(help="Input DDR archive")] image: PathBuf,
        #[arg(help="Logical byte offset")] offset: u64,
        #[arg(help="Number of bytes to extract")] length: u64,
        #[arg(help="New output file")] destination: PathBuf,
        #[arg(long,help="DDR v2 only: check selected blocks, not full archive")] fast:bool
    },
    /// Fully verify a DDR archive and its stored integrity hashes
    Verify { #[arg(help="Input DDR archive")] image: PathBuf, #[arg(long,default_value_t=0,help="Verification workers (0=auto; 1-16)")] threads:usize },
    /// Display DDR version, sizes and full verification result
    Info { #[arg(help="Input DDR archive")] image: PathBuf },
    /// Restore a DDR archive to RAW or a supported disposable Windows disk
    #[command(after_help="Examples:\n  diskdump restore backup.ddr restored.img --sparse\n  diskdump restore full.ddr disk3 --overwrite --prepare-target --dry-run\n  Repeat without --dry-run and add --confirm TOKEN from that plan.\nPhysical restore requires DDR v3/v4, equal/larger destination, elevation and explicit confirmation.\nWARNING: confirmed disk restore destroys destination data.")]
    Restore {
        #[arg(help="Input DDR archive")] image: PathBuf,
        #[arg(help="New RAW file, or disposable Windows diskN for DDR v3")] destination: PathBuf,
        #[arg(long,help="Use sparse allocation for new RAW file only")] sparse:bool,
        #[arg(long,default_value_t=0,help="Verification workers (0=auto; 1-16)")] threads:usize,
        #[arg(long,help="Verify archive and plan disk restore without writing")] dry_run:bool,
        #[arg(long,help="Permit erasure of existing destination partitions/data")] overwrite:bool,
        #[arg(long,help="Allow offlining the confirmed destination")] prepare_target:bool,
        #[arg(long,help="Exact confirmation token from matching dry-run")] confirm:Option<String>
    },
    /// Show QEMU setup instructions or test the configured executable
    #[command(long_about=cli_help::QEMU_GUIDE)]
    Qemu { #[arg(long,help="Locate qemu-img, print resolved path and execute --version")] check:bool },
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
fn dump(source: &Path, image: &Path, offline: bool, engine:&engine::Engine) -> Result<()> {
    let (f,size,regular)=source_file(source,offline)?;
    let mut r=f;
    let mut w=BufWriter::new(output(image)?);
    w.write_all(MAGIC)?;
    w.write_all(&size.to_le_bytes())?;
    let mut left=size;
    let mut total=blake3::Hasher::new();
    total.update(MAGIC); total.update(&size.to_le_bytes());
    let mut progress=engine::Progress::new("Capture",size);
    let mut remaining=size;
    engine::pipeline(
        ||{
            if remaining==0{return Ok(None);}
            let mut batch=Vec::new();
            for _ in 0..engine.threads {
                if remaining==0{break;}
                let n=remaining.min(BLOCK as u64) as usize;
                let mut data=vec![0;n];r.read_exact(&mut data)?;remaining-=n as u64;batch.push(data);
            }
            Ok(Some(batch))
        },
        |batch|engine.compress(batch),
        |blocks|{
            for (data,hash,payload) in blocks {
                total.update(&data);
                w.write_all(&(payload.len() as u32).to_le_bytes())?;
                w.write_all(hash.as_bytes())?;w.write_all(&payload)?;
                left-=data.len() as u64;progress.update(size-left,"logical throughput");
            }
            Ok(())
        }
    )?;
    ensure!(left==0,"incomplete capture");
    progress.finish();
    if regular { ensure!(r.read(&mut [0;1])?==0,"source grew during capture"); }
    w.write_all(total.finalize().as_bytes())?;
    w.flush()?; w.get_ref().sync_all()?;
    eprintln!("\nDump complete");
    Ok(())
}
fn scan(r:&mut (impl Read+Send),out:Option<&mut dyn Write>)->Result<u64>{
    scan_with(r,out,&engine::Engine::new(3,0)?)
}
fn scan_with(r:&mut (impl Read+Send),mut out:Option<&mut dyn Write>,engine:&engine::Engine)->Result<u64>{
    let mut magic=[0;8];r.read_exact(&mut magic)?;ensure!(&magic==MAGIC,"invalid DDR signature");
    let size=u64read(r)?;
    let mut total=blake3::Hasher::new();total.update(MAGIC);total.update(&size.to_le_bytes());
    let mut left=size;let mut remaining=size;
    let mut progress=engine::Progress::new(if out.is_some(){"Restore"}else{"Verify"},size);
    engine::pipeline(
        ||{
            if remaining==0{return Ok(None);}
            let mut batch=Vec::new();
            for _ in 0..engine.threads {
                if remaining==0{break;}
                let n=remaining.min(BLOCK as u64) as usize;
                batch.push(engine::read_record(r,n)?);remaining-=n as u64;
            }
            Ok(Some(batch))
        },
        |batch|engine.decode(batch),
        |blocks|{
            for data in blocks{
                total.update(&data);
                if let Some(w)=out.as_deref_mut(){w.write_all(&data)?;}
                left-=data.len() as u64;progress.update(size-left,"checking block hashes");
            }
            Ok(())
        }
    )?;
    ensure!(left==0,"incomplete verification");
    let mut digest=[0;32];r.read_exact(&mut digest)?;ensure!(total.finalize().as_bytes()==&digest,"global integrity failure");
    ensure!(r.read(&mut [0;1])?==0,"unexpected trailing bytes");progress.finish();Ok(size)
}
fn verify_file(image:&Path,threads:usize)->Result<()>{
    let f=input(image)?;let stored=f.metadata()?.len();
    let mut reader=BufReader::new(f);let engine=engine::Engine::new(3,threads)?;
    if disk_image::is_disk(&mut reader)?{let mut img=disk_image::DiskImage::open(reader,&engine)?;let size=img.size;let sector=img.sector;clone::layout(&mut img,size,size,sector)?;println!("DDR whole disk; logical bytes: {size}; archive bytes: {stored}; verified");return Ok(());}
    let v2=is_v2(&mut reader)?;
    let size=if v2{smart::scan_with(&mut reader,None,None,&engine)?}else{scan_with(&mut reader,None,&engine)?};
    println!("DDR v{} experimental; logical bytes: {size}; archive bytes: {stored}; verified",if v2{2}else{1});Ok(())
}
fn disk_arg(p:&Path)->Option<&str>{let s=p.to_str()?;let d=s.strip_prefix("disk")?;if !d.is_empty() && d.bytes().all(|b|b.is_ascii_digit()){Some(s)}else{None}}
fn main() -> Result<()> {
    match Cli::parse().cmd {
        Command::Reindex{image,destination,threads}=>disk_image::reindex(&image,&destination,&engine::Engine::new(3,threads)?),
        Command::Partitions{image}=>recover::run(&image,None,None,None),
        Command::PlanDdr{image,size}=>migration::report(&image,analysis::parse_size(&size)?),
        Command::Ls{image,path,partition}=>recover::run(&image,partition,Some(&path),None),
        Command::Cp{image,path,destination,partition}=>recover::run(&image,partition,Some(&path),Some(&destination)),
        Command::List => list_disks(),
        Command::Qemu{check}=>{if check{virtual_disk::check_qemu()}else{println!("{}",cli_help::QEMU_GUIDE);Ok(())}},
        Command::Export{image,destination,fixed,threads,staging_dir,keep_raw}=>virtual_disk::export_with_options(&image,&destination,fixed,&engine::Engine::new(3,threads)?,staging_dir.as_deref(),keep_raw),
        Command::Mount{image,readonly,no_drive_letter,output,socket_dir,threads,staging_dir,keep_raw}=>{
            ensure!(readonly,"only --readonly mount is supported");
            if let Some(dir)=socket_dir{
                #[cfg(target_os="linux")] {return native_nbd::serve(&image,&dir,threads);}
                #[cfg(not(target_os="linux"))] {let _=dir;anyhow::bail!("direct DDR NBD mount currently Linux only; on Windows use --output inspect.vhdx");}
            }
            #[cfg(not(windows))] {let _=(image,no_drive_letter,output,threads,staging_dir,keep_raw);anyhow::bail!("native mount requires Windows");}
            #[cfg(windows)] {if let Some(dest)=output{ensure!(virtual_disk::Format::from_path(&image).is_none(),"--output is for DDR archives");virtual_disk::export_with_options(&image,&dest,false,&engine::Engine::new(3,threads)?,staging_dir.as_deref(),keep_raw)?;virtual_disk::mount(&dest,readonly,no_drive_letter)}else{virtual_disk::mount(&image,readonly,no_drive_letter)}}
        },
        Command::Unmount{image}=>virtual_disk::unmount(&image),
        Command::Clone{source,target,dry_run,offline,online,overwrite,prepare_target,smart,resize,confirm}=>clone::run(&source,&target,dry_run,offline,confirm.as_deref(),online,overwrite,prepare_target,smart,resize),
        Command::Vss{action} => vss::run(action),
        Command::Bitmap{volume} => analysis::bitmap(&volume),
        Command::Plan{disk,size} => analysis::plan(&disk,size.as_deref()),
        Command::Inspect{volume} => inspect_volume(&volume),
        Command::Read{image,offset,length,destination,fast} => read_range(&image,offset,length,&destination,fast),
        Command::Dump{source,image,fixed,stage_raw,offline,online,smart,level,threads}=>{if virtual_disk::Format::from_path(&image).is_some(){ensure!(online && smart && !offline,"virtual dump requires --online --smart and diskN source");ensure!(level==3 && threads==0,"virtual capture does not use DDR compression parameters");let disk=disk_arg(&source).context("virtual dump requires whole diskN source; export DDR v2 for volume backups")?;return clone::backup_virtual(disk,&image,fixed,stage_raw);}ensure!(!stage_raw,"--stage-raw requires VHD/VHDX output");ensure!(!fixed,"--fixed is for VHD/VHDX only");ensure!(online==smart && !(offline && online),"online and smart must be used together; conflicts with offline"); let start=std::time::Instant::now(); let engine=engine::Engine::new(level,threads)?; println!("ZSTD level {}; compression workers {}",engine.level,engine.threads); let result=if online && disk_arg(&source).is_some(){clone::backup(disk_arg(&source).unwrap(),&image,&engine)}else if online {smart::dump_online(&source,&image,&engine)} else {dump(&source,&image,offline,&engine)}; eprintln!("Total elapsed: {} ({})",engine::duration(start.elapsed()),if result.is_ok(){"PASS"}else{"FAIL"}); result.context("dump failed; incomplete output may remain")},
        Command::Verify{image,threads}=>verify_file(&image,threads),
        Command::Info{image}=>verify_file(&image,0),
        Command::Restore{image,destination,sparse,threads,dry_run,overwrite,prepare_target,confirm}=>{
            if let Some(target)=disk_arg(&destination){ensure!(!sparse,"sparse is file-only");return clone::restore(&image,target,dry_run,overwrite,prepare_target,confirm.as_deref(),&engine::Engine::new(3,threads)?);}
            ensure!(!dry_run && !overwrite && !prepare_target && confirm.is_none(),"disk restore options require diskN destination");
            let mut reader=BufReader::new(input(&image)?);
            let engine=engine::Engine::new(3,threads)?;
            if disk_image::is_disk(&mut reader)?{let mut img=disk_image::DiskImage::open(reader,&engine)?;let size=img.size;let sector=img.sector;clone::layout(&mut img,size,size,sector)?;img.seek(SeekFrom::Start(0))?;let mut w=sparse::Output::new(output(&destination)?,sparse)?;std::io::copy(&mut img,&mut w)?;w.finish(size)?;println!("Restored {size} whole-disk logical bytes");return Ok(());}
            let v2=is_v2(&mut reader)?;
            // Validate before opening destination, then validate again during extraction.
            if v2 {smart::scan_with(&mut reader,None,None,&engine)?;}else{scan_with(&mut reader,None,&engine)?;}
            reader.seek(SeekFrom::Start(0))?;
            let mut w=crate::sparse::Output::new(output(&destination)?,sparse)?;
            let size=if v2 {smart::scan_with(&mut reader,Some(&mut w),None,&engine)?}else{scan_with(&mut reader,Some(&mut w),&engine)?};
            w.finish(size)?;
            println!("Restored {size} logical bytes");Ok(())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn help_contract() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        let help=Cli::try_parse_from(["diskdump","help","qemu"]).err().unwrap().to_string();
        assert!(help.contains("DISKDUMP_QEMU_IMG") && help.contains("qemu-utils") && help.contains("qemu --check"));
        let top=Cli::try_parse_from(["diskdump","--help"]).err().unwrap().to_string();
        assert!(top.contains("backup") && top.contains("help qemu"));
        let dump=Cli::try_parse_from(["diskdump","dump","--help"]).err().unwrap().to_string();
        assert!(dump.contains("VSS") && dump.contains("ZSTD") && dump.contains("windows.vhdx"));
        let restore=Cli::try_parse_from(["diskdump","restore","--help"]).err().unwrap().to_string();
        assert!(restore.contains("dry-run") && restore.contains("destroys destination data"));
        assert!(matches!(Cli::try_parse_from(["diskdump","qemu","--check"]).unwrap().cmd,Command::Qemu{check:true}));
    }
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
        let status=crate::system_command::command("powershell.exe")?.args(["-NoProfile","-NonInteractive","-Command","Get-Disk | Format-Table Number,FriendlyName,SerialNumber,Size,IsOffline,IsBoot,IsSystem"]).status()?;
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
    #[cfg(windows)]
    { windows_source(p,offline) }
    #[cfg(not(any(target_os="linux",windows)))]
    { let _=(p,offline); anyhow::bail!("physical capture not enabled on this platform") }
}
// Build a bounded in-memory index from the existing DDR v1 stream, without changing its format.
// Verify the complete archive before extracting a range; use the same open handle.
fn read_range(image:&Path,offset:u64,length:u64,destination:&Path,fast:bool)->Result<()> {
    let mut f=BufReader::new(input(image)?);
    if disk_image::is_disk(&mut f)?{ensure!(!fast,"Whole-disk DDR requires full verification");let mut img=disk_image::DiskImage::open(f,&engine::Engine::new(3,0)?)?;ensure!(offset.checked_add(length).is_some_and(|end|end<=img.size),"range outside image");img.seek(SeekFrom::Start(offset))?;let mut w=BufWriter::new(output(destination)?);ensure!(std::io::copy(&mut img.take(length),&mut w)?==length,"short archive read");w.flush()?;w.get_ref().sync_all()?;return Ok(());}
    if fast {ensure!(is_v2(&mut f)?,"fast indexed read requires DDR v2"); eprintln!("WARNING: indexed read checks selected block hashes only; run verify for full integrity.");let mut w=BufWriter::new(output(destination)?);smart::indexed_read(&mut f,offset,length,&mut w)?;w.flush()?;w.get_ref().sync_all()?;return Ok(());}
    if is_v2(&mut f)? {let size=smart::scan(&mut f,None,None)?; let end=offset.checked_add(length).context("range overflow")?; ensure!(end<=size,"range outside image"); f.seek(SeekFrom::Start(0))?; let mut w=BufWriter::new(output(destination)?); smart::scan(&mut f,Some(&mut w),Some((offset,end)))?; w.flush()?; w.get_ref().sync_all()?; return Ok(());}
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

#[cfg(windows)]
fn disk_number(s:&str)->Result<u32> {
    let lower=s.to_ascii_lowercase();
    let digits=lower.strip_prefix("disk").or_else(||lower.strip_prefix(r"\\.\physicaldrive")).context("use diskN or an ordinary image file")?;
    ensure!(!digits.is_empty() && digits.bytes().all(|c|c.is_ascii_digit()),"invalid disk number");
    Ok(digits.parse()?)
}
#[cfg(windows)]
fn ps(script:&str)->Result<String>{
    let script=format!("[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); {}",script);
    let o=crate::system_command::command("powershell.exe")?.args(["-NoProfile","-NonInteractive","-Command",&script]).output()?;
    ensure!(o.status.success(),"PowerShell failed: {}",String::from_utf8_lossy(&o.stderr));
    Ok(String::from_utf8(o.stdout)?.trim().to_string())
}
#[cfg(windows)]
fn offline_disk_info(n:u32)->Result<(u64,String)> {
    let script=format!("$ErrorActionPreference='Stop'; $d=Get-Disk -Number {}; if (!$d.IsOffline -or !$d.IsReadOnly -or $d.IsBoot -or $d.IsSystem) {{ throw 'Disk must already be offline, read-only, and not a boot/system disk' }}; if ([string]::IsNullOrWhiteSpace($d.UniqueId)) {{ throw 'Missing disk identity' }}; [Console]::WriteLine($d.Size); [Console]::WriteLine($d.UniqueId)",n);
    let out=ps(&script)?;
    let mut lines=out.lines();
    let size:u64=lines.next().context("missing disk size")?.trim().parse()?;
    let id=lines.next().context("missing disk identity")?.trim().to_owned();
    ensure!(size>0 && !id.is_empty() && lines.next().is_none(),"invalid disk information");
    Ok((size,id))
}
#[cfg(windows)]
fn windows_source(p:&Path,offline:bool)->Result<(File,u64,bool)> {
    use std::os::windows::fs::OpenOptionsExt;
    ensure!(offline,"physical capture requires --offline");
    let n=disk_number(&p.to_string_lossy())?;
    let before=offline_disk_info(n)?;
    // No write access requested. Share flags are required by Windows physical disks.
    let path=format!(r"\\.\PhysicalDrive{}",n);
    let f=OpenOptions::new().read(true).share_mode(3).open(path)?;
    let after=offline_disk_info(n)?;
    ensure!(before==after,"disk identity or size changed");
    ensure!(before.0%4096==0,"prototype requires disk length aligned to 4096 bytes");
    eprintln!("Offline read-only disk {}: {} bytes; ID {}",n,before.0,before.1);
    Ok((f,before.0,false))
}
fn inspect_volume(volume:&str)->Result<()> {
    #[cfg(windows)]
    {
        let b=volume.as_bytes();
        ensure!(b.len()==2 && b[0].is_ascii_alphabetic() && b[1]==b':',"use a drive letter such as C:");
        let letter=b[0].to_ascii_uppercase() as char;
        let script=format!("$ErrorActionPreference='Stop'; $v=Get-Volume -DriveLetter '{0}'; $p=Get-Partition -DriveLetter '{0}'; $d=$p | Get-Disk; $v | Select-Object DriveLetter,FileSystem,Size,SizeRemaining,HealthStatus | Format-List; $p | Select-Object DiskNumber,PartitionNumber,Offset,Size | Format-List; $d | Select-Object Number,PartitionStyle,IsBoot,IsSystem | Format-List; if ($v.FileSystem -eq 'NTFS') {{ try {{ Get-PartitionSupportedSize -DriveLetter '{0}' | Format-List }} catch {{ Write-Warning ('Minimum size unavailable: ' + $_.Exception.Message + ' [' + $_.FullyQualifiedErrorId + ']') }} }}",letter);
        println!("{}",ps(&script)?);
        println!("SizeMin is advisory for the current partition, not a guaranteed restore size.");
    }
    #[cfg(not(windows))]
    {let _=volume; anyhow::bail!("volume inspection currently Windows only");}
    Ok(())
}
#[cfg(all(test,windows))]
mod windows_tests {
    use super::*;
    #[test] fn parses_disk_numbers() {
        assert_eq!(disk_number("disk12").unwrap(),12);
        assert_eq!(disk_number(r"\\.\PhysicalDrive0").unwrap(),0);
        assert!(disk_number("C:").is_err());
        assert!(disk_number("disk1;foo").is_err());
    }
}

fn is_v2(r:&mut (impl Read+Seek))->Result<bool>{let mut magic=[0;8];r.read_exact(&mut magic)?;r.seek(SeekFrom::Start(0))?;Ok(&magic==smart::MAGIC2)}
