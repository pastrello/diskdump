use anyhow::{ensure,Result};
use std::{fs::File,io::{self,Write,Seek,SeekFrom,BufWriter}};
pub struct Output {writer:BufWriter<File>,sparse:bool,pos:u64}
impl Output{
    pub fn new(f:File,sparse:bool)->Result<Self>{
        ensure!(f.metadata()?.is_file() && f.metadata()?.len()==0,"restore requires new empty regular file");
        if sparse {enable(&f)?;}
        Ok(Self{writer:BufWriter::new(f),sparse,pos:0})
    }
    pub fn finish(mut self,size:u64)->Result<()>{
        ensure!(self.pos==size,"restored size mismatch");
        self.writer.flush()?;self.writer.get_ref().set_len(size)?;self.writer.get_ref().sync_all()?;Ok(())
    }
}
impl Write for Output{
    fn write(&mut self,data:&[u8])->io::Result<usize>{
        // Skip zero ranges only on a new empty file. All nonzero data remains exact.
        for part in data.chunks(65536){
            if self.sparse && part.iter().all(|&b|b==0){
                self.writer.seek(SeekFrom::Current(part.len() as i64))?;
            }else{self.writer.write_all(part)?;}
            self.pos+=part.len() as u64;
        }
        Ok(data.len())
    }
    fn flush(&mut self)->io::Result<()>{self.writer.flush()}
}
#[cfg(windows)]
fn enable(f:&File)->Result<()>{
    use std::{ffi::c_void,os::windows::io::AsRawHandle};
    #[link(name="kernel32")]
    extern "system" {fn DeviceIoControl(h:*mut c_void,code:u32,input:*const c_void,ilen:u32,output:*mut c_void,olen:u32,returned:*mut u32,overlapped:*mut c_void)->i32;}
    let mut got=0;
    let ok=unsafe{DeviceIoControl(f.as_raw_handle(),0x000900c4,std::ptr::null(),0,std::ptr::null_mut(),0,&mut got,std::ptr::null_mut())};
    if ok==0{return Err(std::io::Error::last_os_error().into());}Ok(())
}
#[cfg(not(windows))]
fn enable(_:&File)->Result<()>{Ok(())}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn trailing_hole(){
        let path=std::env::temp_dir().join(format!("diskdump-sparse-{}-{}.raw",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let f=std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        let mut w=Output::new(f,true).unwrap();w.write_all(&[42;65536]).unwrap();w.write_all(&[0;65536]).unwrap();w.finish(131072).unwrap();
        let bytes=std::fs::read(&path).unwrap();std::fs::remove_file(path).unwrap();assert_eq!(bytes.len(),131072);assert_eq!(&bytes[..65536],&[42;65536]);assert!(bytes[65536..].iter().all(|&b|b==0));
    }
}
