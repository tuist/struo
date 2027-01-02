//! Build a graph of targets from an embedding program.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use struo_cas::{Digest, ErrorKind};
use struo_core::{
    EvidenceCacheState, LogStream, RemoteExecution, ResourceLimits, ResourcePool, ResourceRequest,
    RunEvent, RunEventBus, SandboxMode, TargetResult,
};
use struo_engine::analysis::{known_changes, ActionExecutionFailure, BuildSession};
use struo_engine::verb::{build_outcome_record, ensure_verb, record_verb_run, run_target_verb};
use struo_engine::ResolvedConfiguration;
use struo_session::bus_events::BusOutputObserver;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

use crate::{Cache, Error, Result};

mod hosted;
pub use hosted::GraphFile;
use hosted::Snapshot;

/// Events a slow callback may fall behind by before the oldest are dropped.
const EVENT_CAPACITY: usize = 4096;

/// Least memory a build on a provider reserves, for loading its graph and a few
/// transfers at a time.
const REMOTE_BUILD_MEMORY_BYTES: u64 = 1 << 30;

/// Smallest limit that leaves room to load a graph and run an action.
const MIN_BUILD_MEMORY_BYTES: u64 = 512 << 20;

/// One target of a [`Graph`], with the arguments its kind takes in
/// `struo.star`.
#[derive(Debug, Clone)]
pub struct Target {
    fields: Map<String, Value>,
}

impl Target {
    /// A target of `kind`, such as `genrule`. The part of `name` before its
    /// last `/` is the directory its files are relative to.
    pub fn new(kind: impl Into<String>, name: impl Into<String>) -> Self {
        let mut fields = Map::new();
        fields.insert("kind".into(), Value::String(kind.into()));
        fields.insert("name".into(), Value::String(name.into()));
        Self { fields }
    }

    /// Set an argument, such as `srcs`, `deps` or an attribute of the kind.
    #[must_use]
    pub fn set(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.fields.insert(name.into(), value.into());
        self
    }
}

impl From<Map<String, Value>> for Target {
    fn from(fields: Map<String, Value>) -> Self {
        Self { fields }
    }
}

/// Targets to build, and the directory their files are in.
#[derive(Debug, Clone)]
pub struct Graph {
    root: Option<PathBuf>,
    hosted: Option<Arc<Snapshot>>,
    /// `None` when the workspace declares the targets.
    targets: Option<Vec<Target>>,
}

impl Graph {
    /// An empty graph whose targets read their files below `root`.
    ///
    /// Outputs go to `root/.struo/out`. When `root` holds a `struo.star`, its
    /// settings and the target kinds it loads apply, but not its targets.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
            hosted: None,
            targets: Some(Vec::new()),
        }
    }

    /// The graph `struo build` loads from a workspace directory or its `struo.star` path.
    pub fn from_workspace(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
            hosted: None,
            targets: None,
        }
    }

    /// Evaluate `source` as the root `struo.star`. Supply loaded modules and inputs
    /// by their workspace-relative paths. A second root manifest is an error.
    pub fn from_starlark(
        source: impl Into<String>,
        files: BTreeMap<String, GraphFile>,
    ) -> Result<Self> {
        let mut snapshot = Snapshot { version: 1, files };
        snapshot
            .set_manifest(source.into())
            .map_err(|message| Error::Configuration(message.into()))?;
        Ok(Self::from_files(snapshot.files))
    }

    /// Build a complete snapshot of trusted files in a private temporary directory.
    /// Supply a [`Build::cache`] for inputs and outputs. When `struo.star` is
    /// present it declares the targets; otherwise add them with [`Self::target`].
    pub fn from_files(files: BTreeMap<String, GraphFile>) -> Self {
        Self {
            root: None,
            targets: (!files.contains_key("struo.star")).then(Vec::new),
            hosted: Some(Arc::new(Snapshot { version: 1, files })),
        }
    }

    /// Add a target.
    ///
    /// # Panics
    ///
    /// When a workspace or snapshot declares the targets in `struo.star`.
    #[must_use]
    pub fn target(mut self, target: Target) -> Self {
        self.targets
            .as_mut()
            .expect("the targets of a workspace are declared in its struo.star")
            .push(target);
        self
    }

    /// Prepare to build this graph on this machine. Choose a provider with
    /// [`Build::remote`].
    pub fn build(self) -> Build {
        Build {
            graph: self,
            targets: Vec::new(),
            cache: None,
            remote: None,
            configuration: Vec::new(),
            memory_bytes: None,
        }
    }
}

/// The execution provider [`Build::remote`] runs commands on.
#[derive(Debug, Clone)]
pub enum Remote {
    /// The one `struo build --remote` uses in the graph's directory, unless the
    /// build's cache was opened with an [`Infrastructure`](crate::Infrastructure)
    /// that chooses another.
    Workspace,
    /// The infrastructure with this name, in the
    /// [`Infrastructure`](crate::Infrastructure) the build's cache was opened
    /// with or in the graph's directory.
    Infrastructure(String),
    /// This one.
    Provider(Box<RemoteExecution>),
}

impl From<&str> for Remote {
    fn from(name: &str) -> Self {
        Self::Infrastructure(name.into())
    }
}

impl From<String> for Remote {
    fn from(name: String) -> Self {
        Self::Infrastructure(name)
    }
}

impl From<RemoteExecution> for Remote {
    fn from(provider: RemoteExecution) -> Self {
        Self::Provider(Box::new(provider))
    }
}

/// A graph with the choices for building it.
#[derive(Clone)]
#[must_use = "a build does nothing until it runs"]
pub struct Build {
    graph: Graph,
    targets: Vec<String>,
    cache: Option<Cache>,
    remote: Option<Remote>,
    configuration: Vec<String>,
    memory_bytes: Option<u64>,
}

impl Build {
    /// Build these targets and what they depend on. Without any, a graph
    /// made with [`Graph::new`] builds every target it holds.
    pub fn targets<I, S>(mut self, targets: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.targets.extend(targets.into_iter().map(Into::into));
        self
    }

    /// Read and write results in `cache` instead of the one the workspace
    /// configures.
    pub fn cache(mut self, cache: Cache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Run commands on an execution provider instead of this machine:
    /// [`Remote::Workspace`], the name of an infrastructure, or a
    /// [`RemoteExecution`].
    pub fn remote(mut self, provider: impl Into<Remote>) -> Self {
        self.remote = Some(provider.into());
        self
    }

    /// Set a build setting, such as `os` to `linux`, as `--config` does.
    pub fn config(mut self, name: impl std::fmt::Display, value: impl std::fmt::Display) -> Self {
        self.configuration.push(format!("{name}={value}"));
        self
    }

    /// Reserve `bytes` of memory for this build's work on this machine.
    ///
    /// Every build and `Compute` in this process shares one budget, two thirds
    /// of the machine's memory. A build waits until its part of the budget is
    /// free, so this also decides how many run at once. Without it, a build on
    /// a provider reserves a quarter of the budget, and at least 1 GiB, and a
    /// build on this machine reserves all of it.
    ///
    /// A limit above the budget reserves all of it. [`Build::run`] fails with
    /// [`Error::Configuration`] when the limit is below 512 MiB.
    pub fn memory_limit(mut self, bytes: u64) -> Self {
        self.memory_bytes = Some(bytes);
        self
    }

    /// Build the targets, calling `on_event` as work happens.
    ///
    /// Dropping the future stops the build. Commands on this machine are
    /// killed. A remote execution server may finish a command it has already
    /// started, whose result then goes unused.
    pub async fn run(&self, on_event: impl FnMut(BuildEvent) + Send) -> Result<BuildReport> {
        crate::compute::prepare_host()?;
        // Erasing the type proves it is `Send` here, so an embedder can spawn
        // this future without raising its own crate's recursion limit.
        let run: Pin<Box<dyn Future<Output = Result<BuildReport>> + Send + '_>> =
            Box::pin(self.observed(on_event));
        // The engine reports an error when loading finds its pool full, since
        // it expects to be the only build using it. Each build therefore gets
        // its own pool, paid for from the budget they share.
        let limits = self.limits()?;
        let share = crate::compute::shared_resources()
            .host()
            .acquire(ResourceRequest::new(1, limits.memory_bytes))
            .await;
        share.release_cpu_slots();
        let resources = Arc::new(ResourcePool::backed_by(limits.clone(), share));
        let _retire = RetireOnDrop(Arc::clone(&resources));
        struo_core::with_operation_supervision(struo_session::resources::with_command_resources(
            resources, limits, run,
        ))
        .await
    }

    async fn observed(&self, mut on_event: impl FnMut(BuildEvent) + Send) -> Result<BuildReport> {
        let bus = RunEventBus::new(EVENT_CAPACITY);
        let mut events = bus.subscribe();
        let loaded = AtomicBool::new(false);
        let mut build = Box::pin(self.execute(&bus, &loaded));
        let mut decoders = [Decoder::default(), Decoder::default()];
        let mut on_run_event = |event| match BuildEvent::from_run(event, &mut decoders) {
            Some(BuildEvent::Log { text, .. }) if text.is_empty() => {}
            Some(event) => on_event(event),
            None => {}
        };
        let result = loop {
            tokio::select! {
                result = &mut build => break result,
                event = events.recv() => match event {
                    Ok(event) => on_run_event(Ok(event)),
                    Err(RecvError::Lagged(count)) => on_run_event(Err(count)),
                    Err(RecvError::Closed) => break (&mut build).await,
                },
            }
        };
        loop {
            match events.try_recv() {
                Ok(event) => on_run_event(Ok(event)),
                Err(TryRecvError::Lagged(count)) => on_run_event(Err(count)),
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
            }
        }
        result.map_err(|error| {
            let otherwise = if loaded.load(Ordering::Relaxed) {
                BuildFailureKind::TargetFailed
            } else {
                BuildFailureKind::InvalidGraph
            };
            Error::Build(Box::new(BuildFailure::from_error(&error, otherwise)))
        })
    }

    /// Sets `loaded` once the graph is known to be valid.
    async fn execute(&self, bus: &RunEventBus, loaded: &AtomicBool) -> anyhow::Result<BuildReport> {
        let Loaded {
            _scratch,
            root,
            cache,
            targets,
            session,
        } = self.load_off_worker().await?;
        let cache = cache.provider();
        let run_id = &targets[0];
        let session = session
            .with_resource_pool(struo_frontend::analysis::analysis_resource_pool())
            .with_event_bus(bus.clone())
            .with_output_observer(BusOutputObserver::new(bus.clone(), run_id.clone()));
        for target in &targets {
            let target = session.select_compatible_target(target).await?;
            // A deferred target learns its verbs when the build resolves it.
            if target.deferred.is_none() {
                ensure_verb(&target, "build")?;
            }
        }
        loaded.store(true, Ordering::Relaxed);
        let mut report = BuildReport::default();
        for (target, outcome) in session.build_roots(run_id, &targets).await? {
            let record = match outcome {
                Some(outcome) => {
                    build_outcome_record(&target, ensure_verb(&target, "build")?, outcome).0
                }
                None => {
                    run_target_verb(&root, cache, &target, "build", SandboxMode::Off, &session)
                        .await?
                }
            };
            record_verb_run(&root, &record).await;
            let mut digests = session.recorded_output_digests(&record.outputs);
            report.targets.push(BuiltTarget {
                cached: record.cache_state == EvidenceCacheState::Hit,
                outputs: record
                    .outputs
                    .into_iter()
                    .map(|path| {
                        let digest = digests
                            .remove(&path)
                            .or_else(|| record.result.outputs.get(&path).copied());
                        (path, digest)
                    })
                    .collect(),
                target: record.target,
                kind: record.kind,
                action_digest: crate::digest_from_hex(&record.action_digest)?,
            });
        }
        Ok(report)
    }

    /// Load the graph on a blocking thread. Evaluating it doesn't yield, and
    /// would hold a thread that the embedder's other futures need.
    async fn load_off_worker(&self) -> anyhow::Result<Loaded> {
        let build = self.clone();
        let resources = struo_frontend::analysis::analysis_resource_pool();
        let runtime = tokio::runtime::Handle::current();
        // Dropping this future drops the sender, which ends the load.
        let (_running, dropped) = tokio::sync::oneshot::channel::<()>();
        let load = tokio::task::spawn_blocking(move || {
            let limits = resources.limits();
            let load = struo_core::with_operation_supervision(
                struo_session::resources::with_command_resources(resources, limits, build.load()),
            );
            runtime.block_on(async {
                tokio::select! {
                    loaded = load => loaded,
                    _ = dropped => Err(anyhow::anyhow!("the build was cancelled")),
                }
            })
        });
        match load.await {
            Ok(loaded) => loaded,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(error) => Err(error.into()),
        }
    }

    async fn load(&self) -> anyhow::Result<Loaded> {
        let (path, scratch) = match (&self.graph.root, &self.graph.hosted) {
            (Some(root), None) if self.graph.targets.is_none() && root.is_file() => {
                anyhow::ensure!(
                    root.file_name().is_some_and(|name| name == "struo.star"),
                    "a workspace file must be named struo.star"
                );
                let parent = root
                    .parent()
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                (parent.to_owned(), None)
            }
            (Some(root), None) => (root.clone(), None),
            (None, Some(snapshot)) => {
                let cache = self
                    .cache
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("a hosted graph requires a cache"))?;
                anyhow::ensure!(
                    snapshot.files.contains_key("struo.star") == self.graph.targets.is_none(),
                    "supply either struo.star or targets"
                );
                let scratch = snapshot.stage(cache).await?;
                (scratch.path().to_owned(), Some(scratch))
            }
            _ => anyhow::bail!("supply exactly one of root or hosted"),
        };
        let root = std::fs::canonicalize(&path).map_err(|error| {
            anyhow::anyhow!(
                "cannot open the graph's directory `{}`: {error}",
                path.display()
            )
        })?;
        let cache = match &self.cache {
            Some(cache) => cache.clone(),
            None => Cache::from_workspace(&root)?,
        };
        let resolved = self.configuration(&root, &cache).await?;
        let targets = self.selected(&root, &resolved)?;
        let session = BuildSession::load_workspace_with_configuration_for_targets(
            &root,
            cache.provider(),
            SandboxMode::Off,
            &resolved,
            &known_changes(None, None),
            &targets,
        )
        .await?;
        Ok(Loaded {
            _scratch: scratch,
            root,
            cache,
            targets,
            session,
        })
    }

    async fn configuration(
        &self,
        root: &Path,
        cache: &Cache,
    ) -> anyhow::Result<ResolvedConfiguration> {
        let (origin, cache) = (cache.origin(), cache.provider());
        let mut resolved =
            struo_engine::resolve_invocation_configuration(root, &self.configuration)?;
        if let Some(targets) = &self.graph.targets {
            resolved.native_targets = Some(struo_frontend::targets_from_declarations(
                root,
                &resolved.configuration,
                targets.iter().map(|target| target.fields.clone()).collect(),
                &mut resolved.loading,
            )?);
        }
        let name = match &self.remote {
            None => return Ok(resolved),
            Some(Remote::Provider(provider)) => {
                let provider = struo_core::bind_execution_image((**provider).clone(), cache);
                return resolved.with_execution(provider.await?);
            }
            Some(Remote::Workspace) => None,
            Some(Remote::Infrastructure(name)) => Some(name.as_str()),
        };
        let xdg = struo_core::Xdg::from_env();
        let execution = origin.within(Some(root), |root| {
            crate::compute::configured_provider(root, &xdg, name)?;
            struo_session::cache_provider::resolve_execution(root, &xdg, name)
                .map_err(|error| Error::Configuration(error.into()))
        })??;
        resolved.with_execution(struo_core::bind_execution_image(execution, cache).await?)
    }

    /// The targets to build. The session reports a name the graph lacks,
    /// along with similar ones, before it builds anything.
    fn selected(
        &self,
        root: &Path,
        resolved: &ResolvedConfiguration,
    ) -> anyhow::Result<Vec<String>> {
        let mut selected = Vec::new();
        if self.targets.is_empty() {
            let declared = resolved.native_targets.as_ref().ok_or_else(|| {
                anyhow::anyhow!("name at least one target of the workspace to build")
            })?;
            selected.extend(declared.iter().map(struo_frontend::Target::id));
            anyhow::ensure!(!selected.is_empty(), "the graph has no targets");
        }
        for target in &self.targets {
            let id = struo_frontend::normalize_cli_target_from(root, root, target)?;
            if !selected.contains(&id) {
                selected.push(id);
            }
        }
        Ok(selected)
    }

    fn limits(&self) -> Result<ResourceLimits> {
        let limits = crate::compute::shared_resources().host().limits();
        let budget = limits.memory_bytes;
        let bytes = match (self.memory_bytes, &self.remote) {
            (Some(bytes), _) if bytes < MIN_BUILD_MEMORY_BYTES => {
                return Err(Error::Configuration(
                    format!(
                        "a build needs a memory limit of at least {MIN_BUILD_MEMORY_BYTES} bytes, \
                         but got {bytes}"
                    )
                    .into(),
                ));
            }
            (Some(bytes), _) => bytes,
            (None, None) => budget,
            (None, Some(_)) => (budget / 4).max(REMOTE_BUILD_MEMORY_BYTES),
        };
        Ok(limits.with_memory_bytes(bytes.min(budget)))
    }
}

/// Leaves a build that ended or was dropped only the memory its cleanup uses.
struct RetireOnDrop(Arc<ResourcePool>);

impl Drop for RetireOnDrop {
    fn drop(&mut self) {
        self.0.retire();
    }
}

/// A build whose graph is loaded, before any of its work starts.
struct Loaded {
    _scratch: Option<tempfile::TempDir>,
    root: PathBuf,
    cache: Cache,
    targets: Vec<String>,
    session: BuildSession,
}

/// Something that happened during [`Build::run`].
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
pub enum BuildEvent {
    /// The build found `count` more targets to build, dependencies included.
    Planned {
        /// Targets added to the plan.
        count: u32,
    },
    /// Work on a target began.
    TargetStarted {
        /// The target's name.
        target: String,
    },
    /// A command or file operation of a target ended.
    ActionFinished {
        /// The target the action belongs to.
        target: String,
        /// What the action does, for people to read.
        name: String,
        /// Whether it succeeded.
        succeeded: bool,
        /// Whether its result came from the cache.
        cached: bool,
        /// Its exit code.
        exit_code: i32,
        /// How long it took.
        #[serde(rename = "duration_ms", serialize_with = "milliseconds")]
        duration: Duration,
    },
    /// Text the running commands printed. Commands that run at the same time
    /// share one log, and a line starting with `$` names each as it starts.
    Log {
        /// The stream the text was printed to.
        stream: Stream,
        /// The text, with bytes that are not UTF-8 replaced.
        text: String,
    },
    /// Work on a target ended.
    TargetFinished {
        /// The target's name.
        target: String,
        /// Whether it succeeded.
        succeeded: bool,
        /// Whether every result came from the cache.
        cached: bool,
        /// How long it took.
        #[serde(rename = "duration_ms", serialize_with = "milliseconds")]
        duration: Duration,
    },
    /// The callback fell behind, and `count` events were dropped.
    Dropped {
        /// Events that were dropped.
        count: u64,
    },
}

/// Where a command printed text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

impl BuildEvent {
    /// The event for one from the engine, or for the number it dropped.
    fn from_run(
        event: std::result::Result<RunEvent, u64>,
        decoders: &mut [Decoder; 2],
    ) -> Option<Self> {
        let event = match event {
            Ok(event) => event,
            Err(count) => return Some(Self::Dropped { count }),
        };
        let duration = |ms: i64| Duration::from_millis(u64::try_from(ms).unwrap_or(0));
        Some(match event {
            RunEvent::TargetsPlanned { count, .. } => Self::Planned { count },
            RunEvent::TargetStarted { target_id, .. } => Self::TargetStarted { target: target_id },
            RunEvent::ActionCompleted {
                target_id,
                verb,
                identifier,
                display_name,
                result,
                was_cached,
                duration_ms,
                exit_code,
                ..
            } if !verb.starts_with('_') => Self::ActionFinished {
                name: display_name.or(identifier).unwrap_or_default(),
                target: target_id,
                succeeded: result == TargetResult::Succeeded,
                cached: was_cached,
                exit_code,
                duration: duration(duration_ms),
            },
            RunEvent::LogChunk { stream, bytes, .. } => {
                let (stream, decoder) = match stream {
                    LogStream::Stdout => (Stream::Stdout, 0),
                    LogStream::Stderr => (Stream::Stderr, 1),
                };
                Self::Log {
                    stream,
                    text: decoders[decoder].push(&bytes),
                }
            }
            RunEvent::TargetCompleted {
                target_id,
                result,
                was_cached,
                duration_ms,
                ..
            } => Self::TargetFinished {
                target: target_id,
                succeeded: result == TargetResult::Succeeded,
                cached: was_cached,
                duration: duration(duration_ms),
            },
            _ => return None,
        })
    }
}

/// Turns the bytes of one stream into text, holding back a character until
/// all of its bytes have arrived.
#[derive(Default)]
struct Decoder {
    pending: Vec<u8>,
}

impl Decoder {
    fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let end = self.pending.len();
        let incomplete = (end.saturating_sub(3)..end).find(|&start| {
            let length = match self.pending[start] {
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => 0,
            };
            start + length > end
        });
        let rest = self.pending.split_off(incomplete.unwrap_or(end));
        let text = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending = rest;
        text
    }
}

/// The outcome of [`Build::run`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct BuildReport {
    /// The requested targets, in the order they were requested.
    pub targets: Vec<BuiltTarget>,
}

/// One target that [`Build::run`] built.
#[derive(Debug, Clone, Serialize)]
pub struct BuiltTarget {
    /// The target's name.
    pub target: String,
    /// The target's kind.
    pub kind: String,
    /// Whether every result came from the cache.
    pub cached: bool,
    /// Key the target's result is cached under.
    pub action_digest: Digest,
    /// Output paths relative to the graph's root. The digest restores an
    /// output from the cache with [`Cache::get_tree`], where it is known.
    pub outputs: BTreeMap<String, Option<Digest>>,
}

fn milliseconds<S: serde::Serializer>(
    duration: &Duration,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_u64(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
}

/// The kinds of problems that stop a build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuildFailureKind {
    /// The graph, or the choice of what to build, needs fixing.
    InvalidGraph,
    /// A target of a valid graph did not build.
    TargetFailed,
    /// The cache or the execution provider failed. Trying again may help when
    /// this holds [`ErrorKind::Unavailable`].
    Service(ErrorKind),
}

impl BuildFailureKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::InvalidGraph => "invalid_graph",
            Self::TargetFailed => "build_failed",
            Self::Service(kind) => crate::cache::error_kind_name(kind),
        }
    }
}

impl Serialize for BuildFailureKind {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// Why a graph could not be built.
#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[error("{message}")]
pub struct BuildFailure {
    /// What to react to.
    pub kind: BuildFailureKind,
    /// What went wrong, with the output of a command that failed.
    pub message: String,
    /// Stable name of the problem, when Struo has one for a mistake in the
    /// graph.
    pub code: Option<String>,
    /// The target at fault, when it is known.
    pub target: Option<String>,
    /// The argument at fault.
    pub attribute: Option<String>,
    /// Ways to fix the problem.
    pub repairs: Vec<String>,
}

impl BuildFailure {
    fn from_error(error: &anyhow::Error, otherwise: BuildFailureKind) -> Self {
        let mut failure = Self {
            kind: otherwise,
            message: format!("{error:#}"),
            code: None,
            target: None,
            attribute: None,
            repairs: Vec::new(),
        };
        if let Some(analysis) = struo_frontend::analysis::AnalysisFailure::find(error) {
            let diagnostic = analysis.diagnostic.clone();
            failure.kind = BuildFailureKind::InvalidGraph;
            failure.code = Some(diagnostic.code);
            failure.target = diagnostic.target;
            failure.attribute = diagnostic.attribute;
            failure.repairs = diagnostic.repairs;
        } else if let Some(command) = error
            .chain()
            .find_map(|cause| cause.downcast_ref::<ActionExecutionFailure>())
        {
            failure.kind = BuildFailureKind::TargetFailed;
            failure.target = Some(command.target.clone());
        } else if let Some(kind) = error.chain().find_map(service_error_kind) {
            failure.kind = BuildFailureKind::Service(kind);
        }
        failure
    }
}

/// How the cache or an execution provider failed, if `cause` is from one.
fn service_error_kind(cause: &(dyn std::error::Error + 'static)) -> Option<ErrorKind> {
    let kind = if let Some(error) = cause.downcast_ref::<struo_core::Error>() {
        error.kind()
    } else if let Some(error) = cause.downcast_ref::<struo_foundation::Error>() {
        if error.is_misconfigured() {
            ErrorKind::Misconfigured
        } else {
            ErrorKind::Other
        }
    } else if let Some(error) = cause.downcast_ref::<struo_cas::Error>() {
        error.kind()
    } else if let Some(Error::Configuration(_)) = cause.downcast_ref::<Error>() {
        ErrorKind::Misconfigured
    } else {
        return None;
    };
    (kind != ErrorKind::Other).then_some(kind)
}

/// How the other languages describe a build.
#[doc(hidden)]
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRequest {
    root: Option<PathBuf>,
    hosted: Option<Snapshot>,
    /// Absent when the workspace on disk declares the targets.
    targets: Option<Vec<Map<String, Value>>>,
    #[serde(default)]
    select: Vec<String>,
    remote: Option<RemoteRequest>,
    #[serde(default)]
    config: BTreeMap<String, String>,
    memory_limit: Option<u64>,
}

/// `true` for the workspace's provider, a name for one the workspace
/// declares, or a provider's own settings.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RemoteRequest {
    Workspace(bool),
    Named(String),
    Provider(Box<RemoteExecution>),
}

impl BuildRequest {
    pub(crate) fn is_hosted(&self) -> bool {
        self.hosted.is_some()
    }

    /// The build this describes, using the workspace's cache without `cache`.
    pub fn build(self, cache: Option<Cache>) -> Build {
        Build {
            graph: Graph {
                root: self.root,
                hosted: self.hosted.map(Arc::new),
                targets: self
                    .targets
                    .map(|targets| targets.into_iter().map(Target::from).collect()),
            },
            targets: self.select,
            cache,
            remote: match self.remote {
                None | Some(RemoteRequest::Workspace(false)) => None,
                Some(RemoteRequest::Workspace(true)) => Some(Remote::Workspace),
                Some(RemoteRequest::Named(name)) => Some(Remote::Infrastructure(name)),
                Some(RemoteRequest::Provider(provider)) => Some(Remote::Provider(provider)),
            },
            configuration: self
                .config
                .into_iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect(),
            memory_bytes: self.memory_limit,
        }
    }
}

#[cfg(test)]
mod tests;
