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
