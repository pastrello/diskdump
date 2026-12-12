//! Internal one-command NBD transport for qemu-img. No RAW staging.
//! Linux uses a private Unix socket. Windows uses loopback only and checks
//! the TCP peer's owning PID against the actual child before sending any data.
use anyhow::{ensure,Context,Result};
use std::{io::{Read,Seek},process::{Child,Command},time::{Duration,Instant}};
struct ChildGuard(Child);
impl Drop for ChildGuard{fn drop(&mut self){if !matches!(self.0.try_wait(),Ok(Some(_))){let _=self.0.kill();let _=self.0.wait();}}}
fn wait_child(child:&mut ChildGuard)->Result<()>{
    let start=Instant::now();
    loop{
        if let Some(status)=child.0.try_wait()?{ensure!(status.success(),"qemu-img exited with {status}");return Ok(());}
        ensure!(start.elapsed()<Duration::from_secs(120),"qemu-img did not exit after NBD disconnect");
        std::thread::sleep(Duration::from_millis(50));
    }
}
#[cfg(target_os="linux")]
pub fn run(image:&mut (impl Read+Seek),size:u64,command:&mut Command,tail:&[&std::ffi::OsStr])->Result<()>{
    // The socket path is internal and private. Escape URI query delimiters.
    use std::os::unix::{ffi::OsStrExt,fs::PermissionsExt,net::UnixListener};
    let parent=std::path::Path::new("/tmp");
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let dir=parent.join(format!("ddr-{}-{stamp}",std::process::id()));
    let owned=crate::native_nbd::SocketDir::new(&dir)?;
    let listener=UnixListener::bind(&owned.socket)?;
    std::fs::set_permissions(&owned.socket,std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let path=owned.socket.as_os_str().as_bytes().iter().map(|&b|if b.is_ascii_alphanumeric()||b"/-._~".contains(&b){(b as char).to_string()}else{format!("%{b:02X}")}).collect::<String>();
    let uri=format!("nbd+unix:///?socket={path}");
    let mut child=ChildGuard(command.arg(uri).args(tail).spawn()?);
    let start=Instant::now();
    let mut stream=loop{
        match listener.accept(){
            Ok((s,_))=>break s,
            Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{},
            Err(e)=>return Err(e.into()),
        }
        ensure!(child.0.try_wait()?.is_none(),"qemu-img exited before connecting to local NBD");
        ensure!(start.elapsed()<Duration::from_secs(30),"qemu-img local NBD connection timed out");
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(listener);
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(300)))?;
    stream.set_write_timeout(Some(Duration::from_secs(300)))?;
    crate::nbd_protocol::session(&mut stream,image,size).context("local read-only NBD session failed")?;
    drop(stream);
    wait_child(&mut child)
}
#[cfg(windows)]
fn peer_owned(stream:&std::net::TcpStream,pid:u32)->Result<bool>{
    use std::net::{IpAddr,Ipv4Addr};
    use std::ffi::c_void;
    #[link(name="iphlpapi")]
    extern "system"{fn GetExtendedTcpTable(table:*mut c_void,size:*mut u32,order:i32,family:u32,class:u32,reserved:u32)->u32;}
    let local=stream.local_addr()?;let remote=stream.peer_addr()?;
    ensure!(local.ip()==IpAddr::V4(Ipv4Addr::LOCALHOST) && remote.ip()==IpAddr::V4(Ipv4Addr::LOCALHOST),"non-loopback connection refused");
    // MIB_TCPTABLE_OWNER_PID: DWORD count followed by 24-byte rows.
    // Ports are stored in network byte order in the low 16 bits.
    let mut bytes=0u32;
    let first=unsafe{GetExtendedTcpTable(std::ptr::null_mut(),&mut bytes,0,2,5,0)};
    ensure!(first==122 && (4..=64*1024*1024).contains(&bytes),"TCP ownership table unavailable");
    for _ in 0..4{
        ensure!((4..=64*1024*1024).contains(&bytes),"TCP ownership table too large");
        let mut table=vec![0u32;(bytes as usize).div_ceil(4)];
        let status=unsafe{GetExtendedTcpTable(table.as_mut_ptr().cast(),&mut bytes,0,2,5,0)};
        if status==122{continue;}
        ensure!(status==0 && bytes>=4 && bytes as usize<=table.len()*4,"TCP ownership query failed ({status})");
        let count=table[0] as usize;
        ensure!(count<=(bytes as usize-4)/24,"malformed TCP ownership table");
        let loopback=u32::from_ne_bytes([127,0,0,1]);
        let lp=u32::from(remote.port().to_be());let rp=u32::from(local.port().to_be());
        // Inspect the client side, not the server's accepted socket.
        return Ok(table[1..1+count*6].chunks_exact(6).any(|r|r[0]==5 && r[1]==loopback && r[2]&0xffff==lp && r[3]==loopback && r[4]&0xffff==rp && r[5]==pid));
    }
    anyhow::bail!("TCP ownership table changed repeatedly")
}
#[cfg(windows)]
pub fn run(image:&mut (impl Read+Seek),size:u64,command:&mut Command,tail:&[&std::ffi::OsStr])->Result<()>{
    use std::net::{TcpListener,Ipv4Addr};
    let listener=TcpListener::bind((Ipv4Addr::LOCALHOST,0))?;
    listener.set_nonblocking(true)?;
    let port=listener.local_addr()?.port();
    let mut child=ChildGuard(command.arg(format!("nbd://127.0.0.1:{port}/")).args(tail).spawn()?);
    let start=Instant::now();
    let mut stream=loop{
        match listener.accept(){
            Ok((s,_))=>{
                // Fail closed. Do not send even the NBD greeting to other processes.
                let mut accepted=false;
                for _ in 0..10{
                    if peer_owned(&s,child.0.id())?{accepted=true;break;}
                    std::thread::sleep(Duration::from_millis(20));
                }
                if accepted && child.0.try_wait()?.is_none(){break s;}
                drop(s);
            },
            Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{},
            Err(e)=>return Err(e.into()),
        }
        ensure!(child.0.try_wait()?.is_none(),"qemu-img exited before connecting to local NBD");
        ensure!(start.elapsed()<Duration::from_secs(30),"qemu-img local NBD connection timed out");
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(listener);
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(300)))?;
    stream.set_write_timeout(Some(Duration::from_secs(300)))?;
    crate::nbd_protocol::session(&mut stream,image,size).context("local read-only NBD session failed")?;
    drop(stream);
    wait_child(&mut child)
}
#[cfg(not(any(windows,target_os="linux")))]
pub fn run(_:&mut (impl Read+Seek),_:u64,_:&mut Command,_:&[&std::ffi::OsStr])->Result<()>{anyhow::bail!("streaming export is supported only on Windows/Linux")}
#[cfg(test)]
mod tests{
    #[cfg(windows)]
    #[test]fn peer_identity(){
        use std::net::{TcpListener,TcpStream,Ipv4Addr};
        let l=TcpListener::bind((Ipv4Addr::LOCALHOST,0)).unwrap();
        let c=TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s,_)=l.accept().unwrap();
        assert!(super::peer_owned(&s,std::process::id()).unwrap());
        assert!(!super::peer_owned(&s,0).unwrap());
        drop(c);
    }
}
