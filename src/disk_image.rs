mod v4;
pub use v4::reindex;
use anyhow::{ensure,Context,Result};
use std::io::{Read,Write,Seek,SeekFrom};
pub const MAGIC:&[u8;8]=b"DDR00003";
const BLOCK:u64=4*1024*1024;
#[cfg(test)]
pub fn write(r:&mut (impl Read+Send),w:&mut impl Write,size:u64,sector:u64,engine:&crate::engine::Engine)->Result<()>{
    let digest=write_records(r,w,size,sector,engine,MAGIC)?.digest;
    w.write_all(digest.as_bytes())?;w.flush()?;Ok(())
}
// Deliberately omit the commit digest until capture consistency and VSS cleanup
// have succeeded. An interrupted/failed capture must fail every whole-disk reader.
#[cfg(any(windows,test))]
pub fn write_pending(r:&mut (impl Read+Send),w:&mut impl Write,size:u64,sector:u64,engine:&crate::engine::Engine)->Result<v4::Pending>{
    write_records(r,w,size,sector,engine,v4::MAGIC)
}
#[cfg(any(windows,test))]
fn write_records(r:&mut (impl Read+Send),w:&mut impl Write,size:u64,sector:u64,engine:&crate::engine::Engine,magic:&[u8;8])->Result<v4::Pending>{
    ensure!(sector==512 && size%sector==0 && size.div_ceil(BLOCK)<=4_000_000,"unsupported disk geometry");
    let mut header=magic.to_vec();header.extend(size.to_le_bytes());header.extend(sector.to_le_bytes());
    w.write_all(&header)?;
    let mut hash=blake3::Hasher::new();hash.update(&header);
    let mut index=Vec::new();let mut offset=24u64;
    let mut remaining=size;let mut done=0;let mut progress=crate::engine::Progress::new("Disk backup",size);
    crate::engine::pipeline(||{
        if remaining==0{return Ok(None);}
        let mut batch=Vec::new();for _ in 0..engine.threads{if remaining==0{break;}let n=remaining.min(BLOCK) as usize;let mut b=vec![0;n];r.read_exact(&mut b)?;remaining-=n as u64;batch.push(b);}
        Ok(Some(batch))
    },|batch|engine.compress(batch),|batch|{
        for (data,digest,payload) in batch{
            index.push((offset,*digest.as_bytes())); offset+=36+payload.len() as u64;
            w.write_all(&(payload.len() as u32).to_le_bytes())?;w.write_all(digest.as_bytes())?;w.write_all(&payload)?;
            hash.update(&data);done+=data.len() as u64;progress.update(done,"whole disk");
        }Ok(())
    })?;
    ensure!(done==size,"incomplete capture");w.flush()?;progress.finish();Ok(v4::Pending{header,index,digest:hash.finalize()})
}
// Full open verifies the entire archive. Browsing v4 checks the index and
// verifies each loaded block through the retained handle.
pub struct DiskImage<R>{r:R,pub indexed:bool,records_end:u64,pub size:u64,pub sector:u64,pub digest:blake3::Hash,index:Vec<(u64,[u8;32])>,pos:u64,cache:Vec<u8>,cached:u64}
impl<R:Read+Seek+Send> DiskImage<R>{
    #[cfg(windows)]
    pub fn get_ref(&self)->&R{&self.r}
    pub fn open(r:R,engine:&crate::engine::Engine)->Result<Self>{Self::open_inner(r,engine,false,None)}
    pub fn open_volume(r:R,engine:&crate::engine::Engine)->Result<Self>{Self::open_inner(r,engine,true,None)}
    fn open_inner(mut r:R,engine:&crate::engine::Engine,volume:bool,mut upgrade:Option<&mut blake3::Hasher>)->Result<Self>{
        let (size,sector,header)=if volume {
            let h=crate::smart::Header::read(&mut r)?;
            let size=h.size;
            let mut header=crate::smart::MAGIC2.to_vec();
            for v in [h.size,h.cluster,h.count,h.map.len() as u64]{header.extend(v.to_le_bytes());}
            header.extend(&h.map);
            (size,512u64,header)
        }else{
            let mut header=[0;24];r.read_exact(&mut header)?;ensure!(&header[..8]==MAGIC || &header[..8]==v4::MAGIC,"whole-disk DDR v3/v4 required (legacy volume backups cannot boot)");
            let size=u64::from_le_bytes(header[8..16].try_into()?);let sector=u64::from_le_bytes(header[16..24].try_into()?);
            (size,sector,header.to_vec())
        };
        ensure!(sector==512 && size>=sector*128 && size%sector==0 && size.div_ceil(BLOCK)<=4_000_000,"invalid disk geometry");
        if let Some(h)=upgrade.as_mut(){h.update(v4::MAGIC);h.update(&header[8..]);}
        let mut hash=blake3::Hasher::new();hash.update(&header);let mut index=Vec::new();let mut next=0;let mut done=0;
        let mut progress=crate::engine::Progress::new("Verify disk archive",size);
        crate::engine::pipeline(||{
            if next==size{return Ok(None);}
            let mut records=Vec::new();let mut offsets=Vec::new();
            for _ in 0..engine.threads{if next==size{break;}let n=(size-next).min(BLOCK) as usize;let off=r.stream_position()?;let rec=crate::engine::read_record(&mut r,n)?;offsets.push((off,rec.1));records.push(rec);next+=n as u64;}
            Ok(Some((records,offsets)))
        },|(records,offsets)|Ok((engine.decode(records)?,offsets)),|(blocks,offsets)|{
            index.extend(offsets);for data in blocks{if let Some(h)=upgrade.as_mut(){h.update(&data);}hash.update(&data);done+=data.len() as u64;progress.update(done,"block integrity");}Ok(())
        })?;
        let records_end=r.stream_position()?;
        if volume{for (off,_) in &index{let actual=crate::u64read(&mut r)?;ensure!(actual==*off,"volume index mismatch");hash.update(&actual.to_le_bytes());}}
        let digest=hash.finalize();let mut stored=[0;32];r.read_exact(&mut stored)?;
        ensure!(done==size && digest.as_bytes()==&stored,"archive digest mismatch");
        let indexed=if header.starts_with(v4::MAGIC){
            v4::check_commit(&mut r)?;
            v4::check_tail(&mut r,&header,&stored,&index)?
        }else{ensure!(r.read(&mut [0;1])?==0,"unexpected trailing bytes");false};
        progress.finish();
        Ok(Self{r,indexed,records_end,size,sector,digest,index,pos:0,cache:Vec::new(),cached:u64::MAX})
    }
    fn load(&mut self,block:u64)->Result<()>{
        if block==self.cached{return Ok(());}
        let (off,digest)=*self.index.get(block as usize).context("block outside archive")?;
        self.r.seek(SeekFrom::Start(off))?;
        let n=(self.size-block*BLOCK).min(BLOCK) as usize;
        let (_,stored,payload)=crate::engine::read_record(&mut self.r,n)?;
        let end=self.index.get(block as usize+1).map_or(self.records_end,|entry|entry.0);ensure!(off+36+payload.len() as u64==end,"record boundary mismatch");
        ensure!(stored==digest,"archive changed after verification");
        let data=if payload.is_empty(){vec![0;n]}else{zstd::bulk::decompress(&payload,n)?};
        ensure!(data.len()==n && blake3::hash(&data).as_bytes()==&digest,"archive block integrity failure");
        self.cache=data;self.cached=block;Ok(())
    }
}
impl<R:Read+Seek+Send> Read for DiskImage<R>{
    fn read(&mut self,b:&mut [u8])->std::io::Result<usize>{
        if self.pos==self.size || b.is_empty(){return Ok(0);}
        let block=self.pos/BLOCK;self.load(block).map_err(std::io::Error::other)?;
        let start=(self.pos%BLOCK) as usize;let n=b.len().min(self.cache.len()-start);
        b[..n].copy_from_slice(&self.cache[start..start+n]);self.pos+=n as u64;Ok(n)
    }
}
impl<R> Seek for DiskImage<R>{
    fn seek(&mut self,p:SeekFrom)->std::io::Result<u64>{
        let n=match p{SeekFrom::Start(v)=>v as i128,SeekFrom::Current(v)=>self.pos as i128+v as i128,SeekFrom::End(v)=>self.size as i128+v as i128};
        if n<0 || n>self.size as i128{return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"disk archive seek out of range"));}
        self.pos=n as u64;Ok(self.pos)
    }
}
pub fn is_disk(r:&mut (impl Read+Seek))->Result<bool>{let mut b=[0;8];r.read_exact(&mut b)?;r.seek(SeekFrom::Start(0))?;Ok(&b==MAGIC || &b==v4::MAGIC)}
#[cfg(test)]
mod tests{
    use super::*;use std::io::Cursor;
    #[test]fn volume_index_verified_once(){
        let engine=crate::engine::Engine::new(3,2).unwrap();
        let h=crate::smart::Header{size:8*1024*1024,cluster:4096,count:2048,map:vec![0xff;256]};
        let mut data=vec![0;h.size as usize];data[4194300..4194310].fill(7);
        let mut archive=Vec::new();crate::smart::write_image(&mut Cursor::new(&data),&mut archive,&h).unwrap();
        let mut img=DiskImage::open_volume(Cursor::new(&archive),&engine).unwrap();img.seek(SeekFrom::Start(4194298)).unwrap();
        let mut b=[0;16];img.read_exact(&mut b).unwrap();assert_eq!(&b,&data[4194298..4194314]);
        let n=archive.len();archive[n-40]^=1;assert!(DiskImage::open_volume(Cursor::new(&archive),&engine).is_err());
    }
    #[test]fn pending_capture_is_not_restorable(){
        let engine=crate::engine::Engine::new(3,2).unwrap();
        let source=vec![42;128*512];let mut archive=Vec::new();
        let digest=write_pending(&mut Cursor::new(&source),&mut archive,source.len() as u64,512,&engine).unwrap();
        // Post-capture consistency or cleanup failure returns without this digest.
        assert!(DiskImage::open(Cursor::new(&archive),&engine).is_err());
        digest.finish(&mut archive).unwrap();
        assert!(DiskImage::open(Cursor::new(&archive),&engine).is_ok());
        archive.push(0);
        assert!(DiskImage::open(Cursor::new(&archive),&engine).is_err());
    }
    #[test]fn truncated_and_oversized_records_are_rejected(){
        let engine=crate::engine::Engine::new(3,1).unwrap();
        let source=vec![42;128*512];let mut archive=Vec::new();
        write(&mut Cursor::new(&source),&mut archive,source.len() as u64,512,&engine).unwrap();
        for end in [0,8,23,24,28,59,archive.len()-1]{
            assert!(DiskImage::open(Cursor::new(&archive[..end]),&engine).is_err());
        }
        archive[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(DiskImage::open(Cursor::new(&archive),&engine).is_err());
    }
    #[test]fn roundtrip_and_corruption(){
        let mut original=vec![0;5*1024*1024];original[4194300..4194310].fill(7);
        let engine=crate::engine::Engine::new(3,2).unwrap();let mut archive=Vec::new();
        write(&mut Cursor::new(&original),&mut archive,original.len() as u64,512,&engine).unwrap();
        let mut image=DiskImage::open(Cursor::new(&archive),&engine).unwrap();
        image.seek(SeekFrom::Start(4194298)).unwrap();let mut b=[0;16];image.read_exact(&mut b).unwrap();assert_eq!(&b,&original[4194298..4194314]);
        image.seek(SeekFrom::Start(0)).unwrap();let mut restored=Vec::new();image.read_to_end(&mut restored).unwrap();assert_eq!(restored,original);
        let n=archive.len();archive[n-1]^=1;assert!(DiskImage::open(Cursor::new(&archive),&engine).is_err());
    }
}
