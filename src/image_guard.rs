//! Retain the compared file until no-replace publication completes.
use anyhow::{ensure, Context, Result};
use std::{
    fs::{File, OpenOptions},
    path::Path,
};

pub fn open(path: &Path, writable: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(writable);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x00200000); // OPEN_REPARSE_POINT
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).context("pin image for validation")?;
    ensure!(file.metadata()?.is_file(), "regular image required");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            file.metadata()?.file_attributes() & 0x400 == 0,
            "reparse image prohibited"
        );
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        ensure!(
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } == 0,
            "image is locked by a writer"
        );
    }
    Ok(file)
}

pub fn publish(file: &File, source: &Path, destination: &Path) -> Result<()> {
    file.sync_all()?;
    #[cfg(windows)]
    std::fs::hard_link(source, destination)?;
    #[cfg(target_os = "linux")]
    {
        use std::{
            ffi::CString,
            os::{fd::AsRawFd, unix::ffi::OsStrExt},
        };
        let _ = source;
        // Link the retained inode, even if a same-UID process replaced its name.
        let from = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        let to = CString::new(destination.as_os_str().as_bytes())?;
        if unsafe {
            libc::linkat(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::AT_SYMLINK_FOLLOW,
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error())
                .context("publish retained image without replacement");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retained_publication_and_collision() {
        let dir = std::env::temp_dir().join(format!("diskdump-pin-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let src = dir.join("image");
        let dst = dir.join("result");
        std::fs::write(&src, b"verified").unwrap();
        let file = open(&src, true).unwrap();
        #[cfg(windows)]
        {
            assert!(OpenOptions::new().write(true).open(&src).is_err());
            assert!(std::fs::remove_file(&src).is_err());
        }
        publish(&file, &src, &dst).unwrap();
        assert!(publish(&file, &src, &dst).is_err());
        assert_eq!(std::fs::read(&dst).unwrap(), b"verified");
        drop(file);
        std::fs::remove_file(src).unwrap();
        std::fs::remove_file(dst).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
