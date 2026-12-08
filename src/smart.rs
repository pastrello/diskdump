use anyhow::{ensure,Context,Result};
use std::io::{Read,Write,Seek,SeekFrom};
pub const MAGIC2:&[u8;8]=b"DDR00002";
const MAX_MAP:u64=256*1024*1024;
const BLOCK:u64=4*1024*1024;
pub struct Header {pub size:u64,pub cluster:u64,pub count:u64,pub map:Vec<u8>}
impl Header {
    pub(crate) fn validate(&self)->Result<()> {
        ensure!(self.cluster.is_power_of_two() && (512..=65536).contains(&self.cluster),"unsupported cluster size");
        let covered=self.count.checked_mul(self.cluster).context("cluster coverage overflow")?;
        ensure!(self.count>0 && covered<=self.size && self.size-covered<=self.cluster*2,"invalid volume geometry");
        ensure!(self.map.len() as u64==self.count.checked_add(7).context("bitmap overflow")?/8 && self.map.len() as u64<=MAX_MAP,"invalid bitmap length");
        Ok(())
    }
    fn encode(&self)->Result<Vec<u8>> {
        self.validate()?;
        let mut b=MAGIC2.to_vec();
        for n in [self.size,self.cluster,self.count,self.map.len() as u64] {b.extend(n.to_le_bytes());}
        b.extend(&self.map);
        Ok(b)
    }
    pub fn read(r:&mut impl Read)->Result<Self>{
        let mut magic=[0;8];r.read_exact(&mut magic)?;ensure!(&magic==MAGIC2,"invalid DDR v2");
        let size=crate::u64read(r)?;let cluster=crate::u64read(r)?;let count=crate::u64read(r)?;let len=crate::u64read(r)?;
        ensure!(len<=MAX_MAP && len==count.checked_add(7).context("bitmap overflow")?/8,"invalid bitmap length");
        let mut map=vec![0;len as usize];r.read_exact(&mut map)?;
        let h=Self{size,cluster,count,map};h.validate()?;Ok(h)
    }
    fn needed(&self,lcn:u64)->bool {
        // Preserve first and last MiB, as well as trailing non-cluster sectors.
        let pos=lcn*self.cluster;
        pos<1048576 || pos.saturating_add(self.cluster)>self.size.saturating_sub(1048576) || lcn>=self.count || (self.map[(lcn/8) as usize] & (1<<(lcn%8)))!=0
    }
}
pub(crate) fn block_data(r:&mut (impl Read+Seek),h:&Header,pos:u64,n:usize)->Result<(Vec<u8>,u64)> {
    let mut data=vec![0;n];let mut i=0;let mut read=0;
    while i<n {
        let lcn=(pos+i as u64)/h.cluster;
        let needed=h.needed(lcn);
        let mut end=(i+(h.cluster-(pos+i as u64)%h.cluster) as usize).min(n);
        while end<n && h.needed((pos+end as u64)/h.cluster)==needed {end=(end+h.cluster as usize).min(n);}
        if needed {let offset=pos+i as u64; r.seek(SeekFrom::Start(offset)).with_context(||format!("seek source offset {offset}"))?;r.read_exact(&mut data[i..end]).with_context(||format!("read source offset {offset}, length {}",end-i))?;read+=(end-i) as u64;}
        i=end;
    }
    Ok((data,read))
}
#[cfg(test)]
pub fn write_image(r:&mut (impl Read+Seek+Send),w:&mut impl Write,h:&Header)->Result<()> {write_parallel(r,w,h,&crate::engine::Engine::new(3,1)?)}
pub fn write_parallel(r:&mut (impl Read+Seek+Send),w:&mut impl Write,h:&Header,engine:&crate::engine::Engine)->Result<()> {
    let header=h.encode()?;w.write_all(&header)?;
    let mut hash=blake3::Hasher::new();hash.update(&header);
    let mut pos=0;let mut read=0;let mut offsets=Vec::new();let mut filepos=header.len() as u64;
    ensure!(h.size.div_ceil(BLOCK)<=4_000_000,"too many blocks");
    let mut progress=crate::engine::Progress::new("Capture",h.size);
    let mut next=0u64;
    crate::engine::pipeline(
        ||{
            if next==h.size{return Ok(None);}
            let mut batch=Vec::new();let mut bytes=0;
            for _ in 0..engine.threads {
                if next==h.size{break;}
                let n=(h.size-next).min(BLOCK) as usize;
                let (data,b)=block_data(r,h,next,n)?;bytes+=b;next+=n as u64;batch.push(data);
            }
            Ok(Some((batch,bytes)))
        },
        |(batch,bytes)|Ok((engine.compress(batch)?,bytes)),
        |(blocks,bytes)|{
            read+=bytes;
            for (data,digest,payload) in blocks {
                offsets.push(filepos);
                w.write_all(&(payload.len() as u32).to_le_bytes())?;
                w.write_all(digest.as_bytes())?;w.write_all(&payload)?;
                hash.update(&data);filepos+=36+payload.len() as u64;pos+=data.len() as u64;
                progress.update(pos,&format!("source read {:.2} GiB; archive {:.2} GiB",read as f64/1073741824.0,filepos as f64/1073741824.0));
            }
            Ok(())
        }
    )?;
    ensure!(pos==h.size,"incomplete capture");
    progress.finish();
    eprintln!("[Finalize] Writing index and digest...");
    for off in offsets {let b=off.to_le_bytes();w.write_all(&b)?;hash.update(&b);}
    w.write_all(hash.finalize().as_bytes())?;w.flush()?;
    eprintln!("\nSource bytes read: {read}");
    Ok(())
}
pub fn scan(r:&mut (impl Read+Seek+Send),out:Option<&mut dyn Write>,range:Option<(u64,u64)>)->Result<u64>{
    scan_with(r,out,range,&crate::engine::Engine::new(3,0)?)
}
pub fn scan_with(r:&mut (impl Read+Seek+Send),mut out:Option<&mut dyn Write>,range:Option<(u64,u64)>,engine:&crate::engine::Engine)->Result<u64>{
    let h=Header::read(r)?;let header=h.encode()?;
    let (start,end)=range.unwrap_or((0,h.size));ensure!(start<=end && end<=h.size,"range outside image");
    ensure!(h.size.div_ceil(BLOCK)<=4_000_000,"too many blocks");
    let mut hash=blake3::Hasher::new();hash.update(&header);
    let mut offsets=Vec::new();let mut pos=0;let mut next=0;
    let mut progress=crate::engine::Progress::new(if out.is_some() {"Extract"}else{"Verify"},h.size);
    crate::engine::pipeline(
        ||{
            if next==h.size{return Ok(None);}
            let mut records=Vec::new();let mut indices=Vec::new();
            for _ in 0..engine.threads {
                if next==h.size{break;}
                indices.push(r.stream_position()?);
                let n=(h.size-next).min(BLOCK) as usize;
                records.push(crate::engine::read_record(r,n)?);next+=n as u64;
            }
            Ok(Some((records,indices)))
        },
        |(records,indices)|Ok((engine.decode(records)?,indices)),
        |(blocks,indices)|{
            offsets.extend(indices);
            for data in blocks {
                hash.update(&data);
                let n=data.len() as u64;
                if let Some(w)=out.as_deref_mut(){let a=start.max(pos);let b=end.min(pos+n);if a<b{w.write_all(&data[(a-pos) as usize..(b-pos) as usize])?;}}
                pos+=n;progress.update(pos,"checking block hashes");
            }
            Ok(())
        }
    )?;
    ensure!(pos==h.size,"incomplete verification");
    for off in offsets {let actual=crate::u64read(r)?;ensure!(actual==off,"index mismatch");hash.update(&actual.to_le_bytes());}
    let mut digest=[0;32];r.read_exact(&mut digest)?;ensure!(hash.finalize().as_bytes()==&digest,"global integrity failure");
    ensure!(r.read(&mut [0;1])?==0,"trailing bytes");
    progress.finish();
    Ok(h.size)
}
// Explicit local verification only: do not claim that unread blocks or global digest were checked.
pub fn indexed_read(r:&mut (impl Read+Seek),offset:u64,length:u64,w:&mut impl Write)->Result<()> {
    let h=Header::read(r)?;
    let header_end=r.stream_position()?;
    let end=offset.checked_add(length).context("range overflow")?;
    ensure!(end<=h.size,"range outside image");
    let count=h.size.div_ceil(BLOCK);
    ensure!(count<=4_000_000,"too many blocks");
    let file_end=r.seek(SeekFrom::End(0))?;
    let index=file_end.checked_sub(count*8+32).context("truncated index")?;
    ensure!(index>=header_end,"index overlaps header");
    r.seek(SeekFrom::Start(index))?;
    let mut offsets=Vec::with_capacity(count as usize);
    for i in 0..count {
        let off=crate::u64read(r)?;
        ensure!(off>=header_end && off<index,"invalid index entry");
        if i==0 {ensure!(off==header_end,"invalid first record");}
        if let Some(prev)=offsets.last(){ensure!(off>=*prev+36,"unordered index");}
        offsets.push(off);
    }
    if length==0{return Ok(());}
    for block in offset/BLOCK..=(end-1)/BLOCK {
        let pos=block*BLOCK;
        let n=(h.size-pos).min(BLOCK) as usize;
        let off=offsets[block as usize];
        let next=offsets.get(block as usize+1).copied().unwrap_or(index);
        r.seek(SeekFrom::Start(off))?;
        let rec=crate::engine::read_record(r,n)?;
        ensure!(r.stream_position()?==next,"record boundary mismatch");
        let (n,digest,payload)=rec;
        let data=if payload.is_empty(){vec![0;n]}else{zstd::bulk::decompress(&payload,n)?};
        ensure!(data.len()==n && blake3::hash(&data).as_bytes()==&digest,"block integrity failure");
        let a=offset.max(pos)-pos;let b=end.min(pos+n as u64)-pos;
        w.write_all(&data[a as usize..b as usize])?;
    }
    Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;use std::io::Cursor;
    #[test]fn smart_roundtrip(){
        let h=Header{size:4*1024*1024,cluster:4096,count:1024,map:vec![0;128]};
        let mut source=Cursor::new(vec![42;h.size as usize]);let mut image=Vec::new();write_image(&mut source,&mut image,&h).unwrap();
        let mut out=Vec::new();scan(&mut Cursor::new(&image),Some(&mut out),None).unwrap();
        assert_eq!(out[0],42);assert_eq!(out[2*1024*1024],0);assert_eq!(out[out.len()-1],42);
        let i=image.len()-33;image[i]^=1;assert!(scan(&mut Cursor::new(&image),None,None).is_err());
    }
}

pub fn dump_online(source:&std::path::Path,dest:&std::path::Path,engine:&crate::engine::Engine)->Result<()> {
    #[cfg(windows)]
    {
        use std::{fs::OpenOptions,os::windows::fs::OpenOptionsExt,io::BufWriter};
        let volume=source.to_str().context("invalid volume")?;
        let b=volume.as_bytes();ensure!(b.len()==2 && b[0].is_ascii_alphabetic() && b[1]==b':',"use C: or another NTFS drive letter");
        let letter=b[0].to_ascii_uppercase() as char;
        // Limit the prototype to a new file in a local, existing directory on another disk.
        let parent=dest.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        let parent=parent.canonicalize()?;
        let name=dest.file_name().context("missing output file name")?;
        let text=parent.to_str().context("invalid destination")?;
        let plain=text.strip_prefix(r"\\?\").unwrap_or(text);
        let p=plain.as_bytes();
        ensure!(p.len()>=3 && p[0].is_ascii_alphabetic() && p[1]==b':' && p[2]==b'\\',"destination must be a local drive");
        let target=p[0].to_ascii_uppercase() as char;
        ensure!(target!=letter,"destination must be on another disk");
        let script=format!("$ErrorActionPreference='Stop'; $s=Get-Partition -DriveLetter '{}'; $t=Get-Partition -DriveLetter '{}'; if($s.DiskNumber -eq $t.DiskNumber) {{ throw 'Destination is on source disk' }}; if((Get-Volume -DriveLetter '{}').FileSystem -notin @('NTFS','ReFS','exFAT')) {{ throw 'Unsupported destination filesystem' }}; [Console]::WriteLine($t.DiskNumber)",letter,target,target);
        let _=crate::ps(&script)?;
        let dest=std::path::Path::new(plain).join(name);
        ensure!(!dest.exists(),"destination already exists");
        crate::vss::with_shadow(volume,|path,id|{
            let mut f=OpenOptions::new().read(true).share_mode(7).open(path)?;
            let mut boot=[0u8;4096];f.read_exact(&mut boot)?;
            ensure!(&boot[3..11]==b"NTFS    ","not NTFS");
            let sector=u64::from(u16::from_le_bytes([boot[11],boot[12]]));
            let spc=u64::from(boot[13]);
            ensure!(matches!(sector,512|1024|2048|4096) && spc.is_power_of_two(),"unsupported sector geometry");
            let cluster=sector*spc;
            let sectors=u64::from_le_bytes(boot[40..48].try_into()?);
            // NTFS BPB sector count excludes the final backup boot sector on typical volumes.
            // Query device length, rather than guessing from BPB.
            let size=volume_length(&f)?;
            let declared=sectors.checked_mul(sector).context("NTFS geometry overflow")?;
            ensure!(size>=declared && size-declared<=cluster*2 && size%sector==0,"device and NTFS geometry disagree");
            let (map,count)=crate::analysis::capture_map(&f,cluster,path)?;
            let h=Header{size,cluster,count,map};h.validate()?;
            // The filesystem may hide the final sectors even when GET_LENGTH_INFO includes them.
            // Enable extended DASD only on this read-only snapshot handle, never a live volume.
            allow_extended_read(&f)?;
            let mut tail=vec![0u8;(size.min(1048576)) as usize];
            let tail_start=size-tail.len() as u64;
            f.seek(SeekFrom::Start(tail_start))?;
            f.read_exact(&mut tail).with_context(||format!("preflight final volume region at {tail_start}, length {}",tail.len()))?;
            println!("Extended DASD read enabled; final {} bytes readable (preflight PASS)",tail.len());
            println!("Snapshot {id}; NTFS volume only; no writer coordination; logical bytes {size}");
            let mut w=BufWriter::new(crate::output(&dest)?);
            write_parallel(&mut f,&mut w,&h,engine)?;
            eprintln!("[Finalize] Flushing archive to storage...");
            let flush_start=std::time::Instant::now();
            w.flush()?;w.get_ref().sync_all()?;drop(w);
            eprintln!("[Finalize] Storage sync completed in {}",crate::engine::duration(flush_start.elapsed()));
            Ok(())
        })?;
        // Snapshot is no longer needed; release it before the full archive reread.
        let mut reader=std::io::BufReader::new(crate::input(&dest)?);
        scan_with(&mut reader,None,None,engine)?;
        println!("DDR v2 archive verified: {}",dest.display());
        Ok(())
    }
    #[cfg(not(windows))]
    {let _=(source,dest,engine);anyhow::bail!("online smart capture is Windows only")}
}
#[cfg(windows)]
pub(crate) fn volume_length(f:&std::fs::File)->Result<u64>{
    use std::{ffi::c_void,os::windows::io::AsRawHandle};
    #[link(name="kernel32")]
    extern "system" {fn DeviceIoControl(h:*mut c_void,code:u32,input:*const c_void,ilen:u32,output:*mut c_void,olen:u32,returned:*mut u32,overlapped:*mut c_void)->i32;}
    let mut len=0i64;let mut got=0;
    let ok=unsafe{DeviceIoControl(f.as_raw_handle(),0x0007405c,std::ptr::null(),0,(&mut len as *mut i64).cast(),8,&mut got,std::ptr::null_mut())};
    if ok==0{return Err(std::io::Error::last_os_error().into());}
    ensure!(got==8 && len>0,"invalid device length");Ok(len as u64)
}

#[cfg(windows)]
pub(crate) fn allow_extended_read(f:&std::fs::File)->Result<()> {
    use std::{ffi::c_void,os::windows::io::AsRawHandle};
    #[link(name="kernel32")]
    extern "system" {fn DeviceIoControl(h:*mut c_void,code:u32,input:*const c_void,ilen:u32,output:*mut c_void,olen:u32,returned:*mut u32,overlapped:*mut c_void)->i32;}
    const FSCTL_ALLOW_EXTENDED_DASD_IO:u32=0x00090083;
    let mut got=0u32;
    let ok=unsafe{DeviceIoControl(f.as_raw_handle(),FSCTL_ALLOW_EXTENDED_DASD_IO,std::ptr::null(),0,std::ptr::null_mut(),0,&mut got,std::ptr::null_mut())};
    if ok==0 {return Err(std::io::Error::last_os_error()).context("FSCTL_ALLOW_EXTENDED_DASD_IO on read-only snapshot");}
    Ok(())
}
#[cfg(test)]
mod tail_tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn incomplete_tail_is_not_silently_zero_filled() {
        let h=Header{size:5*1024*1024,cluster:4096,count:1280,map:vec![0;160]};
        let mut source=Cursor::new(vec![42;h.size as usize-512]);
        let mut image=Vec::new();
        let err=write_image(&mut source,&mut image,&h).unwrap_err();
        assert!(format!("{err:#}").contains("read source offset 4194304"));
        assert!(scan(&mut Cursor::new(image),None,None).is_err());
    }
    #[test]
    fn preserves_non_cluster_tail() {
        let h=Header{size:4*1024*1024+512,cluster:4096,count:1024,map:vec![0;128]};
        let mut source=Cursor::new(vec![42;h.size as usize]);
        let mut image=Vec::new();write_image(&mut source,&mut image,&h).unwrap();
        let mut out=Vec::new();scan(&mut Cursor::new(image),Some(&mut out),None).unwrap();
        assert_eq!(out.len(),h.size as usize);assert_eq!(&out[out.len()-512..],&[42;512]);
        assert!(out[out.len()-1048576..].iter().all(|&b|b==42));
    }
}

#[cfg(test)]
mod indexed_tests {
    use super::*;use std::io::Cursor;
    #[test]fn index_crosses_blocks(){
        let size=8*1024*1024+512;
        let h=Header{size,cluster:4096,count:2048,map:vec![255;256]};
        let mut bytes=vec![1;size as usize];bytes[BLOCK as usize..].fill(2);
        let mut image=Vec::new();write_parallel(&mut Cursor::new(&bytes),&mut image,&h,&crate::engine::Engine::new(3,4).unwrap()).unwrap();
        let mut extracted=Vec::new();indexed_read(&mut Cursor::new(&image),BLOCK-17,34,&mut extracted).unwrap();
        assert_eq!(extracted,&bytes[BLOCK as usize-17..BLOCK as usize+17]);
        scan(&mut Cursor::new(&image),None,None).unwrap();
        let index=image.len()-32-3*8;image[index..index+8].fill(0);
        assert!(indexed_read(&mut Cursor::new(&image),0,1,&mut Vec::new()).is_err());
        assert!(scan(&mut Cursor::new(&image),None,None).is_err());
    }
}
