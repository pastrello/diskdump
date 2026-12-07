use anyhow::{ensure,Result};
use rayon::prelude::*;
use std::time::{Instant,Duration};
pub struct Engine {pool:rayon::ThreadPool,pub level:i32,pub threads:usize}
impl Engine {
    pub fn new(level:i32,threads:usize)->Result<Self>{
        ensure!((1..=19).contains(&level),"compression level must be 1..19");
        ensure!(threads<=16,"threads must be 0 (auto) or 1..16");
        let threads=if threads==0 {std::thread::available_parallelism().map(|n|n.get()).unwrap_or(1).min(8)}else{threads};
        let pool=rayon::ThreadPoolBuilder::new().num_threads(threads).build()?;
        Ok(Self{pool,level,threads})
    }
    pub fn compress(&self,blocks:Vec<Vec<u8>>)->Result<Vec<(Vec<u8>,blake3::Hash,Vec<u8>)>>{
        self.pool.install(||blocks.into_par_iter().map(|data|{
            let digest=blake3::hash(&data);
            let payload=if data.iter().all(|&b|b==0){Vec::new()}else{zstd::bulk::compress(&data,self.level)?};
            Ok((data,digest,payload))
        }).collect())
    }
}
pub fn duration(d:Duration)->String {
    let s=d.as_secs();format!("{:02}:{:02}:{:02}",s/3600,(s/60)%60,s%60)
}
pub struct Progress {label:&'static str,start:Instant,last:Instant,total:u64}
impl Progress {
    pub fn new(label:&'static str,total:u64)->Self{
        eprintln!("\n[{label}] Started; logical bytes: {total}");
        let now=Instant::now();Self{label,start:now,last:now,total}
    }
    pub fn update(&mut self,done:u64,detail:&str){
        if done!=self.total && self.last.elapsed()<Duration::from_secs(1){return;}
        self.last=Instant::now();
        let elapsed=self.start.elapsed();let secs=elapsed.as_secs_f64();
        let rate=if secs>0.0{done as f64/secs}else{0.0};
        let eta=if done>0 && rate>0.0 {duration(Duration::from_secs_f64(((self.total.saturating_sub(done) as f64/rate).min(1e12)).max(0.0)))}else{"--:--:--".into()};
        let pct=if self.total>0{100.0*done as f64/self.total as f64}else{100.0};
        eprint!("\r[{}] {:6.2}% | elapsed {} | ETA {} | {:.1} MiB/s | {}    ",self.label,pct,duration(elapsed),eta,rate/1048576.0,detail);
        if done==self.total {eprintln!();}
    }
    pub fn finish(&self){eprintln!("[{}] Completed in {}",self.label,duration(self.start.elapsed()));}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn parallel_order(){
        let inputs=vec![vec![1;4096],vec![0;4096],vec![3;123]];
        let a=Engine::new(3,1).unwrap().compress(inputs.clone()).unwrap();
        let b=Engine::new(3,4).unwrap().compress(inputs).unwrap();
        assert_eq!(a,b);
    }
    #[test]fn config_limits(){assert!(Engine::new(20,1).is_err());assert!(Engine::new(3,17).is_err());}
}

// Two bounded queues; one ordered compression stage backed by the Rayon pool.
// Scope joins all stages, including on I/O failure. Dropping receivers unblocks senders.
pub fn pipeline<I:Send,O:Send>(
    mut read:impl FnMut()->Result<Option<I>>+Send,
    transform:impl Fn(I)->Result<O>+Send,
    mut write:impl FnMut(O)->Result<()>,
)->Result<()> {
    std::thread::scope(|scope|{
        let (tx,rx)=std::sync::mpsc::sync_channel::<I>(1);
        let (otx,orx)=std::sync::mpsc::sync_channel::<O>(1);
        let reader=scope.spawn(move||->Result<()>{
            while let Some(batch)=read()? {if tx.send(batch).is_err(){break;}}
            Ok(())
        });
        let worker=scope.spawn(move||->Result<()>{
            for batch in rx {let result=transform(batch)?;if otx.send(result).is_err(){break;}}
            Ok(())
        });
        let written=(||->Result<()>{for result in &orx {write(result)?;} Ok(())})();
        drop(orx);
        let processed=worker.join().map_err(|_|anyhow::anyhow!("pipeline worker panicked"))?;
        let loaded=reader.join().map_err(|_|anyhow::anyhow!("pipeline reader panicked"))?;
        written?;processed?;loaded
    })
}
pub type Encoded=(usize,[u8;32],Vec<u8>);
impl Engine {
    pub fn decode(&self,blocks:Vec<Encoded>)->Result<Vec<Vec<u8>>>{
        self.pool.install(||blocks.into_par_iter().map(|(n,digest,payload)|{
            let data=if payload.is_empty(){vec![0;n]}else{zstd::bulk::decompress(&payload,n)?};
            ensure!(data.len()==n && blake3::hash(&data).as_bytes()==&digest,"block integrity failure");
            Ok(data)
        }).collect())
    }
}
pub fn read_record(r:&mut impl std::io::Read,n:usize)->Result<Encoded>{
    let len=crate::u32read(r)? as usize;
    ensure!(len<=4*1024*1024+65536,"invalid payload length");
    let mut digest=[0;32];r.read_exact(&mut digest)?;
    let mut payload=vec![0;len];r.read_exact(&mut payload)?;
    Ok((n,digest,payload))
}
#[cfg(test)]
mod pipeline_tests {
    use super::*;
    #[test]fn ordered_and_error(){
        let mut n=0;let mut out=Vec::new();
        pipeline(||{n+=1;Ok((n<=100).then_some(n))},|n|Ok(n*2),|n|{out.push(n);Ok(())}).unwrap();
        assert_eq!(out,(1..=100).map(|n|n*2).collect::<Vec<_>>());
        let e=pipeline(||Ok(Some(1)),|n|Ok(n),|_|anyhow::bail!("write failure"));
        assert!(e.is_err());
        let e=pipeline(||->Result<Option<i32>>{anyhow::bail!("read failure")},|n|Ok(n),|_|Ok(()));
        assert!(e.is_err());
    }
}
