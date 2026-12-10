use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use struo_cas::Digest;

use super::lease::{exclusive_gate, KernelLease};
use super::records::{self, Record};

mod transaction;

const MAX_FAMILIES: usize = 4096;
static MANAGERS: OnceLock<Mutex<BTreeMap<PathBuf, Weak<Inner>>>> = OnceLock::new();

#[derive(Serialize, Deserialize)]
struct Identity {
    root: String,
    instance: String,
}

struct Inner {
    workspace: PathBuf,
    root: PathBuf,
    key: Digest,
    boot: String,
    max_size: u64,
    _gate: Arc<KernelLease>,
    entries: Mutex<BTreeMap<String, Entry>>,
    released: tokio::sync::Notify,
}

/// The budget is held by other active writers; their release can admit this one.
#[derive(Debug)]
struct BudgetBusy;

impl std::fmt::Display for BudgetBusy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("local execution state budget is held by active writers")
    }
}

impl std::error::Error for BudgetBusy {}

struct Entry {
    used: u64,
    growth: u64,
    pinned: bool,
    uncertain: bool,
    touched: u64,
}

/// Cloneable manager for workspace-local mutable state. Opening requires a
/// registered exclusive workspace gate; clones share disk admission and pins.
#[derive(Clone)]
pub struct LocalExecutionState(Arc<Inner>);

/// A dirty attempt. Drop leaves its durable marker dirty, including when commit
/// fails. Only commit after successful producers, validation and local capture.
pub struct LocalStateTransaction {
    state: LocalExecutionState,
    family: String,
    record: Record,
    lease: Option<Arc<KernelLease>>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn family(path: &str) -> Result<&str> {
    let name = path
        .strip_prefix(".struo/local-execution-state/data/")
        .context("state path must be .struo/local-execution-state/data/<family>")?;
    ensure!(
        !name.is_empty()
            && name.len() <= 128
            && name != "."
            && name != ".."
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        "state family must be one bounded ASCII path component without traversal"
    );
    Ok(name)
}

impl LocalExecutionState {
    pub fn open(workspace: &Path, max_size: u64) -> Result<Self> {
        ensure!(
            cfg!(target_os = "linux"),
            "local execution state requires Linux; disable local execution state on this host"
        );
        ensure!(
            max_size > 0,
            "local execution state requires a positive max_size disk budget"
        );
        let workspace = workspace.canonicalize()?;
        let gate = exclusive_gate(&workspace)?;
        let managers = MANAGERS.get_or_init(Mutex::default);
        let mut managers = managers.lock().unwrap();
        managers.retain(|_, manager| manager.strong_count() > 0);
        if let Some(manager) = managers.get(&workspace).and_then(Weak::upgrade) {
            ensure!(
                manager.max_size == max_size,
                "workspace already opened with a different local state budget"
            );
            return Ok(Self(manager));
        }
        let root = workspace.join(".struo/local-execution-state");
        for directory in [&root, &root.join("data"), &root.join("records")] {
            records::directory(directory)?;
        }
        records::directory(&workspace.join(".struo/locks/local-execution-state"))?;
        let boot = records::boot()?;
        #[cfg(target_os = "linux")]
        let root_identity = {
            use std::os::unix::fs::MetadataExt;
            let meta = fs::metadata(&workspace)?;
            format!("v1:{}:{}:{}", workspace.display(), meta.dev(), meta.ino())
        };
        #[cfg(not(target_os = "linux"))]
        let root_identity = String::new();
        let identity_path = root.join("workspace.json");
        let identity = match records::read::<Identity>(&identity_path) {
            Ok(identity) if identity.root == root_identity => identity,
            _ => {
                tracing::info!(
                    reason = "workspace_identity",
                    "resetting local execution state identity"
                );
                let identity = Identity {
                    root: root_identity,
                    instance: uuid::Uuid::new_v4().to_string(),
                };
                records::write(&identity_path, &identity)?;
                identity
            }
        };
        let key = Digest::of_bytes(&serde_json::to_vec(&identity)?);
        let mut entries = BTreeMap::new();
        for entry in fs::read_dir(root.join("data"))? {
            ensure!(
                entries.len() < MAX_FAMILIES,
                "too many local state families; clear inactive state or disable local execution state"
            );
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("non-UTF8 state family"))?;
            family(&format!(".struo/local-execution-state/data/{name}"))?;
            ensure!(
                entry.file_type()?.is_dir(),
                "state family must be a real directory"
            );
            let touched =
                records::read::<Record>(&root.join("records").join(format!("{name}.json")))
                    .map_or(0, |record| record.touched);
            entries.insert(
                name,
                Entry {
                    used: records::usage(&entry.path(), 0)?,
                    growth: 0,
                    pinned: false,
                    uncertain: false,
                    touched,
                },
            );
        }
        let inner = Arc::new(Inner {
            workspace: workspace.clone(),
            root,
            key,
            boot,
            max_size,
            _gate: gate,
            entries: Mutex::new(entries),
            released: tokio::sync::Notify::new(),
        });
        managers.insert(workspace, Arc::downgrade(&inner));
        let state = Self(inner);
        state.reserve(&mut state.0.entries.lock().unwrap(), "", 0, false)?;
        Ok(state)
    }

    pub fn workspace_key(&self) -> Digest {
        self.0.key
    }

    /// Persist the dirty marker before returning a directory to its writer.
    /// Compatibility is opaque, bounded text, independent of source contents.
    pub async fn begin(
        &self,
        path: &str,
        compatibility: &str,
        estimated_growth_bytes: u64,
    ) -> Result<LocalStateTransaction> {
        let family = family(path)?.to_owned();
        ensure!(
            compatibility.len() <= 4096,
            "state compatibility exceeds 4096 bytes"
        );
        loop {
            let state = self.clone();
            let family = family.clone();
            let compatibility = compatibility.to_owned();
            let released = self.0.released.notified();
            tokio::pin!(released);
            released.as_mut().enable();
            match tokio::task::spawn_blocking(move || {
                state.begin_sync(family, compatibility, estimated_growth_bytes)
            })
            .await?
            {
                Ok(transaction) => return Ok(transaction),
                Err(error)
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::WouldBlock) =>
                {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
                // Wait for an active writer to release its reservation.
                Err(error) if error.is::<BudgetBusy>() => {
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_millis(250), released).await;
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn begin_sync(
        &self,
        family: String,
        compatibility: String,
        growth: u64,
    ) -> Result<LocalStateTransaction> {
        let mut entries = self.0.entries.lock().unwrap();
        ensure!(
            !entries.get(&family).is_some_and(|entry| entry.pinned),
            "local state family {family} already has an active writer; use distinct families for parallel actions"
        );
        let lease = KernelLease::acquire(&self.0.workspace, &self.lock_path(&family), false, true)?;
        let path = self.data_path(&family);
        let old = records::read::<Record>(&self.record_path(&family));
        let reason = match &old {
            Err(_) => Some("missing_or_invalid_record"),
            Ok(old) if old.workspace != self.0.key.to_string() => Some("workspace_identity"),
            Ok(old) if old.boot != self.0.boot => Some("boot_continuity"),
            Ok(old) if !old.ready => Some("dirty_attempt"),
            Ok(old) if old.compatibility != compatibility => Some("compatibility"),
            _ => None,
        };
        ensure!(
            entries.contains_key(&family) || entries.len() < MAX_FAMILIES,
            "too many local state families; clear inactive state"
        );
        // Admit before marking the family dirty, so an attempt that waits for
        // budget keeps its retained state.
        let used = if reason.is_some() {
            0
        } else {
            records::usage(&path, 0)?
        };
        entries.insert(
            family.clone(),
            Entry {
                used,
                growth: 0,
                pinned: true,
                uncertain: false,
                touched: now(),
            },
        );
        if let Err(error) = self.reserve(&mut entries, &family, growth, true) {
            if let Some(entry) = entries.get_mut(&family) {
                entry.pinned = false;
            }
            return Err(error);
        }
        let record = Record {
            workspace: self.0.key.to_string(),
            boot: self.0.boot.clone(),
            compatibility,
            ready: false,
            used: 0,
            touched: now(),
        };
        let prepared = records::write(&self.record_path(&family), &record).and_then(|()| {
            if let Some(reason) = reason {
                tracing::info!(family, reason, "resetting local execution state");
                records::remove_data(&path)?;
            }
            records::directory(&path)
        });
        if let Err(error) = prepared {
            entries.get_mut(&family).unwrap().pinned = false;
            return Err(error);
        }
        entries.get_mut(&family).unwrap().growth = growth;
        lease.activate();
        Ok(LocalStateTransaction {
            state: self.clone(),
            family,
            record,
            lease: Some(lease),
        })
    }

    fn reserve(
        &self,
        entries: &mut BTreeMap<String, Entry>,
        family: &str,
        growth: u64,
        wait_for_writers: bool,
    ) -> Result<()> {
        for (name, entry) in entries
            .iter_mut()
            .filter(|(_, entry)| !entry.pinned && entry.uncertain)
        {
            // Dropped attempts can have grown since their last recorded size.
            let _lease =
                KernelLease::acquire(&self.0.workspace, &self.lock_path(name), false, true)?;
            entry.used = records::usage(&self.data_path(name), 0)?;
            entry.uncertain = false;
        }
        loop {
            let total = entries.values().try_fold(growth, |sum, entry| {
                sum.checked_add(entry.used)?.checked_add(entry.growth)
            });
            if total.is_some_and(|total| total <= self.0.max_size) {
                let reserved = entries
                    .values()
                    .fold(growth, |sum, entry| sum.saturating_add(entry.growth));
                return super::capacity::check(&self.0.root, reserved, self.0.max_size);
            }
            let victim = entries
                .iter()
                .filter(|(name, entry)| !entry.pinned && name.as_str() != family)
                .min_by_key(|(_, entry)| entry.touched)
                .map(|(name, _)| name.clone());
            let Some(victim) = victim else {
                let writers = entries
                    .iter()
                    .any(|(name, entry)| entry.pinned && name.as_str() != family);
                if wait_for_writers && writers && growth <= self.0.max_size {
                    return Err(BudgetBusy.into());
                }
                anyhow::bail!(
                    "local execution state disk budget {} bytes cannot admit {growth} bytes growth for {family}; increase local_execution_state.max_size, clear inactive state, or disable local execution state",
                    self.0.max_size
                );
            };
            let _lease =
                KernelLease::acquire(&self.0.workspace, &self.lock_path(&victim), false, true)?;
            tracing::info!(
                family = victim,
                reason = "disk_budget",
                "evicting local execution state"
            );
            // Invalidate first, durably, so partial deletion cannot leave ready state.
            let mut record =
                records::read::<Record>(&self.record_path(&victim)).unwrap_or(Record {
                    workspace: String::new(),
                    boot: String::new(),
                    compatibility: String::new(),
                    ready: false,
                    used: 0,
                    touched: 0,
                });
            record.ready = false;
            records::write(&self.record_path(&victim), &record)?;
            records::remove_data(&self.data_path(&victim))?;
            entries.remove(&victim);
        }
    }

    fn data_path(&self, family: &str) -> PathBuf {
        self.0.root.join("data").join(family)
    }
    fn record_path(&self, family: &str) -> PathBuf {
        self.0.root.join("records").join(format!("{family}.json"))
    }
    fn lock_path(&self, family: &str) -> PathBuf {
        self.0
            .workspace
            .join(".struo/locks/local-execution-state")
            .join(format!("{family}.lock"))
    }
}
