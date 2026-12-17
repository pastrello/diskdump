use anyhow::{ensure,Context,Result};
use std::io::{Read,Write,Seek,SeekFrom};
const MAX_TABLE:usize=16*1024*1024;
fn u32at(b:&[u8],i:usize)->u32{u32::from_le_bytes(b[i..i+4].try_into().unwrap())}
fn u64at(b:&[u8],i:usize)->u64{u64::from_le_bytes(b[i..i+8].try_into().unwrap())}
fn put32(b:&mut [u8],i:usize,n:u32){b[i..i+4].copy_from_slice(&n.to_le_bytes());}
fn put64(b:&mut [u8],i:usize,n:u64){b[i..i+8].copy_from_slice(&n.to_le_bytes());}
fn read_at(r:&mut (impl Read+Seek),offset:u64,n:usize)->Result<Vec<u8>>{let mut b=vec![0;n];r.seek(SeekFrom::Start(offset))?;r.read_exact(&mut b).with_context(||format!("read offset {offset}, length {n}"))?;Ok(b)}
fn crc(b:&[u8])->u32{crc32fast::hash(b)}
fn valid_header(b:&[u8])->Result<()>{
    ensure!(&b[..8]==b"EFI PART","missing GPT header");
    let n=u32at(b,12) as usize;ensure!((92..=b.len()).contains(&n),"invalid GPT header length");
    ensure!(u32at(b,8)==0x10000 && u32at(b,20)==0,"unsupported GPT revision");
    let mut h=b[..n].to_vec();let stored=u32at(&h,16);put32(&mut h,16,0);
    ensure!(crc(&h)==stored,"GPT header CRC mismatch");Ok(())
}
fn fix_crc(b:&mut [u8]){let n=u32at(b,12) as usize;put32(b,16,0);let c=crc(&b[..n]);put32(b,16,c);}
pub struct Layout {pub partitions:Vec<(usize,u64,u64)>,pub patches:Vec<(u64,Vec<u8>)>,pub kind:&'static str,pub source_gpt_tail:u64}
pub fn layout(r:&mut (impl Read+Seek),source:u64,target:u64,sector:u64)->Result<Layout>{
    ensure!(matches!(sector,512|4096) && source%sector==0 && target%sector==0 && source>=sector*128 && target>=source,"unsupported disk geometry or smaller target");
    let mut partitions=Vec::new();
    let old_last=source/sector-1;let new_last=target/sector-1;
    let mut mbr=read_at(r,0,sector as usize)?;
    ensure!(mbr[510..512]==[0x55,0xaa],"missing MBR signature");
    let protective=(0..4).filter(|i|mbr[446+i*16+4]==0xee).count();
    if protective==0 {
        ensure!(target/sector<=u32::MAX as u64+1,"MBR target exceeds addressable range");
        let mut spans=Vec::new();
        for i in 0..4{let p=446+i*16;let typ=mbr[p+4];let first=u32at(&mbr,p+8) as u64;let len=u32at(&mbr,p+12) as u64;
            if typ==0{ensure!(first==0 && len==0,"malformed empty MBR entry");continue;}
            ensure!(!matches!(typ,0x05|0x0f|0x85|0x42),"extended/dynamic MBR unsupported");
            ensure!(first>0 && len>0 && first+len<=old_last+1,"MBR partition out of bounds");spans.push((first,first+len));partitions.push((i+1,first*sector,len*sector));
            println!("MBR partition {}: LBA {first}, sectors {len}, type {typ:02x}",i+1);
        }
        spans.sort_unstable();ensure!(!spans.is_empty() && spans.windows(2).all(|p|p[0].1<=p[1].0),"empty or overlapping MBR partitions");
        return Ok(Layout{partitions,patches:vec![],kind:"MBR",source_gpt_tail:0});
    }
    ensure!(protective==1 && (0..4).all(|i|matches!(mbr[446+i*16+4],0|0xee)),"hybrid GPT unsupported");
    let mut primary=read_at(r,sector,sector as usize)?;
    let mut backup=read_at(r,old_last*sector,sector as usize)?;
    valid_header(&primary)?;valid_header(&backup)?;
    ensure!(u64at(&primary,24)==1 && u64at(&primary,32)==old_last && u64at(&backup,24)==old_last && u64at(&backup,32)==1,"GPT header locations disagree");
    ensure!(primary[40..72]==backup[40..72] && primary[80..92]==backup[80..92],"GPT headers disagree");
    let count=u32at(&primary,80) as usize;let entry=u32at(&primary,84) as usize;
    ensure!(count>0 && entry>=128 && entry%128==0,"unsupported GPT entries");
    let bytes=count.checked_mul(entry).context("GPT table overflow")?;ensure!(bytes<=MAX_TABLE,"GPT table too large");
    let table_sectors=(bytes as u64).div_ceil(sector);
    let p_lba=u64at(&primary,72);let b_lba=u64at(&backup,72);let first=u64at(&primary,40);let last=u64at(&primary,48);
    ensure!(p_lba>=2 && p_lba.checked_add(table_sectors).is_some_and(|v|v<=first) && first<=last && last<b_lba && b_lba.checked_add(table_sectors)==Some(old_last),"invalid GPT table geometry");
    let table=read_at(r,p_lba*sector,(table_sectors*sector) as usize)?;
    let other=read_at(r,b_lba*sector,table.len())?;
    ensure!(table[..bytes]==other[..bytes] && crc(&table[..bytes])==u32at(&primary,88),"GPT partition table CRC or copy mismatch");
    let mut spans=Vec::new();let mut ids=std::collections::HashSet::new();
    for (i,e) in table[..bytes].chunks_exact(entry).enumerate(){
        if e[..16].iter().all(|&v|v==0){continue;}
        ensure!(e[16..32].iter().any(|&v|v!=0) && ids.insert(e[16..32].to_vec()),"invalid or duplicate GPT partition ID");
        let a=u64at(e,32);let b=u64at(e,40);ensure!(a>=first && a<=b && b<=last,"GPT partition outside usable area");
        spans.push((a,b));partitions.push((i+1,a*sector,(b-a+1)*sector));println!("GPT partition {}: LBA {a}..{b}",i+1);
    }
    spans.sort_unstable();ensure!(!spans.is_empty() && spans.windows(2).all(|p|p[0].1<p[1].0),"empty or overlapping GPT partitions");
    let source_gpt_tail=(old_last-last)*sector;
    if source==target{return Ok(Layout{partitions,patches:vec![],kind:"GPT",source_gpt_tail});}
    let new_table=new_last-table_sectors;
    ensure!(new_table>=old_last+1,"larger target must have enough room for nonoverlapping backup GPT");
    let new_usable=new_table-1;
    put64(&mut primary,32,new_last);put64(&mut primary,48,new_usable);fix_crc(&mut primary);
    put64(&mut backup,24,new_last);put64(&mut backup,48,new_usable);put64(&mut backup,72,new_table);fix_crc(&mut backup);
    let p=(0..4).find(|i|mbr[446+i*16+4]==0xee).unwrap();
    put32(&mut mbr,446+p*16+12,new_last.min(u32::MAX as u64) as u32);
    // Clear old backup GPT, only outside the source usable range.
    Ok(Layout{partitions,kind:"GPT",source_gpt_tail,patches:vec![(0,mbr),(sector,primary),(b_lba*sector,vec![0;(table_sectors*sector+sector) as usize]),(new_table*sector,table),(new_last*sector,backup)]})
}
pub fn transfer(src:&mut (impl Read+Seek+Send),dst:&mut (impl Read+Write+Seek),size:u64,target:u64,sector:u64,plan:&Layout)->Result<()>{
    let mut pos=0;let mut next=0;let mut hash=blake3::Hasher::new();
    let mut progress=crate::engine::Progress::new("Clone",target);
    src.seek(SeekFrom::Start(0))?;dst.seek(SeekFrom::Start(0))?;
    crate::engine::pipeline(
        ||{
            if next==target{return Ok(None);}
            let n=(target-next).min(4*1024*1024) as usize;
            let mut data=vec![0;n];
            if next<size{let m=(size-next).min(n as u64) as usize;src.read_exact(&mut data[..m]).with_context(||format!("source read at {next}"))?;}
            let offset=next;next+=n as u64;Ok(Some((offset,data)))
        },
        |(offset,mut data)|{
            for (off,patch) in &plan.patches{
                let a=offset.max(*off);let z=(offset+data.len() as u64).min(*off+patch.len() as u64);
                if a<z{data[(a-offset) as usize..(z-offset) as usize].copy_from_slice(&patch[(a-*off) as usize..(z-*off) as usize]);}
            }
            Ok((offset,data))
        },
        |(offset,data)|{
            ensure!(offset==pos,"clone pipeline order mismatch");
            dst.write_all(&data).with_context(||format!("target write at {pos}"))?;
            hash.update(&data);pos+=data.len() as u64;progress.update(pos,"pipelined raw copy");Ok(())
        }
    )?;
    ensure!(pos==target,"incomplete target write");
    let mut data=vec![0;4*1024*1024];
    dst.flush()?;progress.finish();
    // Physical caller must sync before readback; file caller supplies a syncing wrapper.
    let expected=hash.finalize();let mut actual=blake3::Hasher::new();dst.seek(SeekFrom::Start(0))?;
    let mut progress=crate::engine::Progress::new("Readback",target);pos=0;
    while pos<target{let n=(target-pos).min(data.len() as u64) as usize;dst.read_exact(&mut data[..n])?;actual.update(&data[..n]);pos+=n as u64;progress.update(pos,"checking destination");}
    ensure!(expected==actual.finalize(),"destination readback mismatch");
    let verified=layout(dst,target,target,sector)?;ensure!(verified.kind==plan.kind,"destination partition layout mismatch");progress.finish();println!("Clone readback BLAKE3: {expected}");Ok(())
}

pub fn run(source:&str,target:&str,dry_run:bool,offline:bool,confirm:Option<&str>,online:bool,overwrite:bool,prepare:bool,smart:bool,resize:bool)->Result<()>{
    #[cfg(windows)]
    {win::run(source,target,dry_run,offline,confirm,online,overwrite,prepare,smart,resize)}
    #[cfg(not(windows))]
    {let _=(source,target,dry_run,offline,confirm,online,overwrite,prepare,smart,resize);anyhow::bail!("physical clone currently Windows only")}
}
#[cfg(windows)]
mod win {
    use super::*;
    use std::{fs::{File,OpenOptions},os::windows::fs::OpenOptionsExt};
    #[derive(Debug,PartialEq,Eq,Clone)]
    struct Disk{number:u32,size:u64,sector:u64,physical:u64,id:String,serial:String,offline:bool,readonly:bool,boot:bool,system:bool,parts:u32,bus:String,style:String,model:String}
    fn info(n:u32)->Result<Disk>{
        let script=format!("$ErrorActionPreference='Stop'; $d=Get-Disk -Number {n}; $p=@(Get-Partition -DiskNumber {n} -ErrorAction SilentlyContinue); [Console]::WriteLine(($d.Number,$d.Size,$d.LogicalSectorSize,$d.PhysicalSectorSize,$d.UniqueId,$d.IsOffline,$d.IsReadOnly,$d.IsBoot,$d.IsSystem,$d.NumberOfPartitions, $d.BusType,$d.PartitionStyle,$d.FriendlyName -join '|')); foreach($x in $p) {{ [Console]::Error.WriteLine(('Partition '+$x.PartitionNumber+' '+$x.Type+' '+$x.Offset+' '+$x.Size)) }}");
        let out=crate::ps(&script)?;let p:Vec<_>=out.split('|').collect();ensure!(p.len()==13,"invalid disk inventory");
        let boolean=|s:&str|->Result<bool>{match s.to_ascii_lowercase().as_str(){"true"=>Ok(true),"false"=>Ok(false),_=>anyhow::bail!("unknown disk flag")}};
        let d=Disk{serial:crate::win_storage::serial(&OpenOptions::new().access_mode(0).share_mode(3).open(format!(r"\\.\PhysicalDrive{n}"))?)?,number:p[0].parse()?,size:p[1].parse()?,sector:p[2].parse()?,physical:p[3].parse()?,id:p[4].trim().to_string(),offline:boolean(p[5])?,readonly:boolean(p[6])?,boot:boolean(p[7])?,system:boolean(p[8])?,parts:p[9].parse()?,bus:p[10].to_string(),style:p[11].to_string(),model:p[12].to_string()};
        ensure!(d.number==n && !d.id.is_empty(),"missing disk identity");Ok(d)
    }
    fn open(n:u32,write:bool)->Result<File>{Ok(OpenOptions::new().read(true).write(write).share_mode(if write{0}else{3}).open(format!(r"\\.\PhysicalDrive{n}"))?)}
    fn check_handle(f:&File,d:&Disk)->Result<()>{
        use std::{ffi::c_void,os::windows::io::AsRawHandle};
        #[link(name="kernel32")]
        extern "system" {fn DeviceIoControl(h:*mut c_void,code:u32,input:*const c_void,ilen:u32,output:*mut c_void,olen:u32,returned:*mut u32,overlapped:*mut c_void)->i32;}
        let mut info=[0u32;3];let mut got=0;
        let ok=unsafe{DeviceIoControl(f.as_raw_handle(),0x002d1080,std::ptr::null(),0,info.as_mut_ptr().cast(),12,&mut got,std::ptr::null_mut())};
        if ok==0{return Err(std::io::Error::last_os_error()).context("query opened disk number");}
        ensure!(got==12 && info[0]==7 && info[1]==d.number && matches!(info[2],0|u32::MAX),"opened handle is not expected whole disk");
        let mut size=0i64;
        let ok=unsafe{DeviceIoControl(f.as_raw_handle(),0x0007405c,std::ptr::null(),0,(&mut size as *mut i64).cast(),8,&mut got,std::ptr::null_mut())};
        if ok==0{return Err(std::io::Error::last_os_error()).context("query opened disk length");}
        ensure!(got==8 && size>0 && size as u64==d.size,"opened disk size differs");
        ensure!(crate::win_storage::serial(f)?==d.serial,"opened disk serial differs");Ok(())
    }
    struct SyncFile(File,Disk);
    impl Read for SyncFile{fn read(&mut self,b:&mut [u8])->std::io::Result<usize>{check_handle(&self.0,&self.1).map_err(std::io::Error::other)?;self.0.read(b)}}
    impl Write for SyncFile{fn write(&mut self,b:&[u8])->std::io::Result<usize>{check_handle(&self.0,&self.1).map_err(std::io::Error::other)?;self.0.write(b)}fn flush(&mut self)->std::io::Result<()>{check_handle(&self.0,&self.1).map_err(std::io::Error::other)?;self.0.sync_all()}}
    impl Seek for SyncFile{fn seek(&mut self,p:SeekFrom)->std::io::Result<u64>{self.0.seek(p)}}
    struct CheckedSource(File,Disk);
    impl Read for CheckedSource{fn read(&mut self,b:&mut [u8])->std::io::Result<usize>{check_handle(&self.0,&self.1).map_err(std::io::Error::other)?;self.0.read(b)}}
    impl Seek for CheckedSource{fn seek(&mut self,p:SeekFrom)->std::io::Result<u64>{self.0.seek(p)}}
    #[derive(Clone,Debug,PartialEq,Eq)]
    struct HotSpec{efi:(u64,u64),ntfs:(u64,u64),volume:String,metadata:Vec<(u64,Vec<u8>)>}
    fn hot_spec(src:&mut File,s:&Disk)->Result<HotSpec>{
        let sector=s.sector;
        let primary=read_at(src,sector,sector as usize)?;
        let backup=read_at(src,s.size-sector,sector as usize)?;
        valid_header(&primary)?;valid_header(&backup)?;
        let count=u32at(&primary,80) as usize;let entry=u32at(&primary,84) as usize;
        let bytes=count.checked_mul(entry).context("GPT table overflow")?;
        ensure!(entry>=128 && bytes<=MAX_TABLE,"unsupported GPT table");
        let plen=(bytes as u64).div_ceil(sector)*sector;
        let po=u64at(&primary,72)*sector;let bo=u64at(&backup,72)*sector;
        let table=read_at(src,po,plen as usize)?;
        let mut efi=None;let mut ntfs=None;let mut msr=0;
        // GPT GUID byte order on disk.
        let eg=[0x28,0x73,0x2a,0xc1,0x1f,0xf8,0xd2,0x11,0xba,0x4b,0,0xa0,0xc9,0x3e,0xc9,0x3b];
        let mg=[0x16,0xe3,0xc9,0xe3,0x5c,0x0b,0xb8,0x4d,0x81,0x7d,0xf9,0x2d,0xf0,0x02,0x15,0xae];
        let ng=[0xa2,0xa0,0xd0,0xeb,0xe5,0xb9,0x33,0x44,0x87,0xc0,0x68,0xb6,0xb7,0x26,0x99,0xc7];
        for e in table[..bytes].chunks_exact(entry){
            if e[..16].iter().all(|&b|b==0){continue;}
            let a=u64at(e,32);let b=u64at(e,40);
            ensure!(a<=b && b<s.size/sector,"partition geometry invalid");
            let span=(a*sector,(b-a+1)*sector);
            if e[..16]==eg {ensure!(efi.replace(span).is_none(),"multiple EFI partitions");}
            else if e[..16]==mg {msr+=1;}
            else if e[..16]==ng {ensure!(ntfs.replace(span).is_none(),"multiple data partitions");}
            else {anyhow::bail!("unsupported GPT partition type for online clone");}
        }
        let efi=efi.context("missing EFI")?;let ntfs=ntfs.context("missing Windows partition")?;
        ensure!(msr==1 && efi.1<=512*1024*1024,"unsupported EFI/MSR layout");
        let script=format!("$ErrorActionPreference='Stop'; $letter=$env:SystemDrive.TrimEnd(':'); $p=Get-Partition -DriveLetter $letter; $v=Get-Volume -DriveLetter $letter; if($p.DiskNumber -ne {} -or $p.Offset -ne {} -or $p.Size -ne {} -or $v.FileSystem -ne 'NTFS') {{ throw 'System NTFS geometry mismatch' }}; $b=Get-BitLockerVolume -MountPoint $env:SystemDrive -ErrorAction Stop; if($b.VolumeStatus -ne 'FullyDecrypted' -or $b.EncryptionPercentage -ne 0) {{ throw 'BitLocker is not fully decrypted' }}; [Console]::WriteLine($env:SystemDrive)",s.number,ntfs.0,ntfs.1);
        let volume=crate::ps(&script)?;
        ensure!(volume.len()==2 && volume.as_bytes()[0].is_ascii_alphabetic() && volume.ends_with(':'),"invalid system volume");
        let metadata=vec![(0,read_at(src,0,sector as usize)?),(sector,primary),(po,table),(bo,read_at(src,bo,plen as usize)?),(s.size-sector,backup)];
        Ok(HotSpec{efi,ntfs,volume,metadata})
    }
    // Composite source: frozen NTFS snapshot, buffered EFI and GPT; all other sectors zero.
    struct Composite{pos:u64,size:u64,regions:Vec<(u64,Vec<u8>)>,ntfs:(u64,u64),shadow:File,map:Option<crate::smart::Header>,source_read:u64}
    impl Seek for Composite{
        fn seek(&mut self,p:SeekFrom)->std::io::Result<u64>{
            let v=match p{SeekFrom::Start(n)=>n as i128,SeekFrom::Current(n)=>self.pos as i128+n as i128,SeekFrom::End(n)=>self.size as i128+n as i128};
            if v<0 || v>self.size as i128{return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"composite seek"));}
            self.pos=v as u64;Ok(self.pos)
        }
    }
    impl Read for Composite{
        fn read(&mut self,b:&mut [u8])->std::io::Result<usize>{
            let n=(self.size-self.pos).min(b.len() as u64) as usize;let b=&mut b[..n];b.fill(0);
            let p=self.pos;let end=p+n as u64;
            for (off,data) in &self.regions {let a=p.max(*off);let z=end.min(*off+data.len() as u64);if a<z{b[(a-p) as usize..(z-p) as usize].copy_from_slice(&data[(a-*off) as usize..(z-*off) as usize]);}}
            let a=p.max(self.ntfs.0);let z=end.min(self.ntfs.0+self.ntfs.1);
            if a<z {let n=(z-a) as usize; if let Some(h)=&self.map {let (data,read)=crate::smart::block_data(&mut self.shadow,h,a-self.ntfs.0,n).map_err(std::io::Error::other)?;b[(a-p) as usize..(z-p) as usize].copy_from_slice(&data);self.source_read+=read;}else{self.shadow.seek(SeekFrom::Start(a-self.ntfs.0))?;self.shadow.read_exact(&mut b[(a-p) as usize..(z-p) as usize])?;self.source_read+=n as u64;}}
            self.pos=end;Ok(n)
        }
    }
    fn with_composite(mut src:File,s:&Disk,spec:HotSpec,smart:bool,operation:impl FnOnce(&mut Composite)->Result<()>)->Result<()>{
        check_handle(&src,s)?;
        let efi=read_at(&mut src,spec.efi.0,spec.efi.1 as usize)?;
        ensure!(efi[82..90]==*b"FAT32   " && efi[510..512]==[0x55,0xaa],"EFI not recognized as FAT32");
        crate::vss::with_shadow(&spec.volume,|path,_|{
            let mut shadow=OpenOptions::new().read(true).share_mode(7).open(path)?;
            crate::smart::allow_extended_read(&shadow)?;
            ensure!(crate::smart::volume_length(&shadow)?==spec.ntfs.1,"snapshot length does not match partition");
            let boot=read_at(&mut shadow,0,4096)?;
            ensure!(&boot[3..11]==b"NTFS    ","snapshot is not NTFS");
            read_at(&mut shadow,spec.ntfs.1-1048576,1048576)?;
            ensure!(hot_spec(&mut src,s)?==spec && read_at(&mut src,spec.efi.0,spec.efi.1 as usize)?==efi,"source GPT or EFI changed during snapshot creation");
            let map=if smart {
                let sector=u64::from(u16::from_le_bytes([boot[11],boot[12]]));let spc=u64::from(boot[13]);
                ensure!(sector==s.sector && spc.is_power_of_two(),"unsupported NTFS geometry");
                let cluster=sector*spc;
                let (map,count)=crate::analysis::capture_map(&shadow,cluster,path)?;
                let h=crate::smart::Header{size:spec.ntfs.1,cluster,count,map};h.validate()?;Some(h)
            }else{None};
            let mut regions=spec.metadata.clone();regions.push((spec.efi.0,efi.clone()));
            let mut composite=Composite{pos:0,size:s.size,regions,ntfs:spec.ntfs,shadow,map,source_read:0};
            operation(&mut composite)?;
            check_handle(&src,s)?;
            println!("NTFS source bytes read across all passes: {}",composite.source_read);
            ensure!(hot_spec(&mut src,s)?==spec && read_at(&mut src,spec.efi.0,spec.efi.1 as usize)?==efi,"source GPT or EFI changed during clone; do not boot target");
            Ok(())
        })
    }
    fn hot_clone(src:File,s:&Disk,t:&Disk,plan:&Layout,spec:HotSpec,overwrite:bool,prepare:bool,smart:bool,resize:bool)->Result<()>{
        let started=std::time::Instant::now();
        with_composite(src,s,spec,smart,|composite|{
            let mut dst=target_open(Some(s),t,overwrite,prepare)?;
            transfer(composite,&mut dst,s.size,t.size,s.sector,plan)
        })?;
        println!("Online clone PASS; elapsed {}; independent boot validation required; target remains offline",crate::engine::duration(started.elapsed()));
        if resize {println!("Expansion deferred until isolated boot");} Ok(())
    }
    fn partitions(n:u32)->Result<String>{
        crate::ps(&format!("$ErrorActionPreference='Stop'; $d=Get-Disk -Number {n}; if($d.NumberOfPartitions -gt 0) {{ Get-Partition -DiskNumber {n} | Format-Table PartitionNumber,DriveLetter,Type,GptType,Offset,Size -AutoSize | Out-String -Width 240 }}"))
    }
    fn source_unchanged(s:Option<&Disk>)->Result<bool>{match s{Some(d)=>Ok(info(d.number)?==*d),None=>Ok(true)}}
    fn target_dependencies(t:&Disk)->Result<()>{
        let script=format!("$TargetNumber={};\n{}",t.number,include_str!("windows_target_guard.ps1"));
        let report=crate::ps(&script)?;
        crate::win_storage::verify_dependencies(&report,t.number,|kind,value|{
            if kind=="VOLUME"{crate::win_storage::volume_disk(value)}
            else{crate::win_storage::dependency_disk(std::path::Path::new(value))}
        })
    }
    fn target_open(s:Option<&Disk>,t:&Disk,overwrite:bool,prepare:bool)->Result<SyncFile>{
        target_dependencies(t)?;
        ensure!(source_unchanged(s)? && info(t.number)?==*t,"disk inventory changed before preparation");
        let mut expected=(*t).clone();
        if !t.offline {
            ensure!(prepare,"target must be offline");
            // Dependency inventory above applies even to already-offline targets.
            let n=t.number;
            let id=t.id.replace('\'',"''");
            crate::ps(&format!("$ErrorActionPreference='Stop'; $d=Get-Disk -Number {n}; if($d.UniqueId.Trim() -cne '{id}' -or $d.IsBoot -or $d.IsSystem -or $d.IsReadOnly -or $d.Size -ne {}) {{ throw 'Target identity/state changed' }}; $d | Set-Disk -IsOffline $true -ErrorAction Stop",t.size))?;
            expected.offline=true;
        }
        target_dependencies(&expected)?;
        ensure!(source_unchanged(s)? && info(t.number)?==expected,"disk inventory changed after preparation");
        let mut dst=SyncFile(open(t.number,true).context("exclusive offline target open failed; no data written")?,expected.clone());
        check_handle(&dst.0,&expected)?;
        ensure!(source_unchanged(s)? && info(t.number)?==expected,"disk state changed after opening target");
        if !overwrite {
            let edge=1024*1024usize;ensure!(t.size>=2*edge as u64,"target too small");
            ensure!(read_at(&mut dst,0,edge)?.iter().all(|&b|b==0) && read_at(&mut dst,t.size-edge as u64,edge)?.iter().all(|&b|b==0),"target edges not blank");
        }
        Ok(dst)
    }
    // Resolve mounted-folder and other reparse-point ambiguity conservatively.
    fn plain_path(path:&std::path::Path)->Result<std::path::PathBuf>{
        crate::win_storage::plain_path(path)
    }
    pub(super) fn backup_virtual(source:&str,dest:&std::path::Path,fixed:bool,stage_raw:bool)->Result<()>{
        let n=crate::disk_number(source)?;let s=info(n)?;
        crate::virtual_disk::Format::from_path(dest).context("invalid virtual disk extension")?.validate(s.size)?;
        ensure!(s.boot && s.system && !s.offline && s.style=="GPT" && s.parts==3 && s.sector==512,"requires supported running GPT system disk");
        let parent=crate::win_storage::archive_directory(dest.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(std::path::Path::new(".")))?;
        let archive_disk=parent.disk;
        ensure!(archive_disk!=n,"virtual image must be on a different local disk");
        let archive_guard=info(archive_disk)?;
        ensure!(archive_guard.id!=s.id && archive_guard.serial!=s.serial,"virtual image disk aliases source");
        let mut src=open(n,false)?;check_handle(&src,&s)?;
        layout(&mut src,s.size,s.size,s.sector)?;let spec=hot_spec(&mut src,&s)?;
        ensure!(info(n)?==s,"source changed");
        if !stage_raw {
            return crate::virtual_disk::stream_transaction(dest,fixed,s.size,true,|dir,convert|{
                let stage=crate::win_storage::archive_directory(dir)?;
                ensure!(stage.disk==archive_disk && info(archive_disk)?==archive_guard,"output disk changed");
                with_composite(src,&s,spec,true,|composite|{
                    ensure!(info(archive_disk)?==archive_guard,"output disk changed before conversion");
                    layout(composite,s.size,s.size,s.sector)?;
                    convert(composite)
                })?;
                ensure!(info(n)?==s && info(archive_disk)?==archive_guard,"disk identity changed before publication");
                Ok(())
            });
        }
        crate::virtual_disk::produce(dest,fixed,|raw|{
            let stage=crate::win_storage::archive_directory(raw.parent().context("missing staging directory")?)?;
            ensure!(stage.disk==archive_disk && info(archive_disk)?==archive_guard,"staging disk changed");
            // Retain the directory pins and validate the raw file before capture.
            with_composite(src,&s,spec,true,|composite|{
                ensure!(info(archive_disk)?==archive_guard,"staging disk changed before capture");
                crate::virtual_disk::capture_raw(composite,s.size,raw)
            })?;
            ensure!(info(archive_disk)?==archive_guard && crate::win_storage::path_disk(raw)?==archive_disk,"staging disk changed after capture");
            Ok(s.size)
        })
    }
    pub(super) fn backup(source:&str,dest:&std::path::Path,engine:&crate::engine::Engine)->Result<()>{
        let n=crate::disk_number(source)?;let s=info(n)?;
        ensure!(s.boot && s.system && !s.offline && s.style=="GPT" && s.parts==3 && s.sector==512,"requires supported running GPT system disk");
        let parent=crate::win_storage::archive_directory(dest.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(std::path::Path::new(".")))?;
        let archive_disk=parent.disk;
        ensure!(archive_disk!=n,"backup must be on a different local disk");
        let archive_guard=info(archive_disk)?;
        ensure!(archive_guard.id!=s.id && archive_guard.serial!=s.serial,"backup disk aliases source");
        let name=dest.file_name().context("missing archive filename")?;
        ensure!(!name.to_string_lossy().contains(':'),"alternate streams prohibited");
        let display_dest=dest.to_path_buf();
        let dest=parent.path.join(name);
        let mut src=open(n,false)?;check_handle(&src,&s)?;
        layout(&mut src,s.size,s.size,s.sector)?;let spec=hot_spec(&mut src,&s)?;
        ensure!(info(n)?==s,"source changed");
        let file=OpenOptions::new().read(true).write(true).create_new(true).share_mode(1).open(&dest)?;
        ensure!(crate::win_storage::file_disk(&file)?==archive_disk,"created archive has unexpected disk ownership");
        let mut w=std::io::BufWriter::new(file);
        let mut digest=None;
        with_composite(src,&s,spec,true,|composite|{
            ensure!(info(archive_disk)?==archive_guard,"archive disk changed before capture");
            digest=Some(crate::disk_image::write_pending(composite,&mut w,s.size,s.sector,engine)?);
            w.flush()?;w.get_ref().sync_all()?;Ok(())
        })?;
        ensure!(crate::win_storage::file_disk(w.get_ref())?==archive_disk && info(archive_disk)?==archive_guard,"archive disk changed during capture");
        // with_composite includes the post-capture EFI/GPT check and VSS cleanup.
        // Until both succeed the file has no final digest and is not restorable.
        digest.context("missing capture digest")?.finish(&mut w)?;
        w.flush()?;w.get_ref().sync_all()?;
        let mut file=w.into_inner().map_err(|e|e.into_error())?;
        file.seek(SeekFrom::Start(0))?;
        let mut image=crate::disk_image::DiskImage::open(std::io::BufReader::new(file),engine)?;
        ensure!(image.indexed,"new DDR v4 index failed readback");layout(&mut image,s.size,s.size,s.sector)?;
        println!("Whole-disk DDR v4 verified: {}",display_dest.display());Ok(())
    }
    pub(super) fn restore(image:&std::path::Path,target:&str,dry:bool,overwrite:bool,prepare:bool,confirm:Option<&str>,engine:&crate::engine::Engine)->Result<()>{
        let n=crate::disk_number(target)?;let t=info(n)?;
        let path=plain_path(image)?;
        let file=OpenOptions::new().read(true).share_mode(1).open(&path)?;
        ensure!(file.metadata()?.is_file(),"regular archive required");
        let archive_disk=crate::win_storage::file_disk(&file)?;
        ensure!(archive_disk!=n,"archive resides on destination disk");
        let guard=info(archive_disk)?;
        ensure!(guard.id!=t.id && guard.serial!=t.serial,"archive disk aliases destination");
        ensure!(!t.boot && !t.system && !t.readonly,"protected destination");
        let m=t.model.to_ascii_lowercase();ensure!(matches!(t.bus.as_str(),"Virtual"|"File Backed Virtual") || m.contains("xensrc pv") || m.contains("qemu harddisk") || m.contains("vmware virtual") || m.contains("msft virtual"),"recognized virtual target required");
        ensure!(t.offline || prepare,"target requires --prepare-target");
        ensure!(overwrite || (t.parts==0 && t.style=="RAW"),"existing target requires --overwrite");
        target_dependencies(&t)?;
        let mut img=crate::disk_image::DiskImage::open(std::io::BufReader::new(file),engine)?;
        let size=img.size;let sector=img.sector;
        ensure!(sector==t.sector && t.physical==sector && t.size>=size,"target geometry incompatible or smaller");
        let plan=layout(&mut img,size,t.size,sector)?;
        let token=blake3::hash(format!("restore|{}|{:?}|{:?}|{overwrite}|{prepare}",img.digest,t,guard).as_bytes()).to_hex().to_string();
        println!("Archive verified; source bytes {size}; target {t:#?}; confirmation token: {token}");
        if dry{println!("DRY RUN: no disk writes");return Ok(());}
        ensure!(confirm==Some(token.as_str()),"exact --confirm token required");
        ensure!(crate::win_storage::file_disk(img.get_ref().get_ref())?==archive_disk,"archive disk changed");
        let mut dst=target_open(Some(&guard),&t,overwrite,prepare)?;
        ensure!(crate::win_storage::file_disk(img.get_ref().get_ref())?==archive_disk,"archive ownership changed before write");
        transfer(&mut img,&mut dst,size,t.size,sector,&plan)?;
        ensure!(crate::win_storage::file_disk(img.get_ref().get_ref())?==archive_disk && source_unchanged(Some(&guard))?,"archive ownership changed during restore");
        println!("Restore PASS; target offline; boot validation required");Ok(())
    }
    pub(super) fn run(source:&str,target:&str,dry_run:bool,offline:bool,confirm:Option<&str>,online:bool,overwrite:bool,prepare:bool,smart:bool,resize:bool)->Result<()>{
        let sn=crate::disk_number(source)?;let tn=crate::disk_number(target)?;ensure!(sn!=tn,"source equals target");
        let s=info(sn)?;let t=info(tn)?;
        println!("Source: {s:#?}\nTarget: {t:#?}");
        let mut blockers=Vec::new();
        if s.id==t.id || s.serial==t.serial {blockers.push("duplicate disk identity");}
        if ![&s,&t].iter().all(|d| {let m=d.model.to_ascii_lowercase(); matches!(d.bus.as_str(),"Virtual"|"File Backed Virtual") || m.contains("xensrc pv") || m.contains("qemu harddisk") || m.contains("vmware virtual") || m.contains("msft virtual") }) {blockers.push("unrecognized virtual disk model");}
        if s.sector!=t.sector || s.physical!=t.physical || !matches!(s.sector,512|4096){blockers.push("sector geometry differs or unsupported");}
        if t.size<s.size{blockers.push("target smaller than source");}
        if t.boot || t.system || t.readonly {blockers.push("target is boot/system or read-only");}
        if !t.offline && !prepare {blockers.push("target online: use --prepare-target or manually offline");}
        if (t.parts!=0 || t.style!="RAW") && !overwrite {blockers.push("target has existing layout: requires --overwrite");}
        if smart && !online {blockers.push("smart currently requires online VSS source");}
        if resize && !online {blockers.push("resize planning currently requires online clone");}
        if resize && t.size<=s.size {blockers.push("resize currently supports larger target only");}
        if online {
            if offline || s.offline || !s.boot || !s.system || s.style!="GPT" || s.parts!=3 || s.sector!=512 {blockers.push("online prototype requires running single-disk GPT/EFI/MSR/NTFS, 512-byte sectors");}
        }else if !s.offline || !s.readonly || s.boot || s.system {blockers.push("offline clone requires offline read-only non-running source; use --online for running system");}
        if !matches!(s.style.as_str(),"GPT"|"MBR"){blockers.push("unsupported source layout");}
        println!("--- Source partitions ---\n{}", partitions(sn)?);
        println!("--- Target partitions ---\n{}", partitions(tn)?);
        for b in &blockers {println!("BLOCK: {b}");}
        let token=blake3::hash(format!("{:?}|{:?}|online={online}|overwrite={overwrite}|prepare={prepare}|smart={smart}|resize={resize}",s,t).as_bytes()).to_hex().to_string();
        if !blockers.is_empty(){if dry_run {println!("DRY RUN: blocked; no changes");} anyhow::bail!("clone prerequisites not met");}
        target_dependencies(&t)?;
        let mut src=open(sn,false)?;check_handle(&src,&s)?;
        ensure!(info(sn)?==s && info(tn)?==t,"disk inventory changed");
        let plan=layout(&mut src,s.size,t.size,s.sector)?;
        let hot=if online{Some(hot_spec(&mut src,&s)?)}else{None};
        println!("Layout {}; source bytes {}; target bytes {}; {} GPT patch regions",plan.kind,s.size,t.size,plan.patches.len());
        if resize {println!("Resize plan: expansion deferred until clone is booted in isolation; no partition resize in this operation.");}
        println!("Confirmation token: {token}");
        if dry_run {println!("DRY RUN: no destination write handle opened or disk state changed");return Ok(());}
        ensure!((offline ^ online) && confirm==Some(token.as_str()),"requires exactly one of --offline/--online and exact --confirm token from matching dry-run");
        ensure!(info(sn)?==s && info(tn)?==t,"disk identity/state changed before opening target");
        if online {
            return hot_clone(src,&s,&t,&plan,hot.context("missing online plan")?,overwrite,prepare,smart,resize);
        }
        let mut dst=target_open(Some(&s),&t,overwrite,prepare)?;
        let mut src=CheckedSource(src,s.clone());
        eprintln!("WARNING: destructive write to confirmed disk {tn}; keep original disconnected when booting clone");
        let started=std::time::Instant::now();
        transfer(&mut src,&mut dst,s.size,t.size,s.sector,&plan)?;
        println!("Clone PASS; elapsed {}; boot not yet validated",crate::engine::duration(started.elapsed()));Ok(())
    }
}
#[cfg(test)]
pub(crate) mod tests{
    use super::*;use std::io::Cursor;
    fn gpt()->Vec<u8>{gpt_fixture(1024*1024,100)}
    pub(crate) fn gpt_fixture(size:usize,end:u64)->Vec<u8>{
        let mut disk=vec![0u8;size];let last=disk.len() as u64/512-1;
        disk[510]=0x55;disk[511]=0xaa;disk[450]=0xee;put32(&mut disk,454,1);put32(&mut disk,458,last as u32);
        let mut table=vec![0;512];table[0]=1;table[16]=2;put64(&mut table,32,34);put64(&mut table,40,end);
        disk[1024..1536].copy_from_slice(&table);
        let b=(last-1) as usize*512;disk[b..b+512].copy_from_slice(&table);
        for (cur,alt,tlba) in [(1,last,2),(last,1,last-1)]{
            let mut h=vec![0;512];h[..8].copy_from_slice(b"EFI PART");put32(&mut h,8,0x10000);put32(&mut h,12,92);put64(&mut h,24,cur);put64(&mut h,32,alt);put64(&mut h,40,34);put64(&mut h,48,last-2);h[56]=3;put64(&mut h,72,tlba);put32(&mut h,80,4);put32(&mut h,84,128);put32(&mut h,88,crc(&table));fix_crc(&mut h);disk[cur as usize*512..(cur as usize+1)*512].copy_from_slice(&h);
        }
        disk[34*512..35*512].fill(42);disk
    }
    #[test]fn exact_and_larger(){
        let bytes=gpt();let size=bytes.len() as u64;
        for target in [size,size*2]{
            let mut src=Cursor::new(bytes.clone());let plan=layout(&mut src,size,target,512).unwrap();let mut dst=Cursor::new(vec![0;target as usize]);
            transfer(&mut src,&mut dst,size,target,512,&plan).unwrap();
            assert_eq!(&dst.get_ref()[34*512..35*512],&[42;512]);
            if target==size{assert_eq!(dst.into_inner(),bytes);}
        }
    }
    #[test]fn ddr_recovery_without_original_same_and_larger(){
        let bytes=gpt();let size=bytes.len() as u64;
        let engine=crate::engine::Engine::new(3,2).unwrap();let mut archive=Vec::new();
        crate::disk_image::write(&mut Cursor::new(&bytes),&mut archive,size,512,&engine).unwrap();
        check_recovery(&bytes,&archive,&engine,false);
    }
    #[test]
    fn ddr_v4_recovery_with_and_without_index() {
        let bytes = gpt();
        let mut archive = Vec::new();
        let engine = crate::engine::Engine::new(3, 2).unwrap();
        let pending = crate::disk_image::write_pending(
            &mut Cursor::new(&bytes), &mut archive, bytes.len() as u64, 512, &engine,
        ).unwrap();
        let records_end = archive.len();
        pending.finish(&mut archive).unwrap();
        check_recovery(&bytes, &archive, &engine, true);

        // Keep the global digest and DDR4DONE while damaging only the index.
        let index_start = records_end + 32 + 8;
        archive[index_start] ^= 1;
        check_recovery(&bytes, &archive, &engine, false);
        archive.truncate(index_start);
        check_recovery(&bytes, &archive, &engine, false);

        // An absent index must never mask damaged data.
        archive[records_end - 1] ^= 1;
        assert!(crate::disk_image::DiskImage::open(Cursor::new(&archive), &engine).is_err());
    }
    fn check_recovery(bytes: &[u8], archive: &[u8], engine: &crate::engine::Engine, indexed: bool) {
        let size = bytes.len() as u64;
        for target in [size,size*2]{
            let mut image=crate::disk_image::DiskImage::open(Cursor::new(archive),engine).unwrap();
            assert_eq!(image.indexed, indexed);
            let plan=layout(&mut image,size,target,512).unwrap();
            let mut dst=Cursor::new(vec![0xa5;target as usize]);
            transfer(&mut image,&mut dst,size,target,512,&plan).unwrap();
            assert_eq!(&dst.get_ref()[34*512..35*512],&[42;512]);
            if target==size{assert_eq!(dst.get_ref(),bytes);}
            else{assert!(dst.get_ref()[size as usize..target as usize-1024].iter().all(|&b|b==0));}
        }
    }
    #[test]fn bad_crc_and_smaller(){let mut b=gpt();let n=b.len() as u64;b[512+16]^=1;assert!(layout(&mut Cursor::new(&b),n,n,512).is_err());assert!(layout(&mut Cursor::new(&b),n,n-512,512).is_err());}
}

pub fn backup(source:&str,dest:&std::path::Path,engine:&crate::engine::Engine)->Result<()>{
 #[cfg(windows)] {win::backup(source,dest,engine)}
 #[cfg(not(windows))] {let _=(source,dest,engine);anyhow::bail!("online whole disk backup requires Windows")}
}
pub fn restore(image:&std::path::Path,target:&str,dry:bool,overwrite:bool,prepare:bool,confirm:Option<&str>,engine:&crate::engine::Engine)->Result<()>{
 #[cfg(windows)] {win::restore(image,target,dry,overwrite,prepare,confirm,engine)}
 #[cfg(not(windows))] {let _=(image,target,dry,overwrite,prepare,confirm,engine);anyhow::bail!("physical restore requires Windows")}
}

pub fn backup_virtual(source:&str,dest:&std::path::Path,fixed:bool,stage_raw:bool)->Result<()>{
 #[cfg(windows)] {win::backup_virtual(source,dest,fixed,stage_raw)}
 #[cfg(not(windows))] {let _=(source,dest,fixed,stage_raw);anyhow::bail!("online virtual disk capture requires Windows")}
}
