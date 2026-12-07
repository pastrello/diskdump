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
pub struct Layout {pub patches:Vec<(u64,Vec<u8>)>,pub kind:&'static str}
pub fn layout(r:&mut (impl Read+Seek),source:u64,target:u64,sector:u64)->Result<Layout>{
    ensure!(matches!(sector,512|4096) && source%sector==0 && target%sector==0 && source>=sector*128 && target>=source,"unsupported disk geometry or smaller target");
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
            ensure!(first>0 && len>0 && first+len<=old_last+1,"MBR partition out of bounds");spans.push((first,first+len));
            println!("MBR partition {}: LBA {first}, sectors {len}, type {typ:02x}",i+1);
        }
        spans.sort_unstable();ensure!(!spans.is_empty() && spans.windows(2).all(|p|p[0].1<=p[1].0),"empty or overlapping MBR partitions");
        return Ok(Layout{patches:vec![],kind:"MBR"});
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
        spans.push((a,b));println!("GPT partition {}: LBA {a}..{b}",i+1);
    }
    spans.sort_unstable();ensure!(!spans.is_empty() && spans.windows(2).all(|p|p[0].1<p[1].0),"empty or overlapping GPT partitions");
    if source==target{return Ok(Layout{patches:vec![],kind:"GPT"});}
    let new_table=new_last-table_sectors;
    ensure!(new_table>=old_last+1,"larger target must have enough room for nonoverlapping backup GPT");
    let new_usable=new_table-1;
    put64(&mut primary,32,new_last);put64(&mut primary,48,new_usable);fix_crc(&mut primary);
    put64(&mut backup,24,new_last);put64(&mut backup,48,new_usable);put64(&mut backup,72,new_table);fix_crc(&mut backup);
    let p=(0..4).find(|i|mbr[446+i*16+4]==0xee).unwrap();
    put32(&mut mbr,446+p*16+12,new_last.min(u32::MAX as u64) as u32);
    // Clear old backup GPT, only outside the source usable range.
    Ok(Layout{kind:"GPT",patches:vec![(0,mbr),(sector,primary),(b_lba*sector,vec![0;(table_sectors*sector+sector) as usize]),(new_table*sector,table),(new_last*sector,backup)]})
}
pub fn transfer(src:&mut (impl Read+Seek),dst:&mut (impl Read+Write+Seek),size:u64,target:u64,sector:u64,plan:&Layout)->Result<()>{
    let mut data=vec![0;4*1024*1024];let mut pos=0;let mut hash=blake3::Hasher::new();
    let mut progress=crate::engine::Progress::new("Clone",target);
    src.seek(SeekFrom::Start(0))?;dst.seek(SeekFrom::Start(0))?;
    // Expected digest covers every destination byte, including new zero space and GPT patches.
    while pos<target{
        let n=(target-pos).min(data.len() as u64) as usize;let b=&mut data[..n];b.fill(0);
        if pos<size{let m=(size-pos).min(n as u64) as usize;src.read_exact(&mut b[..m]).with_context(||format!("source read at {pos}"))?;}
        for (off,patch) in &plan.patches{let a=pos.max(*off);let z=(pos+n as u64).min(*off+patch.len() as u64);if a<z{b[(a-pos) as usize..(z-pos) as usize].copy_from_slice(&patch[(a-*off) as usize..(z-*off) as usize]);}}
        dst.write_all(b).with_context(||format!("target write at {pos}"))?;hash.update(b);pos+=n as u64;progress.update(pos,"ordered raw copy");
    }
    dst.flush()?;progress.finish();
    // Physical caller must sync before readback; file caller supplies a syncing wrapper.
    let expected=hash.finalize();let mut actual=blake3::Hasher::new();dst.seek(SeekFrom::Start(0))?;
    let mut progress=crate::engine::Progress::new("Readback",target);pos=0;
    while pos<target{let n=(target-pos).min(data.len() as u64) as usize;dst.read_exact(&mut data[..n])?;actual.update(&data[..n]);pos+=n as u64;progress.update(pos,"checking destination");}
    ensure!(expected==actual.finalize(),"destination readback mismatch");
    let verified=layout(dst,target,target,sector)?;ensure!(verified.kind==plan.kind,"destination partition layout mismatch");progress.finish();println!("Clone readback BLAKE3: {expected}");Ok(())
}

pub fn run(source:&str,target:&str,dry_run:bool,offline:bool,confirm:Option<&str>,online:bool,overwrite:bool,prepare:bool)->Result<()>{
    #[cfg(windows)]
    {win::run(source,target,dry_run,offline,confirm,online,overwrite,prepare)}
    #[cfg(not(windows))]
    {let _=(source,target,dry_run,offline,confirm,online,overwrite,prepare);anyhow::bail!("physical clone currently Windows only")}
}
#[cfg(windows)]
mod win {
    use super::*;
    use std::{fs::{File,OpenOptions},os::windows::fs::OpenOptionsExt};
    #[derive(Debug,PartialEq,Eq,Clone)]
    struct Disk{number:u32,size:u64,sector:u64,physical:u64,id:String,offline:bool,readonly:bool,boot:bool,system:bool,parts:u32,bus:String,style:String,model:String}
    fn info(n:u32)->Result<Disk>{
        let script=format!("$ErrorActionPreference='Stop'; $d=Get-Disk -Number {n}; $p=@(Get-Partition -DiskNumber {n} -ErrorAction SilentlyContinue); [Console]::WriteLine(($d.Number,$d.Size,$d.LogicalSectorSize,$d.PhysicalSectorSize,$d.UniqueId,$d.IsOffline,$d.IsReadOnly,$d.IsBoot,$d.IsSystem,$d.NumberOfPartitions, $d.BusType,$d.PartitionStyle,$d.FriendlyName -join '|')); foreach($x in $p) {{ [Console]::Error.WriteLine(('Partition '+$x.PartitionNumber+' '+$x.Type+' '+$x.Offset+' '+$x.Size)) }}");
        let out=crate::ps(&script)?;let p:Vec<_>=out.split('|').collect();ensure!(p.len()==13,"invalid disk inventory");
        let boolean=|s:&str|->Result<bool>{match s.to_ascii_lowercase().as_str(){"true"=>Ok(true),"false"=>Ok(false),_=>anyhow::bail!("unknown disk flag")}};
        let d=Disk{number:p[0].parse()?,size:p[1].parse()?,sector:p[2].parse()?,physical:p[3].parse()?,id:p[4].trim().to_string(),offline:boolean(p[5])?,readonly:boolean(p[6])?,boot:boolean(p[7])?,system:boolean(p[8])?,parts:p[9].parse()?,bus:p[10].to_string(),style:p[11].to_string(),model:p[12].to_string()};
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
        ensure!(got==8 && size>0 && size as u64==d.size,"opened disk size differs");Ok(())
    }
    struct SyncFile(File);
    impl Read for SyncFile{fn read(&mut self,b:&mut [u8])->std::io::Result<usize>{self.0.read(b)}}
    impl Write for SyncFile{fn write(&mut self,b:&[u8])->std::io::Result<usize>{self.0.write(b)}fn flush(&mut self)->std::io::Result<()>{self.0.sync_all()}}
    impl Seek for SyncFile{fn seek(&mut self,p:SeekFrom)->std::io::Result<u64>{self.0.seek(p)}}
    fn partitions(n:u32)->Result<String>{
        crate::ps(&format!("$ErrorActionPreference='Stop'; $d=Get-Disk -Number {n}; if($d.NumberOfPartitions -gt 0) {{ Get-Partition -DiskNumber {n} | Format-Table PartitionNumber,DriveLetter,Type,GptType,Offset,Size -AutoSize | Out-String -Width 240 }}"))
    }
    fn target_open(s:&Disk,t:&Disk,overwrite:bool,prepare:bool)->Result<SyncFile>{
        ensure!(info(s.number)?==*s && info(t.number)?==*t,"disk inventory changed before preparation");
        let mut expected=t.clone();
        if !t.offline {
            ensure!(prepare,"target must be offline");
            // Refuse pagefile, crash dump, boot/system, or unknown mounted-volume ownership.
            let n=t.number;
            let id=t.id.replace('\'',"''");
            crate::ps(&format!("$ErrorActionPreference='Stop'; $d=Get-Disk -Number {n}; if($d.UniqueId.Trim() -cne '{id}' -or $d.IsBoot -or $d.IsSystem -or $d.IsReadOnly -or $d.Size -ne {}) {{ throw 'Target identity/state changed' }}; $p=@(Get-Partition -DiskNumber {n} -ErrorAction Stop); foreach($x in $p) {{ if($x.IsBoot -or $x.IsSystem -or $x.IsActive -or $x.IsShadowCopy) {{ throw 'Protected target partition' }}; $v=Get-Volume -Partition $x -ErrorAction SilentlyContinue; if($v -and $v.HealthStatus -ne 'Healthy') {{ throw 'Unhealthy target volume' }} }}; $pf=@(Get-CimInstance Win32_PageFileUsage -ErrorAction Stop); foreach($x in $p) {{ if($x.DriveLetter -and @($pf | Where-Object {{ $_.Name.StartsWith(([string]$x.DriveLetter+':'),[System.StringComparison]::OrdinalIgnoreCase) }}).Count -gt 0) {{ throw 'Target contains pagefile' }} }}; $d | Set-Disk -IsOffline $true -ErrorAction Stop",t.size))?;
            expected.offline=true;
        }
        ensure!(info(s.number)?==*s && info(t.number)?==expected,"disk inventory changed after preparation");
        let mut dst=SyncFile(open(t.number,true).context("exclusive offline target open failed; no data written")?);
        check_handle(&dst.0,&expected)?;
        ensure!(info(s.number)?==*s && info(t.number)?==expected,"disk state changed after opening target");
        if !overwrite {
            let edge=1024*1024usize;ensure!(t.size>=2*edge as u64,"target too small");
            ensure!(read_at(&mut dst,0,edge)?.iter().all(|&b|b==0) && read_at(&mut dst,t.size-edge as u64,edge)?.iter().all(|&b|b==0),"target edges not blank");
        }
        Ok(dst)
    }
    pub(super) fn run(source:&str,target:&str,dry_run:bool,offline:bool,confirm:Option<&str>,online:bool,overwrite:bool,prepare:bool)->Result<()>{
        let sn=crate::disk_number(source)?;let tn=crate::disk_number(target)?;ensure!(sn!=tn,"source equals target");
        let s=info(sn)?;let t=info(tn)?;
        println!("Source: {s:#?}\nTarget: {t:#?}");
        let mut blockers=Vec::new();
        if s.id==t.id {blockers.push("duplicate disk identity");}
        if ![&s,&t].iter().all(|d| {let m=d.model.to_ascii_lowercase(); matches!(d.bus.as_str(),"Virtual"|"File Backed Virtual") || m.contains("xensrc pv") || m.contains("qemu harddisk") || m.contains("vmware virtual") || m.contains("msft virtual") }) {blockers.push("unrecognized virtual disk model");}
        if s.sector!=t.sector || s.physical!=t.physical || !matches!(s.sector,512|4096){blockers.push("sector geometry differs or unsupported");}
        if t.size<s.size{blockers.push("target smaller than source");}
        if t.boot || t.system || t.readonly {blockers.push("target is boot/system or read-only");}
        if !t.offline && !prepare {blockers.push("target online: use --prepare-target or manually offline");}
        if (t.parts!=0 || t.style!="RAW") && !overwrite {blockers.push("target has existing layout: requires --overwrite");}
        if online {
            if offline || s.offline || !s.boot || !s.system || s.style!="GPT" || s.parts!=3 || s.sector!=512 {blockers.push("online prototype requires running single-disk GPT/EFI/MSR/NTFS, 512-byte sectors");}
        }else if !s.offline || !s.readonly || s.boot || s.system {blockers.push("offline clone requires offline read-only non-running source; use --online for running system");}
        if !matches!(s.style.as_str(),"GPT"|"MBR"){blockers.push("unsupported source layout");}
        println!("--- Source partitions ---\n{}", partitions(sn)?);
        println!("--- Target partitions ---\n{}", partitions(tn)?);
        for b in &blockers {println!("BLOCK: {b}");}
        let token=blake3::hash(format!("{:?}|{:?}|online={online}|overwrite={overwrite}|prepare={prepare}",s,t).as_bytes()).to_hex().to_string();
        if !blockers.is_empty(){if dry_run {println!("DRY RUN: blocked; no changes");} anyhow::bail!("clone prerequisites not met");}
        let mut src=open(sn,false)?;check_handle(&src,&s)?;
        ensure!(info(sn)?==s && info(tn)?==t,"disk inventory changed");
        let plan=layout(&mut src,s.size,t.size,s.sector)?;
        let hot=if online{Some(hot_spec(&mut src,&s)?)}else{None};
        println!("Layout {}; source bytes {}; target bytes {}; {} GPT patch regions",plan.kind,s.size,t.size,plan.patches.len());
        println!("Confirmation token: {token}");
        if dry_run {println!("DRY RUN: no destination write handle opened or disk state changed");return Ok(());}
        ensure!((offline ^ online) && confirm==Some(token.as_str()),"requires exactly one of --offline/--online and exact --confirm token from matching dry-run");
        ensure!(info(sn)?==s && info(tn)?==t,"disk identity/state changed before opening target");
        if online {
            return hot_clone(src,&s,&t,&plan,hot.context("missing online plan")?,overwrite,prepare);
        }
        let mut dst=target_open(&s,&t,overwrite,prepare)?;
        eprintln!("WARNING: destructive write to confirmed disk {tn}; keep original disconnected when booting clone");
        let started=std::time::Instant::now();
        transfer(&mut src,&mut dst,s.size,t.size,s.sector,&plan)?;
        println!("Clone PASS; elapsed {}; boot not yet validated",crate::engine::duration(started.elapsed()));Ok(())
    }
}
#[cfg(test)]
mod tests{
    use super::*;use std::io::Cursor;
    fn gpt()->Vec<u8>{
        let mut disk=vec![0u8;1024*1024];let last=disk.len() as u64/512-1;
        disk[510]=0x55;disk[511]=0xaa;disk[450]=0xee;put32(&mut disk,454,1);put32(&mut disk,458,last as u32);
        let mut table=vec![0;512];table[0]=1;table[16]=2;put64(&mut table,32,34);put64(&mut table,40,100);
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
    #[test]fn bad_crc_and_smaller(){let mut b=gpt();let n=b.len() as u64;b[512+16]^=1;assert!(layout(&mut Cursor::new(&b),n,n,512).is_err());assert!(layout(&mut Cursor::new(&b),n,n-512,512).is_err());}
}
