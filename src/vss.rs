use anyhow::Result;
use clap::Subcommand;
#[derive(Subcommand)]
pub enum Action {
    /// Report VSS service, writers, providers and shadow storage
    Check,
    /// Create and remove a temporary snapshot to test access (lab only)
    #[command(after_help="Example: diskdump vss test C: --confirm-snapshot\nRequires elevation; snapshot may consume shadow storage. No application consistency guarantee.")]
    Test { #[arg(help="NTFS drive letter")] volume:String, #[arg(long,help="Authorize temporary snapshot creation")] confirm_snapshot:bool },
}
pub fn run(action:Action)->Result<()> {
    #[cfg(windows)]
    { win::run(action) }
    #[cfg(not(windows))]
    {let _=action; anyhow::bail!("VSS is Windows only")}
}
#[cfg(windows)]
mod win {
    use super::*;
    use anyhow::{ensure,Context};
    use std::process::Command;
    fn guid(s:&str)->bool {
        let b=s.as_bytes();
        b.len()==38 && b[0]==b'{' && b[37]==b'}' &&
        (1..37).all(|i| if matches!(i,9|14|19|24) {b[i]==b'-'} else {b[i].is_ascii_hexdigit()})
    }
    fn shadow_path(s:&str)->bool {
        let prefix=r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy";
        s.strip_prefix(prefix).is_some_and(|n|!n.is_empty() && n.bytes().all(|b|b.is_ascii_digit()))
    }
    fn check()->Result<()> {
        println!("{}",crate::ps("$ErrorActionPreference='Stop'; Get-Service VSS,swprv | Format-Table Name,Status,StartType")?);
        for arg in ["writers","providers"] {
            println!("--- VSS {arg} ---");
            let status=Command::new("vssadmin.exe").args(["list",arg]).status()?;
            ensure!(status.success(),"vssadmin list {arg} failed: {status}");
        }
        println!("--- VSS shadowstorage ---");
        println!("{}",crate::ps(include_str!("windows_shadowstorage.ps1"))?);
        println!("Review writer status manually; this check does not certify application consistency.");
        Ok(())
    }
    struct Shadow {id:String, cleaned:bool}
    impl Shadow {
        fn remove(&mut self)->Result<()> {
            ensure!(guid(&self.id),"invalid snapshot ID");
            let script=format!("$ErrorActionPreference='Stop'; $s=@(Get-CimInstance Win32_ShadowCopy -Filter \"ID='{}'\"); if($s.Count -gt 1) {{ throw 'Ambiguous snapshot ID' }}; if($s.Count -eq 1) {{ $s[0] | Remove-CimInstance -ErrorAction Stop }}; if(@(Get-CimInstance Win32_ShadowCopy -Filter \"ID='{}'\").Count -ne 0) {{ throw 'Snapshot still present' }}",self.id,self.id);
            crate::ps(&script)?;
            self.cleaned=true;
            println!("Snapshot cleanup verified: {}",self.id);
            Ok(())
        }
    }
    impl Drop for Shadow {
        fn drop(&mut self) {
            if !self.cleaned {
                if let Err(e)=self.remove() {eprintln!("WARNING: cleanup failed for {}: {e:#}; review with vssadmin list shadows",self.id);}
            }
        }
    }
    fn test(volume:&str,confirm:bool)->Result<()> {
        with_shadow(volume,confirm,|path,id| {let _=id; crate::analysis::snapshot_bitmap(path).context("snapshot raw read / bitmap probe")})
    }
    pub(super) fn with_shadow(volume:&str,confirm:bool,operation:impl FnOnce(&str,&str)->Result<()>)->Result<()> {
        ensure!(confirm,"test creates a temporary VSS snapshot; repeat with --confirm-snapshot");
        let b=volume.as_bytes();
        ensure!(b.len()==2 && b[0].is_ascii_alphabetic() && b[1]==b':',"use a drive letter such as C:");
        let letter=b[0].to_ascii_uppercase() as char;
        let fs=crate::ps(&format!("$ErrorActionPreference='Stop'; (Get-Volume -DriveLetter '{}').FileSystem",letter))?;
        ensure!(fs=="NTFS","VSS test requires NTFS");
        println!("--- Live bitmap (advisory) ---");
        crate::analysis::bitmap(volume)?;
        // ClientAccessible is a diagnostic context without writer coordination.
        // No application-consistency claim. Creation may consume shadow storage.
        println!("Creating ClientAccessible snapshot (no writer coordination)...");
        let script=format!("$ErrorActionPreference='Stop'; $r=Invoke-CimMethod -ClassName Win32_ShadowCopy -MethodName Create -Arguments @{{Volume='{}:\\';Context='ClientAccessible'}}; if($r.ReturnValue -ne 0) {{ throw ('VSS Create return code '+$r.ReturnValue) }}; [Console]::WriteLine($r.ShadowID)",letter);
        let id=crate::ps(&script)?;
        ensure!(guid(&id),"invalid snapshot ID returned; inspect vssadmin list shadows before retrying");
        let mut shadow=Shadow{id,cleaned:false};
        println!("Created snapshot ID: {}",shadow.id);
        let probe=(||->Result<()> {
            let path=crate::ps(&format!("$ErrorActionPreference='Stop'; $s=@(Get-CimInstance Win32_ShadowCopy -Filter \"ID='{}'\"); if($s.Count -ne 1) {{ throw 'Snapshot not uniquely found' }}; [Console]::WriteLine($s[0].DeviceObject)",shadow.id))?;
            ensure!(shadow_path(&path),"unexpected snapshot device path");
            println!("--- Snapshot bitmap ---");
            println!("Snapshot device: {path}");
            operation(&path,&shadow.id)?;
            Ok(())
        })();
        eprintln!("[VSS cleanup] Removing owned snapshot {}...",shadow.id);
        let cleanup_start=std::time::Instant::now();
        let cleanup=shadow.remove();
        eprintln!("[VSS cleanup] Elapsed {}",crate::engine::duration(cleanup_start.elapsed()));
        match (probe,cleanup) {
            (Ok(()),Ok(()))=>{println!("VSS operation and cleanup PASS");Ok(())},
            (Err(e),Ok(()))=>Err(e),
            (Ok(()),Err(e))=>Err(e.context("snapshot cleanup failed")),
            (Err(e),Err(c))=>Err(e.context(format!("snapshot cleanup also failed: {c:#}"))),
        }
    }
    pub(super) fn run(action:Action)->Result<()> {
        match action {Action::Check=>check(),Action::Test{volume,confirm_snapshot}=>test(&volume,confirm_snapshot)}
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test] fn validate_identifiers(){
            assert!(guid("{12345678-1234-1234-1234-123456789abc}"));
            assert!(!guid("{12345678-1234-1234-1234-123456789ab'}"));
            assert!(shadow_path(r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy12"));
            assert!(!shadow_path(r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy12\foo"));
        }
    }
}

#[cfg(windows)]
pub(crate) fn with_shadow(volume:&str,operation:impl FnOnce(&str,&str)->Result<()>)->Result<()> {win::with_shadow(volume,true,operation)}
