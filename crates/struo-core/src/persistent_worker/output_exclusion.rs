use std::{
    fs::{File, TryLockError},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use tokio::time::Instant;

use crate::WorkspacePath;

/// Action output locks bound to the workspace and paths they protect.
pub struct OutputExclusion {
    pub(super) workspace: PathBuf,
    pub(super) outputs: Vec<WorkspacePath>,
    _locks: Vec<File>,
    _slots: tokio::sync::SemaphorePermit<'static>,
}

impl OutputExclusion {
    /// Acquire the pilot's output locks before worker admission.
    ///
    /// # Errors
    /// Returns an error if the workspace or locks cannot be opened, an output
    /// overlaps Struo state, or the deadline expires.
    pub async fn acquire(
        workspace: &Path,
        outputs: Vec<WorkspacePath>,
        deadline: Instant,
    ) -> io::Result<Self> {
        let workspace = workspace.canonicalize()?;
        if outputs.iter().any(|output| {
            let path = Path::new(output.as_str());
            path == Path::new(".") || path.starts_with(".struo")
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "worker output overlaps Struo state",
            ));
        }
        let plan = crate::output_lock_paths(&workspace, &outputs, crate::OutputLockAccess::Write)?;
        let slots = tokio::time::timeout_at(deadline, crate::reserve_output_locks(plan.len()))
            .await
            .map_err(|_| io::ErrorKind::TimedOut)?;
        let mut locks = Vec::new();
        std::fs::create_dir_all(workspace.join(".struo/locks/actions"))?;
        for (path, exclusive) in plan {
            let file = File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?;
            loop {
                if Instant::now() >= deadline {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                match if exclusive {
                    file.try_lock()
                } else {
                    file.try_lock_shared()
                } {
                    Ok(()) => break,
                    Err(TryLockError::WouldBlock) => {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                    Err(TryLockError::Error(error)) => return Err(error),
                }
            }
            locks.push(file);
        }
        Ok(Self {
            workspace,
            outputs,
            _locks: locks,
            _slots: slots,
        })
    }
}
