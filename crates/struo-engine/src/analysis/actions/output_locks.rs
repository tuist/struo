use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_core::OutputLockAccess;

mod cache;
pub(super) use cache::LockPlanCache;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LockMode {
    SharedInProcess,
    SharedCrossProcess,
    Exclusive,
}

impl LockMode {
    const fn needs_os_file(self) -> bool {
        !matches!(self, Self::SharedInProcess)
    }

    #[cfg(test)]
    const fn is_exclusive(self) -> bool {
        matches!(self, Self::Exclusive)
    }
}

/// Explicit state machine for in-process and cross-process holders sharing one
/// lock file descriptor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum HolderState {
    #[default]
    Unlocked,
    Shared {
        in_process: usize,
        cross_process: usize,
    },
    Exclusive,
}

/// OS flock operation required by a [`HolderState`] transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OsLockOp {
    None,
    TryLockExclusive,
    TryLockShared,
    Unlock,
}

impl HolderState {
    /// Compute the next state and required OS lock operation for acquiring
    /// `mode`, returning `None` when another holder conflicts.
    fn plan_acquire(self, mode: LockMode) -> Option<(Self, OsLockOp)> {
        match (self, mode) {
            (Self::Unlocked, LockMode::Exclusive) => {
                Some((Self::Exclusive, OsLockOp::TryLockExclusive))
            }
            (Self::Shared { .. } | Self::Exclusive, LockMode::Exclusive)
            | (Self::Exclusive, LockMode::SharedInProcess | LockMode::SharedCrossProcess) => None,
            (Self::Unlocked, LockMode::SharedInProcess) => Some((
                Self::Shared {
                    in_process: 1,
                    cross_process: 0,
                },
                OsLockOp::None,
            )),
            (
                Self::Shared {
                    in_process,
                    cross_process,
                },
                LockMode::SharedInProcess,
            ) => Some((
                Self::Shared {
                    in_process: in_process + 1,
                    cross_process,
                },
                OsLockOp::None,
            )),
            (Self::Unlocked, LockMode::SharedCrossProcess) => Some((
                Self::Shared {
                    in_process: 0,
                    cross_process: 1,
                },
                OsLockOp::TryLockShared,
            )),
            (
                Self::Shared {
                    in_process,
                    cross_process: 0,
                },
                LockMode::SharedCrossProcess,
            ) => Some((
                Self::Shared {
                    in_process,
                    cross_process: 1,
                },
                OsLockOp::TryLockShared,
            )),
            (
                Self::Shared {
                    in_process,
                    cross_process,
                },
                LockMode::SharedCrossProcess,
            ) => Some((
                Self::Shared {
                    in_process,
                    cross_process: cross_process + 1,
                },
                OsLockOp::None,
            )),
        }
    }

    /// Compute the next state and required OS lock operation when releasing a
    /// previously acquired holder of `mode`.
    fn release(self, mode: LockMode) -> (Self, OsLockOp) {
        match (self, mode) {
            (Self::Exclusive, LockMode::Exclusive) => (Self::Unlocked, OsLockOp::Unlock),
            (
                Self::Shared {
                    in_process,
                    cross_process,
                },
                LockMode::SharedInProcess,
            ) if in_process > 0 => {
                let next_in_process = in_process - 1;
                let next = if next_in_process == 0 && cross_process == 0 {
                    Self::Unlocked
                } else {
                    Self::Shared {
                        in_process: next_in_process,
                        cross_process,
                    }
                };
                (next, OsLockOp::None)
            }
            (
                Self::Shared {
                    in_process,
                    cross_process,
                },
                LockMode::SharedCrossProcess,
            ) if cross_process > 0 => {
                let next_cross_process = cross_process - 1;
                let os_op = if next_cross_process == 0 {
                    OsLockOp::Unlock
                } else {
                    OsLockOp::None
                };
                let next = if in_process == 0 && next_cross_process == 0 {
                    Self::Unlocked
                } else {
                    Self::Shared {
                        in_process,
                        cross_process: next_cross_process,
                    }
                };
                (next, os_op)
            }
            _ => {
                debug_assert!(
                    false,
                    "releasing lock in mode {mode:?} from incompatible state {self:?}"
                );
                (self, OsLockOp::None)
            }
        }
    }
}

pub(super) struct OutputLock {
    file: Arc<LockFile>,
    mode: LockMode,
    held: AtomicBool,
}

/// One open lock file per path for the whole process, shared by every
/// holder in it. Each holder opening its own descriptor ran a large graph
/// out of descriptors, since concurrent restores all lock the same
/// ancestors. The file holds the cross-process lock while any holder here
/// does; `holders` excludes holders within the process the way separate
/// descriptors did.
struct LockFile {
    holders: Mutex<Holders>,
}

#[derive(Default)]
struct Holders {
    file: Option<File>,
    state: HolderState,
}

#[derive(Default)]
struct OpenLocks {
    files: HashMap<PathBuf, Weak<LockFile>>,
    next_sweep: usize,
}

static OPEN: Mutex<Option<OpenLocks>> = Mutex::new(None);

impl LockFile {
    fn open(path: &Path, cross_process: bool) -> Result<Arc<Self>> {
        let entry = {
            let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
            let open = open.get_or_insert_default();
            if let Some(existing) = open.files.get(path).and_then(Weak::upgrade) {
                existing
            } else {
                let lock = Arc::new(Self {
                    holders: Mutex::new(Holders::default()),
                });
                // A wide plan keeps all its locks alive until validation ends.
                // Give survivors room to double before scanning them again.
                if open.files.len() >= open.next_sweep.max(1024) {
                    open.files.retain(|_, file| file.strong_count() > 0);
                    open.next_sweep = open.files.len().saturating_mul(2);
                }
                open.files.insert(path.to_path_buf(), Arc::downgrade(&lock));
                lock
            }
        };
        if cross_process {
            let mut holders = entry.holders.lock().unwrap_or_else(PoisonError::into_inner);
            if holders.file.is_none() {
                let file = OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .read(true)
                    .write(true)
                    .open(path)
                    .with_context(|| format!("opening action lock `{}`", path.display()))?;
                holders.file = Some(file);
            }
        }
        Ok(entry)
    }
}

impl Drop for OutputLock {
    fn drop(&mut self) {
        let _ = self.unlock();
    }
}

impl OutputLock {
    #[cfg(test)]
    pub(super) fn open_shared<'a>(
        workspace: &Path,
        outputs: impl IntoIterator<Item = &'a str>,
    ) -> Result<Vec<Self>> {
        LockPlan::new(
            workspace,
            Digest::of_bytes(b"output-validation"),
            outputs,
            OutputLockAccess::Validate,
        )?
        .open()
    }

    #[cfg(test)]
    pub(super) fn open_all<'a>(
        workspace: &Path,
        digest: Digest,
        outputs: impl IntoIterator<Item = &'a str>,
    ) -> Result<Vec<Self>> {
        LockPlan::new(workspace, digest, outputs, OutputLockAccess::Write)?.open()
    }

    /// Named slots stand for host resources, such as a simulator, so they
    /// must also exclude other Struo processes: `struo test` runs each batch
    /// in its own process with its own resource pool.
    pub(super) fn open_slots(request: &struo_core::ResourceRequest) -> Result<Vec<Self>> {
        if request.slots.is_empty() {
            return Ok(Vec::new());
        }
        let directory = struo_core::Xdg::from_env()
            .struo_runtime()
            .join("locks/slots");
        let paths = request
            .slots
            .keys()
            .map(|name| {
                let key = Digest::of_bytes(name.as_bytes());
                (directory.join(format!("{key}.lock")), true)
            })
            .collect();
        LockPlan {
            directory,
            paths,
            cross_process: true,
        }
        .open()
    }

    /// One lock per in-flight key for every Struo process of this user, so a
    /// process that needs an action another checkout is already running
    /// waits for its cached result instead of running it again. The lock
    /// guards no files: a process that takes it after an unrelated holder
    /// simply misses the cache and runs the action.
    pub(super) fn open_in_flight(digest: Digest) -> Result<Vec<Self>> {
        let directory = struo_core::Xdg::from_env()
            .struo_runtime()
            .join("locks/in-flight");
        let path = directory.join(format!("{digest}.lock"));
        LockPlan {
            directory,
            paths: vec![(path, true)],
            cross_process: true,
        }
        .open()
    }

    pub(super) fn try_lock(&self) -> std::result::Result<(), TryLockError> {
        if self.held.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut holders = self
            .file
            .holders
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.held.load(Ordering::SeqCst) {
            return Ok(());
        }
        let Some((next_state, os_op)) = holders.state.plan_acquire(self.mode) else {
            return Err(TryLockError::WouldBlock);
        };
        if let Some(file) = holders.file.as_ref() {
            match os_op {
                OsLockOp::TryLockExclusive => file.try_lock()?,
                OsLockOp::TryLockShared => file.try_lock_shared()?,
                OsLockOp::None | OsLockOp::Unlock => {}
            }
        }
        holders.state = next_state;
        self.held.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub(super) fn unlock(&self) -> std::io::Result<()> {
        if !self.held.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        let mut holders = self
            .file
            .holders
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (next_state, os_op) = holders.state.release(self.mode);
        holders.state = next_state;
        if os_op == OsLockOp::Unlock {
            if let Some(file) = holders.file.as_ref() {
                return file.unlock();
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct LockPlan {
    directory: PathBuf,
    paths: Vec<(PathBuf, bool)>,
    cross_process: bool,
}

impl LockPlan {
    pub(super) fn new<'a>(
        workspace: &Path,
        digest: Digest,
        outputs: impl IntoIterator<Item = &'a str>,
        access: OutputLockAccess,
    ) -> Result<Self> {
        let directory = workspace.join(".struo/locks/actions");
        let normalized = outputs
            .into_iter()
            .map(|output| super::workspace_path(output, "action lock path"))
            .collect::<Result<Vec<_>>>()?;
        let mut paths = struo_core::output_lock_paths(workspace, &normalized, access)?;
        if paths.is_empty() {
            paths.push((
                directory.join(format!("{digest}.lock")),
                access == OutputLockAccess::Write,
            ));
        }
        Ok(Self {
            directory,
            paths,
            cross_process: access != OutputLockAccess::ValidateInProcess,
        })
    }

    pub(super) async fn reserve(&self) -> tokio::sync::SemaphorePermit<'static> {
        struo_core::reserve_output_locks(self.paths.len()).await
    }

    pub(super) fn open(&self) -> Result<Vec<OutputLock>> {
        if self.cross_process {
            std::fs::create_dir_all(&self.directory).with_context(|| {
                format!(
                    "creating action lock directory `{}`",
                    self.directory.display()
                )
            })?;
        }
        self.paths
            .iter()
            .map(|(path, exclusive)| {
                let mode = if *exclusive {
                    LockMode::Exclusive
                } else if self.cross_process {
                    LockMode::SharedCrossProcess
                } else {
                    LockMode::SharedInProcess
                };
                Ok(OutputLock {
                    file: LockFile::open(path, mode.needs_os_file())?,
                    mode,
                    held: AtomicBool::new(false),
                })
            })
            .collect()
    }

    fn storage_bytes(&self) -> usize {
        self.directory.capacity()
            + self.paths.capacity() * size_of::<(PathBuf, bool)>()
            + self
                .paths
                .iter()
                .map(|(path, _)| path.capacity())
                .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::{HolderState, LockMode, OsLockOp};

    #[test]
    fn exclusive_holder_blocks_all_contenders_until_released() {
        let state = HolderState::Unlocked;
        let (state, op) = state.plan_acquire(LockMode::Exclusive).unwrap();
        assert_eq!(state, HolderState::Exclusive);
        assert_eq!(op, OsLockOp::TryLockExclusive);

        assert_eq!(state.plan_acquire(LockMode::Exclusive), None);
        assert_eq!(state.plan_acquire(LockMode::SharedInProcess), None);
        assert_eq!(state.plan_acquire(LockMode::SharedCrossProcess), None);

        let (state, op) = state.release(LockMode::Exclusive);
        assert_eq!(state, HolderState::Unlocked);
        assert_eq!(op, OsLockOp::Unlock);
    }

    #[test]
    fn mixed_in_process_and_cross_process_shared_holders_manage_os_lock_once() {
        // First in-process shared holder takes no OS lock.
        let (state, op) = HolderState::Unlocked
            .plan_acquire(LockMode::SharedInProcess)
            .unwrap();
        assert_eq!(op, OsLockOp::None);
        assert_eq!(state.plan_acquire(LockMode::Exclusive), None);

        // First cross-process shared holder upgrades to an OS shared lock.
        let (state, op) = state.plan_acquire(LockMode::SharedCrossProcess).unwrap();
        assert_eq!(op, OsLockOp::TryLockShared);

        // Second cross-process shared holder reuses the existing OS shared lock.
        let (state, op) = state.plan_acquire(LockMode::SharedCrossProcess).unwrap();
        assert_eq!(op, OsLockOp::None);

        // Releasing one cross-process holder keeps the OS shared lock active.
        let (state, op) = state.release(LockMode::SharedCrossProcess);
        assert_eq!(op, OsLockOp::None);

        // Releasing the last cross-process holder drops the OS lock while keeping
        // the in-process holder active.
        let (state, op) = state.release(LockMode::SharedCrossProcess);
        assert_eq!(op, OsLockOp::Unlock);
        assert_eq!(
            state,
            HolderState::Shared {
                in_process: 1,
                cross_process: 0,
            }
        );
        assert_eq!(state.plan_acquire(LockMode::Exclusive), None);

        // Releasing the last in-process holder returns to Unlocked without OS unlock.
        let (state, op) = state.release(LockMode::SharedInProcess);
        assert_eq!(state, HolderState::Unlocked);
        assert_eq!(op, OsLockOp::None);
    }
}
