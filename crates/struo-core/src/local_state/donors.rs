#![allow(unsafe_code)]

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use struo_cas::Digest;

use super::lease::try_lock;
use super::manager::{root_identity, Identity, LocalExecutionState};
use super::records::{self, Record};

const MAX_DONORS: usize = 8;
const MAX_INDEX_BYTES: u64 = 64 * 1024;
const MAX_SEED_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_SEED_ENTRIES: usize = 65_536;
const MAX_DEPTH: usize = 128;

#[derive(Serialize, Deserialize, Clone)]
struct DonorEntry {
    workspace: PathBuf,
    workspace_key: String,
    boot: String,
    used: u64,
    touched: u64,
}

pub(super) fn default_dir() -> PathBuf {
    crate::Xdg::from_env()
        .cache_home
        .join("struo/local-execution-state/donors")
}

fn slot_path(dir: &Path, family: &str, compatibility: &str) -> Result<PathBuf> {
    let slot = Digest::of_bytes(&serde_json::to_vec(&(
        "struo.local-state-donor.v1",
        family,
        compatibility,
    ))?);
    Ok(dir.join(format!("{}.json", slot.to_hex())))
}

fn read_index(path: &Path) -> Vec<DonorEntry> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if !meta.is_file() {
        return Vec::new();
    }
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_INDEX_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_INDEX_BYTES
    {
        return Vec::new();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub(super) fn record(state: &LocalExecutionState, family: &str, record: &Record) {
    if !record.ready || record.used == 0 {
        return;
    }
    if let Err(error) = record_inner(state, family, record) {
        tracing::debug!(family, %error, "could not update local state donor index");
    }
}

fn record_inner(state: &LocalExecutionState, family: &str, record: &Record) -> Result<()> {
    let dir = state.donor_dir();
    fs::create_dir_all(dir)?;
    let path = slot_path(dir, family, &record.compatibility)?;
    let mut entries = read_index(&path);
    entries.retain(|entry| {
        entry.boot == record.boot
            && entry.workspace != state.workspace_path()
            && entry.workspace.exists()
    });
    entries.push(DonorEntry {
        workspace: state.workspace_path().to_path_buf(),
        workspace_key: record.workspace.clone(),
        boot: record.boot.clone(),
        used: record.used,
        touched: record.touched,
    });
    entries.sort_by(|left, right| {
        right
            .touched
            .cmp(&left.touched)
            .then_with(|| left.workspace.cmp(&right.workspace))
    });
    entries.truncate(MAX_DONORS);
    let bytes = serde_json::to_vec(&entries)?;
    ensure!(
        bytes.len() as u64 <= MAX_INDEX_BYTES,
        "donor index exceeds bound"
    );
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&bytes)?;
    temp.persist(&path)?;
    Ok(())
}

/// Seed an empty portable state directory from a compatible committed donor
/// checkout on this host. Never fails the build: busy, stale, over-budget or
/// damaged donors are skipped and leave the directory empty.
pub(super) fn seed(
    state: &LocalExecutionState,
    family: &str,
    compatibility: &str,
    growth: u64,
) -> Option<u64> {
    let path = slot_path(state.donor_dir(), family, compatibility).ok()?;
    let entries = read_index(&path);
    for donor in entries {
        if donor.workspace == state.workspace_path() || donor.boot != state.boot_id() {
            continue;
        }
        if donor.used == 0
            || donor.used > MAX_SEED_BYTES
            || donor.used.saturating_add(growth) > state.max_size()
        {
            continue;
        }
        let started = std::time::Instant::now();
        match try_seed_from(state, family, compatibility, growth, &donor) {
            Ok(Some(bytes)) => {
                tracing::debug!(
                    family,
                    donor = %donor.workspace.display(),
                    seeded_bytes = bytes,
                    elapsed_ms = started.elapsed().as_millis(),
                    "seeded local execution state from donor checkout"
                );
                return Some(bytes);
            }
            Ok(None) => {}
            Err(error) => {
                tracing::debug!(
                    family,
                    donor = %donor.workspace.display(),
                    %error,
                    "skipping local state donor"
                );
            }
        }
    }
    None
}

fn try_seed_from(
    state: &LocalExecutionState,
    family: &str,
    compatibility: &str,
    growth: u64,
    donor: &DonorEntry,
) -> Result<Option<u64>> {
    let donor_workspace = fs::canonicalize(&donor.workspace)?;
    if donor_workspace != donor.workspace {
        return Ok(None);
    }
    let Some(_gate_lock) =
        open_shared_lock(&donor_workspace.join(".struo/locks/workspace-build.lock"))
    else {
        return Ok(None);
    };
    let Some(_family_lock) = open_shared_lock(
        &donor_workspace
            .join(".struo/locks/local-execution-state")
            .join(format!("{family}.lock")),
    ) else {
        return Ok(None);
    };
    let donor_root = donor_workspace.join(".struo/local-execution-state");
    let identity: Identity = records::read(&donor_root.join("workspace.json"))?;
    if identity.root != root_identity(&donor_workspace)? {
        return Ok(None);
    }
    let key = Digest::of_bytes(&serde_json::to_vec(&identity)?).to_hex();
    if key != donor.workspace_key {
        return Ok(None);
    }
    let record: Record = records::read(&donor_root.join("records").join(format!("{family}.json")))?;
    if !record.ready
        || record.boot != state.boot_id()
        || record.workspace != key
        || record.compatibility != compatibility
        || record.used == 0
        || record.used > MAX_SEED_BYTES
        || record.used.saturating_add(growth) > state.max_size()
    {
        return Ok(None);
    }
    let donor_data = donor_root.join("data").join(family);
    if !fs::symlink_metadata(&donor_data)?.is_dir() {
        return Ok(None);
    }
    if !state.reserve_seed(family, record.used) {
        return Ok(None);
    }
    let destination = state.data_path(family);
    let max_bytes = record
        .used
        .saturating_add(1024 * 1024)
        .min(MAX_SEED_BYTES)
        .min(state.max_size().saturating_sub(growth));
    let mut limits = CloneLimits {
        max_bytes,
        bytes: 0,
        entries: 0,
        reflink_supported: true,
    };
    match clone_dir(&donor_data, &destination, 0, &mut limits) {
        Ok(()) => {
            state.set_seed_usage(family, limits.bytes);
            Ok(Some(limits.bytes))
        }
        Err(error) => {
            let _ = records::remove_data(&destination);
            let _ = records::directory(&destination);
            state.set_seed_usage(family, 0);
            Err(error)
        }
    }
}

fn open_shared_lock(path: &Path) -> Option<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        try_lock(&file, false).ok()?;
        Some(file)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, try_lock);
        None
    }
}

struct CloneLimits {
    max_bytes: u64,
    bytes: u64,
    entries: usize,
    reflink_supported: bool,
}

fn clone_dir(src: &Path, dst: &Path, depth: usize, limits: &mut CloneLimits) -> Result<()> {
    ensure!(
        depth < MAX_DEPTH,
        "donor state exceeds maximum directory depth"
    );
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        limits.entries += 1;
        ensure!(
            limits.entries <= MAX_SEED_ENTRIES,
            "donor state exceeds entry bound"
        );
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let meta = fs::symlink_metadata(&src_path)?;
        if meta.is_dir() {
            fs::create_dir(&dst_path)?;
            clone_dir(&src_path, &dst_path, depth + 1, limits)?;
        } else if meta.is_file() {
            clone_file(&src_path, &dst_path, limits)?;
        } else {
            bail!(
                "donor state contains non-regular entry {}",
                src_path.display()
            );
        }
    }
    Ok(())
}

fn clone_file(src: &Path, dst: &Path, limits: &mut CloneLimits) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

        let mut src_file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(src)?;
        let meta = src_file.metadata()?;
        ensure!(meta.is_file(), "donor entry must be a regular file");
        let size = meta.len().max(meta.blocks().saturating_mul(512));
        limits.bytes = limits
            .bytes
            .checked_add(size)
            .ok_or_else(|| anyhow::anyhow!("donor state size overflow"))?;
        ensure!(
            limits.bytes <= limits.max_bytes,
            "donor state exceeded byte budget"
        );
        #[cfg(target_os = "macos")]
        if limits.reflink_supported {
            use std::os::unix::ffi::OsStrExt;
            let target = std::ffi::CString::new(dst.as_os_str().as_bytes())?;
            // SAFETY: the source descriptor is an open regular file and the
            // target a live NUL-terminated path. fclonefileat creates the
            // target, failing if it exists, and shares extents copy-on-write.
            let rc = unsafe {
                libc::fclonefileat(src_file.as_raw_fd(), libc::AT_FDCWD, target.as_ptr(), 0)
            };
            if rc == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if matches!(
                error.raw_os_error(),
                Some(libc::ENOTSUP | libc::EOPNOTSUPP | libc::EXDEV | libc::EINVAL | libc::ENOSYS)
            ) {
                limits.reflink_supported = false;
            } else {
                return Err(error.into());
            }
        }
        let mode = meta.mode() & 0o777;
        let mut dst_file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if mode == 0 { 0o600 } else { mode })
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(dst)?;
        if meta.len() == 0 {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if limits.reflink_supported {
            // SAFETY: both descriptors are open regular files; FICLONE clones
            // extents atomically without sharing mutable inodes.
            let rc = unsafe {
                libc::ioctl(
                    dst_file.as_raw_fd(),
                    libc::FICLONE as libc::Ioctl,
                    src_file.as_raw_fd(),
                )
            };
            if rc == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if matches!(
                error.raw_os_error(),
                Some(libc::EOPNOTSUPP | libc::EXDEV | libc::EINVAL | libc::ENOSYS)
            ) {
                limits.reflink_supported = false;
            }
        }
        let copied = io::copy(&mut src_file, &mut dst_file)?;
        ensure!(
            copied <= limits.max_bytes,
            "donor file grew past byte budget"
        );
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (src, dst, limits);
        bail!("donor state seeding requires a Unix host")
    }
}
