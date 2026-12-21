#![allow(unsafe_code)]

use std::path::Path;

use anyhow::{ensure, Result};

pub(super) fn check(path: &Path, reserved_growth: u64, budget: u64) -> Result<()> {
    let required = reserved_growth.saturating_add((budget / 100).max(1));
    validate(available(path)?, required)
}

fn validate(available: u64, required: u64) -> Result<()> {
    ensure!(available >= required,
        "local execution state has only {available} bytes of free disk space but needs {required} bytes for outstanding growth and safety headroom; stop and reap writers, free disk space, or disable local execution state");
    Ok(())
}

#[cfg(target_os = "linux")]
fn available(path: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: statvfs writes this valid storage on success; the path is a live
    // NUL-terminated string and the result is checked before reading storage.
    let stat = unsafe {
        if libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        stat.assume_init()
    };
    Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
}

// macOS's statvfs reports 32-bit block counts; statfs reports 64-bit ones.
#[cfg(target_os = "macos")]
fn available(path: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: statfs writes this valid storage on success; the path is a live
    // NUL-terminated string and the result is checked before reading storage.
    let stat = unsafe {
        if libc::statfs(path.as_ptr(), stat.as_mut_ptr()) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        stat.assume_init()
    };
    Ok(stat.f_bavail.saturating_mul(u64::from(stat.f_bsize)))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn available(_path: &Path) -> Result<u64> {
    anyhow::bail!("local execution state capacity monitoring requires Linux or macOS")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_space_is_actionable_and_never_falls_back() {
        assert!(validate(1024, 1024).is_ok());
        let error = validate(1023, 1024).unwrap_err().to_string();
        assert!(error.contains("stop and reap writers"));
        assert!(error.contains("free disk space"));
    }
}
