//! Put a deferred output back on disk when the cache no longer holds it.
//!
//! A cache hit leaves its outputs in the cache and answers "can this be
//! reused" when it is probed. The bytes still have to be there when a later
//! action, a dependent target, or the end of the build restores them, and
//! eviction or a later action replacing the only on-disk copy can take them
//! away in between. Each action that ran or hit in this invocation is
//! remembered as the producer of its outputs, so a restore the cache confirms
//! is impossible runs that producer again instead of failing the build.
//!
//! Confirmed absence or a classified cache outage can take that path, but
//! only a recorded producer can reconstruct the exact expected bytes. An
//! outage never proves absence. Corruption, refusals, and local errors propagate.
//!
//! A repair is owned by the registry, not by whoever asked for it first: it
//! runs as its own task, every caller observes the same terminal answer, and a
//! caller that goes away leaves it running. A repair that ends without an
//! answer, runs out of time, or would wait on itself through a chain of other
//! repairs fails, and is never attempted again in the same invocation, so a
//! partially executed producer is not silently run a second time. The chain
//! of repairs one restore may need and the invocation's total re-executions
//! are bounded too.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use futures::future::{BoxFuture, FutureExt as _, Shared};
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{ResourcePool, ResourceRequest, RunEvent, RunEventBus, TargetResult};
use struo_frontend::analysis::DeclaredAction;

use super::legacy_outputs::{self, FingerprintKind};
use super::output_locks::{LockPlan, LockPlanCache, OutputLock};
use super::{restore_outputs, SourceDigestCache};

mod snapshot;
mod start_over;
pub(super) use snapshot::StoredAction;

/// The attempt a repair reports: the producer's first attempt was the run or
/// cache hit that recorded it.
const REPAIR_ATTEMPT: u32 = 2;

/// How much repairing one invocation may do.
#[derive(Clone, Copy, Debug)]
pub(in crate::analysis) struct RepairLimits {
    /// Producers one restore may run again in a chain, counting the
    /// producers of a re-executed producer's own missing inputs.
    pub(in crate::analysis) depth: usize,
    /// Re-executions the invocation may spend in total.
    pub(in crate::analysis) executions: usize,
    /// How long one repair may take before it fails, when bounded. A producer
    /// may legitimately take as long as it took the first time, so this is
    /// unbounded unless a caller asks otherwise.
    pub(in crate::analysis) deadline: Option<Duration>,
}

impl Default for RepairLimits {
    fn default() -> Self {
        Self {
            depth: 8,
            executions: 64,
            deadline: None,
        }
    }
}

/// The digest a cache operation confirmed is absent from every tier, if that
/// is what `error` reports.
pub(in crate::analysis) fn confirmed_missing_blob(error: &anyhow::Error) -> Option<Digest> {
    error.chain().find_map(|cause| {
        if let Some(struo_core::Error::Cas(struo_cas::Error::BlobNotFound(digest))) =
            cause.downcast_ref::<struo_core::Error>()
        {
            return Some(*digest);
        }
        match cause.downcast_ref::<struo_cas::Error>() {
            Some(struo_cas::Error::BlobNotFound(digest)) => Some(*digest),
            _ => None,
        }
    })
}

pub(in crate::analysis) fn can_recompute_output(error: &anyhow::Error) -> bool {
    confirmed_missing_blob(error).is_some()
        || error.chain().any(|cause| {
            if let Some(struo_core::Error::Cas(error)) = cause.downcast_ref::<struo_core::Error>() {
                return error.is_unavailable();
            }
            cause
                .downcast_ref::<struo_cas::Error>()
                .is_some_and(struo_cas::Error::is_unavailable)
        })
}

/// How one action produced its outputs, retained so it can run again and be
/// reported as the same action when it does.
pub(in crate::analysis) struct Producer {
    pub(super) target_id: String,
    pub(super) verb: String,
    pub(super) index: usize,
    pub(super) identifier: String,
    pub(super) report: ProducerReport,
    pub(super) action: StoredAction,
    /// Command setup run before the command, absent for built-in operations.
    pub(super) setup: Option<CommandSetup>,
    /// Outputs of other actions that must be on disk before it runs.
    pub(super) inputs: BTreeMap<String, Digest>,
    /// What it produced the time it was recorded.
    pub(super) outputs: BTreeMap<String, Digest>,
}

/// What the producer's own events carried, so its repair reports the same
/// action rather than unattributed work.
#[derive(Default)]
pub(in crate::analysis) struct ProducerReport {
    pub(super) reported: bool,
    pub(super) identifier: Option<String>,
    pub(super) display_name: Option<String>,
    pub(super) source_files: Vec<String>,
    pub(super) presentation: Option<struo_core::ActionPresentation>,
    pub(super) history: Option<struo_core::ActionHistoryKey>,
}

pub(in crate::analysis) struct CommandSetup {
    pub(super) arg_files: Vec<struo_frontend::analysis::DeclaredArgFile>,
    pub(super) clean_paths: Vec<String>,
    pub(super) create_dirs: Vec<String>,
    pub(super) cwd: Option<String>,
    /// The discovery the run honored. Its record is written by Struo after
    /// the command, so a repair has to write it again too.
    pub(super) input_discovery: Option<struo_frontend::analysis::DeclaredInputDiscovery>,
    pub(super) rewritten_inputs: Vec<String>,
}

#[derive(Clone)]
struct FingerprintEvidence {
    kind: FingerprintKind,
    producer: String,
}

type RepairOutcome = std::result::Result<(), RepairFailure>;

/// Why a producer could not run again, for every restore that waited for it.
#[derive(Clone, Debug)]
struct RepairFailure {
    message: String,
    lookup_may_recover: bool,
}

impl RepairFailure {
    fn new(error: &anyhow::Error) -> Self {
        Self {
            message: format!("{error:#}"),
            lookup_may_recover: lookup_may_recover(error),
        }
    }
}

impl std::fmt::Display for RepairFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RepairFailure {}

/// An output is gone, and only looking its action up again can bring it back.
#[derive(Debug)]
struct LookupNeeded(String);

impl std::fmt::Display for LookupNeeded {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for LookupNeeded {}

/// Whether looking every dependency up could get past `error`.
pub(in crate::analysis) fn lookup_may_recover(error: &anyhow::Error) -> bool {
    confirmed_missing_blob(error).is_some()
        || error.is::<LookupNeeded>()
        || error
            .downcast_ref::<RepairFailure>()
            .is_some_and(|failure| failure.lookup_may_recover)
}

/// Where repairs report themselves.
struct Reporting {
    bus: RunEventBus,
    workers: struo_session::bus_events::WorkerSlots,
}

/// Producers of the outputs this invocation has seen, shared by every target.
#[derive(Clone)]
pub(in crate::analysis) struct Producers {
    inner: Arc<ProducersInner>,
    /// Set for a build that may start over.
    first_run: Option<Arc<start_over::FirstRun>>,
}

/// Compiler state nobody asked for, opened when a command can first use it.
struct OptionalState {
    workspace: PathBuf,
    max_size: u64,
    opened: OnceLock<Option<struo_core::LocalExecutionState>>,
}

struct ProducersInner {
    snapshot_compressor: Mutex<Option<zstd::zstd_safe::CCtx<'static>>>,
    lock_plans: OnceLock<Arc<LockPlanCache>>,
    execution_lease: OnceLock<Arc<struo_core::WorkspaceExecutionLease>>,
    local_state: OnceLock<struo_core::LocalExecutionState>,
    optional_state: OnceLock<Arc<OptionalState>>,
    /// Targets that may keep compiler state, or depend on one that may.
    workspace_targets: Mutex<HashSet<String>>,
    /// Targets with a private result in this invocation, and those results'
    /// outputs. Only private steps add to them, before anything can read what
    /// they write.
    private_targets: Mutex<HashSet<String>>,
    private_outputs: Mutex<BTreeSet<String>>,
    state_owners: Mutex<HashMap<String, (String, usize)>>,
    by_output: Mutex<HashMap<(String, Digest), Arc<Producer>>>,
    /// The bytes each output path was last written with in this invocation,
    /// by cached and uncached actions alike, so a repair never puts back
    /// bytes a later action replaced.
    written: Mutex<HashMap<String, Digest>>,
    /// Actions whose sources changed while they ran, so their results were
    /// not stored and may not belong to their keys. Each has the digest that
    /// stands for it in the keys of later actions.
    unkeyed: Mutex<HashMap<Digest, Digest>>,
    verified_outputs: Mutex<BTreeMap<String, Digest>>,
    raw_files: Mutex<HashMap<(String, Digest), u32>>,
    fingerprints: Mutex<HashMap<(String, Digest), FingerprintEvidence>>,
    /// One repair per producer action, kept after it finishes so its answer
    /// is the answer for the rest of the invocation.
    repairs: Mutex<HashMap<Digest, Shared<BoxFuture<'static, RepairOutcome>>>>,
    /// Which repair is waiting on which, to refuse a wait that closes a cycle.
    waits: Mutex<WaitGraph>,
    remaining: AtomicUsize,
    limits: RepairLimits,
    reporting: OnceLock<Reporting>,
    executors: OnceLock<struo_core::ExecutorResources>,
    discovery_admission: Mutex<Option<struo_session::discovery_handoff::DiscoveryAdmission>>,
    execution: OnceLock<struo_core::RemoteExecution>,
    /// The bindings of targets that declare `exec_properties`, by target.
    placed: Mutex<HashMap<String, struo_core::RemoteExecution>>,
    remote_concurrency: OnceLock<usize>,
    /// Uncached producers that succeeded in this invocation, by action
    /// digest. Targets that declare the same action share one execution, as
    /// a native build graph shares one action between the targets that need
    /// it, instead of rewriting outputs another target may be reading. A
    /// declaration waits while the same action runs for another target.
    uncached: Mutex<HashMap<Digest, Arc<tokio::sync::Mutex<Option<ActionResult>>>>>,
    /// The invocation's secret broker, built when the first action that
    /// declares secrets starts, or why it could not be built.
    secrets: OnceLock<std::result::Result<Arc<struo_core::SecretBroker>, String>>,
    machines: struo_core::Machines,
    /// What each target's `restored::Commands` found, by target.
    restored: Mutex<HashMap<String, super::restored::Commands>>,
}

impl Default for Producers {
    fn default() -> Self {
        Self::with_limits(RepairLimits::default())
    }
}

impl Producers {
    pub(in crate::analysis) fn copy_fingerprints_from(&self, other: &Self) {
        let fingerprints = lock(&other.inner.fingerprints).clone();
        lock(&self.inner.fingerprints).extend(fingerprints);
        let admission = lock(&other.inner.discovery_admission).clone();
        if let Some(admission) = admission {
            self.set_discovery_admission(admission);
        }
    }

    pub(in crate::analysis) fn set_discovery_admission(
        &self,
        admission: struo_session::discovery_handoff::DiscoveryAdmission,
    ) {
        *lock(&self.inner.discovery_admission) = Some(admission);
    }

    pub(in crate::analysis) fn ensure_memory_admission(
        &self,
        host: &Arc<ResourcePool>,
        request: &ResourceRequest,
    ) -> Result<()> {
        if let Some(admission) = lock(&self.inner.discovery_admission).as_ref() {
            admission.ensure_fits(host, request)?;
        }
        Ok(())
    }

    /// Reserve this host for a machine. It asks for the size its commands are
    /// used to and gets what fits. Between two commands the graph may expand,
    /// so an expansion must always fit beside the machine. Twice that stays
    /// free at first, because the state this invocation retains grows.
    pub(in crate::analysis) async fn acquire_machine(
        &self,
        resources: &struo_core::ExecutorResources,
        request: &ResourceRequest,
    ) -> Result<struo_core::ExecutionPermit> {
        const ROOM: u64 = crate::analysis::scheduler::EXPANSION_MEMORY_BYTES;
        let mut request = request.clone();
        let capacity = lock(&self.inner.discovery_admission)
            .as_ref()
            .map(struo_session::discovery_handoff::DiscoveryAdmission::capacity);
        if let Some(capacity) = capacity {
            let most = capacity.saturating_sub(2 * ROOM);
            anyhow::ensure!(
                most > 0,
                "a machine needs more than {} bytes of memory, but only {capacity} are usable; increase --memory-limit",
                2 * ROOM
            );
            request.memory_bytes = request.memory_bytes.min(most);
        }
        Ok(resources.acquire_machine(&request, ROOM).await?)
    }

    pub(in crate::analysis) fn with_limits(limits: RepairLimits) -> Self {
        Self {
            inner: Arc::new(ProducersInner {
                snapshot_compressor: Mutex::new(None),
                lock_plans: OnceLock::new(),
                execution_lease: OnceLock::new(),
                local_state: OnceLock::new(),
                optional_state: OnceLock::new(),
                workspace_targets: Mutex::new(HashSet::new()),
                private_targets: Mutex::new(HashSet::new()),
                private_outputs: Mutex::new(BTreeSet::new()),
                state_owners: Mutex::new(HashMap::new()),
                by_output: Mutex::new(HashMap::new()),
                written: Mutex::new(HashMap::new()),
                unkeyed: Mutex::new(HashMap::new()),
                verified_outputs: Mutex::new(BTreeMap::new()),
                raw_files: Mutex::new(HashMap::new()),
                fingerprints: Mutex::new(HashMap::new()),
                repairs: Mutex::new(HashMap::new()),
                waits: Mutex::new(WaitGraph::default()),
                remaining: AtomicUsize::new(limits.executions),
                limits,
                reporting: OnceLock::new(),
                executors: OnceLock::new(),
                discovery_admission: Mutex::new(None),
                secrets: OnceLock::new(),
                machines: struo_core::Machines::default(),
                execution: OnceLock::new(),
                placed: Mutex::new(HashMap::new()),
                remote_concurrency: OnceLock::new(),
                uncached: Mutex::new(HashMap::new()),
                restored: Mutex::new(HashMap::new()),
            }),
            first_run: None,
        }
    }

    pub(in crate::analysis) fn set_execution(&self, execution: struo_core::RemoteExecution) {
        self.inner
            .execution
            .set(execution)
            .expect("execution is configured before graph work");
    }

    pub(in crate::analysis) fn set_local_reuse(
        &self,
        lease: Arc<struo_core::WorkspaceExecutionLease>,
        state: Option<struo_core::LocalExecutionState>,
    ) {
        let _ = self.inner.execution_lease.set(lease);
        if let Some(state) = state {
            let _ = self.inner.local_state.set(state);
        }
    }

    pub(in crate::analysis) fn execution_lease(
        &self,
    ) -> Option<Arc<struo_core::WorkspaceExecutionLease>> {
        self.inner.execution_lease.get().cloned()
    }

    pub(in crate::analysis) fn has_exclusive_execution_lease(&self) -> bool {
        self.inner
            .execution_lease
            .get()
            .is_some_and(|lease| lease.is_exclusive())
    }

    pub(in crate::analysis) fn invalidate_verified_outputs<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a str>,
    ) {
        let mut verified = lock(&self.inner.verified_outputs);
        if verified.is_empty() {
            return;
        }
        for raw in paths {
            let path = raw.trim_end_matches('/');
            for (end, _) in path.match_indices('/') {
                verified.remove(&path[..end]);
            }
            verified.remove(path);
            super::output_state::remove_descendants(&mut verified, path);
        }
    }

    pub(in crate::analysis) fn inherit_local_reuse(&self, prior: &Self) {
        if let Some(lease) = prior.inner.execution_lease.get() {
            self.set_local_reuse(Arc::clone(lease), prior.local_state().cloned());
        }
        if let Some(state) = prior.inner.optional_state.get() {
            let _ = self.inner.optional_state.set(Arc::clone(state));
        }
        lock(&self.inner.workspace_targets)
            .extend(lock(&prior.inner.workspace_targets).iter().cloned());
        lock(&self.inner.private_targets)
            .extend(lock(&prior.inner.private_targets).iter().cloned());
        lock(&self.inner.private_outputs)
            .extend(lock(&prior.inner.private_outputs).iter().cloned());
    }

    pub(in crate::analysis) fn local_state(&self) -> Option<&struo_core::LocalExecutionState> {
        self.inner.local_state.get()
    }

    pub(in crate::analysis) fn set_optional_state(&self, workspace: &Path, max_size: u64) {
        let _ = self.inner.optional_state.set(Arc::new(OptionalState {
            workspace: workspace.to_path_buf(),
            max_size,
            opened: OnceLock::new(),
        }));
    }

    /// Whether builds of this workspace keep state the way a warm-up does.
    pub(super) fn state_is_optional(&self) -> bool {
        self.inner.optional_state.get().is_some()
    }

    /// State for a command that also builds without it. `None` when another
    /// process has it or it can't be opened, so the command runs without.
    pub(super) fn optional_state(&self) -> Option<&struo_core::LocalExecutionState> {
        self.local_state().or_else(|| {
            let state = self.inner.optional_state.get()?;
            state
                .opened
                .get_or_init(|| {
                    struo_core::LocalExecutionState::open_if_idle(&state.workspace, state.max_size)
                        .unwrap_or_else(|error| {
                            tracing::warn!(error = %format!("{error:#}"), "building without local execution state");
                            None
                        })
                })
                .as_ref()
        })
    }

    pub(in crate::analysis) fn mark_workspace_target(&self, target: &str) {
        lock(&self.inner.workspace_targets).insert(target.to_string());
    }

    pub(in crate::analysis) fn workspace_target(&self, target: &str) -> bool {
        lock(&self.inner.workspace_targets).contains(target)
    }

    pub(super) fn register_state_owner(
        &self,
        path: &str,
        target: &str,
        index: usize,
    ) -> Result<()> {
        let mut owners = lock(&self.inner.state_owners);
        let owner = (target.to_owned(), index);
        anyhow::ensure!(
            owners.get(path).is_none_or(|prior| prior == &owner),
            "local_state family is already owned by another action in this invocation"
        );
        owners.insert(path.to_owned(), owner);
        Ok(())
    }

    pub(in crate::analysis) fn mark_private<'a>(
        &self,
        target: &str,
        outputs: impl IntoIterator<Item = &'a String>,
    ) {
        self.mark_workspace_target(target);
        lock(&self.inner.private_targets).insert(target.to_string());
        lock(&self.inner.private_outputs).extend(outputs.into_iter().cloned());
    }

    pub(super) fn restored(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, super::restored::Commands>> {
        lock(&self.inner.restored)
    }

    pub(in crate::analysis) fn private_target(&self, target: &str) -> bool {
        lock(&self.inner.private_targets).contains(target)
    }

    pub(in crate::analysis) fn has_private_targets(&self) -> bool {
        !lock(&self.inner.private_targets).is_empty()
    }

    pub(in crate::analysis) fn private_output(&self, path: &str) -> bool {
        let outputs = lock(&self.inner.private_outputs);
        within(&outputs, path)
    }

    /// Whether the action can read a private output: one it names, one inside
    /// a directory it names, or, when it depends on the steps before it, any
    /// that its target wrote.
    pub(super) fn reads_private(&self, target: &str, declared: &DeclaredAction) -> bool {
        if declared.depends_on_prior_actions && self.private_target(target) {
            return true;
        }
        let outputs = lock(&self.inner.private_outputs);
        !outputs.is_empty()
            && declared.inputs.iter().any(|input| {
                let input = input.trim_end_matches('/');
                let children = format!("{input}/");
                within(&outputs, input)
                    || outputs
                        .range(children.clone()..)
                        .next()
                        .is_some_and(|output| output.starts_with(&children))
            })
    }

    /// Bound outstanding remote requests by what the execution service
    /// advertises instead of host CPU slots, which do not run remote work.
    pub(in crate::analysis) fn set_remote_concurrency(&self, count: usize) {
        let _ = self.inner.remote_concurrency.set(count);
    }

    pub(in crate::analysis) fn remote_concurrency(&self) -> Option<usize> {
        self.inner.remote_concurrency.get().copied()
    }

    /// Targets and actions that may be in flight: every action the host admits
    /// at once, counting those that reserve memory but no CPU slot, plus every
    /// remote request, so neither waits on local CPU slots.
    pub(in crate::analysis) fn max_parallel_work(&self, host: &struo_core::ResourcePool) -> usize {
        host.max_admitted_actions()
            .saturating_add(self.remote_concurrency().unwrap_or_default())
    }

    pub(in crate::analysis) fn execution(&self) -> Option<&struo_core::RemoteExecution> {
        self.inner.execution.get()
    }

    /// Keep where `target` runs, before its actions do. Without a provider
    /// that places work, this machine has to be the one the target asks for.
    pub(in crate::analysis) fn place(&self, target: &struo_frontend::GraphTarget) -> Result<()> {
        if target.exec_properties.is_empty() {
            return Ok(());
        }
        let local = || struo_core::RemoteExecution::provider("local");
        let binding = self
            .execution()
            .cloned()
            .unwrap_or_else(local)
            .with_exec_properties(&target.exec_properties);
        match struo_core::Executor::from_binding(&binding)? {
            struo_core::Executor::Local => {
                let host = struo_core::Platform::host();
                let platform = struo_core::requested_platform(&binding, &host);
                anyhow::ensure!(
                    platform == host,
                    "target `{}` runs on {platform}, but this machine is {host}; add `--remote` to run it on a provider that has {platform}",
                    target.label.id
                );
            }
            struo_core::Executor::Tuist | struo_core::Executor::Reapi => {
                lock(&self.inner.placed).insert(target.label.id.clone(), binding);
            }
            // The others run every command on the one kind of machine their
            // image or template provides, and would ignore the request.
            executor => {
                return Err(anyhow::Error::from(executor.unsupported("exec_properties"))
                    .context(format!("placing target `{}`", target.label.id)));
            }
        }
        Ok(())
    }

    /// Whether `target` chose its machine with `exec_properties`.
    pub(in crate::analysis) fn is_placed(&self, target: &str) -> bool {
        lock(&self.inner.placed).contains_key(target)
    }

    /// The binding `target`'s commands run with.
    pub(in crate::analysis) fn execution_for(
        &self,
        target: &str,
    ) -> Option<struo_core::RemoteExecution> {
        lock(&self.inner.placed)
            .get(target)
            .or_else(|| self.execution())
            .cloned()
    }

    /// Whether an action in this invocation read a secret. A result found
    /// by a secret's fingerprint depends on a credential the watcher can't
    /// see change, so its build must not be skipped on a later run.
    pub(in crate::analysis) fn read_secrets(&self) -> bool {
        self.inner.secrets.get().is_some()
    }

    /// The broker that hands this invocation's actions their secrets and
    /// reports each hand-over on the run's event bus. Built once, from this
    /// process's environment, the user configuration, and the root
    /// manifest's secret providers.
    pub(in crate::analysis) fn secret_broker(
        &self,
        workspace: &Path,
    ) -> std::result::Result<Arc<struo_core::SecretBroker>, String> {
        self.inner
            .secrets
            .get_or_init(|| {
                let xdg = struo_core::Xdg::from_env();
                let user_config = xdg.config_home.join("struo").join("config.toml");
                let user_sources =
                    struo_frontend::user_secret_sources(&user_config).map_err(|error| {
                        format!(
                            "reading secret sources from {}: {error:#}",
                            user_config.display()
                        )
                    })?;
                let providers =
                    struo_frontend::load_secret_providers(workspace).map_err(|error| {
                        format!("reading secret providers from the root manifest: {error:#}")
                    })?;
                let key_env = struo_frontend::load_secret_fingerprint_key_env(workspace).map_err(
                    |error| {
                        format!("reading `secret_fingerprints` from the root struo.star: {error:#}")
                    },
                )?;
                let shared_key = key_env
                    .clone()
                    .and_then(|name| std::env::var_os(&name).map(|key| (name, key)));
                let fingerprinter = if let Some((name, key)) = shared_key {
                    struo_core::Fingerprinter::shared(key.as_encoded_bytes())
                        .map_err(|error| format!("`{name}`: {error}"))?
                } else {
                    let path = xdg.state_home.join("struo").join("secret-fingerprint-key");
                    struo_core::Fingerprinter::machine(&path).map_err(|error| {
                        format!(
                            "reading this machine's fingerprint key at {}: {error}",
                            path.display()
                        )
                    })?
                };
                let bus = self
                    .inner
                    .reporting
                    .get()
                    .map(|reporting| reporting.bus.clone());
                Ok(Arc::new(struo_core::SecretBroker::new(
                    struo_core::SecretEnvironment {
                        // Sources and the commands they run never see the
                        // fingerprint key.
                        environment: std::env::vars_os()
                            .filter(|(name, _)| key_env.as_deref() != name.to_str())
                            .collect(),
                        user_sources,
                        excluded_dirs: vec![workspace.to_path_buf()],
                        providers: Arc::new(providers),
                        fingerprinter,
                    },
                    bus,
                )))
            })
            .clone()
    }

    /// Report repairs on `bus`, taking lanes from `workers`. The first
    /// reporter registered for the invocation is kept.
    pub(in crate::analysis) fn report_to(
        &self,
        bus: Option<&RunEventBus>,
        workers: &struo_session::bus_events::WorkerSlots,
    ) {
        if let Some(bus) = bus {
            let _ = self.inner.reporting.set(Reporting {
                bus: bus.clone(),
                workers: workers.clone(),
            });
        }
    }

    /// Reports a command's output under `target_id` as it is written, or
    /// `None` when nothing listens to this invocation.
    pub(super) fn output_of(
        &self,
        target_id: &str,
    ) -> Option<Arc<struo_session::bus_events::BusOutputObserver>> {
        let reporting = self.inner.reporting.get()?;
        Some(struo_session::bus_events::BusOutputObserver::new(
            reporting.bus.clone(),
            target_id,
        ))
    }

    /// Run an uncached action once per invocation, or return the result of
    /// the identical action that already succeeded while every output it
    /// recorded is still on disk unchanged. A failed run is not remembered,
    /// so it fails every target that declares it.
    pub(super) async fn run_uncached_once<F, Fut>(
        &self,
        workspace: &Path,
        digest: Digest,
        run: F,
    ) -> Result<ActionResult>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<ActionResult>>,
    {
        let cell = Arc::clone(lock(&self.inner.uncached).entry(digest).or_default());
        let mut slot = cell.lock().await;
        if let Some(result) = slot.take() {
            let outputs = result
                .outputs
                .iter()
                .map(|(path, digest)| (workspace.join(path), *digest))
                .collect::<Vec<_>>();
            let unchanged = tokio::task::spawn_blocking(move || {
                outputs
                    .iter()
                    .all(|(path, digest)| struo_core::existing_output_matches_digest(path, *digest))
            })
            .await?;
            if unchanged {
                *slot = Some(result.clone());
                return Ok(result);
            }
        }
        let result = run().await?;
        if result.exit_code == 0 {
            *slot = Some(result.clone());
        }
        Ok(result)
    }

    pub(in crate::analysis) fn record(&self, producer: Producer) {
        if producer.outputs.is_empty() {
            return;
        }
        let producer = Arc::new(producer);
        let mut by_output = lock(&self.inner.by_output);
        for (path, digest) in &producer.outputs {
            by_output.insert((path.clone(), *digest), Arc::clone(&producer));
        }
    }

    pub(in crate::analysis) fn note_written(&self, outputs: &BTreeMap<String, Digest>) {
        let mut written = lock(&self.inner.written);
        for (path, digest) in outputs {
            written.insert(path.clone(), *digest);
        }
    }

    pub(super) fn note_unkeyed(&self, action: Digest, later_key: Digest) {
        lock(&self.inner.unkeyed)
            .entry(action)
            .and_modify(|known| {
                // Two runs of the action found different changes, and a later
                // action can follow either.
                if *known != later_key {
                    *known = struo_core::unrepeatable_digest();
                }
            })
            .or_insert(later_key);
    }

    pub(super) fn later_key(&self, action: Digest) -> Option<Digest> {
        lock(&self.inner.unkeyed).get(&action).copied()
    }

    /// A path the producer would write again, as an input it restores or an
    /// output it produces, that a later action replaced with other bytes.
    fn superseded_path<'p>(&self, producer: &'p Producer) -> Option<&'p str> {
        let written = lock(&self.inner.written);
        producer
            .inputs
            .iter()
            .chain(&producer.outputs)
            .find(|(path, digest)| written.get(*path).is_some_and(|latest| latest != *digest))
            .map(|(path, _)| path.as_str())
    }

    pub(in crate::analysis) fn log_paths(&self) -> Vec<String> {
        lock(&self.inner.by_output)
            .values()
            .flat_map(|producer| producer.action.log_paths.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(super) fn record_raw_file(&self, path: &str, digest: Digest, mode: u32) {
        lock(&self.inner.raw_files).insert((path.to_owned(), digest), mode);
    }

    pub(super) fn raw_files(&self, generated: &BTreeMap<String, Digest>) -> BTreeMap<String, u32> {
        let raw = lock(&self.inner.raw_files);
        if raw.is_empty() {
            return BTreeMap::new();
        }
        generated
            .iter()
            .filter_map(|(path, digest)| Some((path.clone(), *raw.get(&(path.clone(), *digest))?)))
            .collect()
    }

    pub(in crate::analysis) fn record_fingerprint(
        &self,
        path: &str,
        digest: Digest,
        kind: FingerprintKind,
        producer: &str,
    ) {
        // Later raw files can equal manifest bytes while earlier readers still need the tree.
        lock(&self.inner.fingerprints)
            .entry((path.to_string(), digest))
            .or_insert_with(|| FingerprintEvidence {
                kind,
                producer: producer.to_string(),
            });
    }

    pub(super) async fn verify_fingerprints(
        &self,
        workspace: &Path,
        result: &ActionResult,
        lease: &struo_core::ExecutionPermit,
    ) -> Result<Vec<String>> {
        let fingerprints = {
            let known = lock(&self.inner.fingerprints);
            result
                .outputs
                .iter()
                .filter_map(|(path, digest)| {
                    known
                        .get(&(path.clone(), *digest))
                        .map(|evidence| (path.clone(), *digest, evidence.clone()))
                })
                .collect::<Vec<_>>()
        };
        let mut verified = Vec::with_capacity(fingerprints.len());
        for (path, digest, evidence) in fingerprints {
            legacy_outputs::verify(workspace, &path, digest, evidence.kind, lease)
                .await
                .with_context(|| {
                    format!(
                        "verifying output `{path}` of uncached action `{}`",
                        evidence.producer
                    )
                })?;
            verified.push(path);
        }
        Ok(verified)
    }

    pub(in crate::analysis) fn has_fingerprint(&self, path: &str, digest: Digest) -> bool {
        self.has_any_fingerprint([(path, digest)])
    }

    pub(in crate::analysis) fn has_fingerprints(&self) -> bool {
        !lock(&self.inner.fingerprints).is_empty()
    }

    pub(in crate::analysis) fn has_any_fingerprint<'a>(
        &self,
        inputs: impl IntoIterator<Item = (&'a str, Digest)>,
    ) -> bool {
        let fingerprints = lock(&self.inner.fingerprints);
        !fingerprints.is_empty()
            && inputs
                .into_iter()
                .any(|(path, digest)| fingerprints.contains_key(&(path.to_owned(), digest)))
    }

    /// The machines this invocation's commands share.
    pub(in crate::analysis) fn machines(&self) -> &struo_core::Machines {
        &self.inner.machines
    }

    pub fn executors(&self, host: &Arc<ResourcePool>) -> Result<&struo_core::ExecutorResources> {
        // ExecutorResources reserves 16 MiB for host-only materialization.
        self.ensure_memory_admission(host, &ResourceRequest::new(1, 16 * 1024 * 1024))?;
        let executors = self.inner.executors.get_or_init(|| {
            let resources = struo_core::ExecutorResources::new(Arc::clone(host));
            match self.inner.remote_concurrency.get() {
                Some(count) => resources.with_remote_concurrency(*count),
                None => resources,
            }
        });
        anyhow::ensure!(
            Arc::ptr_eq(executors.host(), host),
            "graph admission pool changed after work started"
        );
        Ok(executors)
    }

    fn producer_of(&self, path: &str, digest: Digest) -> Option<Arc<Producer>> {
        lock(&self.inner.by_output)
            .get(&(path.to_string(), digest))
            .cloned()
    }

    fn validate_zip_outputs(
        &self,
        workspace: &Path,
        outputs: &BTreeMap<String, Digest>,
    ) -> Result<()> {
        for (path, digest) in outputs {
            if let Some(producer) = self.producer_of(path, *digest) {
                if let Some((source, destination)) = producer.action.zip_paths.as_deref() {
                    struo_core::validate_local_zip_paths(workspace, source, destination)?;
                }
            }
        }
        Ok(())
    }

    fn spend_repair(&self) -> bool {
        self.inner
            .remaining
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |remaining| {
                remaining.checked_sub(1)
            })
            .is_ok()
    }

    /// Record that the repair of `waiter` waits on the repair of `awaited`,
    /// refusing the wait when `awaited` already waits on `waiter`.
    fn begin_wait(&self, waiter: Digest, awaited: Digest) -> Result<WaitEdge> {
        let mut waits = lock(&self.inner.waits);
        if !waits.try_insert(waiter, awaited) {
            anyhow::bail!(
                "recovering action {waiter} needs action {awaited} to run again, which itself \
                 needs {waiter}; the recorded producers form a cycle"
            );
        }
        Ok(WaitEdge {
            producers: self.clone(),
            waiter,
            awaited,
        })
    }
}

/// Whether `outputs` holds `path` or a directory around it.
fn within(outputs: &BTreeSet<String>, path: &str) -> bool {
    Path::new(path)
        .ancestors()
        .filter_map(Path::to_str)
        .any(|path| outputs.contains(path))
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct WaitGraph {
    edges: HashMap<Digest, HashMap<Digest, usize>>,
}

impl WaitGraph {
    fn try_insert(&mut self, waiter: Digest, awaited: Digest) -> bool {
        if waiter == awaited || self.reaches(awaited, waiter) {
            return false;
        }
        *self
            .edges
            .entry(waiter)
            .or_default()
            .entry(awaited)
            .or_default() += 1;
        true
    }

    fn remove(&mut self, waiter: Digest, awaited: Digest) {
        if let Some(awaited_counts) = self.edges.get_mut(&waiter) {
            if let Some(count) = awaited_counts.get_mut(&awaited) {
                *count -= 1;
                if *count == 0 {
                    awaited_counts.remove(&awaited);
                }
            }
            if awaited_counts.is_empty() {
                self.edges.remove(&waiter);
            }
        }
    }

    fn reaches(&self, from: Digest, to: Digest) -> bool {
        let mut stack = vec![from];
        let mut seen = HashSet::new();
        while let Some(next) = stack.pop() {
            if next == to {
                return true;
            }
            if seen.insert(next) {
                stack.extend(
                    self.edges
                        .get(&next)
                        .into_iter()
                        .flat_map(HashMap::keys)
                        .copied(),
                );
            }
        }
        false
    }
}

struct WaitEdge {
    producers: Producers,
    waiter: Digest,
    awaited: Digest,
}

impl Drop for WaitEdge {
    fn drop(&mut self) {
        lock(&self.producers.inner.waits).remove(self.waiter, self.awaited);
    }
}

/// What restoring with repair needs to run a producer again.
#[derive(Clone, Copy)]
pub(in crate::analysis) struct Repair<'a> {
    pub(in crate::analysis) workspace: &'a Path,
    pub(in crate::analysis) cache: &'a CacheProvider,
    pub(in crate::analysis) source_digest_cache: Option<&'a SourceDigestCache>,
    pub(in crate::analysis) resources: &'a Arc<ResourcePool>,
    pub(in crate::analysis) producers: &'a Producers,
}

/// The same, owned, for a repair task that outlives the restore that
/// started it.
pub(in crate::analysis) struct RepairEnv {
    workspace: PathBuf,
    cache: CacheProvider,
    source_digest_cache: Option<SourceDigestCache>,
    resources: Arc<ResourcePool>,
    producers: Producers,
}

impl RepairEnv {
    pub(in crate::analysis) fn repair(&self) -> Repair<'_> {
        Repair {
            workspace: &self.workspace,
            cache: &self.cache,
            source_digest_cache: self.source_digest_cache.as_ref(),
            resources: &self.resources,
            producers: &self.producers,
        }
    }
}

impl Repair<'_> {
    pub(super) fn has_repairs(&self) -> bool {
        !lock(&self.producers.inner.repairs).is_empty()
    }

    /// Restore `result`, running the producer of any output whose bytes the
    /// cache confirms are gone.
    ///
    /// Must not be called while holding an admission permit: a producer that
    /// runs again needs one of its own.
    pub(in crate::analysis) async fn restore(&self, result: &ActionResult) -> Result<()> {
        self.restore_at(result, 0, None).await
    }

    pub(in crate::analysis) fn owned(&self) -> RepairEnv {
        RepairEnv {
            workspace: self.workspace.to_path_buf(),
            cache: self.cache.clone(),
            source_digest_cache: self.source_digest_cache.cloned(),
            resources: Arc::clone(self.resources),
            producers: self.producers.clone(),
        }
    }

    #[allow(clippy::too_many_lines)]
    async fn restore_attempt(&self, result: &ActionResult) -> Result<()> {
        let resources = self.producers.executors(self.resources)?;
        let exclusive_workspace = self.producers.has_exclusive_execution_lease();
        if let Some(cache) = self.source_digest_cache {
            let unverified = if exclusive_workspace {
                let verified = lock(&self.producers.inner.verified_outputs);
                let mut missing = BTreeMap::new();
                for (path, digest) in &result.outputs {
                    if self.producers.has_fingerprint(path, *digest)
                        || verified.get(path) != Some(digest)
                    {
                        missing.insert(path.clone(), *digest);
                    }
                }
                if missing.is_empty() {
                    return Ok(());
                }
                Some(missing)
            } else {
                None
            };
            let check_outputs = unverified.as_ref().unwrap_or(&result.outputs);
            let plans = self
                .producers
                .inner
                .lock_plans
                .get_or_init(|| LockPlanCache::new(Arc::clone(resources.host())));
            let batches = if exclusive_workspace {
                vec![check_outputs.clone()]
            } else {
                struo_core::validation_batches(check_outputs)
            };
            let mut matches = true;
            for batch in &batches {
                let validation_slots = if exclusive_workspace {
                    None
                } else {
                    Some(
                        struo_core::reserve_validation_locks(batch.keys().map(String::as_str))
                            .await,
                    )
                };
                matches = with_output_locks_and_permit(
                    validation_slots,
                    || {
                        if exclusive_workspace {
                            plans.open_shared_in_process(self.workspace, batch)
                        } else {
                            plans.open_shared(self.workspace, batch)
                        }
                    },
                    Digest::of_bytes(b"output-validation"),
                    || resources.acquire_materialization(),
                    |lease| async move {
                        let _lease = lease;
                        self.producers.validate_zip_outputs(self.workspace, batch)?;
                        Ok(batch.iter().all(|(path, digest)| {
                            !self.producers.has_fingerprint(path, *digest)
                                && cache.output_matches(self.workspace, path, *digest)
                        }))
                    },
                )
                .await?;
                if !matches {
                    break;
                }
            }
            if matches {
                if exclusive_workspace {
                    let mut verified = lock(&self.producers.inner.verified_outputs);
                    for (path, digest) in check_outputs {
                        verified.insert(path.clone(), *digest);
                    }
                }
                return Ok(());
            }
        }
        self.producers
            .invalidate_verified_outputs(result.outputs.keys().map(String::as_str));
        with_action_lock_and_permit(
            self.workspace,
            Digest::of_bytes(b"output-restoration"),
            result.outputs.keys().map(String::as_str),
            &ResourceRequest::default(),
            || resources.acquire_materialization(),
            |lease| async move {
                self.producers
                    .validate_zip_outputs(self.workspace, &result.outputs)?;
                let fingerprints = self
                    .producers
                    .verify_fingerprints(self.workspace, result, &lease)
                    .await?;
                let mut restorable = result.clone();
                for path in fingerprints {
                    restorable.outputs.remove(&path);
                }
                if restorable.outputs.is_empty() {
                    return Ok(());
                }
                let mut local = restorable.clone();
                local
                    .outputs
                    .retain(|path, _| self.producers.private_output(path));
                restorable
                    .outputs
                    .retain(|path, _| !self.producers.private_output(path));
                if !local.outputs.is_empty() {
                    restore_outputs(
                        self.workspace,
                        &self.cache.local_tier(),
                        &local,
                        self.source_digest_cache,
                        lease.clone(),
                    )
                    .await?;
                }
                if restorable.outputs.is_empty() {
                    return Ok(());
                }
                restore_outputs(
                    self.workspace,
                    self.cache,
                    &restorable,
                    self.source_digest_cache,
                    lease,
                )
                .await
            },
        )
        .await
    }

    /// `waiter` is the repair this restore runs inside, if any.
    fn restore_at<'s>(
        &'s self,
        result: &'s ActionResult,
        depth: usize,
        waiter: Option<Digest>,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 's>> {
        Box::pin(async move {
            let error = match self.restore_attempt(result).await {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            if !can_recompute_output(&error) {
                return Err(error);
            }
            for (path, digest) in &result.outputs {
                let single = single_output(path, *digest);
                let error = match self.restore_attempt(&single).await {
                    Ok(()) => continue,
                    Err(error) => error,
                };
                if !can_recompute_output(&error) {
                    return Err(error);
                }
                let missing = confirmed_missing_blob(&error);
                let Some(producer) = self.producers.producer_of(path, *digest) else {
                    return Err(error.context(LookupNeeded(format!(
                        "output `{path}` could not be restored and no action in this build \
                         recorded producing it; run the build again to produce it"
                    ))));
                };
                tracing::warn!(
                    output = %path,
                    blob = %digest,
                    confirmed_missing = missing.is_some(),
                    error = %error,
                    target = %producer.target_id,
                    action_index = producer.index,
                    identifier = %producer.identifier,
                    depth,
                    "deferred output could not be restored; running its recorded producer again"
                );
                self.repair(&producer, depth, waiter)
                    .await
                    .with_context(|| {
                        format!(
                            "running action {} for {} ({}) again to recover `{path}`",
                            producer.index, producer.target_id, producer.identifier
                        )
                    })?;
                self.restore_attempt(&single)
                    .await
                    .with_context(|| format!("restoring `{path}` after running its producer"))?;
            }
            Ok(())
        })
    }

    async fn repair(
        &self,
        producer: &Arc<Producer>,
        depth: usize,
        waiter: Option<Digest>,
    ) -> Result<()> {
        let limits = self.producers.inner.limits;
        if depth >= limits.depth {
            anyhow::bail!(
                "recovering missing outputs needed more than {} producers in a chain",
                limits.depth
            );
        }
        let digest = producer.action.digest;
        let _edge = waiter
            .map(|waiter| self.producers.begin_wait(waiter, digest))
            .transpose()?;
        let repair = lock(&self.producers.inner.repairs)
            .entry(digest)
            .or_insert_with(|| self.spawn_repair(Arc::clone(producer), depth))
            .clone();
        repair.await.map_err(anyhow::Error::new)
    }

    fn spawn_repair(
        &self,
        producer: Arc<Producer>,
        depth: usize,
    ) -> Shared<BoxFuture<'static, RepairOutcome>> {
        let env = self.owned();
        let digest = producer.action.digest;
        let task = tokio::spawn(async move {
            let repair = env.repair();
            if !repair.producers.spend_repair() {
                return Err(RepairFailure::new(&anyhow::anyhow!(
                    "this build already ran {} actions again to recover missing cache content; \
                     the cache is losing content faster than it can be repaired",
                    repair.producers.inner.limits.executions
                )));
            }
            let rerun = repair.rerun(&producer, depth);
            let outcome = match repair.producers.inner.limits.deadline {
                Some(deadline) => match tokio::time::timeout(deadline, rerun).await {
                    Ok(outcome) => outcome,
                    Err(_) => Err(anyhow::anyhow!(
                        "running the producer again did not finish within {deadline:?}"
                    )),
                },
                None => rerun.await,
            };
            outcome.map_err(|error| RepairFailure::new(&error))
        });
        async move {
            task.await.unwrap_or_else(|error| {
                Err(RepairFailure::new(&anyhow::anyhow!(
                    "running action {digest} again ended without an answer ({error}); it may \
                     have partially run, so it is not attempted again"
                )))
            })
        }
        .boxed()
        .shared()
    }

    #[allow(clippy::too_many_lines)]
    async fn rerun(&self, producer: &Producer, depth: usize) -> Result<()> {
        let digest = producer.action.digest;
        let (action, sources) = producer.action.load()?;
        let action = &action;
        if matches!(action, struo_core::Action::FetchResponse { .. }) {
            return Err(LookupNeeded(
                "retained observation is missing output content; recover the original cache blobs or change refresh_identity to acquire a new observation".into(),
            )
            .into());
        }
        anyhow::ensure!(
            !producer
                .outputs
                .keys()
                .any(|path| self.producers.private_output(path)),
            "workspace output for {} was evicted; run the build again to regenerate it under its managed state lease",
            producer.target_id
        );
        if let Some(path) = self.producers.superseded_path(producer) {
            anyhow::bail!(
                "running it again would overwrite `{path}`, which a later action in this build \
                 replaced; run the build again to produce the missing output"
            );
        }
        if !producer.inputs.is_empty() {
            self.restore_at(
                &ActionResult {
                    exit_code: 0,
                    stdout: None,
                    stderr: None,
                    outputs: producer.inputs.clone(),
                },
                depth + 1,
                Some(digest),
            )
            .await
            .context("restoring the producer's inputs")?;
        }
        let reporting = self.producers.inner.reporting.get();
        let resources = self.producers.executors(self.resources)?;
        let executor = struo_core::resolve_executor(action)?;
        if executor.resource_domain() == struo_core::ResourceDomain::Host {
            self.producers
                .ensure_memory_admission(self.resources, action.resource_request())?;
        }
        let clean_paths = producer.setup.iter().flat_map(|setup| &setup.clean_paths);
        let paths = producer.outputs.keys().chain(clean_paths);
        if let Some(cache) = self.source_digest_cache {
            cache.forget_outputs(paths.clone().map(String::as_str));
        }
        let result = with_action_lock_and_permit(
            self.workspace,
            digest,
            paths.map(String::as_str),
            action.resource_request(),
            || resources.acquire(executor, action.resource_request()),
            |lease| async move {
                let attempt = match reporting {
                    Some(reporting) => Some(AttemptReport::start(reporting, producer).await),
                    None => None,
                };
                let outcome = async {
                    let setup = producer.setup.as_ref();
                    let discovery = setup.and_then(|setup| setup.input_discovery.as_ref());
                    let digests = self.source_digest_cache;
                    let check = super::source_check::begin_again(
                        self.workspace,
                        self.cache,
                        digests,
                        producer,
                        sources,
                        &lease,
                    )
                    .await?;
                    self.prepare_rerun(producer, action, &lease).await?;
                    let reading = discovery
                        .map(|discovery| {
                            super::discovered_inputs::begin(
                                self.workspace,
                                self.source_digest_cache,
                                discovery,
                            )
                        })
                        .transpose()?;
                    let mut result = super::provider::execute(
                        action,
                        self.workspace,
                        self.cache,
                        None,
                        lease.clone(),
                        setup.map_or(&[], |setup| setup.clean_paths.as_slice()),
                        setup.map_or(&[], |setup| setup.create_dirs.as_slice()),
                        setup.map_or(&[], |setup| setup.arg_files.as_slice()),
                        struo_core::OutputCapture::Store,
                        false,
                        true,
                    )
                    .await?;
                    if let (0, Some(discovery), Some(reading)) =
                        (result.exit_code, discovery, &reading)
                    {
                        super::discovered_inputs::record(
                            self.workspace,
                            self.cache,
                            self.source_digest_cache,
                            setup.and_then(|setup| setup.cwd.as_deref()),
                            discovery,
                            reading,
                            &mut result,
                        )
                        .await
                        .context("recording the producer's discovered inputs")?;
                    }
                    let identity = (producer.target_id.as_str(), producer.identifier.as_str());
                    if result.exit_code == 0
                        && super::source_check::key_for_later_actions(
                            digests, check, digest, identity, &lease,
                        )
                        .await?
                            == digest
                        && super::discovered_inputs::cacheable(discovery, &result)
                    {
                        self.cache.put_action_result(&digest, &result).await?;
                    }
                    Ok::<_, anyhow::Error>(result)
                }
                .await;
                if let Some(attempt) = attempt {
                    attempt.finish(
                        producer,
                        digest,
                        outcome.as_ref().map_or(1, |result| result.exit_code),
                    );
                }
                outcome
            },
        )
        .await?;
        if result.exit_code != 0 {
            anyhow::bail!("the producer exited with status {}", result.exit_code);
        }
        if let Some(cache) = self.source_digest_cache {
            cache.record_outputs(&result, self.workspace);
        }
        let changed = producer
            .outputs
            .iter()
            .filter(|(path, digest)| result.outputs.get(*path) != Some(digest))
            .map(|(path, _)| path.as_str())
            .collect::<Vec<_>>();
        if !changed.is_empty() {
            anyhow::bail!(
                "the producer wrote different bytes than its cached result for {}; \
                 consumers were keyed on the cached bytes, so run the build again",
                changed.join(", ")
            );
        }
        Ok(())
    }

    async fn prepare_rerun(
        &self,
        producer: &Producer,
        action: &struo_core::Action,
        lease: &struo_core::ExecutionPermit,
    ) -> Result<()> {
        if let Some(setup) = producer.setup.as_ref() {
            if matches!(
                action,
                struo_core::Action::RunCommand {
                    sandbox: struo_core::SandboxMode::Off,
                    ..
                }
            ) && struo_core::resolve_executor(action)? == struo_core::Executor::Local
            {
                super::prepare_command_setup_admitted(
                    self.workspace,
                    &setup.clean_paths,
                    &setup.create_dirs,
                    lease,
                )
                .await?;
            }
            if !super::preparation::private_arg_files(action)? {
                super::preparation::write_args(self.workspace, &setup.arg_files, lease).await?;
            }
        }
        let outputs = producer.outputs.keys().cloned().collect::<Vec<_>>();
        super::preparation::output_parents(self.workspace, action, &outputs, lease).await
    }
}

/// The events of one repair attempt, reported as another attempt of the
/// producer's own action with its original identity, presentation, history,
/// and source files.
struct AttemptReport<'a> {
    bus: &'a RunEventBus,
    worker: struo_session::bus_events::WorkerGuard,
    started_at_ms: i64,
    started: Instant,
}

impl<'a> AttemptReport<'a> {
    async fn start(reporting: &'a Reporting, producer: &Producer) -> Self {
        let worker = reporting.workers.acquire().await;
        let started_at_ms = struo_session::bus_events::now_ms();
        if producer.report.reported {
            reporting.bus.publish(RunEvent::ActionAttemptStarted {
                at_epoch_ms: started_at_ms,
                target_id: producer.target_id.clone(),
                verb: producer.verb.clone(),
                action_index: action_index(producer),
                attempt: REPAIR_ATTEMPT,
                worker_id: worker.worker_id().to_string(),
            });
        }
        Self {
            bus: &reporting.bus,
            worker,
            started_at_ms,
            started: Instant::now(),
        }
    }

    fn finish(self, producer: &Producer, digest: Digest, exit_code: i32) {
        // Struo's own file plumbing is reported only when it fails, as on its
        // first attempt.
        if !producer.report.reported && exit_code == 0 {
            return;
        }
        let duration_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.bus.publish(RunEvent::ActionAttemptCompleted {
            at_epoch_ms: struo_session::bus_events::now_ms(),
            target_id: producer.target_id.clone(),
            verb: producer.verb.clone(),
            action_index: action_index(producer),
            attempt: REPAIR_ATTEMPT,
            result: if exit_code == 0 {
                TargetResult::Succeeded
            } else {
                TargetResult::Failed
            },
            exit_code,
            duration_ms: i64::try_from(duration_ms).unwrap_or(i64::MAX),
            was_cached: false,
        });
        let report = &producer.report;
        struo_session::bus_events::action_completed(
            self.bus,
            &producer.target_id,
            &producer.verb,
            action_index(producer),
            report.identifier.as_deref(),
            report.display_name.as_deref(),
            &report.source_files,
            report.presentation.as_ref(),
            report.history.as_ref(),
            duration_ms,
            false,
            exit_code,
            self.started_at_ms,
            self.worker.worker_id(),
            0,
            i64::try_from(duration_ms).unwrap_or(i64::MAX),
            &digest.to_string(),
            REPAIR_ATTEMPT,
        );
    }
}

fn action_index(producer: &Producer) -> u32 {
    u32::try_from(producer.index).unwrap_or(u32::MAX)
}

fn single_output(path: &str, digest: Digest) -> ActionResult {
    ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs: BTreeMap::from([(path.to_string(), digest)]),
    }
}

fn open_action_locks(
    plan: &LockPlan,
    in_flight: Option<Digest>,
    request: &ResourceRequest,
) -> Result<Vec<OutputLock>> {
    let mut locks = match in_flight {
        Some(key) => OutputLock::open_in_flight(key)?,
        None => Vec::new(),
    };
    locks.extend(plan.open()?);
    locks.extend(OutputLock::open_slots(request)?);
    Ok(locks)
}

/// Hold an action's locks and an admission permit together, never waiting for
/// one while holding the other.
///
/// Waiting for admission while holding the locks would stall every other
/// process waiting for the same action behind this one's queue position;
/// waiting for a lock while holding a permit or another lock would pin
/// capacity behind work that may already be done.
pub(super) async fn with_action_lock_and_permit<'a, T, A, Admit, F, Fut>(
    workspace: &Path,
    digest: Digest,
    outputs: impl IntoIterator<Item = &'a str>,
    request: &ResourceRequest,
    acquire: A,
    work: F,
) -> Result<T>
where
    A: Fn() -> Admit,
    Admit: Future<Output = struo_core::ExecutionPermit>,
    F: FnOnce(struo_core::ExecutionPermit) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let plan = LockPlan::new(
        workspace,
        digest,
        outputs,
        struo_core::OutputLockAccess::Write,
    )?;
    let slots = plan.reserve().await;
    let open = move || open_action_locks(&plan, None, request);
    with_output_locks_and_permit(Some(slots), open, digest, acquire, work).await
}

/// Like [`with_action_lock_and_permit`], and also waits while another Struo
/// process holds `in_flight`, the key of a run whose result `work` can reuse.
pub(super) async fn with_deduplicated_action_lock_and_permit<'a, T, A, Admit, F, Fut>(
    workspace: &Path,
    digest: Digest,
    in_flight: Digest,
    outputs: impl IntoIterator<Item = &'a str>,
    request: &ResourceRequest,
    acquire: A,
    work: F,
) -> Result<T>
where
    A: Fn() -> Admit,
    Admit: Future<Output = struo_core::ExecutionPermit>,
    F: FnOnce(struo_core::ExecutionPermit) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let plan = LockPlan::new(
        workspace,
        digest,
        outputs,
        struo_core::OutputLockAccess::Write,
    )?;
    let slots = plan.reserve().await;
    let open = move || open_action_locks(&plan, Some(in_flight), request);
    with_output_locks_and_permit(Some(slots), open, digest, acquire, work).await
}

/// Opens the lock files only once admitted, so work waiting for a permit
/// holds no descriptors and open locks stay bounded by admitted work.
async fn with_output_locks_and_permit<T, O, A, Admit, F, Fut>(
    slots: Option<tokio::sync::SemaphorePermit<'static>>,
    open: O,
    digest: Digest,
    acquire: A,
    work: F,
) -> Result<T>
where
    O: FnOnce() -> Result<Vec<OutputLock>>,
    A: Fn() -> Admit,
    Admit: Future<Output = struo_core::ExecutionPermit>,
    F: FnOnce(struo_core::ExecutionPermit) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let mut permit = acquire().await;
    let owner = Arc::new((open()?, slots));
    let locks = &owner.0;
    while let Some(busy) =
        try_lock_all(locks).with_context(|| format!("locking action {digest}"))?
    {
        drop(permit);
        wait_for_action_lock(&locks[busy], digest).await?;
        permit = acquire().await;
    }
    work(permit.with_lifetime_owner(Arc::clone(&owner))).await
}

/// Lock every file, or none of them and return the first one another holder
/// has.
fn try_lock_all(locks: &[OutputLock]) -> Result<Option<usize>> {
    for (index, lock) in locks.iter().enumerate() {
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                for held in &locks[..index] {
                    held.unlock()?;
                }
                return Ok(Some(index));
            }
            Err(std::fs::TryLockError::Error(error)) => {
                for held in &locks[..index] {
                    let _ = held.unlock();
                }
                return Err(error.into());
            }
        }
    }
    Ok(None)
}

async fn wait_for_action_lock(lock: &OutputLock, digest: Digest) -> Result<()> {
    loop {
        match lock.try_lock() {
            Ok(()) => {
                lock.unlock()
                    .with_context(|| format!("unlocking action {digest}"))?;
                return Ok(());
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(error) => {
                return Err(anyhow::Error::msg(error.to_string()))
                    .with_context(|| format!("locking action {digest}"));
            }
        }
    }
}

#[cfg(test)]
mod wait_graph_tests {
    use struo_cas::Digest;

    use super::WaitGraph;

    fn id(byte: u8) -> Digest {
        Digest::of_bytes(&[byte])
    }

    #[test]
    fn rejects_self_direct_and_transitive_cycles() {
        let mut graph = WaitGraph::default();
        let (a, b, c) = (id(1), id(2), id(3));

        assert!(!graph.try_insert(a, a));
        assert!(graph.try_insert(a, b));
        assert!(!graph.try_insert(b, a));
        assert!(graph.try_insert(b, c));
        assert!(!graph.try_insert(c, a));

        // Removing the edge that closes the path allows the reverse wait.
        graph.remove(b, c);
        assert!(graph.try_insert(c, a));
    }

    #[test]
    fn allows_diamonds_and_preserves_duplicate_wait_edges_until_last_release() {
        let mut graph = WaitGraph::default();
        let (a, b, c, d) = (id(1), id(2), id(3), id(4));

        // Diamond A -> B -> D and A -> C -> D is acyclic.
        assert!(graph.try_insert(a, b));
        assert!(graph.try_insert(a, c));
        assert!(graph.try_insert(b, d));
        assert!(graph.try_insert(c, d));
        assert!(!graph.try_insert(d, a));

        // Duplicate (A, B) edge keeps B reachable from A until both are removed.
        assert!(graph.try_insert(a, b));
        graph.remove(a, b);
        assert!(!graph.try_insert(b, a));
        graph.remove(a, b);
        assert!(graph.try_insert(b, a));
    }
}

#[cfg(test)]
mod tests;
