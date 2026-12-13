//! File-only virtual disk export. Never attach an output during capture.
use anyhow::{ensure,Context,Result};
use std::{fs::{self,File,OpenOptions},io::{Read,Write,Seek,SeekFrom,BufReader},path::{Path,PathBuf}};
const MIB:u64=1024*1024;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Format{Vhd,Vhdx}
impl Format{
    pub fn from_path(p:&Path)->Option<Self>{match p.extension()?.to_str()?.to_ascii_lowercase().as_str(){"vhd"=>Some(Self::Vhd),"vhdx"=>Some(Self::Vhdx),_=>None}}
    fn driver(self)->&'static str{match self{Self::Vhd=>"vpc",Self::Vhdx=>"vhdx"}}
    fn options(self,fixed:bool)->&'static str{match (self,fixed){(Self::Vhd,_)=>"subformat=fixed,force_size=on",(Self::Vhdx,true)=>"subformat=fixed",(Self::Vhdx,false)=>"subformat=dynamic,block_state_zero=on"}}
    pub(crate) fn validate(self,size:u64)->Result<()>{
        ensure!(size>0 && size%512==0,"virtual disk must have aligned 512-byte sectors");
        if self==Self::Vhd{ensure!(size%MIB==0 && size<=2040*1024*MIB,"fixed VHD requires 1 MiB alignment and at most 2040 GiB; no implicit resize");}
        Ok(())
    }
}
fn abs(p:&Path)->Result<PathBuf>{Ok(if p.is_absolute(){p.to_owned()}else{std::env::current_dir()?.join(p)})}
fn qemu()->Result<PathBuf>{
    // Explicit override, executable-relative bundle, absolute PATH, known install locations.
    // Resolve before launching so the staging directory cannot supply a binary.
    let name=if cfg!(windows){"qemu-img.exe"}else{"qemu-img"};
    let exe=if let Some(p)=std::env::var_os("DISKDUMP_QEMU_IMG"){
        let p=PathBuf::from(p);ensure!(p.is_absolute(),"DISKDUMP_QEMU_IMG must be an absolute executable path. Run diskdump help qemu.");p
    }else{
        let bundled=std::env::current_exe()?.parent().context("missing executable directory")?.join("tools").join("qemu").join(name);
        let mut candidates=vec![bundled];
        candidates.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p|p.is_absolute()).map(|p|p.join(name)));
        #[cfg(windows)]
        for key in ["ProgramFiles","ProgramW6432"]{
            if let Some(p)=std::env::var_os(key){let p=PathBuf::from(p);if p.is_absolute(){candidates.push(p.join("qemu").join(name));}}
        }
        candidates.into_iter().find(|p|p.is_file()).context(crate::cli_help::QEMU_HINT)?
    };
    let exe=exe.canonicalize().with_context(||format!("Cannot resolve qemu-img at {}. Check DISKDUMP_QEMU_IMG or run diskdump help qemu.",exe.display()))?;ensure!(exe.is_file(),"qemu-img path is not a file. Run diskdump help qemu.");
    let status=crate::qemu_command::command(&exe)?.arg("--version").status().with_context(||format!("Cannot launch {}. Check runtime DLLs/dependencies; run diskdump help qemu.",exe.display()))?;ensure!(status.success(),"qemu-img version check failed; run diskdump help qemu");Ok(exe)
}
pub fn check_qemu()->Result<()>{let exe=qemu()?;println!("Resolved qemu-img: {}\nQEMU check: PASS",exe.display());Ok(())}
fn new_file(p:&Path)->Result<File>{
    let mut o=OpenOptions::new();o.read(true).write(true).create_new(true);
    #[cfg(windows)] {use std::os::windows::fs::OpenOptionsExt;o.share_mode(1);}
    Ok(o.open(p)?)
}
fn unused(p:&Path)->Result<()>{match fs::symlink_metadata(p){Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(()),Ok(_)=>anyhow::bail!("destination already exists"),Err(e)=>Err(e.into())}}
struct Stage{dir:PathBuf,keep_raw:bool}
impl Stage{
    fn new(parent:&Path)->Result<Self>{
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let dir=parent.join(format!(".diskdump-{}-{stamp}",std::process::id()));
        let mut b=fs::DirBuilder::new();
        #[cfg(unix)] {use std::os::unix::fs::DirBuilderExt;b.mode(0o700);}
        b.create(&dir)?;Ok(Self{dir,keep_raw:false})
    }
}
impl Drop for Stage{fn drop(&mut self){
    // Delete only the two owned staging filenames, never recurse.
    for n in ["source.raw","image.tmp"]{if n=="source.raw" && self.keep_raw{continue;}let p=self.dir.join(n);if let Err(e)=fs::remove_file(&p){if e.kind()!=std::io::ErrorKind::NotFound{eprintln!("WARNING: remove temporary {} manually: {e}",p.display());}}}
    if self.keep_raw{eprintln!("Verified staging RAW retained: {}",self.dir.join("source.raw").display());return;}
    if let Err(e)=fs::remove_dir(&self.dir){eprintln!("WARNING: temporary directory {} retained: {e}",self.dir.display());}
}}
// Parse only the top-level image size. QEMU may repeat virtual-size inside
// format-specific metadata. Reject duplicate root fields rather than silently
// accepting the last one; ignore unknown, properly parsed JSON values.
fn virtual_size(json:&str)->Result<u64>{
    use serde::de::{self,MapAccess,Visitor,IgnoredAny};
    use serde::Deserializer;
    struct ImageSize;
    impl<'de> Visitor<'de> for ImageSize{
        type Value=u64;
        fn expecting(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
            f.write_str("a QEMU image info object with one unsigned integer virtual-size")
        }
        fn visit_map<A:MapAccess<'de>>(self,mut map:A)->std::result::Result<u64,A::Error>{
            let mut size=None;
            while let Some(key)=map.next_key::<String>()?{
                if key=="virtual-size"{
                    if size.is_some(){return Err(de::Error::duplicate_field("virtual-size"));}
                    size=Some(map.next_value::<u64>()?);
                }else{
                    map.next_value::<IgnoredAny>()?;
                }
            }
            size.ok_or_else(||de::Error::missing_field("virtual-size"))
        }
    }
    let mut parser=serde_json::Deserializer::from_str(json);
    let size=parser.deserialize_map(ImageSize).context("invalid qemu-img image info")?;
    parser.end().context("unexpected trailing qemu-img JSON")?;
    Ok(size)
}
fn check_size(exe:&Path,p:&Path,format:Format,size:u64)->Result<()>{
    let o=crate::qemu_command::command(exe)?.args(["info","--output=json","-f",format.driver()]).arg(p).output()?;
    ensure!(o.status.success(),"qemu-img info failed: {}",String::from_utf8_lossy(&o.stderr));
    ensure!(virtual_size(std::str::from_utf8(&o.stdout)?)?==size,"virtual size differs");
    if format==Format::Vhd{ensure!(fs::metadata(p)?.len()==size+512,"fixed VHD file length must equal logical size + 512");}
    Ok(())
}
// Windows Virtual Disk APIs reject sparse, compressed or EFS-encrypted
// backing files. Normalize only our own newly converted output, never inputs
// or an existing image requested for mount.
#[cfg(windows)]
fn mountable_attributes(attrs:u32)->Result<()>{
    ensure!(attrs&0x800==0,"VHD/VHDX backing file uses NTFS compression; choose an uncompressed destination");
    ensure!(attrs&0x4000==0,"VHD/VHDX backing file uses EFS encryption; choose an unencrypted destination");
    ensure!(attrs&0x200==0,"VHD/VHDX backing file is sparse; with the image detached, check free space and use fsutil sparse setflag <file> 0, or export again");
    Ok(())
}
#[cfg(windows)]
fn normalize_output(path:&Path,parent:&Path,expected_disk:u32)->Result<File>{
    use std::os::windows::fs::MetadataExt;
    let f=crate::image_guard::open(path,true)?;
    ensure!(f.metadata()?.is_file(),"expected regular converted image");
    ensure!(crate::win_storage::file_disk(&f)?==expected_disk,"converted image disk mismatch");
    let attrs=f.metadata()?.file_attributes();
    mountable_attributes(attrs&!0x200)?;
    if attrs&0x200!=0{
        let length=f.metadata()?.len();
        let used=allocated(path)?;
        let free=available(parent)?;
        // Approximation: allocation granularity, metadata, quotas and races
        // may still require more space; the native operation must succeed.
        let additional=length.saturating_sub(used);
        println!("Removing SparseFile in place: estimated additional {:.2} GiB; available {:.2} GiB",gib(additional),gib(free));
        ensure!(free>=additional,"insufficient free space to normalize VHD/VHDX; need about {:.2} GiB more",gib(additional));
        crate::sparse::clear(&f)?;
        ensure!(f.metadata()?.len()==length,"converted file length changed while clearing sparse attribute");
    }
    mountable_attributes(f.metadata()?.file_attributes())?;
    f.sync_all()?;
    println!("Windows VHD/VHDX attributes: PASS (not sparse, compressed or EFS-encrypted)");
    Ok(f)
}
// Free space and allocated-size diagnostics. Dynamic VHDX allocation depends on
// virtual blocks and metadata; allocated RAW bytes are an estimate, not a bound.
#[cfg(windows)]
fn available(path:&Path)->Result<u64>{
    use std::os::windows::ffi::OsStrExt;
    #[link(name="kernel32")]
    extern "system"{fn GetDiskFreeSpaceExW(path:*const u16,available:*mut u64,total:*mut u64,free:*mut u64)->i32;}
    let name:Vec<u16>=path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut n=0;
    if unsafe{GetDiskFreeSpaceExW(name.as_ptr(),&mut n,std::ptr::null_mut(),std::ptr::null_mut())}==0{return Err(std::io::Error::last_os_error()).context("query destination free space");}
    Ok(n)
}
#[cfg(windows)]
fn allocated(path:&Path)->Result<u64>{
    use std::os::windows::ffi::OsStrExt;
    #[link(name="kernel32")]
    extern "system"{fn GetCompressedFileSizeW(path:*const u16,high:*mut u32)->u32;fn SetLastError(error:u32);fn GetLastError()->u32;}
    let name:Vec<u16>=path.as_os_str().encode_wide().chain(Some(0)).collect();let mut high=0;
    let low=unsafe{SetLastError(0);GetCompressedFileSizeW(name.as_ptr(),&mut high)};
    if low==u32::MAX && unsafe{GetLastError()}!=0{return Err(std::io::Error::last_os_error()).context("query allocated staging bytes");}
    Ok((u64::from(high)<<32)|u64::from(low))
}
#[cfg(target_os="linux")]
fn available(path:&Path)->Result<u64>{
    use std::os::unix::ffi::OsStrExt;
    let p=std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut v=std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe{libc::statvfs(p.as_ptr(),v.as_mut_ptr())}!=0{return Err(std::io::Error::last_os_error()).context("query destination free space");}
    let v=unsafe{v.assume_init()};Ok((v.f_bavail as u64).saturating_mul(v.f_frsize as u64))
}
#[cfg(target_os="linux")]
fn allocated(path:&Path)->Result<u64>{use std::os::unix::fs::MetadataExt;Ok(fs::metadata(path)?.blocks().saturating_mul(512))}
#[cfg(not(any(windows,target_os="linux")))]
fn available(_:&Path)->Result<u64>{anyhow::bail!("free space query unsupported")}
#[cfg(not(any(windows,target_os="linux")))]
fn allocated(path:&Path)->Result<u64>{Ok(fs::metadata(path)?.len())}
fn gib(n:u64)->f64{n as f64/1073741824.0}
fn space_report(parent:&Path,raw:&Path,size:u64,format:Format,fixed:bool)->Result<()>{
    let free=available(parent)?;let used=allocated(raw)?;
    println!("Staging RAW: {:.2} GiB allocated / {:.2} GiB logical; destination free: {:.2} GiB",gib(used),gib(size),gib(free));
    if format==Format::Vhd || fixed{
        let minimum=if format==Format::Vhd{size.checked_add(512).context("fixed VHD size overflow")?}else{size};
        ensure!(free>=minimum,"insufficient destination space for fixed image (minimum {:.2} GiB; free {:.2} GiB); use a larger destination or separate --staging-dir",gib(minimum),gib(free));
    }else if free<used{
        eprintln!("WARNING: destination free space is below the allocated RAW size; dynamic VHDX may need at least comparable space plus metadata. Consider a larger destination or separate --staging-dir.");
    }
    Ok(())
}
// Capture into sparse staging, then convert and compare. Only the output
// temporary file must reside on the destination volume for atomic publication.
pub fn produce(dest:&Path,fixed:bool,capture:impl FnOnce(&Path)->Result<u64>)->Result<()>{
    produce_with_options(dest,fixed,None,false,capture)
}
fn produce_with_options(dest:&Path,fixed:bool,staging:Option<&Path>,keep_raw:bool,capture:impl FnOnce(&Path)->Result<u64>)->Result<()>{
    let format=Format::from_path(dest).context("output must be .vhd or .vhdx")?;
    let exe=qemu()?;let dest=abs(dest)?;unused(&dest)?;
    let parent=dest.parent().context("missing destination directory")?;
    let raw_parent=match staging{Some(p)=>abs(p)?,None=>parent.to_owned()};
    #[cfg(windows)] let guard=crate::win_storage::archive_directory(parent)?;
    #[cfg(windows)] let raw_guard=crate::win_storage::archive_directory(&raw_parent)?;
    println!("Destination free before staging: {:.2} GiB; staging volume free: {:.2} GiB",gib(available(parent)?),gib(available(&raw_parent)?));
    let mut raw_stage=Stage::new(&raw_parent)?;
    let out_stage=Stage::new(parent)?;
    #[cfg(windows)] let stage_guard=crate::win_storage::archive_directory(&raw_stage.dir)?;
    #[cfg(windows)] let out_guard=crate::win_storage::archive_directory(&out_stage.dir)?;
    #[cfg(windows)] ensure!(stage_guard.disk==raw_guard.disk && out_guard.disk==guard.disk,"staging directory disk mismatch");
    let raw=raw_stage.dir.join("source.raw");let tmp=out_stage.dir.join("image.tmp");
    println!("Virtual disk staging: {}",raw_stage.dir.display());
    let size=capture(&raw)?;format.validate(size)?;
    ensure!(fs::metadata(&raw)?.len()==size,"staged RAW length mismatch");
    #[cfg(windows)] ensure!(crate::win_storage::path_disk(&raw)?==stage_guard.disk,"staged RAW disk mismatch");
    let mut src=crate::image_guard::open(&raw,false)?;crate::clone::layout(&mut src,size,size,512)?;
    // Only a completed, layout-validated RAW may be deliberately retained.
    raw_stage.keep_raw=keep_raw;
    space_report(parent,&raw,size,format,fixed)?;
    let status=crate::qemu_command::command(&exe)?.args(["convert","-p","-f","raw","-O",format.driver(),"-o",format.options(fixed)]).arg(&raw).arg(&tmp).status()?;
    if !status.success(){
        if let Ok(free)=available(parent){eprintln!("Destination free after conversion failure: {:.2} GiB",gib(free));}
        anyhow::bail!("qemu-img convert failed ({status}); check destination capacity/filesystem and QEMU version. Use --staging-dir on another volume and --keep-raw to retain a verified RAW on export failure.");
    }
    #[cfg(windows)] let result=normalize_output(&tmp,parent,out_guard.disk)?;
    #[cfg(not(windows))] let result=crate::image_guard::open(&tmp,true)?;
    check_size(&exe,&tmp,format,size)?;
    let status=crate::qemu_command::command(&exe)?.args(["compare","-p","-f","raw","-F",format.driver()]).arg(&raw).arg(&tmp).status()?;
    ensure!(status.success(),"virtual disk content comparison failed");

    #[cfg(windows)] ensure!(crate::win_storage::file_disk(&result)?==out_guard.disk,"virtual disk output ownership mismatch");

    crate::image_guard::publish(&result,&tmp,&dest).context("publish verified image without replacing an existing file (requires hard-link support)")?;
    raw_stage.keep_raw=false;
    println!("Virtual disk verified: {} ({size} logical bytes)",dest.display());Ok(())
}
pub fn capture_raw(r:&mut impl Read,size:u64,path:&Path)->Result<()>{
    let file=new_file(path)?;
    #[cfg(windows)] {let parent=path.parent().context("missing staging parent")?;ensure!(crate::win_storage::file_disk(&file)?==crate::win_storage::path_disk(parent)?,"staging file ownership changed");}
    let mut w=crate::sparse::Output::new(file,true)?;
    let mut remaining=size;let mut progress=crate::engine::Progress::new("Virtual disk capture",size);let mut b=vec![0;4*1024*1024];
    while remaining>0{let n=remaining.min(b.len() as u64) as usize;r.read_exact(&mut b[..n])?;w.write_all(&b[..n])?;remaining-=n as u64;progress.update(size-remaining,"sparse RAW");}
    w.finish(size)?;progress.finish();Ok(())
}
fn volume_mbr(size:u64,signature:u32)->Result<[u8;512]>{
    ensure!(size>=512 && size%512==0 && size/512<=u32::MAX as u64-2048,"legacy volume too large or unaligned for MBR wrapper");
    let mut b=[0u8;512];b[440..444].copy_from_slice(&signature.max(1).to_le_bytes());
    b[450]=0x07;b[447..450].copy_from_slice(&[0xfe,0xff,0xff]);b[451..454].copy_from_slice(&[0xfe,0xff,0xff]);
    b[454..458].copy_from_slice(&2048u32.to_le_bytes());b[458..462].copy_from_slice(&((size/512) as u32).to_le_bytes());b[510]=0x55;b[511]=0xaa;Ok(b)
}
// A virtual image is produced in the destination directory, not in a RAW file.
// Compare the output against a second independent read of the verified DDR.
fn produce_stream(dest:&Path,fixed:bool,image:&mut (impl Read+Seek),size:u64)->Result<()>{
    stream_transaction(dest,fixed,size,false,|_,convert| convert(image))
}

// The owner controls the source lifetime. A conversion can only prepare a
// pinned file. Publication requires the owner to return successfully, including
// post-capture checks and cleanup of any snapshot.
pub(crate) fn stream_transaction<R:Read+Seek>(
    dest:&Path, fixed:bool, size:u64, live:bool,
    owner:impl FnOnce(&Path,&mut dyn FnMut(&mut R)->Result<()>)->Result<()>,
)->Result<()>{
    let format=Format::from_path(dest).context("output must be .vhd or .vhdx")?;
    format.validate(size)?;
    let exe=qemu()?;let dest=abs(dest)?;unused(&dest)?;
    let parent=dest.parent().context("missing destination directory")?;
    #[cfg(windows)] let guard=crate::win_storage::archive_directory(parent)?;
    let free=available(parent)?;
    println!("Direct virtual conversion (no intermediate RAW): {:.2} GiB logical; {:.2} GiB destination free",gib(size),gib(free));
    if format==Format::Vhd || fixed{
        let minimum=if format==Format::Vhd{size.checked_add(512).context("fixed VHD size overflow")?}else{size};
        ensure!(free>=minimum,"insufficient free space for fixed image: {:.2} GiB minimum",gib(minimum));
    }
    let stage=Stage::new(parent)?;
    #[cfg(windows)] let out_guard=crate::win_storage::archive_directory(&stage.dir)?;
    #[cfg(windows)] ensure!(out_guard.disk==guard.disk,"output directory disk mismatch");
    let tmp=stage.dir.join("image.tmp");
    let mut prepared=None;
    let mut attempted=false;
    owner(&stage.dir,&mut |image| {
        ensure!(!attempted,"conversion may only run once");
        attempted=true;
        let started=std::time::Instant::now();
        let mut cmd=crate::qemu_command::command(&exe)?;
        // Single coroutine keeps the bounded single-block DDR cache effective.
        cmd.args(["convert","-p","-m","1","-f","raw","-O",format.driver(),"-o",format.options(fixed)]);
        let (mut checked,mut plain)=if live {(Some(crate::pass_check::Checked::new(image,size)?),None)} else {(None,Some(image))};
        if let Some(reader)=checked.as_mut(){
            crate::stream_nbd::run(reader,size,&mut cmd,&[tmp.as_os_str()]).context("live conversion failed")?;
            reader.compare()?;
            println!("Live source first pass indexed; checking each 1 MiB block again during comparison");
        }else{
            crate::stream_nbd::run(plain.as_deref_mut().context("missing DDR reader")?,size,&mut cmd,&[tmp.as_os_str()]).context("streamed conversion failed; no final image published")?;
        }
        #[cfg(windows)] let result=normalize_output(&tmp,parent,out_guard.disk)?;
        #[cfg(not(windows))] let result=crate::image_guard::open(&tmp,true)?;
        check_size(&exe,&tmp,format,size)?;
        println!("Comparing virtual image against retained source (no RAW)...");
        let mut cmd=crate::qemu_command::command(&exe)?;cmd.args(["compare","-p","-f","raw","-F",format.driver()]);
        if let Some(reader)=checked.as_mut(){
            crate::stream_nbd::run(reader,size,&mut cmd,&[tmp.as_os_str()]).context("live comparison failed; inspect source hash errors and QEMU output")?;
        }else{
            crate::stream_nbd::run(plain.as_deref_mut().context("missing DDR reader")?,size,&mut cmd,&[tmp.as_os_str()]).context("streamed content comparison failed")?;
        }

        #[cfg(windows)] ensure!(crate::win_storage::file_disk(&result)?==out_guard.disk,"virtual disk output ownership mismatch");

        println!("Conversion and comparison completed in {}",crate::engine::duration(started.elapsed()));
        prepared=Some(result);
        Ok(())
    })?;
    let result=prepared.context("source closed without a verified conversion")?;
    #[cfg(windows)] ensure!(crate::win_storage::file_disk(&result)?==out_guard.disk,"output disk changed before publication");
    crate::image_guard::publish(&result,&tmp,&dest).context("publish verified image without overwriting existing file")?;
    println!("Virtual disk verified: {} ({size} logical bytes; no RAW)",dest.display());Ok(())
}
// DDR v2 contains a volume, not a bootable disk. Synthesize the same 1 MiB
// MBR prefix and zero padding used by the existing staging path.
struct VolumeDisk<R>{volume:R,volume_size:u64,size:u64,pos:u64,mbr:[u8;512]}
impl<R:Read+Seek> Read for VolumeDisk<R>{
    fn read(&mut self,b:&mut [u8])->std::io::Result<usize>{
        if self.pos>=self.size || b.is_empty(){return Ok(0);}
        let n=(self.size-self.pos).min(b.len() as u64) as usize;
        if self.pos<512{
            let k=n.min((512-self.pos) as usize);
            b[..k].copy_from_slice(&self.mbr[self.pos as usize..self.pos as usize+k]);self.pos+=k as u64;return Ok(k);
        }
        if self.pos<MIB{
            let k=n.min((MIB-self.pos) as usize);b[..k].fill(0);self.pos+=k as u64;return Ok(k);
        }
        let off=self.pos-MIB;
        if off<self.volume_size{
            let k=n.min((self.volume_size-off) as usize);
            self.volume.seek(SeekFrom::Start(off))?;
            self.volume.read_exact(&mut b[..k])?;self.pos+=k as u64;return Ok(k);
        }
        b[..n].fill(0);self.pos+=n as u64;Ok(n)
    }
}
impl<R> Seek for VolumeDisk<R>{
    fn seek(&mut self,p:SeekFrom)->std::io::Result<u64>{
        let n=match p{SeekFrom::Start(v)=>v as i128,SeekFrom::Current(v)=>self.pos as i128+v as i128,SeekFrom::End(v)=>self.size as i128+v as i128};
        if n<0 || n>self.size as i128{return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"volume disk seek out of bounds"));}
        self.pos=n as u64;Ok(self.pos)
    }
}
#[cfg(test)]
pub fn export(image:&Path,dest:&Path,fixed:bool,engine:&crate::engine::Engine)->Result<()>{export_with_options(image,dest,fixed,engine,None,false)}
pub fn export_with_options(image:&Path,dest:&Path,fixed:bool,engine:&crate::engine::Engine,staging:Option<&Path>,keep_raw:bool)->Result<()>{
    Format::from_path(dest).context("output must be .vhd or .vhdx")?;unused(dest)?;
    #[cfg(windows)] let checked=crate::win_storage::plain_path(image)?;
    #[cfg(not(windows))] let checked=image.to_owned();
    let file=crate::image_guard::open(&checked,false)?;
    let mut reader=BufReader::new(file);
    if crate::disk_image::is_disk(&mut reader)?{
        let mut img=crate::disk_image::DiskImage::open(reader,engine)?;let size=img.size;let sector=img.sector;
        crate::clone::layout(&mut img,size,size,sector)?;
        Format::from_path(dest).context("invalid format")?.validate(size)?;
        img.seek(SeekFrom::Start(0))?;
        if staging.is_none() && !keep_raw{return produce_stream(dest,fixed,&mut img,size);}
        println!("Legacy RAW staging explicitly selected");
        return produce_with_options(dest,fixed,staging,keep_raw,|raw|{capture_raw(&mut img,size,raw)?;Ok(size)});
    }
    // DDR v2 is an NTFS volume, not a disk. Wrap it in a data-only MBR.
    let h=crate::smart::Header::read(&mut reader).context("export requires DDR v2 NTFS volume or DDR v3 whole disk")?;let volume=h.size;
    let total=MIB.checked_add(volume).context("volume size overflow")?.div_ceil(MIB).checked_mul(MIB).context("disk size overflow")?;
    Format::from_path(dest).context("invalid format")?.validate(total)?;
    reader.seek(SeekFrom::Start(0))?;
    volume_mbr(volume,1)?;
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let sig=blake3::hash(&stamp.to_le_bytes());let mbr=volume_mbr(volume,u32::from_le_bytes(sig.as_bytes()[..4].try_into()?))?;
    if staging.is_none() && !keep_raw{
        let mut img=crate::disk_image::DiskImage::open_volume(reader,engine)?;
        ensure!(img.size==volume,"volume size changed");
        let mut boot=[0;512];img.read_exact(&mut boot)?;
        ensure!(&boot[3..11]==b"NTFS    " && boot[510..512]==[0x55,0xaa] && u16::from_le_bytes([boot[11],boot[12]])==512,"unsupported NTFS volume boot sector");
        let mut disk=VolumeDisk{volume:img,volume_size:volume,size:total,pos:0,mbr};
        crate::clone::layout(&mut disk,total,total,512)?;
        println!("DDR v2 exported as data-only disk; not a bootable system backup");
        return produce_stream(dest,fixed,&mut disk,total);
    }
    let verified=crate::smart::scan_with(&mut reader,None,None,engine)?;ensure!(verified==volume,"volume size mismatch");
    reader.seek(SeekFrom::Start(0))?;
    produce_with_options(dest,fixed,staging,keep_raw,|raw|{
        let file=new_file(raw)?;
        #[cfg(windows)] ensure!(crate::win_storage::file_disk(&file)?==crate::win_storage::path_disk(raw.parent().context("missing staging parent")?)?,"volume staging file ownership mismatch");
        let mut w=crate::sparse::Output::new(file,true)?;
        w.write_all(&mbr)?;w.write_all(&vec![0;MIB as usize-512])?;
        ensure!(crate::smart::scan_with(&mut reader,Some(&mut w),None,engine)?==volume,"volume changed");
        w.write_all(&vec![0;(total-MIB-volume) as usize])?;w.finish(total)?;
        let mut f=File::open(raw)?;f.seek(SeekFrom::Start(MIB))?;let mut boot=[0;512];f.read_exact(&mut boot)?;
        ensure!(&boot[3..11]==b"NTFS    " && boot[510..512]==[0x55,0xaa] && u16::from_le_bytes([boot[11],boot[12]])==512,"unsupported NTFS volume boot sector");
        println!("DDR v2 exported as data-only disk; not a bootable system backup");Ok(total)
    })
}
pub fn mount(image:&Path,readonly:bool,no_drive_letter:bool)->Result<()>{
    ensure!(readonly,"only --readonly mount is supported");
    ensure!(Format::from_path(image).is_some(),"mount requires VHD/VHDX; export DDR first");
    #[cfg(windows)] {
        let path=crate::win_storage::plain_path(image)?;
        use std::os::windows::fs::MetadataExt;
        let pinned=crate::image_guard::open(&path,false)?;let meta=pinned.metadata()?;ensure!(meta.is_file(),"mount requires regular image file");
        mountable_attributes(meta.file_attributes())?;
        let text=path.to_str().context("invalid path")?;let text=text.strip_prefix(r"\\?\").unwrap_or(text).replace('\'',"''");
        let flag=if no_drive_letter{" -NoDriveLetter"}else{""};
        let script=format!("$ErrorActionPreference='Stop'; $p='{text}'; if((Get-DiskImage -ImagePath $p).Attached) {{ throw 'Image already attached' }}; Mount-DiskImage -ImagePath $p -Access ReadOnly{flag} -PassThru | Format-List ImagePath,Attached,DevicePath; Get-DiskImage -ImagePath $p | Get-Disk | Format-Table Number,IsOffline,IsReadOnly,Size");
        println!("{}",crate::ps(&script)?);println!("If offline due to a duplicate disk ID, use an isolated VM; do not force online.");Ok(())
    }
    #[cfg(not(windows))] {let _=(image,no_drive_letter);anyhow::bail!("native mount requires Windows")}
}
pub fn unmount(image:&Path)->Result<()>{
    ensure!(Format::from_path(image).is_some(),"unmount requires exact VHD/VHDX path");
    #[cfg(windows)] {
        let path=crate::win_storage::plain_path(image)?;let text=path.to_str().context("invalid path")?;let text=text.strip_prefix(r"\\?\").unwrap_or(text).replace('\'',"''");
        println!("{}",crate::ps(&format!("$ErrorActionPreference='Stop'; $p='{text}'; if(-not (Get-DiskImage -ImagePath $p).Attached) {{ throw 'Image not attached' }}; Dismount-DiskImage -ImagePath $p; if((Get-DiskImage -ImagePath $p).Attached) {{ throw 'Image still attached' }}"))?);println!("Image detached");Ok(())
    }
    #[cfg(not(windows))] {let _=image;anyhow::bail!("native unmount requires Windows")}
}
#[cfg(test)]
mod tests{
 use super::*;
 #[cfg(windows)]
 #[test]fn mount_attributes(){
    assert!(mountable_attributes(0x20).is_ok());
    for attrs in [0x200,0x800,0x4000,0x4200]{assert!(mountable_attributes(attrs).is_err());}
 }
 #[test]fn virtual_volume_boundaries(){
    let bytes=vec![77;MIB as usize+512];
    let mut d=VolumeDisk{volume:std::io::Cursor::new(&bytes),volume_size:bytes.len() as u64,size:3*MIB,pos:0,mbr:volume_mbr(bytes.len() as u64,123).unwrap()};
    let mut b=[0;4];d.seek(SeekFrom::Start(MIB-2)).unwrap();d.read_exact(&mut b).unwrap();assert_eq!(b,[0,0,77,77]);
    d.seek(SeekFrom::Start(MIB+bytes.len() as u64-2)).unwrap();d.read_exact(&mut b).unwrap();assert_eq!(b,[77,77,0,0]);
    assert!(d.seek(SeekFrom::End(1)).is_err());
 }
 #[test]fn formats_and_geometry(){assert_eq!(Format::from_path(Path::new("x.VHDX")),Some(Format::Vhdx));assert!(Format::Vhd.validate(MIB).is_ok());assert!(Format::Vhd.validate(MIB+512).is_err());assert!(Format::Vhdx.validate(MIB+512).is_ok());}
 #[test]fn size_parser(){
    assert_eq!(virtual_size(r#"{"virtual-size":1048576,"format":"vhdx"}"#).unwrap(),MIB);
    assert_eq!(virtual_size(r#"{"format-specific":{"data":{"virtual-size":99}},"virtual-size":85899345920,"filename":"virtual-size","nested":[{"virtual-size":12}]}"#).unwrap(),85899345920);
    assert_eq!(virtual_size(r#"{"virtual\u002dsize":1048576}"#).unwrap(),MIB);
    for bad in [
        r#"{}"#,
        r#"{"format-specific":{"virtual-size":1048576}}"#,
        r#"{"virtual-size":1,"virtual-size":2}"#,
        r#"{"virtual-size":-1}"#,
        r#"{"virtual-size":1.5}"#,
        r#"{"virtual-size":"1048576"}"#,
        r#"{"virtual-size":null}"#,
        r#"{"virtual-size":18446744073709551616}"#,
        r#"{"virtual-size":1,"nested":{"x":}}"#,
        r#"{"virtual-size":1} trailing"#,
        r#"[{"virtual-size":1}]"#,
    ]{assert!(virtual_size(bad).is_err(),"accepted invalid metadata: {bad}");}
 }
 #[test]fn wrapper(){let b=volume_mbr(16*MIB,123).unwrap();assert_eq!(b[450],7);assert_eq!(u32::from_le_bytes(b[454..458].try_into().unwrap()),2048);assert_eq!(u32::from_le_bytes(b[458..462].try_into().unwrap()),32768);assert_eq!(&b[510..],&[0x55,0xaa]);assert!(volume_mbr(513,1).is_err());}
 // Runs against real qemu-img only when explicitly enabled in CI.
 #[test]fn real_conversion(){
    if std::env::var("DISKDUMP_TEST_QEMU").as_deref()!=Ok("1"){return;}
    let stage=Stage::new(&std::env::temp_dir()).unwrap();
    let mbr=volume_mbr(MIB,123).unwrap();
    let mut data=vec![0;2*MIB as usize];data[..512].copy_from_slice(&mbr);
    data[MIB as usize+512..MIB as usize+1024].fill(42);
    let engine=crate::engine::Engine::new(3,2).unwrap();
    let input=stage.dir.join("backup.ddr");
    let mut f=File::create(&input).unwrap();
    crate::disk_image::write(&mut std::io::Cursor::new(&data),&mut f,data.len() as u64,512,&engine).unwrap();drop(f);
    let result=(||->Result<()>{
        // Model the lifetime of the live composite without requesting VSS.
        let path=stage.dir.join("live.vhdx");
        let size=data.len() as u64;
        for failure in ["source changed","snapshot cleanup failed"] {
            let err=stream_transaction(&path,false,size,true,|dir,convert|{
                convert(&mut std::io::Cursor::new(&data))?;
                assert!(!dir.join("source.raw").exists() && !path.exists());
                anyhow::bail!("{failure}")
            }).unwrap_err();
            assert_eq!(err.to_string(),failure);
            assert!(!path.exists());
        }
        let short=stream_transaction(&path,false,size,true,|_,convert|{
            convert(&mut std::io::Cursor::new(&data[..512]))
        });
        assert!(short.is_err() && !path.exists());
        struct Changed(std::io::Cursor<Vec<u8>>,bool);
        impl Seek for Changed {
            fn seek(&mut self,p:SeekFrom)->std::io::Result<u64>{self.0.seek(p)}
        }
        impl Read for Changed {
            fn read(&mut self,b:&mut [u8])->std::io::Result<usize>{
                let n=self.0.read(b)?;
                if self.1 { b[..n].iter_mut().for_each(|v| *v ^= 0xff); }
                if self.0.position()==self.0.get_ref().len() as u64 { self.1=true; }
                Ok(n)
            }
        }
        let mismatch=stream_transaction(&path,false,size,true,|_,convert|{
            convert(&mut Changed(std::io::Cursor::new(data.clone()),false))
        }).unwrap_err();
        assert!(format!("{mismatch:#}").contains("SOURCE BYTES CHANGED"),"{mismatch:#}");
        assert!(!path.exists());
        let mismatch=stream_transaction(&path,false,size,false,|_,convert|{
            convert(&mut Changed(std::io::Cursor::new(data.clone()),false))
        }).unwrap_err();
        assert!(mismatch.to_string().contains("comparison failed"),"{mismatch:#}");
        assert!(!path.exists());
        let collision=stream_transaction(&path,false,size,true,|_,convert|{
            convert(&mut std::io::Cursor::new(&data))?;
            fs::write(&path,b"other process")?;
            Ok(())
        });
        assert!(collision.is_err());
        assert_eq!(fs::read(&path)?,b"other process");
        fs::remove_file(&path)?;
        assert_eq!(fs::read_dir(&stage.dir)?.count(),1,"temporary output leaked");
        for name in ["test.vhdx","test.vhd"]{
            let path=stage.dir.join(name);
            export(&input,&path,false,&engine)?;
            #[cfg(windows)] {use std::os::windows::fs::MetadataExt;mountable_attributes(fs::metadata(&path)?.file_attributes())?;}
            ensure!(export(&input,&path,false,&engine).is_err(),"overwrite accepted");
            fs::remove_file(&path)?;
        }
        let separate=stage.dir.join("separate");fs::create_dir(&separate)?;
        let separated=stage.dir.join("separated.vhdx");export_with_options(&input,&separated,false,&engine,Some(&separate),true)?;
        #[cfg(windows)] {use std::os::windows::fs::MetadataExt;mountable_attributes(fs::metadata(&separated)?.file_attributes())?;}
        ensure!(fs::read_dir(&separate)?.next().is_none(),"staging leaked on success");fs::remove_dir(&separate)?;fs::remove_file(&separated)?;
        let volume=stage.dir.join("volume.ddr");
        let mut bytes=vec![0;2*MIB as usize];bytes[3..11].copy_from_slice(b"NTFS    ");bytes[11..13].copy_from_slice(&512u16.to_le_bytes());bytes[13]=8;bytes[510]=0x55;bytes[511]=0xaa;
        let h=crate::smart::Header{size:bytes.len() as u64,cluster:4096,count:512,map:vec![0xff;64]};
        let mut f=File::create(&volume)?;crate::smart::write_image(&mut std::io::Cursor::new(bytes),&mut f,&h)?;drop(f);
        let wrapped=stage.dir.join("volume.vhdx");export(&volume,&wrapped,false,&engine)?;
        #[cfg(windows)] {use std::os::windows::fs::MetadataExt;mountable_attributes(fs::metadata(&wrapped)?.file_attributes())?;}
        fs::remove_file(volume)?;fs::remove_file(wrapped)?;
        Ok(())
    })();
    let _=fs::remove_file(&input);
    for n in ["test.vhdx","test.vhd","volume.ddr","volume.vhdx"]{let _=fs::remove_file(stage.dir.join(n));}
    result.unwrap();
 }
}
