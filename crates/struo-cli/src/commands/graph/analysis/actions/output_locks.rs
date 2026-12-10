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
    held: AtomicBool,
}

/// One open lock file per path for the whole process, shared by every
/// holder in it. Each holder opening its own descriptor ran a large graph
/// out of descriptors, since concurrent restores all lock the same
/// ancestors. The file holds the cross-process lock while any holder here
/// does; `holders` excludes holders within the process the way separate
/// descriptors did.
struct LockFile {
    file: File,
    holders: Mutex<Holders>,
}

#[derive(Default)]
struct Holders {
    shared: usize,
    exclusive: bool,
}

static OPEN: Mutex<Option<HashMap<PathBuf, Weak<LockFile>>>> = Mutex::new(None);

impl LockFile {
    fn open(path: &Path) -> Result<Arc<Self>> {
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        let open = open.get_or_insert_with(HashMap::new);
        if let Some(file) = open.get(path).and_then(Weak::upgrade) {
            return Ok(file);
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .with_context(|| format!("opening action lock `{}`", path.display()))?;
        let file = Arc::new(Self {
            file,
            holders: Mutex::new(Holders::default()),
        });
        if open.len() >= 1024 {
            open.retain(|_, file| file.strong_count() > 0);
        }
        open.insert(path.to_path_buf(), Arc::downgrade(&file));
        Ok(file)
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
            self.file.file.try_lock()?;
            holders.exclusive = true;
        } else {
            if holders.exclusive {
                return Err(TryLockError::WouldBlock);
            }
            if holders.shared == 0 {
                self.file.file.try_lock_shared()?;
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
        } else {
            holders.shared = holders.shared.saturating_sub(1);
            if holders.shared > 0 {
                return Ok(());
            }
        }
        self.file.file.unlock()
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
        std::fs::create_dir_all(&self.directory).with_context(|| {
            format!(
                "creating action lock directory `{}`",
                self.directory.display()
            )
        })?;
        self.paths
            .iter()
            .map(|(path, exclusive)| {
                Ok(OutputLock {
                    file: LockFile::open(path)?,
                    exclusive: *exclusive && !shared,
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
