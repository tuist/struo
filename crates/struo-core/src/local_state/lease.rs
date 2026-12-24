#![allow(unsafe_code)]

use std::fs::File;
#[cfg(unix)]
use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use anyhow::{bail, Context, Result};

use super::records::directory;

static LEASES: OnceLock<Mutex<Vec<Weak<KernelLease>>>> = OnceLock::new();

fn registry() -> &'static Mutex<Vec<Weak<KernelLease>>> {
    LEASES.get_or_init(Mutex::default)
}

#[derive(Debug)]
pub(crate) struct KernelLease {
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) file: File,
    workspace: PathBuf,
    gate: bool,
    exclusive: bool,
    active: AtomicBool,
}

impl KernelLease {
    pub(super) fn acquire(
        workspace: &Path,
        path: &Path,
        gate: bool,
        exclusive: bool,
    ) -> Result<Arc<Self>> {
        let file = lock_file(path)?;
        try_lock(&file, exclusive).map_err(|error| {
            let message = if error.kind() == io::ErrorKind::WouldBlock {
                format!(
                    "execution lease {} is busy; wait for its writers to finish",
                    path.display()
                )
            } else {
                format!(
                    "cannot lock execution lease {}; local execution state needs a local volume that supports flock",
                    path.display()
                )
            };
            anyhow::Error::new(error).context(message)
        })?;
        let lease = Arc::new(Self {
            file,
            workspace: workspace.to_path_buf(),
            gate,
            exclusive,
            active: AtomicBool::new(gate),
        });
        let mut leases = registry().lock().unwrap();
        leases.retain(|lease| lease.strong_count() > 0);
        leases.push(Arc::downgrade(&lease));
        Ok(lease)
    }

    pub(super) fn retire(&self) {
        self.active.store(false, Ordering::Release);
    }

    pub(super) fn activate(&self) {
        self.active.store(true, Ordering::Release);
    }
}

pub(super) fn lock_file(path: &Path) -> Result<File> {
    #[cfg(unix)]
    {
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::fs::OpenOptionsExt;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        // SAFETY: duplicate this live descriptor above stdio. A caller may
        // have closed stdio; spawn file actions must not overwrite the lease.
        let fd = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
        if fd < 0 {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: fcntl returned a newly owned descriptor.
        Ok(unsafe { File::from_raw_fd(fd) })
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        bail!("local execution leases require a Unix host; disable local execution state")
    }
}

pub(super) fn try_lock(file: &File, exclusive: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let operation = if exclusive {
            libc::LOCK_EX
        } else {
            libc::LOCK_SH
        };
        // SAFETY: flock borrows a live file descriptor. Never explicitly unlock:
        // the open file description must remain locked in inherited writers.
        if unsafe { libc::flock(file.as_raw_fd(), operation | libc::LOCK_NB) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (file, exclusive);
        Err(io::Error::other("execution leases require a Unix host"))
    }
}

/// Stable workspace build gate. All managed readers and writers must cooperate.
///
/// Acquire before output locks and RAM reservations. Acquiring is cancellable;
/// descriptors remain CLOEXEC in the parent and are inherited only by local
/// commands for this workspace. Never unlink `.struo/locks` while writers live.
/// Unix only (Linux and macOS). Unlike a supervisor, the kernel lock waits for orphan writers
/// after client SIGKILL rather than cancelling them. Trusted commands must not
/// close their inherited leases or delegate writes to unmanaged services.
/// On other hosts shared acquisition is a no-op; exclusive acquisition fails.
pub struct WorkspaceExecutionLease {
    lease: Option<Arc<KernelLease>>,
}

impl WorkspaceExecutionLease {
    /// Whether this lease excludes other processes from running actions in the workspace.
    #[must_use]
    pub fn is_exclusive(&self) -> bool {
        self.lease.as_ref().is_some_and(|lease| lease.exclusive)
    }

    /// Wait for a shared (stateless) or exclusive (stateful) workspace gate.
    pub fn acquire<'a>(
        workspace: &'a Path,
        exclusive: bool,
    ) -> futures::future::BoxFuture<'a, Result<Arc<Self>>> {
        Box::pin(async move {
            if !cfg!(unix) {
                if !exclusive {
                    return Ok(Arc::new(Self { lease: None }));
                }
                bail!("local execution leases require a Unix host; disable local execution state");
            }
            let workspace = workspace.canonicalize()?;
            directory(&workspace.join(".struo"))?;
            directory(&workspace.join(".struo/locks"))?;
            let path = workspace.join(".struo/locks/workspace-build.lock");
            let started = std::time::Instant::now();
            loop {
                match KernelLease::acquire(&workspace, &path, true, exclusive) {
                    Ok(lease) => {
                        tracing::debug!(
                            exclusive,
                            wait_ms = started.elapsed().as_millis(),
                            "workspace execution gate acquired"
                        );
                        return Ok(Arc::new(Self { lease: Some(lease) }));
                    }
                    Err(error)
                        if error
                            .downcast_ref::<io::Error>()
                            .is_some_and(|e| e.kind() == io::ErrorKind::WouldBlock) => {}
                    // No exclusive holder can exist on a volume that refuses
                    // flock, so stateless builds there run without a gate.
                    Err(error)
                        if !exclusive
                            && error
                                .downcast_ref::<io::Error>()
                                .and_then(io::Error::raw_os_error)
                                .is_some_and(|code| {
                                    [libc::ENOTSUP, libc::EOPNOTSUPP].contains(&code)
                                }) =>
                    {
                        tracing::debug!(%error, "workspace volume does not support flock");
                        return Ok(Arc::new(Self { lease: None }));
                    }
                    Err(error) => return Err(error),
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
    }
}

pub(super) fn exclusive_gate(workspace: &Path) -> Result<Arc<KernelLease>> {
    registry()
        .lock()
        .unwrap()
        .iter()
        .filter_map(Weak::upgrade)
        .find(|lease| lease.workspace == workspace && lease.gate && lease.exclusive)
        .context(
            "acquire an exclusive WorkspaceExecutionLease before opening local execution state",
        )
}

pub(crate) fn inheritance(workspace: &Path) -> io::Result<Vec<Arc<KernelLease>>> {
    let workspace = workspace.canonicalize()?;
    Ok(registry()
        .lock()
        .unwrap()
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|lease| lease.workspace == workspace && lease.active.load(Ordering::Acquire))
        .collect())
}

pub(crate) fn inheritance_scoped(
    workspace: &Path,
    family: Option<&Weak<KernelLease>>,
) -> io::Result<Vec<Arc<KernelLease>>> {
    let workspace = workspace.canonicalize()?;
    let mut leases: Vec<Arc<KernelLease>> = registry()
        .lock()
        .unwrap()
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|lease| {
            lease.workspace == workspace && lease.gate && lease.active.load(Ordering::Acquire)
        })
        .collect();
    if let Some(family) = family.and_then(Weak::upgrade) {
        if family.workspace == workspace && family.active.load(Ordering::Acquire) {
            leases.push(family);
        }
    }
    Ok(leases)
}

#[cfg(unix)]
impl KernelLease {
    pub(crate) fn fd(&self) -> std::os::fd::RawFd {
        use std::os::fd::AsRawFd;
        self.file.as_raw_fd()
    }
}

pub(crate) fn attach(command: &mut tokio::process::Command, leases: Vec<Arc<KernelLease>>) {
    #[cfg(unix)]
    if !leases.is_empty() {
        // SAFETY: only async-signal-safe fcntl operations run after fork. The
        // captured Arcs keep every borrowed descriptor live through spawn.
        unsafe {
            command.pre_exec(move || {
                for lease in &leases {
                    if libc::fcntl(lease.fd(), libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = (command, leases);
}

#[cfg(all(test, not(unix)))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unsupported_hosts_keep_stateless_builds_unchanged_and_reject_state() {
        let workspace = tempfile::tempdir().unwrap();
        assert!(WorkspaceExecutionLease::acquire(workspace.path(), false)
            .await
            .is_ok());
        assert!(!workspace.path().join(".struo").exists());
        assert!(WorkspaceExecutionLease::acquire(workspace.path(), true)
            .await
            .is_err());
        assert!(crate::LocalExecutionState::open(workspace.path(), 1024).is_err());
    }
}
