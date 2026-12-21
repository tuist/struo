#![allow(unsafe_code)]

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};

const MAX_RECORD: u64 = 16 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Record {
    pub workspace: String,
    pub boot: String,
    pub compatibility: String,
    pub ready: bool,
    pub used: u64,
    pub touched: u64,
}

pub(super) fn directory(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => File::open(path.parent().unwrap())?.sync_all()?,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            ensure!(
                fs::symlink_metadata(path)?.is_dir(),
                "managed path {} must be a real directory, not a symlink",
                path.display()
            );
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

pub(super) fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    ensure!(
        fs::symlink_metadata(path)?.is_file(),
        "record must be a regular file"
    );
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_RECORD + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_RECORD,
        "local state record exceeds {MAX_RECORD} bytes"
    );
    Ok(serde_json::from_slice(&bytes)?)
}

pub(super) fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(
        bytes.len() as u64 <= MAX_RECORD,
        "local state record exceeds {MAX_RECORD} bytes"
    );
    let parent = path.parent().unwrap();
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

pub(super) fn boot() -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        let mut value = String::new();
        File::open("/proc/sys/kernel/random/boot_id")?
            .take(128)
            .read_to_string(&mut value)?;
        let value = value.trim();
        ensure!(
            uuid::Uuid::parse_str(value).is_ok(),
            "cannot establish host boot continuity"
        );
        Ok(value.to_owned())
    }
    #[cfg(target_os = "macos")]
    {
        let mut buffer = [0_u8; 64];
        let mut len = buffer.len();
        // SAFETY: the name is a NUL-terminated literal, and sysctlbyname writes
        // at most `len` bytes into the live buffer and updates `len`.
        let rc = unsafe {
            libc::sysctlbyname(
                c"kern.bootsessionuuid".as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            bail!(
                "cannot establish host boot continuity: {}",
                std::io::Error::last_os_error()
            );
        }
        ensure!(len <= buffer.len(), "cannot establish host boot continuity");
        let value = std::str::from_utf8(&buffer[..len])?.trim_end_matches('\0');
        ensure!(
            uuid::Uuid::parse_str(value).is_ok(),
            "cannot establish host boot continuity"
        );
        Ok(value.to_owned())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    bail!("cannot establish host boot continuity; local execution state requires Linux or macOS")
}

pub(super) fn usage(path: &Path, depth: usize) -> Result<u64> {
    ensure!(
        depth < 128,
        "local execution state exceeds maximum directory depth"
    );
    let meta = fs::symlink_metadata(path)?;
    #[cfg(unix)]
    let own_size = {
        use std::os::unix::fs::MetadataExt;
        meta.len().max(meta.blocks().saturating_mul(512))
    };
    #[cfg(not(unix))]
    let own_size = meta.len();
    if !meta.is_dir() {
        return Ok(own_size);
    }
    let mut total = own_size;
    for entry in fs::read_dir(path)? {
        total = total
            .checked_add(usage(&entry?.path(), depth + 1)?)
            .ok_or_else(|| anyhow::anyhow!("state size overflow"))?;
    }
    Ok(total)
}

pub(super) fn remove_data(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path)?,
        Ok(_) => bail!(
            "managed state {} must be a directory, not a symlink or file",
            path.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
