use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use anyhow::{Context, Result};
use struo_cas::Digest;

mod cache;
pub(super) use cache::LockPlanCache;

pub(super) struct OutputLock {
    file: Arc<LockFile>,
    exclusive: bool,
    cross_process: bool,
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
    shared: usize,
    shared_os: usize,
    exclusive: bool,
}

static OPEN: Mutex<Option<HashMap<PathBuf, Weak<LockFile>>>> = Mutex::new(None);

impl LockFile {
    fn open(path: &Path, cross_process: bool) -> Result<Arc<Self>> {
        let entry = {
            let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
            let open = open.get_or_insert_with(HashMap::new);
            if let Some(existing) = open.get(path).and_then(Weak::upgrade) {
                existing
            } else {
                let lock = Arc::new(Self {
                    holders: Mutex::new(Holders::default()),
                });
                if open.len() >= 1024 {
                    open.retain(|_, file| file.strong_count() > 0);
                }
                open.insert(path.to_path_buf(), Arc::downgrade(&lock));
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
        let mut locks = Self::open_all(workspace, Digest::of_bytes(b"output-validation"), outputs)?;
        for lock in &mut locks {
            lock.exclusive = false;
        }
        Ok(locks)
    }

    pub(super) fn open_all<'a>(
        workspace: &Path,
        digest: Digest,
        outputs: impl IntoIterator<Item = &'a str>,
    ) -> Result<Vec<Self>> {
        LockPlan::new(workspace, digest, outputs)?.open(false)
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
        LockPlan { directory, paths }.open(false)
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
        }
        .open(false)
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
        if self.exclusive {
            if holders.exclusive || holders.shared > 0 {
                return Err(TryLockError::WouldBlock);
            }
            if let Some(file) = holders.file.as_ref() {
                file.try_lock()?;
            }
            holders.exclusive = true;
        } else {
            if holders.exclusive {
                return Err(TryLockError::WouldBlock);
            }
            if self.cross_process {
                if holders.shared_os == 0 {
                    if let Some(file) = holders.file.as_ref() {
                        file.try_lock_shared()?;
                    }
                }
                holders.shared_os += 1;
            }
            holders.shared += 1;
        }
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
        if self.exclusive {
            holders.exclusive = false;
            if let Some(file) = holders.file.as_ref() {
                return file.unlock();
            }
            return Ok(());
        }
        holders.shared = holders.shared.saturating_sub(1);
        if self.cross_process {
            holders.shared_os = holders.shared_os.saturating_sub(1);
            if holders.shared_os == 0 {
                if let Some(file) = holders.file.as_ref() {
                    return file.unlock();
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
struct LockPlan {
    directory: PathBuf,
    paths: Vec<(PathBuf, bool)>,
}

impl LockPlan {
    fn new<'a>(
        workspace: &Path,
        digest: Digest,
        outputs: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self> {
        let directory = workspace.join(".struo/locks/actions");
        let normalized = outputs
            .into_iter()
            .map(|output| super::workspace_path(output, "action lock path"))
            .collect::<Result<Vec<_>>>()?;
        let mut paths = struo_core::action_output_lock_paths(workspace, &normalized);
        if paths.is_empty() {
            paths.push((directory.join(format!("{digest}.lock")), true));
        }
        Ok(Self { directory, paths })
    }

    fn open(&self, shared: bool) -> Result<Vec<OutputLock>> {
        self.open_with_mode(shared, true)
    }

    fn open_in_process_shared(&self) -> Result<Vec<OutputLock>> {
        self.open_with_mode(true, false)
    }

    fn open_with_mode(&self, shared: bool, cross_process: bool) -> Result<Vec<OutputLock>> {
        if cross_process {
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
                let exclusive = *exclusive && !shared;
                let cross_process = cross_process || exclusive;
                Ok(OutputLock {
                    file: LockFile::open(path, cross_process)?,
                    exclusive,
                    cross_process,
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
