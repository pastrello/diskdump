//! The selected QEMU installation is trusted; the caller's CWD/environment is not.
use anyhow::{ensure, Context, Result};
use std::{path::Path, process::Command};
pub fn command(exe: &Path) -> Result<Command> {
    ensure!(exe.is_absolute(), "absolute QEMU executable required");
    let parent = exe.parent().context("QEMU parent directory")?;
    let mut cmd = Command::new(exe);
    cmd.current_dir(parent).env_clear();
    #[cfg(windows)]
    {
        let system = crate::system_command::directory()?;
        let root = system.parent().context("Windows directory")?;
        cmd.env("SystemRoot", root).env("WINDIR", root);
        cmd.env("PATH", std::env::join_paths([parent, system.as_path()])?);
    }
    #[cfg(unix)]
    cmd.env("PATH", "/usr/bin:/bin").env("LANG", "C");
    Ok(cmd)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_launch() {
        let exe = std::env::current_exe().unwrap();
        let cmd = command(&exe).unwrap();
        assert_eq!(cmd.get_current_dir(), exe.parent());
        assert!(command(Path::new("qemu-img")).is_err());
        assert!(!cmd
            .get_envs()
            .any(|(k, _)| k == "LD_PRELOAD" || k == "QEMU_MODULE_DIR"));
    }
}
