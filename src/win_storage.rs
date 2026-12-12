//! Bounded parsing of Windows storage replies and handle-based ownership checks.
#![cfg_attr(not(windows), allow(dead_code))]
use anyhow::{ensure, Context, Result};

fn word(b: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(offset..offset + 4)
            .context("short storage reply")?
            .try_into()?,
    ))
}

fn descriptor_serial(b: &[u8]) -> Result<String> {
    let size = word(b, 4)? as usize;
    ensure!(
        size >= 36 && size <= b.len(),
        "invalid device descriptor size"
    );
    let offset = word(b, 24)? as usize;
    ensure!(
        offset >= 36 && offset < size,
        "missing device serial number"
    );
    let raw = &b[offset..size];
    let end = raw
        .iter()
        .position(|&v| v == 0)
        .context("unterminated device serial")?;
    ensure!(
        raw[..end].iter().all(|v| (32..=126).contains(v)),
        "non-ASCII device serial"
    );
    let serial = std::str::from_utf8(&raw[..end])?.trim();
    ensure!(!serial.is_empty(), "empty device serial");
    Ok(serial.to_owned())
}

// x86_64 Windows: DWORD count + 4 padding bytes, then a 24-byte DISK_EXTENT.
// Reject spanning/dynamic volumes rather than silently selecting one extent.
fn single_extent(b: &[u8]) -> Result<u32> {
    ensure!(
        b.len() == 32 && word(b, 0)? == 1,
        "single disk extent required"
    );
    let start = i64::from_le_bytes(b[16..24].try_into()?);
    let len = i64::from_le_bytes(b[24..32].try_into()?);
    ensure!(
        start >= 0 && len > 0 && start.checked_add(len).is_some(),
        "invalid volume extent"
    );
    word(b, 8)
}

fn volume_root(path: &str) -> Result<&str> {
    ensure!(
        path.starts_with(r"\\?\Volume{"),
        "local volume GUID path required"
    );
    let end = path.find('}').context("invalid volume GUID")?;
    let guid = &path[11..end];
    ensure!(
        guid.len() == 36
            && guid.bytes().enumerate().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    c == b'-'
                } else {
                    c.is_ascii_hexdigit()
                }
            }),
        "invalid volume GUID"
    );
    ensure!(
        path.as_bytes().get(end + 1) == Some(&b'\\'),
        "invalid volume root separator"
    );
    Ok(&path[..=end])
}

fn root_pagefile(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes[1..].eq_ignore_ascii_case(br":\pagefile.sys")
}

pub fn verify_dependencies(
    report: &str,
    target: u32,
    mut resolve: impl FnMut(&str, &str) -> Result<u32>,
) -> Result<()> {
    let mut lines: Vec<_> = report.lines().collect();
    ensure!(
        lines.pop() == Some("GUARD_OK"),
        "incomplete target dependency inventory"
    );
    for line in lines {
        let (kind, value) = line
            .split_once('|')
            .context("invalid dependency inventory")?;
        ensure!(
            matches!(kind, "PATH" | "VOLUME") && !value.is_empty(),
            "unknown dependency"
        );
        ensure!(
            resolve(kind, value)? != target,
            "destination hosts protected dependency: {value}"
        );
    }
    Ok(())
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{
        ffi::c_void,
        fs::{File, OpenOptions},
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        path::{Path, PathBuf},
    };

    #[link(name = "kernel32")]
    extern "system" {
        fn DeviceIoControl(
            h: *mut c_void,
            code: u32,
            input: *const c_void,
            ilen: u32,
            output: *mut c_void,
            olen: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn GetFinalPathNameByHandleW(h: *mut c_void, path: *mut u16, len: u32, flags: u32) -> u32;
    }

    fn ioctl(file: &File, code: u32, input: &[u8], output: &mut [u8]) -> Result<usize> {
        let mut got = 0;
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                code,
                if input.is_empty() {
                    std::ptr::null()
                } else {
                    input.as_ptr().cast()
                },
                input.len() as u32,
                output.as_mut_ptr().cast(),
                output.len() as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error()).context("storage handle query failed");
        }
        ensure!(got as usize <= output.len(), "oversized storage reply");
        Ok(got as usize)
    }

    pub fn serial(file: &File) -> Result<String> {
        // STORAGE_PROPERTY_QUERY: StorageDeviceProperty=0, PropertyStandardQuery=0.
        let query = [0; 12];
        let mut header = [0; 8];
        ensure!(
            ioctl(file, 0x002d1400, &query, &mut header)? == 8,
            "short descriptor header"
        );
        let size = word(&header, 4)? as usize;
        ensure!((36..=65536).contains(&size), "unbounded device descriptor");
        let mut reply = vec![0; size];
        let got = ioctl(file, 0x002d1400, &query, &mut reply)?;
        descriptor_serial(&reply[..got])
    }

    fn final_path(file: &File) -> Result<String> {
        let mut buf = vec![0u16; 32768];
        let len = unsafe {
            GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 1)
        };
        if len == 0 {
            return Err(std::io::Error::last_os_error()).context("resolve retained file handle");
        }
        ensure!((len as usize) < buf.len(), "file handle path too long");
        Ok(String::from_utf16(&buf[..len as usize])?)
    }

    pub fn volume_disk(path: &str) -> Result<u32> {
        let root = volume_root(path)?;
        let volume = OpenOptions::new()
            .access_mode(0)
            .share_mode(7)
            .open(root)
            .context("open owning volume for metadata query")?;
        let mut reply = [0; 32];
        let got = ioctl(&volume, 0x00560000, &[], &mut reply)?;
        single_extent(&reply[..got])
    }

    pub fn file_disk(file: &File) -> Result<u32> {
        volume_disk(&final_path(file)?)
    }

    pub fn path_disk(path: &Path) -> Result<u32> {
        let file = OpenOptions::new()
            .access_mode(0)
            .share_mode(7)
            .custom_flags(0x02000000)
            .open(path)
            .with_context(|| format!("open path for ownership query: {}", path.display()))?;
        file_disk(&file)
    }

    pub struct ArchiveDirectory {
        pub path: PathBuf,
        pub disk: u32,
        _pins: Vec<File>,
    }

    pub fn archive_directory(path: &Path) -> Result<ArchiveDirectory> {
        use std::os::windows::fs::MetadataExt;
        let canonical = plain_path(path)?;
        let mut pins = Vec::new();
        // Deny directory deletion/rename until capture and verification finish.
        // OPEN_REPARSE_POINT makes a raced replacement visible to metadata checks.
        for ancestor in canonical.ancestors() {
            let pin = OpenOptions::new()
                .access_mode(0)
                .share_mode(3)
                .custom_flags(0x02200000)
                .open(ancestor)?;
            let metadata = pin.metadata()?;
            ensure!(
                metadata.is_dir() && metadata.file_attributes() & 0x400 == 0,
                "archive directory changed or is a reparse point"
            );
            pins.push(pin);
        }
        let parent = pins.first().context("missing archive directory handle")?;
        let disk = file_disk(parent)?;
        let path = PathBuf::from(final_path(parent)?);
        Ok(ArchiveDirectory {
            path,
            disk,
            _pins: pins,
        })
    }

    // Configured crash dump paths need not exist yet. Resolve the nearest existing
    // parent through its handle; access errors are never treated as missing paths.
    fn listed_pagefile(root: &Path) -> Result<()> {
        use std::os::windows::fs::MetadataExt;
        let mut found = false;
        for entry in std::fs::read_dir(root).context("enumerate paging volume root")? {
            let entry = entry?;
            if entry.file_name().eq_ignore_ascii_case("pagefile.sys") {
                // Windows DirEntry metadata comes from the directory enumeration.
                let meta = entry.metadata()?;
                ensure!(
                    !found && meta.is_file() && meta.file_attributes() & 0x400 == 0,
                    "ambiguous paging file entry"
                );
                found = true;
            }
        }
        ensure!(found, "locked paging file missing from root listing");
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn locked_paging_entry_requires_regular_file() {
        let root = std::env::temp_dir().join(format!("dd-paging-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("PAGEFILE.SYS");
        assert!(listed_pagefile(&root).is_err());
        let locked = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        listed_pagefile(&root).unwrap();
        drop(locked);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(listed_pagefile(&root).is_err());
        std::fs::remove_dir(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    pub fn dependency_disk(path: &Path) -> Result<u32> {
        ensure!(path.is_absolute(), "dependency path must be absolute");
        // An active paging file may deny even a zero-access open. For an
        // ordinary root entry there is no intervening folder mount. Inspect
        // the entry without following links, then query the root's real extent.
        if path.to_str().is_some_and(super::root_pagefile) {
            use std::os::windows::ffi::OsStrExt;
            #[link(name = "kernel32")]
            extern "system" {
                fn GetFileAttributesW(name: *const u16) -> u32;
            }
            let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let attrs = unsafe { GetFileAttributesW(name.as_ptr()) };
            if attrs == u32::MAX {
                let error = std::io::Error::last_os_error();
                // A configured next-boot file may not yet exist.
                if error.raw_os_error() == Some(32) {
                    listed_pagefile(path.parent().context("missing pagefile root")?)?;
                } else if error.raw_os_error() != Some(2) {
                    return Err(error).with_context(|| format!("inspect {}", path.display()));
                }
            } else {
                ensure!(attrs & (0x400 | 0x10) == 0, "ambiguous paging file entry");
            }
            return path_disk(path.parent().context("missing pagefile root")?);
        }
        let mut current = path;
        loop {
            match std::fs::metadata(current) {
                Ok(_) => return path_disk(current),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    current = current
                        .parent()
                        .context("dependency has no existing parent")?;
                }
                Err(e) => return Err(e).context("cannot resolve dependency"),
            }
        }
    }

    pub fn plain_path(path: &Path) -> Result<PathBuf> {
        use std::os::windows::fs::MetadataExt;
        // Inspect original components BEFORE canonicalization can erase aliases.
        let absolute = if path.is_absolute() {
            path.to_owned()
        } else {
            std::env::current_dir()?.join(path)
        };
        let text = absolute.to_str().context("non-Unicode archive path")?;
        let b = text.as_bytes();
        ensure!(
            b.len() >= 3
                && b[0].is_ascii_alphabetic()
                && &b[1..3] == b":\\"
                && !text[2..].contains(':'),
            "ordinary local drive path required"
        );
        ensure!(
            !text[3..].split(['\\', '/']).any(|p| p == ".."),
            "parent traversal unsupported"
        );
        for ancestor in absolute.ancestors() {
            ensure!(
                std::fs::symlink_metadata(ancestor)?.file_attributes() & 0x400 == 0,
                "reparse path unsupported"
            );
        }
        let canonical = absolute.canonicalize()?;
        for ancestor in canonical.ancestors() {
            ensure!(
                std::fs::symlink_metadata(ancestor)?.file_attributes() & 0x400 == 0,
                "resolved reparse path unsupported"
            );
        }
        // Ownership is always obtained separately from the actual retained handle,
        // including SUBST drive aliases; a drive letter is never ownership proof.
        Ok(canonical)
    }
}

#[cfg(windows)]
pub use native::*;

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn powershell_dependency_policy_with_mocked_providers() {
        let script =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/target_guard.ps1");
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(script)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    #[cfg(windows)]
    #[test]
    fn rejects_junction_before_canonicalization() {
        let root = std::env::temp_dir().join(format!("diskdump-path-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let real = root.join("real");
        let alias = root.join("alias");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("archive.ddr"), b"fixture").unwrap();
        let quote = |p: &std::path::Path| p.to_str().unwrap().replace('\'', "''");
        let script = format!("$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path '{}' -Target '{}' | Out-Null", quote(&alias), quote(&real));
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let accepted_real = plain_path(&real.join("archive.ddr")).is_ok();
        let rejected_alias = plain_path(&alias.join("archive.ddr")).is_err();
        // Remove the junction itself, never recursively traverse it.
        std::fs::remove_dir(&alias).unwrap();
        std::fs::remove_file(real.join("archive.ddr")).unwrap();
        std::fs::remove_dir(real).unwrap();
        std::fs::remove_dir(root).unwrap();
        assert!(accepted_real && rejected_alias);
    }
    #[test]
    fn only_direct_root_paging_files_use_volume_query() {
        assert!(root_pagefile(r"C:\pagefile.sys"));
        assert!(root_pagefile(r"f:\PAGEFILE.SYS"));
        for path in [
            r"F:\mount\pagefile.sys",
            r"C:\pagefile.sys:ads",
            r"\\host\pagefile.sys",
            r"C:\dump.sys",
            "",
        ] {
            assert!(!root_pagefile(path));
        }
        assert!(verify_dependencies("PATH|F:\\pagefile.sys\nGUARD_OK", 2, |_, _| Ok(2)).is_err());
    }
    #[test]
    fn dependency_conflicts_and_unknowns_fail_closed() {
        assert!(verify_dependencies("PATH|C:\\pagefile.sys\nGUARD_OK", 3, |_, _| Ok(0)).is_ok());
        for kind in ["PATH", "VOLUME"] {
            assert!(
                verify_dependencies(&format!("{kind}|dependency\nGUARD_OK"), 3, |_, _| Ok(3))
                    .is_err()
            );
            assert!(verify_dependencies(
                &format!("{kind}|dependency\nGUARD_OK"),
                3,
                |_, _| anyhow::bail!("query failed")
            )
            .is_err());
        }
        for report in ["", "PATH|x", "UNKNOWN|x\nGUARD_OK", "GUARD_OK\nGUARD_OK"] {
            assert!(verify_dependencies(report, 3, |_, _| Ok(0)).is_err());
        }
    }
    #[test]
    fn rejects_missing_or_malformed_serial() {
        let mut b = vec![0; 64];
        b[4..8].copy_from_slice(&64u32.to_le_bytes());
        assert!(descriptor_serial(&b).is_err());
        b[24..28].copy_from_slice(&36u32.to_le_bytes());
        b[36..40].copy_from_slice(b"abc\0");
        assert_eq!(descriptor_serial(&b).unwrap(), "abc");
        b[36..].fill(b'a');
        assert!(descriptor_serial(&b).is_err());
        b[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(descriptor_serial(&b).is_err());
        for len in 0..36 {
            assert!(descriptor_serial(&b[..len]).is_err());
        }
    }
    #[test]
    fn rejects_ambiguous_or_invalid_extents() {
        let mut b = [0; 32];
        b[..4].copy_from_slice(&1u32.to_le_bytes());
        b[8..12].copy_from_slice(&3u32.to_le_bytes());
        b[24..32].copy_from_slice(&1024i64.to_le_bytes());
        assert_eq!(single_extent(&b).unwrap(), 3);
        b[..4].copy_from_slice(&2u32.to_le_bytes());
        assert!(single_extent(&b).is_err());
        b[..4].copy_from_slice(&1u32.to_le_bytes());
        b[16..24].copy_from_slice(&i64::MAX.to_le_bytes());
        assert!(single_extent(&b).is_err());
        assert!(single_extent(&b[..31]).is_err());
    }
    #[test]
    fn volume_guid_paths_only() {
        let root = r"\\?\Volume{12345678-1234-1234-1234-123456789abc}";
        assert_eq!(volume_root(&format!("{root}\\file.ddr")).unwrap(), root);
        for p in [
            r"C:\file.ddr",
            r"\\server\share\file",
            r"\\?\Volume{}\file",
            r"\\?\Volume{a}\file",
        ] {
            assert!(volume_root(p).is_err());
        }
    }
}
