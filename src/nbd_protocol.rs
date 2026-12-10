//! Bounded read-only NBD wire protocol, shared by local transports.
use anyhow::{ensure,Result};
use std::io::{Read,Write,Seek,SeekFrom};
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
pub(crate) fn session(s:&mut (impl Read+Write),image:&mut (impl Read+Seek),size:u64)->Result<()>{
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
