//! Minimal local, read-only NBD server. No TCP, no automatic kernel attachment.
use anyhow::{ensure,Context,Result};
use std::{fs::{self,OpenOptions},io::{Read,Write,Seek,SeekFrom},os::unix::{fs::{DirBuilderExt,OpenOptionsExt,PermissionsExt,MetadataExt},net::{UnixListener,UnixStream}},path::{Path,PathBuf}};
const OPT_MAGIC:u64=0x49484156454f5054;
const REP_MAGIC:u64=0x0003e889045565a9;
const FLAGS:u16=3; // HAS_FLAGS | READ_ONLY
const MAX_REQUEST:u32=32*1024*1024;
fn u16be(r:&mut impl Read)->Result<u16>{let mut b=[0;2];r.read_exact(&mut b)?;Ok(u16::from_be_bytes(b))}
fn u32be(r:&mut impl Read)->Result<u32>{let mut b=[0;4];r.read_exact(&mut b)?;Ok(u32::from_be_bytes(b))}
fn u64be(r:&mut impl Read)->Result<u64>{let mut b=[0;8];r.read_exact(&mut b)?;Ok(u64::from_be_bytes(b))}
fn opt_reply(w:&mut impl Write,opt:u32,kind:u32,data:&[u8])->Result<()>{
    w.write_all(&REP_MAGIC.to_be_bytes())?;w.write_all(&opt.to_be_bytes())?;w.write_all(&kind.to_be_bytes())?;w.write_all(&(data.len() as u32).to_be_bytes())?;w.write_all(data)?;Ok(())
}
fn reply(w:&mut impl Write,cookie:[u8;8],error:u32,data:&[u8])->Result<()>{
    w.write_all(&0x67446698u32.to_be_bytes())?;w.write_all(&error.to_be_bytes())?;w.write_all(&cookie)?;w.write_all(data)?;Ok(())
}
fn negotiate(s:&mut (impl Read+Write),size:u64)->Result<bool>{
    s.write_all(b"NBDMAGIC")?;s.write_all(&OPT_MAGIC.to_be_bytes())?;s.write_all(&3u16.to_be_bytes())?;
    let flags=u32be(s)?;ensure!(flags&1!=0 && flags&!3==0,"unsupported NBD client flags");
    for _ in 0..64 {
        ensure!(u64be(s)?==OPT_MAGIC,"bad NBD option magic");
        let opt=u32be(s)?;let len=u32be(s)? as usize;ensure!(len<=65536,"oversized NBD option");
        let mut data=vec![0;len];s.read_exact(&mut data)?;
        match opt {
            1=>{ensure!(data.is_empty(),"only the default export exists");s.write_all(&size.to_be_bytes())?;s.write_all(&FLAGS.to_be_bytes())?;if flags&2==0{s.write_all(&[0;124])?;}return Ok(true);}
            2=>{opt_reply(s,opt,1,&[])?;return Ok(false);}
            3 if data.is_empty()=>{opt_reply(s,opt,2,&0u32.to_be_bytes())?;opt_reply(s,opt,1,&[])?;}
            6|7=>{
                if len<6{opt_reply(s,opt,0x80000003,&[])?;continue;}
                let name_len=u32::from_be_bytes(data[..4].try_into()?) as usize;
                if name_len!=0{opt_reply(s,opt,0x80000006,&[])?;continue;}
                let count=u16::from_be_bytes(data[4..6].try_into()?) as usize;
                if len!=6+count*2{opt_reply(s,opt,0x80000003,&[])?;continue;}
                let mut info=0u16.to_be_bytes().to_vec();info.extend(size.to_be_bytes());info.extend(FLAGS.to_be_bytes());
                opt_reply(s,opt,3,&info)?;
                let mut block=3u16.to_be_bytes().to_vec();for n in [1u32,4096,MAX_REQUEST]{block.extend(n.to_be_bytes());}
                opt_reply(s,opt,3,&block)?;opt_reply(s,opt,1,&[])?;
                if opt==7{return Ok(true);}
            }
            _=>opt_reply(s,opt,0x80000001,&[])?,
        }
    }
    anyhow::bail!("too many NBD options")
}
fn session(s:&mut (impl Read+Write),image:&mut (impl Read+Seek),size:u64)->Result<()>{
    if !negotiate(s,size)?{return Ok(());}
    loop{
        let magic=u32be(s)?;ensure!(magic==0x25609513,"bad NBD request magic");
        let flags=u16be(s)?;let cmd=u16be(s)?;let mut cookie=[0;8];s.read_exact(&mut cookie)?;
        let offset=u64be(s)?;let len=u32be(s)?;
        ensure!(len<=MAX_REQUEST,"oversized NBD request");
        match cmd{
            2=>return Ok(()), // disconnect; no reply
            1=>{ // consume bounded write payload, reject, never write image
                let mut remaining=len;let mut buf=[0;65536];
                while remaining>0{let n=remaining.min(buf.len() as u32) as usize;s.read_exact(&mut buf[..n])?;remaining-=n as u32;}
                reply(s,cookie,1,&[])?;
            }
            0=>{
                if flags!=0 || len==0 || !offset.checked_add(len as u64).is_some_and(|end|end<=size){reply(s,cookie,22,&[])?;continue;}
                let mut buf=vec![0;len as usize];
                if let Err(e)=image.seek(SeekFrom::Start(offset)).and_then(|_|image.read_exact(&mut buf)){eprintln!("DDR read failed: {e}");reply(s,cookie,5,&[])?;return Err(e.into());}
                reply(s,cookie,0,&buf)?;
            }
            3|4|6=>reply(s,cookie,1,&[])?, // flush/trim/write zeroes are not advertised
            _=>reply(s,cookie,22,&[])?,
        }
    }
}
struct SocketDir{dir:PathBuf,socket:PathBuf}
impl SocketDir{
    fn new(dir:&Path)->Result<Self>{
        // Always create a fresh private directory. Never unlink pre-existing files.
        let dir=if dir.is_absolute(){dir.to_owned()}else{std::env::current_dir()?.join(dir)};
        let parent=dir.parent().context("missing socket parent")?.canonicalize()?;
        let meta=fs::metadata(&parent)?;let uid=unsafe{libc::geteuid()};
        ensure!(meta.is_dir() && (meta.uid()==uid || meta.uid()==0) && (meta.mode()&0o022==0 || meta.mode()&0o1000!=0),"socket parent must be owned by you/root and private or sticky");
        let name=dir.file_name().context("missing socket directory name")?;
        let dir=parent.join(name);
        fs::DirBuilder::new().mode(0o700).create(&dir).context("socket directory must not exist")?;
        let socket=dir.join("ddr.sock");Ok(Self{dir,socket})
    }
}
impl Drop for SocketDir{fn drop(&mut self){let _=fs::remove_file(&self.socket);let _=fs::remove_dir(&self.dir);}}
pub fn serve(path:&Path,dir:&Path,threads:usize)->Result<()>{
    // No writable handle, no symlink-follow on the final archive component.
    let file=OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path)?;
    ensure!(file.metadata()?.is_file(),"regular DDR file required");
    // Cooperative exclusive advisory lock: external privileged/uncooperative writers remain out of scope.
    use std::os::fd::AsRawFd;
    ensure!(unsafe{libc::flock(file.as_raw_fd(),libc::LOCK_SH|libc::LOCK_NB)}==0,"archive is locked for writing");
    let mut reader=std::io::BufReader::new(file);let engine=crate::engine::Engine::new(3,threads)?;
    let full=crate::disk_image::is_disk(&mut reader)?;
    let mut image=if full{crate::disk_image::DiskImage::open(reader,&engine)?}else{crate::disk_image::DiskImage::open_volume(reader,&engine)?};
    let size=image.size;
    if full{crate::clone::layout(&mut image,size,size,512)?;}else{
        let mut boot=[0;512];image.read_exact(&mut boot)?;
        ensure!(&boot[3..11]==b"NTFS    " && boot[510..512]==[0x55,0xaa] && u16::from_le_bytes([boot[11],boot[12]])==512,"only 512-byte NTFS DDR v2 supported");
    }
    let owned=SocketDir::new(dir)?;
    let listener=UnixListener::bind(&owned.socket)?;
    fs::set_permissions(&owned.socket,fs::Permissions::from_mode(0o600))?;
    println!("Verified DDR; read-only NBD socket: {}",owned.socket.display());
    println!("{} bytes. Connect a single local NBD client; disconnect before stopping.",size);
    let (mut client,_)=listener.accept()?;
    client.set_write_timeout(Some(std::time::Duration::from_secs(60)))?;
    // Idle mounted filesystems may legitimately make no requests for hours.
    session(&mut client,&mut image,size)?;
    println!("NBD session closed");Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;use std::io::Cursor;
    fn request(s:&mut UnixStream,cmd:u16,offset:u64,len:u32)->Result<()>{
        s.write_all(&0x25609513u32.to_be_bytes())?;s.write_all(&0u16.to_be_bytes())?;s.write_all(&cmd.to_be_bytes())?;s.write_all(b"cookie00")?;s.write_all(&offset.to_be_bytes())?;s.write_all(&len.to_be_bytes())?;Ok(())
    }
    fn response(s:&mut UnixStream)->u32{assert_eq!(u32be(s).unwrap(),0x67446698);let e=u32be(s).unwrap();let mut cookie=[0;8];s.read_exact(&mut cookie).unwrap();assert_eq!(&cookie,b"cookie00");e}
    #[test]fn real_qemu_client(){
        if std::env::var("DISKDUMP_TEST_QEMU").as_deref()!=Ok("1"){return;}
        let path=std::env::temp_dir().join(format!("diskdump-nbd-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let owned=SocketDir::new(&path).unwrap();
        let listener=UnixListener::bind(&owned.socket).unwrap();listener.set_nonblocking(true).unwrap();
        let raw=path.join("result.raw");
        let uri=format!("nbd+unix:///?socket={}",owned.socket.display());
        let mut child=std::process::Command::new("qemu-img").args(["convert","-f","raw","-O","raw",&uri]).arg(&raw).spawn().unwrap();
        let start=std::time::Instant::now();
        let client=loop{match listener.accept(){Ok((s,_))=>break Some(s),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock && start.elapsed()<std::time::Duration::from_secs(15)=>std::thread::sleep(std::time::Duration::from_millis(20)),_=>break None}};
        let data=vec![42;1024*1024];
        let result=if let Some(mut client)=client{
            client.set_read_timeout(Some(std::time::Duration::from_secs(15))).unwrap();
            client.set_write_timeout(Some(std::time::Duration::from_secs(15))).unwrap();
            session(&mut client,&mut Cursor::new(&data),data.len() as u64)
        }else{let _=child.kill();Err(anyhow::anyhow!("QEMU failed to connect"))};
        if result.is_err(){let _=child.kill();}
        let status=child.wait().unwrap();
        let bytes=fs::read(&raw);let _=fs::remove_file(&raw);
        result.unwrap();assert!(status.success());assert_eq!(bytes.unwrap(),data);
    }
    #[test]fn read_only_and_bounds(){
        let (mut server,mut client)=UnixStream::pair().unwrap();
        let h=std::thread::spawn(move||session(&mut server,&mut Cursor::new(vec![42;4096]),4096));
        let mut greeting=[0;18];client.read_exact(&mut greeting).unwrap();assert_eq!(&greeting[..8],b"NBDMAGIC");
        client.write_all(&3u32.to_be_bytes()).unwrap();client.write_all(&OPT_MAGIC.to_be_bytes()).unwrap();client.write_all(&1u32.to_be_bytes()).unwrap();client.write_all(&0u32.to_be_bytes()).unwrap();
        assert_eq!(u64be(&mut client).unwrap(),4096);assert_eq!(u16be(&mut client).unwrap(),FLAGS);
        request(&mut client,0,128,512).unwrap();assert_eq!(response(&mut client),0);let mut b=[0;512];client.read_exact(&mut b).unwrap();assert_eq!(b,[42;512]);
        request(&mut client,1,0,512).unwrap();client.write_all(&[99;512]).unwrap();assert_eq!(response(&mut client),1);
        request(&mut client,0,0,512).unwrap();assert_eq!(response(&mut client),0);client.read_exact(&mut b).unwrap();assert_eq!(b,[42;512]);
        request(&mut client,0,u64::MAX,512).unwrap();assert_eq!(response(&mut client),22);
        request(&mut client,2,0,0).unwrap();h.join().unwrap().unwrap();
    }
}
