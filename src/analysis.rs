use anyhow::{ensure, Context, Result};

pub(crate) fn parse_size(s: &str) -> Result<u64> {
    let s=s.trim();
    let i=s.find(|c:char|!c.is_ascii_digit()).unwrap_or(s.len());
    let n:u64=s[..i].parse().context("size must be an integer followed by B, GB, GiB, TB or TiB")?;
    let scale=match s[i..].to_ascii_lowercase().as_str() {
        ""|"b"=>1, "gb"=>1_000_000_000, "gib"=>1u64<<30, "tb"=>1_000_000_000_000, "tib"=>1u64<<40,
        _=>anyhow::bail!("unknown size unit"),
    };
    n.checked_mul(scale).context("size overflow")
}
fn minimum_end(offset:u64,size:u64)->Result<u64>{
    let end=offset.checked_add(size).context("partition end overflow")?;
    // Conservative 1 MiB alignment plus 1 MiB tail for GPT structures.
    let aligned=end.checked_add(1048575).context("alignment overflow")? & !1048575;
    aligned.checked_add(1048576).context("tail overflow")
}
pub fn plan(disk:&str,target:Option<&str>)->Result<()> {
    let target=target.map(parse_size).transpose()?;
    #[cfg(windows)]
    {
        let n=super::disk_number(disk)?;
        let script=format!("$ErrorActionPreference='Stop'; $d=Get-Disk -Number {0}; [Console]::WriteLine(('DISK|'+$d.Size+'|'+$d.PartitionStyle)); foreach($p in (Get-Partition -DiskNumber {0} | Sort-Object Offset)) {{ $min='unknown'; $fs='unknown'; $free='unknown'; try {{ $v=Get-Volume -Partition $p -ErrorAction Stop; $fs=$v.FileSystem; $free=$v.SizeRemaining; if($fs -eq 'NTFS') {{ $min=(Get-PartitionSupportedSize -DiskNumber {0} -PartitionNumber $p.PartitionNumber -ErrorAction Stop).SizeMin }} }} catch {{ [Console]::Error.WriteLine($_.Exception.Message) }}; [Console]::WriteLine(('PART|'+$p.PartitionNumber+'|'+$p.Offset+'|'+$p.Size+'|'+$min+'|'+$fs+'|'+$free)) }}",n);
        let out=super::ps(&script)?;
        let mut lines=out.lines();
        let header:Vec<_>=lines.next().context("missing disk information")?.split('|').collect();
        ensure!(header.len()==3 && header[0]=="DISK","invalid disk information");
        let original:u64=header[1].parse()?;
        ensure!(original>0,"invalid disk capacity");
        println!("Disk {n}: {original} bytes; layout {}",header[2]);
        let mut max_end=0; let mut seen=0; let mut previous_end=0; let mut unknown=false;
        for line in lines {
            let p:Vec<_>=line.split('|').collect();
            ensure!(p.len()==7 && p[0]=="PART","unexpected partition information");
            let offset:u64=p[2].parse()?; let size:u64=p[3].parse()?;
            let end=offset.checked_add(size).context("partition end overflow")?;
            ensure!(size>0 && offset>=previous_end && end<=original,"invalid or overlapping partition");
            previous_end=end; seen+=1;
            let min=if p[5]=="NTFS" {
                match p[4].parse::<u64>() {Ok(v) if v>0 && v<=size=>v,_=>{unknown=true;size}}
            } else {size};
            max_end=max_end.max(minimum_end(offset,min)?);
            println!("Partition {}: offset={offset}; size={size}; fs={}; minimum={min}; current free={}",p[1],p[5],p[6]);
        }
        ensure!(seen>0,"no partitions found");
        println!("Conservative fixed-offset planning estimate: {max_end} bytes ({:.2} GiB)",max_end as f64/1073741824.0);
        if unknown {println!("WARNING: at least one NTFS minimum unavailable; full partition retained in estimate.");}
        if header[2]!="GPT" {println!("WARNING: non-GPT layout; estimate only.");}
        if let Some(t)=target {
            println!("Requested: {t} bytes");
            if t<max_end {println!("Below fixed-offset estimate; relocation or another strategy would be required.");}
            else {println!("Meets fixed-offset estimate only; actual shrink/restore not validated. Spare capacity over estimate: {} bytes",t-max_end);}
        }
        println!("Read-only plan. No partition or disk has been resized.");
    }
    #[cfg(not(windows))]
    {let _=(disk,target); anyhow::bail!("plan currently Windows only");}
    Ok(())
}
#[cfg(windows)]
mod native {
    use super::*;
    use std::{ffi::c_void,fs::OpenOptions,os::windows::{fs::OpenOptionsExt,io::AsRawHandle}};
    #[link(name="kernel32")]
    extern "system" {
        fn DeviceIoControl(h:*mut c_void, code:u32, input:*const c_void, ilen:u32, output:*mut c_void, olen:u32, returned:*mut u32, overlapped:*mut c_void)->i32;
        fn GetDiskFreeSpaceW(root:*const u16, sectors:*mut u32, bytes:*mut u32, free:*mut u32,total:*mut u32)->i32;
    }
    const FSCTL_GET_VOLUME_BITMAP:u32=0x0009006f;
    const MORE_DATA:i32=234;
    pub fn run(volume:&str)->Result<()> {
        let b=volume.as_bytes();
        ensure!(b.len()==2 && b[0].is_ascii_alphabetic() && b[1]==b':',"use a drive letter such as C:");
        let letter=b[0].to_ascii_uppercase() as char;
        let fs=crate::ps(&format!("$ErrorActionPreference='Stop'; (Get-Volume -DriveLetter '{}').FileSystem",letter))?;
        ensure!(fs=="NTFS","bitmap requires NTFS");
        let root:Vec<u16>=format!("{}:\\",letter).encode_utf16().chain(Some(0)).collect();
        let (mut sectors,mut bytes,mut free,mut total)=(0,0,0,0);
        let ok=unsafe{GetDiskFreeSpaceW(root.as_ptr(),&mut sectors,&mut bytes,&mut free,&mut total)};
        if ok==0 {return Err(std::io::Error::last_os_error().into());}
        let cluster=u64::from(sectors)*u64::from(bytes);
        ensure!(cluster>0,"invalid cluster size");
        let f=OpenOptions::new().read(true).share_mode(7).open(format!(r"\\.\{}:",letter))?;
        scan_handle(&f,cluster,&format!("{}:",letter),false,None).map(|_|())
    }
    pub(super) fn snapshot(path:&str)->Result<()> {
        use std::io::Read;
        let mut f=OpenOptions::new().read(true).share_mode(7).open(path)?;
        let mut boot=[0u8;4096];
        f.read_exact(&mut boot).context("read snapshot boot sector")?;
        ensure!(&boot[3..11]==b"NTFS    ","snapshot boot sector is not NTFS");
        let bytes=u64::from(u16::from_le_bytes([boot[11],boot[12]]));
        let sectors=u64::from(boot[13]);
        ensure!(matches!(bytes,512|1024|2048|4096) && sectors.is_power_of_two(),"unsupported NTFS geometry");
        let cluster=bytes*sectors;
        println!("Snapshot boot sector BLAKE3: {}",blake3::hash(&boot));
        scan_handle(&f,cluster,path,true,None).map(|_|())
    }
    pub(super) fn scan_handle(f:&std::fs::File,cluster:u64,label:&str,snapshot:bool,mut map:Option<&mut Vec<u8>>)->Result<u64> {
        let mut buf=vec![0u8;1024*1024+16];
        let mut next=0u64; let mut allocated=0u64; let mut last=None; let mut expected_total=None;
        loop {
            let start=i64::try_from(next)?;
            let mut got=0u32;
            let ok=unsafe{DeviceIoControl(f.as_raw_handle(),FSCTL_GET_VOLUME_BITMAP,(&start as *const i64).cast(),8,buf.as_mut_ptr().cast(),buf.len() as u32,&mut got,std::ptr::null_mut())};
            if ok==0 {let err=std::io::Error::last_os_error(); if err.raw_os_error()!=Some(MORE_DATA){return Err(err.into());}}
            ensure!(got>=16 && got as usize<=buf.len(),"invalid bitmap response");
            let base=u64::try_from(i64::from_le_bytes(buf[..8].try_into()?))?;
            let bits=u64::try_from(i64::from_le_bytes(buf[8..16].try_into()?))?;
            let end=base.checked_add(bits).context("bitmap overflow")?;
            if let Some(t)=expected_total {ensure!(t==end,"volume geometry changed during scan");} else {expected_total=Some(end); if let Some(m)=map.as_deref_mut() { let len=end.checked_add(7).context("bitmap size overflow")?/8; ensure!(len<=256*1024*1024,"bitmap exceeds 256 MiB limit"); m.resize(len as usize,0); }}
            ensure!(base<=next && next<=end,"bitmap gap");
            let available=bits.min(u64::from(got-16)*8);
            let stop=base.checked_add(available).context("bitmap overflow")?;
            ensure!(stop>next || next==end,"bitmap scan made no progress");
            for lcn in next..stop {
                let i=lcn-base;
                if buf[16+(i/8) as usize] & (1u8 << (i%8)) !=0 {
                    allocated+=1; last=Some(lcn); if let Some(m)=map.as_deref_mut() {m[(lcn/8) as usize]|=1u8<<(lcn%8);}
                }
            }
            next=stop;
            if next==end {break;}
            ensure!(ok==0,"bitmap response ended prematurely");
        }
        println!("Volume: {} (NTFS)",label);
        println!("Bytes per cluster: {cluster}");
        println!("Total clusters: {next}");
        println!("Allocated clusters: {allocated}");
        println!("Free clusters: {}",next-allocated);
        println!("Allocated bytes: {}",allocated.checked_mul(cluster).context("size overflow")?);
        println!("Last allocated LCN: {}",last.map(|v|v.to_string()).unwrap_or_else(||"none".into()));
        if snapshot {println!("Bitmap read from snapshot device; application consistency not established.");} else {println!("Live bitmap is advisory and may change during scan; not suitable for backup without a consistent snapshot.");}
        Ok(next)
    }
}
#[cfg(windows)]
pub(crate) fn snapshot_bitmap(path:&str)->Result<()> {native::snapshot(path)}
#[cfg(windows)]
pub(crate) fn capture_map(f:&std::fs::File,cluster:u64,path:&str)->Result<(Vec<u8>,u64)> {let mut map=Vec::new(); let total=native::scan_handle(f,cluster,path,true,Some(&mut map))?; Ok((map,total))}
pub fn bitmap(volume:&str)->Result<()> {
    #[cfg(windows)]
    {native::run(volume)}
    #[cfg(not(windows))]
    {let _=volume; anyhow::bail!("bitmap currently Windows only")}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn sizes(){assert_eq!(parse_size("75GiB").unwrap(),75u64<<30);assert!(parse_size("18446744073709551615GiB").is_err());assert!(parse_size("12bad").is_err());}
    #[test] fn alignment(){assert_eq!(minimum_end(1048576,1).unwrap(),3145728);assert!(minimum_end(u64::MAX,1).is_err());}
}
