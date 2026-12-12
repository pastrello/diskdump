//! Windows helpers must not resolve executables or modules from the caller's directory.
#![cfg(windows)]
use anyhow::{ensure, Context, Result};
use std::{path::PathBuf, process::Command};

pub fn directory() -> Result<PathBuf> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }
    let mut buffer = vec![0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    ensure!(
        n > 0 && n < buffer.len(),
        "cannot resolve Windows system directory"
    );
    use std::os::windows::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&buffer[..n])))
}

pub fn command(name: &str) -> Result<Command> {
    let system = directory()?;
    let relative = match name {
        "powershell.exe" => r"WindowsPowerShell\v1.0\powershell.exe",
        "vssadmin.exe" => "vssadmin.exe",
        _ => anyhow::bail!("unsupported system helper"),
    };
    let mut cmd = Command::new(system.join(relative));
    cmd.current_dir(&system);
    cmd.env(
        "PATH",
        std::env::join_paths([&system]).context("system PATH")?,
    );
    cmd.env(
        "PSModulePath",
        system.join(r"WindowsPowerShell\v1.0\Modules"),
    );
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn helpers_use_system_paths() {
        let system = directory().unwrap();
        let cmd = command("powershell.exe").unwrap();
        assert_eq!(
            PathBuf::from(cmd.get_program()),
            system.join(r"WindowsPowerShell\v1.0\powershell.exe")
        );
        assert_eq!(cmd.get_current_dir(), Some(system.as_path()));
        assert!(command("..\\powershell.exe").is_err());
        let out = command("powershell.exe")
            .unwrap()
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-Command Get-Disk,Get-CimInstance -ErrorAction Stop | Out-Null",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
