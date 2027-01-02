use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use struo_cas::Digest;

use super::lease::{exclusive_gate, lock_file, try_lock, KernelLease};
use super::records::{self, Record};

mod transaction;

const MAX_FAMILIES: usize = 4096;
static MANAGERS: OnceLock<Mutex<BTreeMap<PathBuf, Weak<Inner>>>> = OnceLock::new();

#[derive(Serialize, Deserialize)]
pub(super) struct Identity {
    pub(super) root: String,
    pub(super) instance: String,
}

pub(super) fn root_identity(workspace: &Path) -> Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(workspace)?;
        Ok(format!(
            "v1:{}:{}:{}",
            workspace.display(),
            meta.dev(),
            meta.ino()
        ))
    }
    #[cfg(not(unix))]
    {
        let _ = workspace;
        Ok(String::new())
    }
}

struct Inner {
    workspace: PathBuf,
    root: PathBuf,
    donor_dir: PathBuf,
    key: Digest,
    boot: String,
    max_size: u64,
    /// Keeps every other process from managing this workspace's state.
    _owner: Arc<KernelLease>,
    ledger: Mutex<BudgetLedger>,
    built: Mutex<BTreeSet<String>>,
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

/// Lifecycle state of one local execution state family in the budget ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryState {
    Idle {
        used: u64,
        touched: u64,
    },
    /// Previous attempt dropped without committing; disk usage must be
    /// re-measured before trusting `used` for admission.
    Uncertain {
        used: u64,
        touched: u64,
    },
    /// Pinned by an active writer with reserved `growth` bytes.
    Active {
        used: u64,
        growth: u64,
        touched: u64,
    },
}

impl EntryState {
    const fn used(self) -> u64 {
        match self {
            Self::Idle { used, .. } | Self::Uncertain { used, .. } | Self::Active { used, .. } => {
                used
            }
        }
    }

    const fn growth(self) -> u64 {
        match self {
            Self::Active { growth, .. } => growth,
            Self::Idle { .. } | Self::Uncertain { .. } => 0,
        }
    }

    const fn touched(self) -> u64 {
        match self {
            Self::Idle { touched, .. }
            | Self::Uncertain { touched, .. }
            | Self::Active { touched, .. } => touched,
        }
    }

    const fn is_active(self) -> bool {
        matches!(self, Self::Active { .. })
    }

    const fn is_uncertain(self) -> bool {
        matches!(self, Self::Uncertain { .. })
    }

    fn set_used(&mut self, new_used: u64) {
        match self {
            Self::Idle { used, .. } | Self::Uncertain { used, .. } | Self::Active { used, .. } => {
                *used = new_used;
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ReservationStep {
    Fits { reserved_growth: u64 },
    Evict(String),
    WaitForWriters,
    Exceeded,
}

/// Pure in-memory budget and LRU eviction state machine for local state families.
struct BudgetLedger {
    max_size: u64,
    entries: BTreeMap<String, EntryState>,
}

impl BudgetLedger {
    fn new(max_size: u64, entries: BTreeMap<String, EntryState>) -> Self {
        Self { max_size, entries }
    }

    fn max_size(&self) -> u64 {
        self.max_size
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn contains(&self, family: &str) -> bool {
        self.entries.contains_key(family)
    }

    fn is_active(&self, family: &str) -> bool {
        self.entries.get(family).is_some_and(|e| e.is_active())
    }

    fn begin_active(&mut self, family: String, used: u64, touched: u64) -> Option<EntryState> {
        self.entries.insert(
            family,
            EntryState::Active {
                used,
                growth: 0,
                touched,
            },
        )
    }

    fn restore_entry(&mut self, family: &str, previous: Option<EntryState>) {
        match previous {
            Some(entry) => {
                self.entries.insert(family.to_owned(), entry);
            }
            None => {
                self.entries.remove(family);
            }
        }
    }

    fn set_active_growth(&mut self, family: &str, new_growth: u64) {
        if let Some(EntryState::Active { growth, .. }) = self.entries.get_mut(family) {
            *growth = new_growth;
        }
    }

    fn prepare_commit(&mut self, family: &str, new_used: u64) {
        if let Some(EntryState::Active { used, growth, .. }) = self.entries.get_mut(family) {
            *used = new_used;
            *growth = 0;
        }
    }

    fn finish_active(&mut self, family: &str, committed: bool) {
        if let Some(entry) = self.entries.get_mut(family) {
            if let EntryState::Active { used, touched, .. } = *entry {
                *entry = if committed {
                    EntryState::Idle { used, touched }
                } else {
                    EntryState::Uncertain { used, touched }
                };
            }
        }
    }

    fn set_used(&mut self, family: &str, used: u64) -> bool {
        let Some(entry) = self.entries.get_mut(family) else {
            return false;
        };
        entry.set_used(used);
        true
    }

    fn remove(&mut self, family: &str) {
        self.entries.remove(family);
    }

    fn uncertain_families(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|(_, entry)| entry.is_uncertain())
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn mark_measured(&mut self, family: &str, used: u64) {
        if let Some(entry) = self.entries.get_mut(family) {
            if let EntryState::Uncertain { touched, .. } = *entry {
                *entry = EntryState::Idle { used, touched };
            }
        }
    }

    fn reserved_growth(&self) -> u64 {
        self.entries
            .values()
            .fold(0u64, |sum, entry| sum.saturating_add(entry.growth()))
    }

    fn plan_reservation(
        &self,
        family: &str,
        growth: u64,
        wait_for_writers: bool,
    ) -> ReservationStep {
        let total = self.entries.values().try_fold(growth, |sum, entry| {
            sum.checked_add(entry.used())?.checked_add(entry.growth())
        });
        if total.is_some_and(|total| total <= self.max_size) {
            let reserved_growth = self
                .entries
                .values()
                .fold(growth, |sum, entry| sum.saturating_add(entry.growth()));
            return ReservationStep::Fits { reserved_growth };
        }
        if let Some(victim) = self
            .entries
            .iter()
            .filter(|(name, entry)| !entry.is_active() && name.as_str() != family)
            .min_by_key(|(_, entry)| entry.touched())
            .map(|(name, _)| name.clone())
        {
            return ReservationStep::Evict(victim);
        }
        let other_writers = self
            .entries
            .iter()
            .any(|(name, entry)| entry.is_active() && name.as_str() != family);
        if wait_for_writers && other_writers && growth <= self.max_size {
            ReservationStep::WaitForWriters
        } else {
            ReservationStep::Exceeded
        }
    }
}

/// Families whose step this checkout has resolved before. It only decides whether
/// keeping state is likely to pay off, so an oversized record starts over.
fn load_built(directory: &Path) -> Result<BTreeSet<String>> {
    let mut built = BTreeSet::new();
    for entry in fs::read_dir(directory)? {
        if built.len() == MAX_FAMILIES {
            records::remove_data(directory)?;
            records::directory(directory)?;
            return Ok(BTreeSet::new());
        }
        built.extend(entry?.file_name().into_string());
    }
    Ok(built)
}

const STAGED: &str = ".struo/local-execution-state/staged";

/// Become the only process that manages the state, next to builds without it.
fn own(workspace: &Path) -> Result<Arc<KernelLease>> {
    let locks = workspace.join(".struo/locks");
    records::directory(&workspace.join(".struo"))?;
    records::directory(&locks)?;
    // Not inherited by commands. A writer that outlives this process still
    // holds the lease of the family it writes.
    KernelLease::acquire(
        workspace,
        &locks.join("local-state-owner.lock"),
        false,
        true,
    )
}

/// Cloneable manager for workspace-local mutable state. One process at a time
/// manages a workspace; clones share disk admission and pins.
#[derive(Clone)]
pub struct LocalExecutionState(Arc<Inner>);

/// A dirty attempt. Drop leaves its durable marker dirty, including when commit
/// fails. Only commit after successful producers, validation and local capture.
pub struct LocalStateTransaction {
    state: LocalExecutionState,
    family: String,
    record: Record,
    portable: bool,
    lease: Option<Arc<KernelLease>>,
}

/// Where a command writes its outputs until they are published. What is left
/// there, such as the old outputs, is removed when the state is opened again,
/// normally by the warm-up after this build. Removing gigabytes takes time.
#[cfg(target_os = "linux")]
pub struct StagedOutputs {
    link: PathBuf,
    staging: PathBuf,
    directory: PathBuf,
    workspace: PathBuf,
}

impl LocalStateTransaction {
    pub(crate) fn kernel_lease(&self) -> Option<Weak<KernelLease>> {
        self.lease.as_ref().map(Arc::downgrade)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn family(path: &str) -> Result<&str> {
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

fn load_existing_entries(
    root: &Path,
    boot: &str,
    key: &Digest,
) -> Result<BTreeMap<String, EntryState>> {
    let workspace_hex = key.to_hex();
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
        let record =
            records::read::<Record>(&root.join("records").join(format!("{name}.json"))).ok();
        let (used, touched) = match record {
            Some(record)
                if record.ready && record.boot == boot && record.workspace == workspace_hex =>
            {
                (record.used, record.touched)
            }
            Some(record) => (records::usage(&entry.path(), 0)?, record.touched),
            None => (records::usage(&entry.path(), 0)?, 0),
        };
        entries.insert(name, EntryState::Idle { used, touched });
    }
    Ok(entries)
}

impl LocalExecutionState {
    /// Requires a registered exclusive workspace gate.
    pub fn open(workspace: &Path, max_size: u64) -> Result<Self> {
        Self::open_with_donors(workspace, max_size, super::donors::default_dir())
    }

    pub(super) fn open_with_donors(
        workspace: &Path,
        max_size: u64,
        donor_dir: PathBuf,
    ) -> Result<Self> {
        Self::open_owned(workspace, max_size, donor_dir, exclusive_gate)
    }

    /// Open the state next to builds that don't use it, which hold the workspace
    /// gate shared. `None` when another process manages it.
    pub fn open_if_idle(workspace: &Path, max_size: u64) -> Result<Option<Self>> {
        match Self::open_owned(workspace, max_size, super::donors::default_dir(), own) {
            Ok(state) => Ok(Some(state)),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::WouldBlock) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Move the outputs that new ones replaced to where the warm-up deletes them.
    /// Deleting gigabytes can't be interrupted, and a build that starts meanwhile
    /// would do without its state if the state were open.
    pub(super) fn set_replaced_aside(workspace: &Path, directory: &Path) -> Result<()> {
        let workspace = workspace.canonicalize()?;
        let _owner = own(&workspace)?;
        let staged = workspace.join(STAGED);
        if staged.exists() {
            fs::rename(&staged, directory.join(uuid::Uuid::new_v4().to_string()))?;
        }
        Ok(())
    }

    fn open_owned(
        workspace: &Path,
        max_size: u64,
        donor_dir: PathBuf,
        owner: impl FnOnce(&Path) -> Result<Arc<KernelLease>>,
    ) -> Result<Self> {
        ensure!(
            cfg!(any(target_os = "linux", target_os = "macos")),
            "local execution state requires Linux or macOS; disable local execution state on this host"
        );
        ensure!(
            max_size > 0,
            "local execution state requires a positive max_size disk budget"
        );
        let workspace = workspace.canonicalize()?;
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
        let owner = owner(&workspace)?;
        let root = workspace.join(".struo/local-execution-state");
        for directory in [
            &root,
            &root.join("data"),
            &root.join("records"),
            &root.join("built"),
            &root.join("links"),
        ] {
            records::directory(directory)?;
        }
        let staged = workspace.join(STAGED);
        records::remove_data(&staged)?;
        records::directory(&staged)?;
        records::directory(&workspace.join(".struo/locks/local-execution-state"))?;
        let boot = records::boot()?;
        let root_identity = root_identity(&workspace)?;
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
        let entries = load_existing_entries(&root, &boot, &key)?;
        let built = load_built(&root.join("built"))?;
        let inner = Arc::new(Inner {
            workspace: workspace.clone(),
            root,
            donor_dir,
            key,
            boot,
            max_size,
            _owner: owner,
            ledger: Mutex::new(BudgetLedger::new(max_size, entries)),
            built: Mutex::new(built),
            released: tokio::sync::Notify::new(),
        });
        managers.insert(workspace, Arc::downgrade(&inner));
        let state = Self(inner);
        state.reserve(&mut state.0.ledger.lock().unwrap(), "", 0, false)?;
        Ok(state)
    }

    pub fn workspace_key(&self) -> Digest {
        self.0.key
    }

    /// Whether this checkout has resolved the step that owns `path` before.
    pub fn has_built(&self, path: &str) -> bool {
        family(path).is_ok_and(|family| self.0.built.lock().unwrap().contains(family))
    }

    /// Whether a command that uses `path` now would find state in it.
    pub fn has_state(&self, path: &str) -> bool {
        family(path).is_ok_and(|family| {
            records::read::<Record>(&self.record_path(family)).is_ok_and(|record| {
                record.ready
                    && record.workspace == self.0.key.to_string()
                    && record.boot == self.0.boot
            })
        })
    }

    /// Whether the budget holds `growth` more bytes without removing state.
    pub fn has_room(&self, growth: u64) -> bool {
        matches!(
            self.0
                .ledger
                .lock()
                .unwrap()
                .plan_reservation("", growth, false),
            ReservationStep::Fits { .. }
        )
    }

    /// Remember that this checkout resolved the step that owns `path`.
    pub fn mark_built(&self, path: &str) -> Result<()> {
        let family = family(path)?;
        let mut built = self.0.built.lock().unwrap();
        if !built.contains(family) {
            fs::File::create(self.0.root.join("built").join(family))?;
            built.insert(family.to_owned());
        }
        Ok(())
    }

    /// Return once it is clear that the state at `path` is held by a command that
    /// outlived its warm-up. That command writes nothing anyone reads, so a
    /// caller that can do without the state need not wait for it. One that
    /// outlived a build still writes the real outputs, and has to be waited for.
    pub async fn held_by_leftover_warm_up(&self, path: &str) {
        const POLL: std::time::Duration = std::time::Duration::from_millis(50);
        /// A killed command takes a moment to let go.
        const POLLS: u32 = 20;
        let mut held = 0;
        while held < POLLS {
            tokio::time::sleep(POLL).await;
            held = if self.warm_up_command_holds(path) {
                held + 1
            } else {
                0
            };
        }
    }

    fn warm_up_command_holds(&self, path: &str) -> bool {
        let Ok(family) = family(path) else {
            return false;
        };
        !self.0.ledger.lock().unwrap().is_active(family)
            && fs::read_link(self.0.root.join("links").join(family))
                .is_ok_and(|target| target == super::warm_up::outputs(&self.0.workspace))
            && lock_file(&self.lock_path(family))
                .map(|file| try_lock(&file, true))
                .is_ok_and(|locked| {
                    locked.is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock)
                })
    }

    /// Persist the dirty marker before returning a directory to its writer.
    /// Compatibility is opaque, bounded text, independent of source contents.
    /// When `portable` is true and this checkout has no ready compatible state,
    /// Struo seeds the directory from a committed compatible donor checkout on
    /// this host if one is available and idle.
    pub fn begin<'a>(
        &'a self,
        path: &'a str,
        compatibility: &'a str,
        estimated_growth_bytes: u64,
        portable: bool,
    ) -> futures::future::BoxFuture<'a, Result<LocalStateTransaction>> {
        Box::pin(async move {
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
                    let (transaction, should_seed) = state.begin_sync(
                        family.clone(),
                        compatibility.clone(),
                        estimated_growth_bytes,
                        portable,
                    )?;
                    if should_seed {
                        super::donors::seed(
                            &state,
                            &family,
                            &compatibility,
                            estimated_growth_bytes,
                        );
                    }
                    Ok::<_, anyhow::Error>(transaction)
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
                            tokio::time::timeout(std::time::Duration::from_millis(250), released)
                                .await;
                    }
                    Err(error) => return Err(error),
                }
            }
        })
    }

    fn begin_sync(
        &self,
        family: String,
        compatibility: String,
        growth: u64,
        portable: bool,
    ) -> Result<(LocalStateTransaction, bool)> {
        let mut ledger = self.0.ledger.lock().unwrap();
        ensure!(
            !ledger.is_active(&family),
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
            ledger.contains(&family) || ledger.len() < MAX_FAMILIES,
            "too many local state families; clear inactive state"
        );
        // Admit before marking the family dirty, so an attempt that waits for
        // budget keeps its retained state.
        let used = if reason.is_some() {
            0
        } else {
            records::usage(&path, 0)?
        };
        let previous = ledger.begin_active(family.clone(), used, now());
        if let Err(error) = self.reserve(&mut ledger, &family, growth, true) {
            ledger.restore_entry(&family, previous);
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
            // It says where the previous holder's outputs went.
            match fs::remove_file(self.0.root.join("links").join(&family)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into());
                }
                _ => {}
            }
            records::directory(&path)
        });
        if let Err(error) = prepared {
            if matches!(
                fs::symlink_metadata(&path),
                Err(io_error) if io_error.kind() == std::io::ErrorKind::NotFound
            ) {
                ledger.remove(&family);
            } else {
                ledger.finish_active(&family, false);
            }
            return Err(error);
        }
        ledger.set_active_growth(&family, growth);
        lease.activate();
        let should_seed = portable && reason.is_some();
        Ok((
            LocalStateTransaction {
                state: self.clone(),
                family,
                record,
                portable,
                lease: Some(lease),
            },
            should_seed,
        ))
    }

    fn reserve(
        &self,
        ledger: &mut BudgetLedger,
        family: &str,
        growth: u64,
        wait_for_writers: bool,
    ) -> Result<()> {
        for name in ledger.uncertain_families() {
            // Dropped attempts can have grown since their last recorded size.
            let _lease =
                KernelLease::acquire(&self.0.workspace, &self.lock_path(&name), false, true)?;
            let data_path = self.data_path(&name);
            if matches!(
                fs::symlink_metadata(&data_path),
                Err(io_error) if io_error.kind() == std::io::ErrorKind::NotFound
            ) {
                ledger.remove(&name);
                continue;
            }
            let used = records::usage(&data_path, 0)?;
            ledger.mark_measured(&name, used);
        }
        loop {
            match ledger.plan_reservation(family, growth, wait_for_writers) {
                ReservationStep::Fits { reserved_growth } => {
                    return super::capacity::check(
                        &self.0.root,
                        reserved_growth,
                        ledger.max_size(),
                    );
                }
                ReservationStep::WaitForWriters => return Err(BudgetBusy.into()),
                ReservationStep::Exceeded => {
                    anyhow::bail!(
                        "local execution state disk budget {} bytes cannot admit {growth} bytes growth for {family}; increase local_execution_state.max_size, clear inactive state, or disable local execution state",
                        ledger.max_size()
                    );
                }
                ReservationStep::Evict(victim) => {
                    let _lease = KernelLease::acquire(
                        &self.0.workspace,
                        &self.lock_path(&victim),
                        false,
                        true,
                    )?;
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
                    ledger.remove(&victim);
                }
            }
        }
    }

    pub(super) fn workspace_path(&self) -> &Path {
        &self.0.workspace
    }
    pub(super) fn donor_dir(&self) -> &Path {
        &self.0.donor_dir
    }
    pub(super) fn boot_id(&self) -> &str {
        &self.0.boot
    }
    pub(super) fn max_size(&self) -> u64 {
        self.0.max_size
    }
    pub(super) fn reserve_seed(&self, family: &str, bytes: u64) -> bool {
        let mut ledger = self.0.ledger.lock().unwrap();
        if !ledger.set_used(family, bytes) {
            return false;
        }
        if self.reserve(&mut ledger, family, 0, false).is_err() {
            ledger.set_used(family, 0);
            return false;
        }
        true
    }
    pub(super) fn set_seed_usage(&self, family: &str, bytes: u64) {
        self.0.ledger.lock().unwrap().set_used(family, bytes);
    }
    pub(super) fn data_path(&self, family: &str) -> PathBuf {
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

#[cfg(test)]
mod ledger_tests {
    use std::collections::BTreeMap;

    use super::{BudgetLedger, EntryState, ReservationStep};

    #[test]
    fn evicts_least_recently_touched_idle_families_and_skips_active_ones() {
        let mut ledger = BudgetLedger::new(
            100,
            BTreeMap::from([
                (
                    "oldest-active".into(),
                    EntryState::Active {
                        used: 30,
                        growth: 10,
                        touched: 1,
                    },
                ),
                (
                    "older-idle".into(),
                    EntryState::Idle {
                        used: 40,
                        touched: 2,
                    },
                ),
                (
                    "newer-idle".into(),
                    EntryState::Idle {
                        used: 30,
                        touched: 5,
                    },
                ),
            ]),
        );

        // Requesting 20 bytes for "target" exceeds 100 (40 + 40 + 30 + 20 = 130):
        // must evict "older-idle" (touched 2), never "oldest-active" (touched 1).
        assert_eq!(
            ledger.plan_reservation("target", 20, true),
            ReservationStep::Evict("older-idle".into())
        );
        ledger.remove("older-idle");
        // Now total = 30 + 10 + 30 + 20 = 90 <= 100, reserved growth = 10 + 20 = 30.
        assert_eq!(
            ledger.plan_reservation("target", 20, true),
            ReservationStep::Fits {
                reserved_growth: 30
            }
        );
    }

    #[test]
    fn distinguishes_waiting_for_active_writers_from_hard_budget_exceeded() {
        let mut ledger = BudgetLedger::new(100, BTreeMap::new());
        ledger.begin_active("writer-a".into(), 40, 1);
        ledger.set_active_growth("writer-a", 40);
        ledger.begin_active("writer-b".into(), 0, 2);

        // 50 bytes fits within max_size (100), blocked only by writer-a -> WaitForWriters.
        assert_eq!(
            ledger.plan_reservation("writer-b", 50, true),
            ReservationStep::WaitForWriters
        );
        // When wait_for_writers is false, the same request fails immediately.
        assert_eq!(
            ledger.plan_reservation("writer-b", 50, false),
            ReservationStep::Exceeded
        );
        // Growth above the entire budget fails immediately even with active writers.
        assert_eq!(
            ledger.plan_reservation("writer-b", 101, true),
            ReservationStep::Exceeded
        );
        // Overflow in total accounting does not falsely report Fits.
        assert_eq!(
            ledger.plan_reservation("writer-b", u64::MAX, true),
            ReservationStep::Exceeded
        );
    }

    #[test]
    fn uncommitted_release_marks_uncertain_until_remeasured() {
        let mut ledger = BudgetLedger::new(100, BTreeMap::new());
        ledger.begin_active("fam".into(), 10, 42);
        ledger.set_active_growth("fam", 25);
        assert_eq!(ledger.reserved_growth(), 25);

        // Dropping an uncommitted transaction clears growth and marks it Uncertain.
        ledger.finish_active("fam", false);
        assert_eq!(ledger.reserved_growth(), 0);
        assert_eq!(ledger.uncertain_families(), vec!["fam".to_owned()]);
        assert!(!ledger.is_active("fam"));

        // Re-measuring moves Uncertain -> Idle with the observed on-disk usage.
        ledger.mark_measured("fam", 60);
        assert!(ledger.uncertain_families().is_empty());
        assert_eq!(
            ledger.plan_reservation("other", 40, false),
            ReservationStep::Fits {
                reserved_growth: 40
            }
        );
        assert_eq!(
            ledger.plan_reservation("other", 41, false),
            ReservationStep::Evict("fam".into())
        );
    }

    #[test]
    fn committed_release_returns_directly_to_idle_with_measured_usage() {
        let mut ledger = BudgetLedger::new(100, BTreeMap::new());
        ledger.begin_active("fam".into(), 10, 7);
        ledger.set_active_growth("fam", 50);
        ledger.prepare_commit("fam", 35);
        assert_eq!(ledger.reserved_growth(), 0);
        assert!(ledger.is_active("fam"));

        ledger.finish_active("fam", true);
        assert!(ledger.uncertain_families().is_empty());
        assert!(!ledger.is_active("fam"));
        assert_eq!(
            ledger.plan_reservation("other", 65, false),
            ReservationStep::Fits {
                reserved_growth: 65
            }
        );
    }

    #[test]
    fn restore_entry_recovers_prior_state_and_removes_new_entries() {
        let mut ledger = BudgetLedger::new(
            100,
            BTreeMap::from([(
                "existing".into(),
                EntryState::Idle {
                    used: 60,
                    touched: 1,
                },
            )]),
        );
        let prior = ledger.begin_active("existing".into(), 0, 10);
        ledger.restore_entry("existing", prior);
        assert_eq!(
            ledger.plan_reservation("other", 50, false),
            ReservationStep::Evict("existing".into())
        );

        let absent = ledger.begin_active("brand-new".into(), 0, 11);
        assert!(ledger.contains("brand-new"));
        ledger.restore_entry("brand-new", absent);
        assert!(!ledger.contains("brand-new"));
    }
}
