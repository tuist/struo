//! Walks the graph in dependency order and executes declared actions
//! for analysis-backed target kinds.
//!
//! For every target the driver calls [`struo_frontend::analysis::analyze_target`].
//! When the target kind has an `impl` callable the analysis returns a list of
//! `DeclaredAction`s plus a provider record; we materialise each
//! declared command according to its cache policy and pass the resulting
//! provider down to consumers. When the target kind has no `impl` declared in
//! the prelude, the driver returns `None` so the caller can fall back to
//! its generic marker action.
//!
//! This module stays toolchain-neutral: it consults the prelude via
//! `target_kind_has_impl` to know which kinds run through analysis, and the
//! analysis layer is fed everything it needs through generic Starlark
//! globals. Dep providers and dep action digests are carried so a
//! parent's input digest composes its deps' action digests.

mod actions;
pub use actions::warm_up::run as run_warm_up;
mod analysis_memo;
mod cache_record;
mod cached_graph;
mod deferred_replay;
mod definitions;
pub mod dependencies;
mod graph_plan;
mod graph_tools;
mod input_layers;
mod inventory;
mod materialization;
mod output_state;
mod pipeline;
mod resolution_cache;
mod roots;
mod scheduler;
mod source_digest_cache;
mod target_outcomes;
mod window;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{
    ActionOutputObserver, EvidenceCacheState, InputFingerprintManifest, ResourceLimits,
    ResourcePool, SandboxMode,
};
use struo_frontend::analysis::{
    AnalysisEngine, AnalysisOptions, CachedToolCommand, CommandPolicy, SharedProvider,
    UnchangedWorkspace,
};
use struo_frontend::ConfigurationOverrides;
use struo_frontend::GraphTarget;

pub(crate) use self::actions::outputs_hold_checkout;
pub use self::actions::{missing_program_hint, ActionExecutionFailure};
use self::actions::{
    run_declared_actions_with, validate_declared_actions, DeclaredActionValidation, Producers,
    Repair,
};
use self::analysis_memo::AnalysisMemo;
use self::cached_graph::CachedGraph;
pub use self::graph_tools::prepare_graph_tools;
use self::graph_tools::{resolve_graph_tools, write_graph_tool_cache, GRAPH_TOOL_ENVIRONMENT_KEYS};
use self::input_layers::{InputLayer, InputLayers, StoredLayers};
use self::resolution_cache::ResolutionCache;
use self::scheduler::{BuildScheduler, DependencyInputs};
use self::source_digest_cache::SourceDigestCache;
use self::target_outcomes::TargetOutcomes;
pub use deferred_replay::replay as replay_deferred_graph;
use struo_session::commands::change_tracker::{ChangePosition, ChangeSnapshot};

pub use self::source_digest_cache::stored_position as recorded_digest_position;
pub use self::source_digest_cache::KnownChanges;
pub use self::source_digest_cache::SourceDigestCache as RecordedDigests;

/// Turn a watcher snapshot into a statement about the recorded digests.
///
/// The snapshot answers "what changed since the position I asked about". That
/// is only useful here when the position asked about is at or before the one
/// the digests were written at, and when the watcher could actually enumerate
/// the changes rather than reporting that it lost track.
pub fn known_changes(
    snapshot: Option<&ChangeSnapshot>,
    recorded_at: Option<&ChangePosition>,
) -> KnownChanges {
    let (Some(snapshot), Some(recorded_at)) = (snapshot, recorded_at) else {
        return KnownChanges::Unknown;
    };
    if snapshot.position.instance_id != recorded_at.instance_id {
        return KnownChanges::Unknown;
    }
    KnownChanges::Since {
        position: Some(recorded_at.clone()),
        sources: snapshot
            .source_changes
            .as_ref()
            .map(|paths| paths.iter().cloned().collect()),
        outputs: snapshot
            .output_changes
            .as_ref()
            .map(|paths| paths.iter().cloned().collect()),
    }
}

use super::configuration::ResolvedConfiguration;

/// Per-target outcome cached during a single command invocation.
///
/// Ordinary builds move outcomes to their last reader. Discovery retains a
/// snapshot so verb execution consumes the same metadata it expanded.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BuildOutcome {
    pub workspace_local: bool,
    pub provider: SharedProvider,
    pub action_digest: Digest,
    pub input_digest: Option<Digest>,
    pub input_fingerprint: Option<InputFingerprintManifest>,
    pub source_digests: Option<BTreeMap<String, Digest>>,
    pub available_inputs: BTreeMap<String, AvailableInput>,
    pub outputs: Vec<String>,
    #[serde(skip)]
    pub cache_tag: &'static str,
    pub cache_state: EvidenceCacheState,
    pub result: ActionResult,
    pub cached_results: Vec<ActionResult>,
    /// Outputs only later actions of the target read. They stay in the cache
    /// rather than on disk unless one of those actions had to run.
    pub intermediate_outputs: BTreeSet<String>,
    /// Outputs nothing writes into once their action finishes, whose identical
    /// files may share one copy on disk.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub read_only_outputs: BTreeSet<String>,
    /// Per-declared-action outcomes recorded during this build.
    ///
    /// One entry per declared action, retained with memoized target outcomes
    /// so subsequent runs can report each reused action as a cache hit.
    pub per_action_outcomes: Vec<PerActionOutcome>,
    /// What the host said, after they ran, about every path this build's
    /// uncached actions read, when each of them asked for its reads to be
    /// tracked and the record was complete. A replay that checks these can
    /// rely on the actions' answers without running them again.
    #[serde(skip)]
    pub tracked_reads: Option<struo_frontend::analysis::AnalysisObservations>,
    /// Cache keys of every action behind the outcome, including Struo's own
    /// file plumbing that `per_action_outcomes` leaves out, so reusing the
    /// outcome can count each of them as used.
    pub cache_keys: Vec<Digest>,
    /// `available_inputs` as what the target changed above its dependencies'
    /// layers, when the outcome came from building the target in this
    /// command. Dependents read this instead of the whole map.
    #[serde(skip)]
    input_layer: Option<Arc<InputLayer>>,
}

impl BuildOutcome {
    /// Resolve `available_inputs` even after the scheduler has dropped the
    /// flat map in favor of the shared `input_layer`.
    pub fn resolved_available_inputs(
        &self,
    ) -> std::borrow::Cow<'_, BTreeMap<String, AvailableInput>> {
        if !self.available_inputs.is_empty() {
            return std::borrow::Cow::Borrowed(&self.available_inputs);
        }
        match &self.input_layer {
            Some(layer) => {
                std::borrow::Cow::Owned(InputLayers::new(vec![Arc::clone(layer)]).flatten())
            }
            None => std::borrow::Cow::Borrowed(&self.available_inputs),
        }
    }

    pub fn into_available_inputs(self) -> BTreeMap<String, AvailableInput> {
        if !self.available_inputs.is_empty() {
            return self.available_inputs;
        }
        match self.input_layer {
            Some(layer) => InputLayers::new(vec![layer]).flatten(),
            None => self.available_inputs,
        }
    }
}

#[derive(Deserialize)]
#[serde(try_from = "StoredDiscovery")]
pub struct DiscoverySnapshot {
    pub graph: Vec<GraphTarget>,
    pub loading: struo_frontend::LoadingInputs,
    outcomes: BTreeMap<String, BuildOutcome>,
    fingerprints: Vec<DiscoveryFingerprint>,
}

/// How workers receive a [`DiscoverySnapshot`]. Targets share most of their
/// dependency lists and inputs, so writing those per target would grow with
/// the square of the graph.
#[derive(Deserialize)]
struct StoredDiscovery {
    graph: CachedGraph,
    loading: struo_frontend::LoadingInputs,
    outcomes: BTreeMap<String, BuildOutcome>,
    input_layers: StoredLayers<'static>,
    /// Positions in `input_layers` of the outcomes that have a layer.
    outcome_layers: BTreeMap<String, usize>,
    fingerprints: Vec<DiscoveryFingerprint>,
}

impl TryFrom<StoredDiscovery> for DiscoverySnapshot {
    type Error = anyhow::Error;

    fn try_from(stored: StoredDiscovery) -> Result<Self> {
        let layers = stored
            .input_layers
            .restore()
            .context("invocation discovery inputs are out of order")?;
        let mut outcomes = stored.outcomes;
        for (id, position) in stored.outcome_layers {
            let outcome = outcomes
                .get_mut(&id)
                .with_context(|| format!("invocation discovery has no outcome for `{id}`"))?;
            let layer = layers
                .get(position)
                .with_context(|| format!("invocation discovery has no inputs for `{id}`"))?;
            outcome.input_layer = Some(Arc::clone(layer));
        }
        Ok(Self {
            graph: stored
                .graph
                .decode()
                .context("invocation discovery graph is invalid or exceeds its memory budget")?,
            loading: stored.loading,
            outcomes,
            fingerprints: stored.fingerprints,
        })
    }
}

#[derive(Deserialize, Serialize)]
struct DiscoveryFingerprint {
    path: String,
    digest: Digest,
    symlink: bool,
    producer: String,
}

/// A single declared action's terminal state, as observed by the runner.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PerActionOutcome {
    pub action_digest: Digest,
    pub identifier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<struo_core::ActionPresentation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<struo_core::ActionHistoryKey>,
    pub index: u32,
    pub cache_state: EvidenceCacheState,
    pub duration_ms: i64,
    pub exit_code: i32,
}

fn has_uncached_actions(cache_state: EvidenceCacheState, actions: &[PerActionOutcome]) -> bool {
    cache_state == EvidenceCacheState::Bypass
        || actions
            .iter()
            .any(|action| action.cache_state == EvidenceCacheState::Bypass)
}

/// Each selected root with what building it produced, or `None` for a kind
/// without an implementation.
pub type BuiltRoots = Vec<(Arc<GraphTarget>, Option<BuildOutcome>)>;

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct AvailableInput {
    pub blob_digest: Digest,
    pub same_target: bool,
    pub materialized: bool,
}

pub struct AnalyzedVerb {
    pub analysis: struo_frontend::analysis::AnalysisResult,
    pub dep_action_digests: Vec<(String, Digest)>,
    pub available_inputs: BTreeMap<String, AvailableInput>,
}

/// Command-scoped graph build session.
///
/// The session owns the target id map and analysis engine so one graph
/// command does not repeatedly parse target kind metadata or linearly scan the
/// graph for every dependency edge.
pub struct BuildSession {
    workspace: PathBuf,
    cache: CacheProvider,
    /// Graph targets are wrapped in `Arc` so spawned tasks can hold a
    /// cheap shared handle (refcount bump) instead of deep-cloning the
    /// whole `GraphTarget` (which itself owns several `Vec`s and a
    /// `BTreeMap`) once for the analysis task and again for action
    /// execution.
    targets: HashMap<String, Arc<GraphTarget>>,
    resolved_targets: Arc<Mutex<HashMap<String, Arc<GraphTarget>>>>,
    completed_expansions: Arc<Mutex<HashMap<String, Digest>>>,
    expansion_budget: Arc<Mutex<scheduler::ExpansionBudget>>,
    replay: Option<Arc<deferred_replay::ReplayState>>,
    validated_replay_snapshot: Option<deferred_replay::LocalSnapshot>,
    discovery_outcomes: Mutex<HashMap<String, BuildOutcome>>,
    discovery_memory: struo_session::discovery_handoff::DiscoveryHandoff,
    loading: Option<struo_frontend::LoadingInputs>,
    analyzer: AnalysisEngine,
    module_source_digest: Digest,
    tool_paths: Arc<BTreeMap<String, String>>,
    tool_cache_fingerprint: Option<Digest>,
    tool_resolution_incomplete: bool,
    cached_tool_commands: Arc<[CachedToolCommand]>,
    resources: Arc<ResourcePool>,
    source_digest_cache: SourceDigestCache,
    analysis_memo: AnalysisMemo,
    /// Present when this session derived (or reused) a graph that is worth
    /// remembering. Absent for commands handed a graph they did not derive.
    resolution: Option<Resolution>,
    bare_builds: BTreeMap<String, struo_frontend::BareBuild>,
    /// What a watcher says cannot have moved, so a stored analysis is not
    /// re-checked against packages nothing touched.
    unchanged: Arc<UnchangedWorkspace>,
    /// The same statement in the form the outcome store reads, which needs the
    /// paths themselves rather than a question about patterns.
    changes: Arc<KnownChanges>,
    target_outcomes: Arc<TargetOutcomes>,
    uncached_work: AtomicBool,
    warned_targets: Arc<Mutex<HashSet<String>>>,
    sandbox: SandboxMode,
    output_observer: Option<Arc<dyn ActionOutputObserver>>,
    /// Optional per-run event bus so the scheduler can publish
    /// `TargetStarted` / `TargetCompleted` per graph target while it
    /// walks the dependency closure.
    event_bus: Option<struo_core::RunEventBus>,
    report_dependencies: bool,
    suppressed_target_lifecycle: Arc<HashSet<String>>,
    failure_reported_by_run: Option<Arc<str>>,
    /// What produced each output this session saw, so a deferred output the
    /// cache lost can be produced again.
    producers: Producers,
    /// Shared settled-graph remote key when the workspace has deferred targets,
    /// used to match early action-bundle prefetches and publications.
    slot_remote_key: Option<Digest>,
    /// Number of action results already prefetched during workspace load.
    early_prefetched_bundle: usize,
}

struct Resolution {
    cache: ResolutionCache,
    key: Option<String>,
    /// What deriving the graph read, or `None` when it was reused rather than
    /// derived and so is already recorded.
    derivation: Option<struo_frontend::ResolutionRecord>,
    /// The derived graph, when the session runs on the graph it settled into
    /// instead.
    seed: Option<Vec<GraphTarget>>,
    /// Metadata record validated directly from `resolution.meta.json`, whose
    /// position stamp can advance when the build finishes with no source edits.
    validated_meta: Option<resolution_cache::ValidatedMeta>,
}

struct AdoptedGraph {
    graph: Vec<GraphTarget>,
    seed: Option<Vec<GraphTarget>>,
    partial_evidence: Option<deferred_replay::Evidence>,
    validated_snapshot: Option<deferred_replay::LocalSnapshot>,
    slot_remote_key: Option<Digest>,
    early_prefetched_bundle: usize,
    replay_parts: Option<deferred_replay::ReplayParts>,
}

#[allow(clippy::too_many_arguments)]
async fn adopt_settled_graph(
    analyzer: &AnalysisEngine,
    workspace: &Path,
    cache: &CacheProvider,
    graph: Vec<GraphTarget>,
    allow: bool,
    prefetch_roots: &[String],
    unchanged: &struo_frontend::analysis::UnchangedWorkspace,
    expected_position: Option<&struo_session::commands::change_tracker::ChangePosition>,
    skip_local_key: Option<&str>,
) -> AdoptedGraph {
    if !allow {
        return AdoptedGraph {
            graph,
            seed: None,
            partial_evidence: None,
            validated_snapshot: None,
            slot_remote_key: None,
            early_prefetched_bundle: 0,
            replay_parts: None,
        };
    }
    let loaded = Box::pin(deferred_replay::settled_with_cache(
        analyzer,
        workspace,
        cache,
        &graph,
        prefetch_roots,
        unchanged,
        expected_position,
        skip_local_key,
    ))
    .await;
    match loaded.graph {
        Some(settled) => {
            tracing::debug!(
                targets = settled.len(),
                complete = loaded.complete,
                "reused the settled graph"
            );
            AdoptedGraph {
                graph: settled,
                seed: Some(graph),
                partial_evidence: loaded.partial_evidence,
                validated_snapshot: loaded.validated_snapshot,
                slot_remote_key: loaded.slot_remote_key,
                early_prefetched_bundle: loaded.prefetched_bundle,
                replay_parts: loaded.replay_parts,
            }
        }
        None => AdoptedGraph {
            graph,
            seed: None,
            partial_evidence: None,
            validated_snapshot: None,
            slot_remote_key: loaded.slot_remote_key,
            early_prefetched_bundle: loaded.prefetched_bundle,
            replay_parts: None,
        },
    }
}

impl BuildSession {
    pub fn discovery_handoff(self) -> Result<struo_session::discovery_handoff::DiscoveryHandoff> {
        #[derive(Serialize)]
        struct Snapshot<'a> {
            graph: CachedGraph,
            loading: &'a struo_frontend::LoadingInputs,
            outcomes: BTreeMap<&'a String, &'a BuildOutcome>,
            input_layers: StoredLayers<'a>,
            outcome_layers: BTreeMap<&'a String, usize>,
            fingerprints: Vec<DiscoveryFingerprint>,
        }
        struo_session::discovery_handoff::DiscoveryHandoff::capture_with(|writer| {
            let loading = self
                .loading
                .as_ref()
                .context("missing invocation loading evidence")?;
            loading.validate_current()?;
            let targets = self.graph_targets();
            let mut graph = targets.values().map(Arc::as_ref).collect::<Vec<_>>();
            graph.sort_by(|a, b| a.label.id.cmp(&b.label.id));
            let completed = self
                .discovery_outcomes
                .lock()
                .expect("discovery outcomes lock");
            let outcomes: BTreeMap<_, _> = completed.iter().collect();
            let mut input_layers = StoredLayers::default();
            let mut outcome_layers = BTreeMap::new();
            for (id, outcome) in &outcomes {
                if let (true, Some(layer)) =
                    (outcome.available_inputs.is_empty(), &outcome.input_layer)
                {
                    outcome_layers.insert(*id, input_layers.store(layer));
                }
            }
            let mut fingerprints = Vec::new();
            for (id, outcome) in &outcomes {
                for (path, digest) in &outcome.result.outputs {
                    if self.producers.has_fingerprint(path, *digest) {
                        let metadata = std::fs::symlink_metadata(self.workspace.join(path))?;
                        fingerprints.push(DiscoveryFingerprint {
                            path: path.clone(),
                            digest: *digest,
                            symlink: metadata.file_type().is_symlink(),
                            producer: (*id).clone(),
                        });
                    }
                }
            }
            serde_json::to_writer(
                writer,
                &Snapshot {
                    graph: CachedGraph::encode(graph),
                    loading,
                    outcomes,
                    input_layers,
                    outcome_layers,
                    fingerprints,
                },
            )?;
            Ok(())
        })
    }

    pub fn load_workspace_with_configuration<'a>(
        workspace: &'a Path,
        cache: &'a CacheProvider,
        sandbox: SandboxMode,
        resolved: &'a ResolvedConfiguration,
        changes: &'a KnownChanges,
    ) -> futures::future::BoxFuture<'a, Result<Self>> {
        Box::pin(async move {
            Self::load_workspace_with_configuration_for_targets(
                workspace,
                cache,
                sandbox,
                resolved,
                changes,
                &[],
            )
            .await
        })
    }

    pub fn load_workspace_with_configuration_for_targets<'a>(
        workspace: &'a Path,
        cache: &'a CacheProvider,
        sandbox: SandboxMode,
        resolved: &'a ResolvedConfiguration,
        changes: &'a KnownChanges,
        prefetch_roots: &'a [String],
    ) -> futures::future::BoxFuture<'a, Result<Self>> {
        Self::load_workspace_with_configuration_for_selection(
            workspace,
            cache,
            sandbox,
            resolved,
            changes,
            prefetch_roots,
            prefetch_roots,
        )
    }

    pub fn load_workspace_with_configuration_for_selection<'a>(
        workspace: &'a Path,
        cache: &'a CacheProvider,
        sandbox: SandboxMode,
        resolved: &'a ResolvedConfiguration,
        changes: &'a KnownChanges,
        requested_targets: &'a [String],
        prefetch_roots: &'a [String],
    ) -> futures::future::BoxFuture<'a, Result<Self>> {
        Box::pin(async move {
            // Loading runs no action, so the records it validates one after
            // another can share what each confirmed about the workspace.
            struo_frontend::WorkspaceReading::scope(Box::pin(Self::load_in_one_reading(
                workspace,
                cache,
                sandbox,
                resolved,
                changes,
                requested_targets,
                prefetch_roots,
            )))
            .await
        })
    }

    #[allow(clippy::too_many_lines)]
    async fn load_in_one_reading(
        workspace: &Path,
        cache: &CacheProvider,
        sandbox: SandboxMode,
        resolved: &ResolvedConfiguration,
        changes: &KnownChanges,
        requested_targets: &[String],
        prefetch_roots: &[String],
    ) -> Result<Self> {
        let requested_targets =
            struo_frontend::analysis::canonical_requested_targets(requested_targets);
        if resolved.discovery.is_present() {
            return Self::new_with_options_with_configuration(
                workspace,
                cache,
                Vec::new(),
                AnalysisOptions {
                    requested_targets,
                    ..AnalysisOptions::default()
                },
                sandbox,
                resolved,
            )
            .await;
        }
        let local_state = resolved.local_execution_state(workspace, sandbox)?;
        let (workspace_targets, loading) = resolved
            .workspace_targets_recorded(workspace)
            .context("loading workspace")?;
        let target_kinds = workspace_targets
            .iter()
            .chain(resolved.native_deferred_targets.iter())
            .map(|target| target.kind.clone())
            .collect::<BTreeSet<_>>();
        let selection = resolved
            .reusable_build_selection(workspace)?
            .filter(|selection| {
                selection.analyzer.requested_targets() == requested_targets.as_slice()
            });
        let analyzer = match selection {
            Some(selection) => selection.analyzer.clone(),
            None => AnalysisEngine::for_target_kinds_recorded(
                workspace,
                AnalysisOptions {
                    execution: resolved.execution.clone(),
                    event: resolved.event.clone(),
                    local_execution_state: local_state.into(),
                    requested_targets: requested_targets.clone(),
                    ..AnalysisOptions::default()
                },
                &target_kinds,
                loading.clone(),
            )?
            .with_configuration(resolved.configuration.clone(), resolved.path_suffix.clone()),
        }
        .with_loading_inputs(Some(loading.clone()));
        let resolution_cache = ResolutionCache::open(workspace);
        let resolution_key = analysis_memo::current_executable_identity().and_then(|identity| {
            resolution_cache::key(
                analyzer.module_source(),
                workspace,
                resolved.digest,
                &identity,
                local_state.into(),
                &[
                    workspace_targets.as_slice(),
                    resolved.native_deferred_targets.as_slice(),
                ],
                &requested_targets,
            )
        });
        let settled_unchanged = match (changes.sources(), changes.outputs()) {
            (Some(sources), Some(outputs)) => {
                let mut paths = sources.clone();
                paths.extend(outputs.iter().cloned());
                struo_frontend::analysis::UnchangedWorkspace::Except(paths)
            }
            _ => struo_frontend::analysis::UnchangedWorkspace::Unknown,
        };
        let mut tried_local_seed_key = None;
        let direct_settled = if selection.is_none() {
            resolution_key.as_deref().and_then(|key| {
                let (record, seed_key, validated_meta) =
                    resolution_cache.reuse_metadata(&analyzer, workspace, key, changes)?;
                if record.loading.is_none() || !record.bare_builds.is_empty() {
                    return None;
                }
                let Some(direct) = deferred_replay::settled_or_partial_by_key(
                    &analyzer,
                    workspace,
                    &seed_key,
                    &settled_unchanged,
                    changes.position(),
                ) else {
                    tried_local_seed_key = Some(seed_key);
                    return None;
                };
                tracing::debug!(
                    targets = direct.graph.len(),
                    complete = direct.complete,
                    "reused the settled graph"
                );
                Some((direct, record, validated_meta))
            })
        } else {
            None
        };
        let (
            graph,
            seed,
            partial_evidence,
            validated_snapshot,
            derivation,
            validated_meta,
            loading,
            resolution_observations,
            bare_builds,
            slot_remote_key,
            early_prefetched_bundle,
            replay_parts,
        ) = if let Some((direct, record, validated_meta)) = direct_settled {
            let loading = record.loading.context("missing cached loading evidence")?;
            analyzer.retain_resolver_observations(&record.observations);
            (
                direct.graph,
                None,
                direct.partial_evidence,
                Some(direct.validated),
                None,
                Some(validated_meta),
                loading,
                record.observations,
                record.bare_builds,
                None,
                0,
                direct.replay_parts,
            )
        } else {
            // Settled graphs can replay outcomes and memoized analysis without
            // ever evaluating Starlark. Only warm the prelude on fallback.
            analyzer.warm_compiled_in_background();
            let reused = selection
                .map(|selection| (selection.graph.clone(), selection.record.clone()))
                .or_else(|| {
                    resolution_key
                        .as_deref()
                        .and_then(|key| {
                            resolution_cache.reuse_recorded(&analyzer, workspace, key, changes)
                        })
                        .filter(|(_, record)| record.loading.is_some())
                });
            let (graph, derivation, loading, resolution_observations, bare_builds) =
                if let Some((graph, record)) = reused {
                    (
                        graph,
                        selection.map(|_| record.clone()),
                        record.loading.context("missing cached loading evidence")?,
                        record.observations,
                        record.bare_builds,
                    )
                } else {
                    // Resolvers may prepare state that loading records read.
                    struo_frontend::WorkspaceReading::forget();
                    let (graph, record) = analyzer
                        .load_graph_workspace_from_seeds_recorded(
                            workspace,
                            workspace_targets,
                            resolved.native_deferred_targets.clone(),
                        )
                        .context("loading graph")?;
                    let loading = record
                        .loading
                        .clone()
                        .context("missing graph loading evidence")?;
                    let observations = record.observations.clone();
                    let bare_builds = record.bare_builds.clone();
                    (graph, Some(record), loading, observations, bare_builds)
                };
            analyzer.retain_resolver_observations(&resolution_observations);
            // A build whose manifests, lockfiles, and observed host state are the
            // ones the graph last settled under needs none of the rounds that
            // settled it. Bare builds rewrite targets before they resolve, so they
            // keep the derived graph.
            if !bare_builds.is_empty() {
                tracing::debug!(
                    owners = bare_builds.len(),
                    "bare builds rewrite targets; resolving the graph again"
                );
            }
            let adopted = adopt_settled_graph(
                &analyzer,
                workspace,
                cache,
                graph,
                bare_builds.is_empty(),
                prefetch_roots,
                &settled_unchanged,
                changes.position(),
                tried_local_seed_key.as_deref(),
            )
            .await;
            (
                adopted.graph,
                adopted.seed,
                adopted.partial_evidence,
                adopted.validated_snapshot,
                derivation,
                None,
                loading,
                resolution_observations,
                bare_builds,
                adopted.slot_remote_key,
                adopted.early_prefetched_bundle,
                adopted.replay_parts,
            )
        };
        let admission = selection
            .map_or_else(
                struo_session::discovery_handoff::DiscoveryHandoff::default,
                |selection| selection.memory.clone(),
            )
            .admission(
                &struo_frontend::analysis::analysis_resource_pool(),
                &loading,
            )?;
        let resolved_tools = resolve_graph_tools(workspace, &graph).await?;
        let analyzer = analyzer.with_tool_cache(
            resolved_tools.paths.clone(),
            resolved_tools.commands.clone(),
        );
        let mut session = Self::new_with_analyzer_replaying(
            workspace,
            cache,
            graph,
            analyzer,
            sandbox,
            seed.is_none() && replay_parts.is_none(),
        );
        session.slot_remote_key = slot_remote_key;
        session.early_prefetched_bundle = early_prefetched_bundle;
        session.validated_replay_snapshot = validated_snapshot;
        session.configure_replay(seed.as_deref(), partial_evidence, replay_parts);
        session.producers.set_discovery_admission(admission);
        session.record_loading(loading);
        if let Some(replay) = &session.replay {
            replay.record_resolution(&resolution_observations);
        }
        if let Some(execution) = &resolved.execution {
            session.producers.set_execution(execution.clone());
            session.advertise_remote_concurrency(execution).await;
        }
        session.tool_paths = Arc::new(resolved_tools.paths);
        session.tool_cache_fingerprint = resolved_tools.fingerprint;
        session.tool_resolution_incomplete = resolved_tools.incomplete;
        session.cached_tool_commands = resolved_tools.commands.into();
        session.bare_builds = bare_builds;
        session.resolution = Some(Resolution {
            cache: resolution_cache,
            key: resolution_key,
            derivation,
            seed,
            validated_meta,
        });
        session.configure_local_reuse(local_state).await?;
        Ok(session)
    }

    pub fn new<'a>(
        workspace: &'a Path,
        cache: &'a CacheProvider,
        graph: Vec<GraphTarget>,
        sandbox: SandboxMode,
    ) -> futures::future::BoxFuture<'a, Result<Self>> {
        Box::pin(async move {
            Self::new_with_options(workspace, cache, graph, AnalysisOptions::default(), sandbox)
                .await
        })
    }

    pub fn new_with_options<'a>(
        workspace: &'a Path,
        cache: &'a CacheProvider,
        graph: Vec<GraphTarget>,
        options: AnalysisOptions,
        sandbox: SandboxMode,
    ) -> futures::future::BoxFuture<'a, Result<Self>> {
        Box::pin(async move {
            let resolved =
                super::configuration::resolve(workspace, &ConfigurationOverrides::default())?;
            let mut session = Self::new_with_options_with_configuration(
                workspace, cache, graph, options, sandbox, &resolved,
            )
            .await?;
            session.loading = None;
            session.replay = None;
            session.analyzer = session.analyzer.with_loading_inputs(None);
            Ok(session)
        })
    }

    pub fn new_with_options_with_configuration<'a>(
        workspace: &'a Path,
        cache: &'a CacheProvider,
        graph: Vec<GraphTarget>,
        options: AnalysisOptions,
        sandbox: SandboxMode,
        resolved: &'a ResolvedConfiguration,
    ) -> futures::future::BoxFuture<'a, Result<Self>> {
        Box::pin(async move {
            let discovery = resolved.discovery.restore::<DiscoverySnapshot>()?;
            let (graph, discovery_outcomes, loading) = match discovery {
                Some(snapshot) => (
                    snapshot.graph,
                    Some((snapshot.outcomes, snapshot.fingerprints)),
                    snapshot.loading,
                ),
                None => (graph, None, resolved.loading.clone()),
            };
            loading.validate_current()?;
            let local_state = resolved.local_execution_state(workspace, sandbox)?;
            let resolved_tools = resolve_graph_tools(workspace, &graph).await?;
            let target_kinds = graph
                .iter()
                .map(|target| target.kind.clone())
                .collect::<BTreeSet<_>>();
            let options = AnalysisOptions {
                execution: resolved.execution.clone(),
                event: resolved.event.clone(),
                local_execution_state: local_state.into(),
                ..options
            };
            let analyzer = AnalysisEngine::for_target_kinds_recorded(
                workspace,
                options,
                &target_kinds,
                loading.clone(),
            )?
            .with_configuration(resolved.configuration.clone(), resolved.path_suffix.clone());
            if let Some(observations) = &resolved.resolution_observations {
                analyzer.retain_resolver_observations(observations);
            }
            let adopted = adopt_settled_graph(
                &analyzer,
                workspace,
                cache,
                graph,
                discovery_outcomes.is_none(),
                &[],
                &struo_frontend::analysis::UnchangedWorkspace::Unknown,
                None,
                None,
            )
            .await;
            let graph = adopted.graph;
            let seed = adopted.seed;
            let partial_evidence = adopted.partial_evidence;
            let resolved_tools = if seed.is_some() {
                resolve_graph_tools(workspace, &graph).await?
            } else {
                resolved_tools
            };
            let analyzer = analyzer.with_tool_cache(
                resolved_tools.paths.clone(),
                resolved_tools.commands.clone(),
            );
            let admission = resolved.discovery.admission(
                &struo_frontend::analysis::analysis_resource_pool(),
                &loading,
            )?;
            let mut session = Self::new_with_analyzer_replaying(
                workspace,
                cache,
                graph,
                analyzer,
                sandbox,
                seed.is_none(),
            );
            session.slot_remote_key = adopted.slot_remote_key;
            session.early_prefetched_bundle = adopted.early_prefetched_bundle;
            session.validated_replay_snapshot = adopted.validated_snapshot;
            session.configure_replay(seed.as_deref(), partial_evidence, adopted.replay_parts);
            session.producers.set_discovery_admission(admission);
            session.record_loading(loading);
            if let (Some(replay), Some(observations)) =
                (&session.replay, &resolved.resolution_observations)
            {
                replay.record_resolution(observations);
            }
            if let Some(execution) = &resolved.execution {
                session.producers.set_execution(execution.clone());
                session.advertise_remote_concurrency(execution).await;
            }
            session.tool_paths = Arc::new(resolved_tools.paths);
            session.tool_cache_fingerprint = resolved_tools.fingerprint;
            session.tool_resolution_incomplete = resolved_tools.incomplete;
            session.cached_tool_commands = resolved_tools.commands.into();
            session.configure_local_reuse(local_state).await?;
            if let Some((discovery_outcomes, fingerprints)) = discovery_outcomes {
                session
                    .restore_discovery_outcomes(
                        resolved.discovery.clone(),
                        discovery_outcomes,
                        fingerprints,
                    )
                    .await?;
            }
            Ok(session)
        })
    }

    async fn restore_discovery_outcomes(
        &mut self,
        discovery: struo_session::discovery_handoff::DiscoveryHandoff,
        discovery_outcomes: BTreeMap<String, BuildOutcome>,
        fingerprints: Vec<DiscoveryFingerprint>,
    ) -> Result<()> {
        self.replay = None;
        self.discovery_memory = discovery;
        for fingerprint in fingerprints {
            let kind = if fingerprint.symlink {
                actions::legacy_outputs::FingerprintKind::Symlink
            } else {
                actions::legacy_outputs::FingerprintKind::Directory
            };
            self.producers.record_fingerprint(
                &fingerprint.path,
                fingerprint.digest,
                kind,
                &fingerprint.producer,
            );
        }
        let mut outcomes = HashMap::new();
        for (id, mut outcome) in discovery_outcomes {
            outcome.cache_tag = outcome.cache_state.as_str();
            if outcome.workspace_local {
                self.producers
                    .mark_private(&id, outcome.result.outputs.keys());
            }
            if has_uncached_actions(outcome.cache_state, &outcome.per_action_outcomes) {
                self.uncached_work.store(true, Ordering::Relaxed);
            }
            self.repair()
                .restore(&outcome.result)
                .await
                .with_context(|| format!("restoring invocation discovery outputs for `{id}`"))?;
            outcomes.insert(id, outcome);
        }
        *self
            .discovery_outcomes
            .lock()
            .expect("discovery outcomes lock") = outcomes;
        Ok(())
    }

    async fn configure_local_reuse(
        &self,
        config: Option<struo_frontend::LocalExecutionStateConfig>,
    ) -> Result<()> {
        // Automatic state must not make other builds of the workspace wait.
        let (requested, automatic) = match config {
            Some(config) if config.automatic => (None, Some(config.max_size)),
            config => (config, None),
        };
        let lease =
            struo_core::WorkspaceExecutionLease::acquire(&self.workspace, requested.is_some())
                .await?;
        struo_core::interrupt_warm_up(&self.workspace).await;
        let state = requested
            .map(|config| struo_core::LocalExecutionState::open(&self.workspace, config.max_size))
            .transpose()?;
        self.producers.set_local_reuse(lease, state);
        if let Some(max_size) = automatic {
            self.producers.set_optional_state(&self.workspace, max_size);
        }
        Ok(())
    }

    pub fn execution_lease(&self) -> Option<Arc<struo_core::WorkspaceExecutionLease>> {
        self.producers.execution_lease()
    }

    #[cfg(test)]
    fn new_with_analyzer(
        workspace: &Path,
        cache: &CacheProvider,
        graph: Vec<GraphTarget>,
        analyzer: AnalysisEngine,
        sandbox: SandboxMode,
    ) -> Self {
        Self::new_with_analyzer_replaying(workspace, cache, graph, analyzer, sandbox, true)
    }

    /// `replaying` is false when the caller replaces the replay state from a
    /// seed, so the whole settled graph is not keyed for nothing.
    fn new_with_analyzer_replaying(
        workspace: &Path,
        cache: &CacheProvider,
        graph: Vec<GraphTarget>,
        analyzer: AnalysisEngine,
        sandbox: SandboxMode,
        replaying: bool,
    ) -> Self {
        let sets = analyzer.transitive_sets();
        let (
            module_source_digest,
            (source_digest_cache, digest_position),
            analysis_memo,
            (mut target_outcomes, outcomes_position),
            replay,
        ) = std::thread::scope(|scope| {
            let module_source = analyzer.module_source().as_bytes();
            let digest_handle = scope.spawn(move || Digest::of_bytes(module_source));
            let sdc_handle = scope.spawn(|| SourceDigestCache::open_with_position(workspace));
            let memo_sets = sets.clone();
            let cache_root = cache.root();
            let memo_handle = scope.spawn(|| AnalysisMemo::open(workspace, memo_sets, cache_root));
            let outcomes_sets = sets.clone();
            let outcomes_handle = scope.spawn(move || {
                TargetOutcomes::open_unverified(workspace, "build", sandbox, "", outcomes_sets)
            });
            let replay = replaying
                .then(|| {
                    deferred_replay::ReplayState::new(&analyzer, workspace, cache_root, &graph)
                })
                .flatten();
            (
                digest_handle.join().expect("module digest thread panicked"),
                sdc_handle
                    .join()
                    .expect("source digest cache thread panicked"),
                memo_handle.join().expect("analysis memo thread panicked"),
                outcomes_handle
                    .join()
                    .expect("target outcomes thread panicked"),
                replay,
            )
        });
        target_outcomes.validate_position(outcomes_position.as_ref(), digest_position.as_ref());
        Self {
            workspace: workspace.to_path_buf(),
            cache: cache.clone(),
            targets: graph
                .into_iter()
                .map(|target| {
                    let id = target.label.id.clone();
                    (id, Arc::new(target))
                })
                .collect(),
            analyzer,
            resolved_targets: Arc::new(Mutex::new(HashMap::new())),
            completed_expansions: Arc::new(Mutex::new(HashMap::new())),
            expansion_budget: Arc::new(Mutex::new(scheduler::ExpansionBudget::default())),
            replay,
            validated_replay_snapshot: None,
            discovery_outcomes: Mutex::new(HashMap::new()),
            discovery_memory: struo_session::discovery_handoff::DiscoveryHandoff::default(),
            loading: None,
            module_source_digest,
            tool_paths: Arc::new(BTreeMap::new()),
            tool_cache_fingerprint: None,
            tool_resolution_incomplete: false,
            cached_tool_commands: Arc::from([]),
            resources: struo_frontend::analysis::analysis_resource_pool(),
            source_digest_cache,
            analysis_memo,
            resolution: None,
            bare_builds: BTreeMap::new(),
            unchanged: Arc::new(UnchangedWorkspace::Unknown),
            changes: Arc::new(KnownChanges::Unknown),
            target_outcomes: Arc::new(target_outcomes),
            uncached_work: AtomicBool::new(false),
            warned_targets: Arc::default(),
            sandbox,
            output_observer: None,
            event_bus: None,
            report_dependencies: false,
            suppressed_target_lifecycle: Arc::new(HashSet::new()),
            failure_reported_by_run: None,
            producers: Producers::default(),
            slot_remote_key: None,
            early_prefetched_bundle: 0,
        }
    }

    fn configure_replay(
        &mut self,
        replay_seed: Option<&[GraphTarget]>,
        partial_evidence: Option<deferred_replay::Evidence>,
        parts: Option<deferred_replay::ReplayParts>,
    ) {
        if let Some(parts) = parts {
            let has_deferred = self
                .targets
                .values()
                .any(|target| target.deferred.is_some());
            self.replay = has_deferred.then(|| deferred_replay::ReplayState::from_parts(parts));
        } else if let Some(seed) = replay_seed {
            let has_deferred = self
                .targets
                .values()
                .any(|target| target.deferred.is_some());
            self.replay = has_deferred
                .then(|| {
                    deferred_replay::ReplayState::new(
                        &self.analyzer,
                        &self.workspace,
                        self.cache.root(),
                        seed,
                    )
                })
                .flatten();
        }
        if let (Some(replay), Some(evidence)) = (&self.replay, partial_evidence) {
            replay.seed_evidence(evidence);
        }
    }

    /// Size the remote request quota from the execution service. Discovery
    /// failures leave the default; the first remote action reports them.
    async fn advertise_remote_concurrency(&self, execution: &struo_core::RemoteExecution) {
        if !matches!(
            struo_core::Executor::from_binding(execution),
            Ok(struo_core::Executor::Tuist | struo_core::Executor::Reapi)
        ) {
            return;
        }
        let CacheProvider::Tuist(cache) = &self.cache else {
            return;
        };
        match cache.execution().await {
            Ok(service) => self
                .producers
                .set_remote_concurrency(service.max_concurrency()),
            Err(error) => tracing::debug!(%error, "remote execution discovery deferred"),
        }
    }

    pub fn executor_resources(&self) -> Result<&struo_core::ExecutorResources> {
        self.producers.executors(&self.resources)
    }

    fn repair(&self) -> Repair<'_> {
        Repair {
            workspace: &self.workspace,
            cache: &self.cache,
            source_digest_cache: Some(&self.source_digest_cache),
            resources: &self.resources,
            producers: &self.producers,
        }
    }

    #[must_use]
    pub fn with_resource_limits(self, limits: ResourceLimits) -> Self {
        if let Some(resources) = struo_session::resources::pool(&limits) {
            return self.with_resource_pool(resources);
        }
        let shared = struo_frontend::analysis::analysis_resource_pool();
        let resources = if shared.limits() == limits {
            shared
        } else {
            Arc::new(ResourcePool::new(limits))
        };
        self.with_resource_pool(resources)
    }

    pub fn log_paths(&self) -> Vec<String> {
        self.producers.log_paths()
    }

    #[must_use]
    pub fn with_resource_pool(mut self, resources: Arc<ResourcePool>) -> Self {
        self.analyzer = self.analyzer.with_resource_pool(Arc::clone(&resources));
        self.resources = resources;
        let execution = self.producers.execution().cloned();
        let remote_concurrency = self.producers.remote_concurrency();
        let producers = Producers::default();
        producers.copy_fingerprints_from(&self.producers);
        producers.inherit_local_reuse(&self.producers);
        self.producers = producers;
        if let Some(execution) = execution {
            self.producers.set_execution(execution);
        }
        if let Some(count) = remote_concurrency {
            self.producers.set_remote_concurrency(count);
        }
        self
    }

    fn record_loading(&mut self, loading: struo_frontend::LoadingInputs) {
        if let Some(replay) = &self.replay {
            replay.record_loading(&loading);
        }
        self.analyzer = self
            .analyzer
            .clone()
            .with_loading_inputs(Some(loading.clone()));
        self.loading = Some(loading);
    }

    pub fn refresh_loading_admission(&mut self) -> Result<()> {
        let loading = self
            .loading
            .as_ref()
            .context("missing invocation loading evidence")?;
        let admission = struo_session::discovery_handoff::DiscoveryHandoff::default()
            .admission(&self.resources, loading)?;
        self.producers.set_discovery_admission(admission);
        Ok(())
    }

    pub fn trigger_resolution(&self) -> Result<JsonValue> {
        let targets: BTreeMap<_, _> = self
            .targets
            .iter()
            .map(|(id, target)| (id, target.as_ref()))
            .collect();
        Ok(serde_json::json!({
            "graph_digest": Digest::of_bytes(&serde_json::to_vec(&targets)?).to_string(),
            "module_digest": self.module_source_digest.to_string(),
            "tool_cache_fingerprint": self.tool_cache_fingerprint,
        }))
    }

    pub fn has_implementation(&self, target: &GraphTarget) -> bool {
        self.analyzer.target_kind_has_impl(&target.kind)
    }

    #[must_use]
    pub fn with_output_observer(mut self, output_observer: Arc<dyn ActionOutputObserver>) -> Self {
        self.output_observer = Some(output_observer);
        self
    }

    /// Wire the session to publish per-target lifecycle events onto
    /// the given bus while it schedules dependencies. Without this the
    /// scheduler is silent per-target and only the outer run's own
    /// events fire.
    #[must_use]
    pub fn with_event_bus(mut self, bus: struo_core::RunEventBus) -> Self {
        self.event_bus = Some(bus);
        self
    }

    #[must_use]
    pub fn with_dependency_reporting(mut self, enabled: bool) -> Self {
        self.report_dependencies = enabled;
        self
    }

    #[must_use]
    pub fn suppress_target_lifecycle(mut self, target_id: &str) -> Self {
        Arc::make_mut(&mut self.suppressed_target_lifecycle).insert(target_id.to_string());
        self
    }

    /// The run reports any failure as its requested target's, so the scheduler
    /// leaves that target's own failure to it.
    #[must_use]
    pub fn with_failure_reported_by_run(mut self, target_id: &str) -> Self {
        self.failure_reported_by_run = Some(target_id.into());
        self
    }

    /// Tell this session what a watcher says moved since the recorded digests
    /// were written, so unchanged paths need not be looked at again.
    pub fn with_known_changes(&mut self, changes: KnownChanges) {
        self.unchanged = Arc::new(changes.unchanged_workspace());
        self.changes = Arc::new(changes);
        self.source_digest_cache
            .with_known_changes(Arc::clone(&self.changes));
    }

    /// Write back what building this graph produced, against the position it
    /// describes, so the next invocation can skip the targets nothing touched.
    /// Cache keys of the actions behind every target this session built or
    /// reused.
    pub fn used_action_digests(&self) -> Vec<Digest> {
        self.target_outcomes.used_actions()
    }

    pub fn record_target_outcomes(&self, position: Option<&ChangePosition>) {
        self.target_outcomes.save(position);
    }

    pub fn flush_source_digest_cache(&self) {
        self.source_digest_cache.flush();
    }

    pub fn performed_uncached_work(&self) -> bool {
        self.uncached_work.load(Ordering::Relaxed) || self.producers.read_secrets()
            // Whole-build receipts skip diagnostics. Keep individual action hits.
            || !self.warned_targets.lock().expect("attribute warnings").is_empty()
    }

    /// The digests recorded for a build's outputs, so a receipt can name what
    /// it produced and recognise those writes when the watcher reports them.
    pub fn recorded_output_digests(&self, outputs: &[String]) -> BTreeMap<String, Digest> {
        outputs
            .iter()
            .filter_map(|path| {
                self.source_digest_cache
                    .recorded_output_digest(path)
                    .map(|digest| (path.clone(), digest))
            })
            .collect()
    }

    /// Stamp the watcher position the recorded digests now describe.
    pub fn record_digest_position(&self, position: Option<ChangePosition>) {
        self.source_digest_cache.set_position(position);
    }

    /// Remember the derived graph against the position it describes, so the
    /// next invocation can skip deriving it.
    pub fn record_resolution(&self, position: Option<&ChangePosition>) {
        let Some(resolution) = &self.resolution else {
            return;
        };
        let (Some(key), Some(record)) = (resolution.key.as_deref(), resolution.derivation.as_ref())
        else {
            return;
        };
        let graph = resolution.seed.clone().unwrap_or_else(|| {
            self.targets
                .values()
                .map(|target| target.as_ref().clone())
                .collect()
        });
        let seed_key = match (&resolution.seed, &self.replay) {
            (Some(_), Some(replay)) => Some(replay.key().to_owned()),
            _ => deferred_replay::seed_key(&self.analyzer, &self.workspace, &graph),
        };
        resolution
            .cache
            .store_with_seed_key(key, position, &graph, record, seed_key.as_deref());
    }

    /// Stamp the watcher position a locally written or validated deferred
    /// replay snapshot describes, so the next invocation may skip filesystem
    /// re-checks for paths the watcher says did not move since that position.
    pub fn record_replay_position(
        &self,
        initial: Option<&ChangeSnapshot>,
        final_snapshot: &ChangeSnapshot,
    ) {
        let Some(initial) = initial else {
            return;
        };
        if initial.position.instance_id != final_snapshot.position.instance_id
            || initial.position.source_generation != final_snapshot.position.source_generation
        {
            return;
        }
        if let Some(resolution) = &self.resolution {
            if let Some(meta) = &resolution.validated_meta {
                resolution
                    .cache
                    .record_meta_position(meta, &final_snapshot.position);
            }
        }
        let snapshot = self
            .replay
            .as_ref()
            .and_then(|replay| replay.written_snapshot())
            .or_else(|| self.validated_replay_snapshot.clone());
        let Some(snapshot) = snapshot else {
            return;
        };
        if !snapshot.outputs_untouched(final_snapshot.output_changes.as_deref()) {
            return;
        }
        deferred_replay::record_position(&self.workspace, &snapshot, &final_snapshot.position);
    }

    pub fn target(&self, target_id: &str) -> Result<&GraphTarget> {
        let Some(target) = self.targets.get(target_id).map(Arc::as_ref) else {
            let missing = struo_session::commands::suggest::unknown_target(
                target_id,
                self.targets.keys().map(AsRef::as_ref),
            );
            return Err(self.resolver_failure_or(target_id, missing));
        };
        ensure_graph_target_valid(target)?;
        Ok(target)
    }

    /// A target a resolver would have emitted is missing because the resolver
    /// failed, and that failure is what the caller can act on. Only a resolver
    /// whose package contains `target_id` could have emitted it; any other
    /// failure is unrelated, so `missing` is returned instead.
    fn resolver_failure_or(&self, target_id: &str, missing: anyhow::Error) -> anyhow::Error {
        let Some(diagnostic) = self
            .targets
            .values()
            .filter(|target| {
                let package = &target.label.package;
                self.analyzer.target_kind_expands_graph(&target.kind)
                    && (package.is_empty()
                        || target_id == package
                        || target_id.starts_with(&format!("{package}/")))
            })
            .flat_map(|target| &target.diagnostics)
            .min_by(|left, right| left.target.cmp(&right.target))
        else {
            return missing;
        };
        anyhow::Error::new(struo_frontend::analysis::AnalysisFailure {
            diagnostic: diagnostic.clone(),
        })
        .context(format!(
            "{missing}; the graph is incomplete because a target failed to load"
        ))
    }

    /// Build a target and the impl-backed portion of its dependency
    /// closure. Returns `Ok(None)` when the target's own kind has no
    /// impl, allowing callers to fall back to generic marker actions.
    pub fn build_with_analysis<'a>(
        &'a self,
        target: &'a GraphTarget,
    ) -> futures::future::BoxFuture<'a, Result<Option<BuildOutcome>>> {
        Box::pin(async move {
            let target =
                if target.deferred.is_some() && self.analyzer.target_kind_has_impl(&target.kind) {
                    Arc::new(target.clone())
                } else {
                    self.resolve_definition(target).await?
                };
            if !self.analyzer.target_kind_has_impl(&target.kind) {
                anyhow::ensure!(
                self.producers.execution().is_none(),
                "provider execution requires declared actions; target `{}` has no implementation",
                target.label.id,
            );
                self.producers.place(&target)?;
                tracing::debug!(
                    target = %target.label.id,
                    kind = %target.kind,
                    "graph target has no Starlark analysis implementation"
                );
                return Ok(None);
            }

            let reachable = self.reachable_analysis_targets(&target)?;
            tracing::debug!(
                target = %target.label.id,
                reachable = reachable.len(),
                "building graph target through Starlark analysis"
            );
            let prefetched_bundle = if self.early_prefetched_bundle > 0 {
                self.early_prefetched_bundle
            } else if self.cache.has_remote() {
                let staging_dir = Some(self.workspace.join(".struo/out"));
                let strip_header = Some(struo_core::file_blob_prefetch_header());
                if let Some(slot_key) = self.slot_remote_key {
                    let bundle_key =
                        deferred_replay::action_bundle_key_for_slot(&slot_key, &target.label.id);
                    self.cache
                        .prefetch_action_bundle_with_outputs(&bundle_key, staging_dir, strip_header)
                        .await
                        .unwrap_or(0)
                } else if let Some(bundle_key) =
                    self.settled_action_bundle_key(&target.label.id, &reachable)
                {
                    self.cache
                        .prefetch_action_bundle_with_outputs(&bundle_key, staging_dir, strip_header)
                        .await
                        .unwrap_or(0)
                } else {
                    0
                }
            } else {
                0
            };
            let outcome = self.build_reachable(&target.label.id, &reachable).await?;
            let (materialized, ()) = tokio::join!(
                materialize_cached_outputs(&outcome, self.repair()),
                self.cache.flush_pending_mirrors(),
            );
            materialized
                .with_context(|| format!("materializing outputs for {}", target.label.id))?;
            if self.cache.has_remote()
                && (prefetched_bundle == 0 || self.uncached_work.load(Ordering::Relaxed))
            {
                let prefetch_blobs = materialized_output_blobs(&outcome);
                if let Some(slot_key) = self.slot_remote_key {
                    let bundle_key =
                        deferred_replay::action_bundle_key_for_slot(&slot_key, &target.label.id);
                    let _ = self
                        .cache
                        .publish_action_bundle(&bundle_key, &prefetch_blobs)
                        .await;
                } else if let Ok(settled_reachable) = self.reachable_analysis_targets(&target) {
                    if let Some(bundle_key) =
                        self.settled_action_bundle_key(&target.label.id, &settled_reachable)
                    {
                        let _ = self
                            .cache
                            .publish_action_bundle(&bundle_key, &prefetch_blobs)
                            .await;
                    }
                }
            }
            self.cache.flush_pending_mirrors().await;
            self.persist_graph_tool_cache();
            Ok(Some(outcome))
        })
    }

    fn settled_action_bundle_key(
        &self,
        root_id: &str,
        reachable: &HashSet<String>,
    ) -> Option<Digest> {
        let targets = self.graph_targets();
        let mut entries = Vec::with_capacity(reachable.len());
        for id in reachable {
            let target = targets.get(id)?;
            if target.deferred.is_some() {
                return None;
            }
            entries.push((id.as_str(), target.kind.as_str()));
        }
        entries.sort_unstable();
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"struo.action-bundle.v1\0");
        hasher.update(root_id.as_bytes());
        hasher.update(b"\0");
        hasher.update(self.analyzer.module_source().as_bytes());
        hasher.update(b"\0");
        hasher.update(std::env::consts::OS.as_bytes());
        hasher.update(b"/");
        hasher.update(std::env::consts::ARCH.as_bytes());
        for (id, kind) in entries {
            hasher.update(b"\0");
            hasher.update(id.as_bytes());
            hasher.update(b":");
            hasher.update(kind.as_bytes());
        }
        Some(Digest::from_bytes(*hasher.finalize().as_bytes()))
    }

    /// Returns a boxed future intentionally because the concrete future
    /// captures dependency outcomes, provider records, and declared action
    /// state. Boxing here keeps graph command callers small enough for
    /// `clippy::large_futures` without spreading `Box::pin` across callers.
    pub fn run_with_analysis<'a>(
        &'a self,
        target: &'a GraphTarget,
        verb: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Option<BuildOutcome>>> + Send + 'a>> {
        self.run_with_analysis_and_provider_validation(target, verb, |_, _| Ok(()))
    }

    pub fn run_with_analysis_and_provider_validation<'a>(
        &'a self,
        target: &'a GraphTarget,
        verb: &'a str,
        validate_provider: fn(&GraphTarget, &JsonValue) -> Result<()>,
    ) -> Pin<Box<dyn Future<Output = Result<Option<BuildOutcome>>> + Send + 'a>> {
        Box::pin(async move {
            let target = self.resolve_definition(target).await?;
            if !self.analyzer.target_kind_has_impl(&target.kind) {
                tracing::debug!(
                    target = %target.label.id,
                    kind = %target.kind,
                    verb,
                    "graph target verb has no Starlark analysis implementation"
                );
                return Ok(None);
            }

            let AnalyzedVerb {
                analysis,
                available_inputs,
                ..
            } = self.analyze_verb(&target, verb).await?;
            validate_provider(&target, &analysis.provider)?;
            let workers = struo_session::bus_events::WorkerSlots::new(
                self.producers.max_parallel_work(&self.resources),
            );
            let outcome = struo_session::bus_events::observe_target_transfers(
                self.event_bus.as_ref(),
                &target.label.id,
                async {
                    let outcome = run_declared_actions_with(
                        Some(&self.analyzer),
                        &self.workspace,
                        &self.cache,
                        self.module_source_digest,
                        &target,
                        verb,
                        analysis,
                        available_inputs,
                        &self.tool_paths,
                        Some(&self.source_digest_cache),
                        self.sandbox,
                        &self.resources,
                        self.output_observer.as_deref(),
                        self.event_bus.as_ref(),
                        &workers,
                        &self.producers,
                        None,
                    )
                    .await
                    .with_context(|| format!("executing {verb} for {}", target.label.id))?;
                    materialize_cached_outputs(&outcome, self.repair())
                        .await
                        .with_context(|| {
                            format!("materializing {verb} outputs for {}", target.label.id)
                        })?;
                    Ok::<_, anyhow::Error>(outcome)
                },
            )
            .await?;
            self.persist_graph_tool_cache();
            Ok(Some(outcome))
        })
    }

    pub fn analyze_verb<'a>(
        &'a self,
        target: &'a GraphTarget,
        verb: &'a str,
    ) -> futures::future::BoxFuture<'a, Result<AnalyzedVerb>> {
        Box::pin(async move {
            let target = self.resolve_definition(target).await?;
            check_execution_attributes(
                &self.analyzer,
                &self.workspace,
                &target,
                &self.warned_targets,
            )?;
            if !self.analyzer.target_kind_has_impl(&target.kind) {
                anyhow::bail!(
                    "target kind `{}` does not declare scripted actions",
                    target.kind
                );
            }
            let dep_outcomes = self.build_direct_analysis_deps(&target).await?;
            tracing::debug!(
                target = %target.label.id,
                verb,
                direct_analysis_deps = dep_outcomes.len(),
                "analysing graph target verb actions"
            );
            let mut providers_by_id = HashMap::with_capacity(dep_outcomes.len());
            let mut dep_action_digests = Vec::with_capacity(dep_outcomes.len());
            let mut available_inputs = BTreeMap::new();
            for (dep_id, outcome) in dep_outcomes {
                dep_action_digests.push((dep_id.clone(), outcome.action_digest));
                let provider = outcome.provider.clone();
                available_inputs.extend(outcome.into_available_inputs().into_iter().map(
                    |(path, mut input)| {
                        input.same_target = false;
                        (path, input)
                    },
                ));
                providers_by_id.insert(dep_id, provider);
            }
            let dep_providers = target
                .deps
                .iter()
                .filter_map(|dep_id| providers_by_id.get(dep_id).cloned())
                .collect::<Vec<_>>();
            let dependency_providers = target
                .dependency_edges
                .iter()
                .map(|(role, dep_ids)| {
                    let providers = dep_ids
                        .iter()
                        .filter_map(|dep_id| providers_by_id.get(dep_id).cloned())
                        .collect::<Vec<_>>();
                    (role.clone(), providers)
                })
                .collect::<BTreeMap<_, _>>();
            // Starlark evaluation is synchronous and can take a while; keep it off
            // the runtime threads that drive actions and transfers.
            let analyzer = self.analyzer.clone();
            let memo = self.analysis_memo.clone();
            let unchanged = Arc::clone(&self.unchanged);
            let analysis_target = target.as_ref().clone();
            let workspace = self.workspace.clone();
            let analysis_verb = verb.to_string();
            let analysis = tokio::task::spawn_blocking(move || {
                analyze_with_memo(
                    &analyzer,
                    &memo,
                    &unchanged,
                    None,
                    &analysis_target,
                    &workspace,
                    &dep_providers,
                    &dependency_providers,
                    &analysis_verb,
                )
            })
            .await
            .context("joining graph analysis task")??;
            Ok(AnalyzedVerb {
                analysis,
                dep_action_digests,
                available_inputs,
            })
        })
    }

    pub fn validate_actions<'a>(
        &'a self,
        target: &'a GraphTarget,
        verb: &'a str,
        selected_index: Option<usize>,
    ) -> futures::future::BoxFuture<'a, Result<Vec<DeclaredActionValidation>>> {
        Box::pin(async move {
            let target = self.resolve_definition(target).await?;
            let AnalyzedVerb {
                analysis,
                available_inputs,
                ..
            } = self.analyze_verb(&target, verb).await?;
            validate_declared_actions(
                &self.workspace,
                &self.cache,
                self.module_source_digest,
                &target,
                analysis,
                &available_inputs,
                selected_index,
            )
            .await
        })
    }

    pub fn has_bare_build(&self, selected: &[String]) -> bool {
        self.bare_builds.iter().any(|(owner, plan)| {
            selected.contains(owner) || plan.roots.iter().any(|root| selected.contains(root))
        })
    }

    pub fn build_bare_roots<'a>(
        &'a self,
        run_id: &'a str,
        selected: &'a [String],
    ) -> futures::future::BoxFuture<'a, Result<BuiltRoots>> {
        Box::pin(async move {
            let mut targets = self.graph_targets();
            let plans = self
                .bare_builds
                .iter()
                .filter(|(owner, plan)| {
                    selected.contains(owner)
                        || plan.roots.iter().any(|root| selected.contains(root))
                })
                .map(|(_, plan)| plan)
                .collect::<Vec<_>>();
            let mut roots = selected.to_vec();
            for plan in plans {
                for root in &plan.roots {
                    if !roots.contains(root) {
                        roots.push(root.clone());
                    }
                }
                for (id, variant) in &plan.variants {
                    let target = targets
                        .get_mut(id)
                        .with_context(|| format!("missing variant target `{id}`"))?;
                    let target = Arc::make_mut(target);
                    target.attrs.extend(variant.attrs.clone());
                    for dep in &variant.after {
                        if !target.dependency_ids().any(|id| id == dep) {
                            Arc::make_mut(&mut target.definition_deps).push(Arc::new(dep.clone()));
                        }
                    }
                }
            }
            let mut retained = HashSet::new();
            for id in &roots {
                let target = targets
                    .get(id)
                    .with_context(|| format!("missing bare build root `{id}`"))?;
                if target.deferred.is_some() || self.analyzer.target_kind_has_impl(&target.kind) {
                    retained.insert(id.clone());
                }
            }
            let reachable = self.reachable_in(retained.iter().cloned(), &targets)?;
            let mut context = self.build_context();
            context.replay = None;
            context.reuse_target_outcomes = false;
            let mut outcomes = BuildScheduler::new(
                run_id,
                context,
                &targets,
                &reachable,
                &retained,
                &self.uncached_work,
            )
            .run()
            .await?;
            let resolved = self.graph_targets();
            let mut records = Vec::new();
            for id in roots {
                let outcome = outcomes.remove(&id);
                if let Some(outcome) = &outcome {
                    materialize_cached_outputs(outcome, self.repair()).await?;
                }
                let target = resolved
                    .get(&id)
                    .with_context(|| format!("missing completed bare build root `{id}`"))?;
                records.push((target.clone(), outcome));
            }
            self.persist_graph_tool_cache();
            Ok(records)
        })
    }

    fn reachable_analysis_targets(&self, target: &GraphTarget) -> Result<HashSet<String>> {
        self.reachable_analysis_targets_from([target.label.id.clone()])
    }

    /// Fails when `target` depends on an id no graph target declares, instead
    /// of building it as if the dependency were absent.
    fn ensure_dependencies_declared(
        &self,
        target: &GraphTarget,
        targets: &HashMap<String, Arc<GraphTarget>>,
    ) -> Result<()> {
        self.ensure_non_definition_dependencies_declared(target, targets)?;
        self.ensure_role_declared(target, "definition_deps", target.definition_ids(), targets)
    }

    fn ensure_non_definition_dependencies_declared(
        &self,
        target: &GraphTarget,
        targets: &HashMap<String, Arc<GraphTarget>>,
    ) -> Result<()> {
        self.ensure_role_declared(target, "deps", &target.deps, targets)?;
        for (role, deps) in &target.dependency_edges {
            self.ensure_role_declared(target, role.as_str(), deps, targets)?;
        }
        Ok(())
    }

    fn ensure_role_declared<'a>(
        &self,
        target: &GraphTarget,
        role: &str,
        deps: impl IntoIterator<Item = &'a String>,
        targets: &HashMap<String, Arc<GraphTarget>>,
    ) -> Result<()> {
        if let Some(missing) = deps.into_iter().find(|id| !targets.contains_key(*id)) {
            let diagnostic = struo_frontend::missing_dependency_diagnostic(
                target,
                role,
                missing,
                targets.keys().map(String::as_str),
            );
            return Err(self.resolver_failure_or(
                missing,
                anyhow::Error::new(struo_frontend::analysis::AnalysisFailure { diagnostic }),
            ));
        }
        Ok(())
    }

    fn reachable_analysis_deps(&self, target: &GraphTarget) -> Result<HashSet<String>> {
        let targets = self.graph_targets();
        self.ensure_dependencies_declared(target, &targets)?;
        let roots = target.dependency_ids().filter_map(|dep_id| {
            let dep = targets.get(dep_id)?;
            (dep.deferred.is_some() || self.analyzer.target_kind_has_impl(&dep.kind))
                .then(|| dep_id.clone())
        });
        self.reachable_analysis_targets_from(roots)
    }

    fn reachable_analysis_targets_from(
        &self,
        roots: impl IntoIterator<Item = String>,
    ) -> Result<HashSet<String>> {
        let targets = self.graph_targets();
        self.reachable_in(roots, &targets)
    }

    fn reachable_in(
        &self,
        roots: impl IntoIterator<Item = String>,
        targets: &HashMap<String, Arc<GraphTarget>>,
    ) -> Result<HashSet<String>> {
        let mut reachable = HashSet::new();
        let mut queued = rustc_hash::FxHashSet::default();
        let mut checked_definition_deps = rustc_hash::FxHashSet::default();
        let mut stack = Vec::new();
        for root in roots {
            if queued.insert(root.clone()) {
                stack.push(root);
            }
        }
        while let Some(target_id) = stack.pop() {
            let target = targets.get(&target_id).cloned();
            reachable.insert(target_id);
            let Some(target) = target else {
                continue;
            };
            self.ensure_non_definition_dependencies_declared(&target, targets)?;
            for dep_id in target
                .deps
                .iter()
                .chain(target.dependency_edges.values().flatten())
            {
                if queued.contains(dep_id) {
                    continue;
                }
                let Some(dep) = targets.get(dep_id) else {
                    continue;
                };
                if dep.deferred.is_some() || self.analyzer.target_kind_has_impl(&dep.kind) {
                    queued.insert(dep_id.clone());
                    stack.push(dep_id.clone());
                }
            }
            if !target.definition_deps.is_empty() {
                let ptr = Arc::as_ptr(&target.definition_deps);
                if !checked_definition_deps.contains(&ptr) {
                    self.ensure_role_declared(
                        &target,
                        "definition_deps",
                        target.definition_ids(),
                        targets,
                    )?;
                    checked_definition_deps.insert(ptr);
                    for dep_id in target.definition_ids() {
                        if queued.contains(dep_id) {
                            continue;
                        }
                        let Some(dep) = targets.get(dep_id) else {
                            continue;
                        };
                        if dep.deferred.is_some() || self.analyzer.target_kind_has_impl(&dep.kind) {
                            queued.insert(dep_id.clone());
                            stack.push(dep_id.clone());
                        }
                    }
                }
            }
        }
        Ok(reachable)
    }

    async fn build_direct_analysis_deps(
        &self,
        target: &GraphTarget,
    ) -> Result<Vec<(String, BuildOutcome)>> {
        let reachable = self.reachable_analysis_deps(target)?;
        if reachable.is_empty() {
            if let Some(bus) = &self.event_bus {
                let root = std::slice::from_ref(&target.label.id);
                graph_plan::publish_changed(bus, &self.graph_targets(), &reachable, root);
            }
            return Ok(Vec::new());
        }

        let mut seen = HashSet::new();
        let direct_deps = target
            .dependency_ids()
            .filter(|dep_id| reachable.contains(*dep_id) && seen.insert((*dep_id).clone()))
            .cloned()
            .collect::<Vec<_>>();
        let retained = direct_deps.iter().cloned().collect::<HashSet<_>>();
        let mut outcomes = self
            .build_reachable_retaining(&target.label.id, &reachable, &retained, true)
            .await?;
        direct_deps
            .into_iter()
            .map(|dep_id| {
                let outcome = outcomes
                    .remove(&dep_id)
                    .with_context(|| format!("missing build outcome for dependency `{dep_id}`"))?;
                Ok((dep_id, outcome))
            })
            .collect()
    }

    async fn build_reachable(
        &self,
        root_id: &str,
        reachable: &HashSet<String>,
    ) -> Result<BuildOutcome> {
        let retained = HashSet::from([root_id.to_string()]);
        let mut outcomes = self
            .build_reachable_retaining(root_id, reachable, &retained, false)
            .await?;
        outcomes
            .remove(root_id)
            .with_context(|| format!("missing build outcome for `{root_id}`"))
    }

    async fn build_reachable_retaining(
        &self,
        root_id: &str,
        reachable: &HashSet<String>,
        retained: &HashSet<String>,
        read_later: bool,
    ) -> Result<HashMap<String, BuildOutcome>> {
        let targets = self.graph_targets();
        let mut context = self.build_context();
        // Nothing in this build reads a result back from the remote tier, so
        // dependents must not wait for it to get there.
        let cache = self.cache.deferring_publication();
        context.cache = cache.clone();
        context.retained_targets = Some(Arc::new(retained.clone()));
        let graph_digest = self
            .validated_replay_snapshot
            .as_ref()
            .filter(|_| {
                self.resolved_targets
                    .lock()
                    .expect("resolved graph lock")
                    .is_empty()
            })
            .and_then(deferred_replay::LocalSnapshot::validated_digest);
        let scheduler = BuildScheduler::new(
            root_id,
            context,
            &targets,
            reachable,
            retained,
            &self.uncached_work,
        )
        .with_graph_digest(graph_digest)
        .read_later(read_later)
        .with_completed(
            &self
                .discovery_outcomes
                .lock()
                .expect("discovery outcomes lock"),
        );
        let outcomes = scheduler.run().await;
        // A build that failed never reaches the commands that stop these.
        self.producers.machines().stop_all().await;
        // A failed build still publishes what succeeded before it failed.
        let flush_started = std::time::Instant::now();
        cache.flush_publications().await;
        tracing::debug!(
            duration_ms = flush_started.elapsed().as_millis(),
            "flushed queued cache publications"
        );
        outcomes
    }

    /// Snapshot the per-build values every spawned task needs.
    fn build_context(&self) -> BuildContext {
        // One executor slot per action the resource pool and the remote
        // quota would let run concurrently. Keeping the numbers in lockstep is
        // what makes a slot equivalent to a real long-lived worker:
        // if the pool ever had fewer slots than the concurrency
        // ceiling, actions would sometimes wait on the WorkerSlots
        // pool instead of the ResourcePool; if it had more, some
        // slots would never be picked.
        let workers = struo_session::bus_events::WorkerSlots::new(
            self.producers.max_parallel_work(&self.resources),
        );
        BuildContext {
            warned_targets: Arc::clone(&self.warned_targets),
            workspace: self.workspace.clone(),
            cache: self.cache.clone(),
            analyzer: self.analyzer.clone(),
            module_source_digest: Digest::of_bytes(self.analyzer.module_source().as_bytes()),
            tool_paths: Arc::clone(&self.tool_paths),
            source_digest_cache: self.source_digest_cache.clone(),
            analysis_memo: self.analysis_memo.clone(),
            unchanged: Arc::clone(&self.unchanged),
            changes: Arc::clone(&self.changes),
            target_outcomes: Arc::clone(&self.target_outcomes),
            reuse_target_outcomes: true,
            sandbox: self.sandbox,
            resources: Arc::clone(&self.resources),
            output_observer: self.output_observer.clone(),
            event_bus: self.event_bus.clone(),
            suppressed_target_lifecycle: Arc::clone(&self.suppressed_target_lifecycle),
            failure_reported_by_run: self.failure_reported_by_run.clone(),
            workers,
            producers: self.producers.clone(),
            resolved_targets: self.resolved_targets.clone(),
            completed_expansions: self.completed_expansions.clone(),
            expansion_budget: self.expansion_budget.clone(),
            replay: self.replay.clone(),
            pipeline: None,
            pending_outcomes: Arc::new(Mutex::new(Vec::new())),
            retained_targets: None,
        }
    }

    fn persist_graph_tool_cache(&self) {
        let Some(fingerprint) = self.tool_cache_fingerprint else {
            return;
        };
        let commands = self.analyzer.cacheable_tool_commands();
        if commands.as_slice() == self.cached_tool_commands.as_ref() {
            return;
        }
        if let Err(error) =
            write_graph_tool_cache(&self.workspace, fingerprint, &self.tool_paths, &commands)
        {
            tracing::debug!(%error, "failed to persist graph tool commands");
        }
    }

    pub fn observed_environment(&self) -> BTreeMap<String, Option<String>> {
        let mut environment = self.analyzer.observed_host_environment();
        for key in GRAPH_TOOL_ENVIRONMENT_KEYS
            .iter()
            .copied()
            .chain(["XDG_CACHE_HOME", "XDG_DATA_HOME"])
        {
            environment
                .entry(key.to_string())
                .or_insert_with(|| std::env::var(key).ok());
        }
        environment
    }

    pub fn observed_host_paths(&self) -> BTreeSet<OsString> {
        let mut paths = self.analyzer.observed_host_paths();
        paths.extend(self.tool_paths.values().map(OsString::from));
        // The watcher does not follow links or report Git's own files, so
        // those inputs are checked the way any other path outside its view is.
        paths.extend(
            self.source_digest_cache
                .observed_unwatched_paths()
                .into_iter()
                .map(|path| struo_core::source_path(&self.workspace, &path).into_os_string()),
        );
        paths
    }

    pub fn receipt_host_observations(
        &self,
    ) -> Option<struo_frontend::analysis::ReceiptHostObservations> {
        if self.tool_resolution_incomplete {
            return None;
        }
        let mut observations = self.analyzer.receipt_host_observations();
        observations.full_environment |=
            self.tool_cache_fingerprint.is_some() || self.discovery_memory.is_present();
        Some(observations)
    }

    pub fn observed_source_digests(&self, changes: Option<&[String]>) -> BTreeMap<String, Digest> {
        self.source_digest_cache.observed_digests_for(changes)
    }

    pub fn source_changes_match(&self, changes: Option<&[String]>) -> bool {
        self.source_digest_cache
            .changes_match(&self.workspace, changes)
    }
}

/// A reused outcome leaves its intermediate outputs in the cache rather than on
/// disk, so it is only usable while the local cache still holds the ones that
/// aren't on disk.
async fn intermediate_outputs_cached(
    outputs: &BTreeSet<String>,
    result: &ActionResult,
    workspace: &Path,
    cache: &CacheProvider,
) -> bool {
    for path in outputs {
        if workspace.join(path).symlink_metadata().is_ok() {
            continue;
        }
        let Some(digest) = result.outputs.get(path) else {
            return false;
        };
        if !cache.has_local_blob(digest).await.unwrap_or(false) {
            return false;
        }
    }
    true
}

/// Put a finished target's deferred outputs on disk.
///
/// Results whose paths overlap another's restore in order, since a later one
/// replaces part of an earlier one. The rest touch disjoint paths and restore
/// concurrently, bounded by how many actions may run at once.
fn materialized_output_blobs(outcome: &BuildOutcome) -> Vec<Digest> {
    if outcome.cache_keys.is_empty() {
        return outcome
            .resolved_available_inputs()
            .values()
            .map(|input| input.blob_digest)
            .collect();
    }
    let mut blobs: Vec<Digest> = outcome
        .result
        .outputs
        .iter()
        .filter(|(path, _)| !outcome.intermediate_outputs.contains(*path))
        .map(|(_, digest)| *digest)
        .collect();
    for result in &outcome.cached_results {
        for (path, digest) in &result.outputs {
            if !outcome.intermediate_outputs.contains(path) {
                blobs.push(*digest);
            }
        }
    }
    blobs
}

async fn materialize_cached_outputs(outcome: &BuildOutcome, repair: Repair<'_>) -> Result<()> {
    if outcome.cache_keys.is_empty() {
        // Actionless workspace roots select their dependency outputs. Inputs
        // already on disk are skipped, as action inputs are: a producer still
        // running holds their locks until it exits.
        let results = outcome
            .resolved_available_inputs()
            .iter()
            .filter(|(_, input)| !input.materialized)
            .map(|(path, input)| ActionResult {
                exit_code: 0,
                stdout: None,
                stderr: None,
                outputs: BTreeMap::from([(path.clone(), input.blob_digest)]),
            })
            .collect::<Vec<_>>();
        return materialization::restore_recovering(&results, repair).await;
    }
    materialization::restore_recovering(&outcome.cached_results, repair).await?;
    share_read_only_outputs(outcome, repair.workspace).await;
    Ok(())
}

/// Link identical files among the target's read-only outputs once they are all
/// on disk, before anything records their state.
async fn share_read_only_outputs(outcome: &BuildOutcome, workspace: &Path) {
    #[cfg(unix)]
    if !outcome.read_only_outputs.is_empty() {
        let outputs = outcome
            .read_only_outputs
            .iter()
            .filter_map(|path| struo_core::WorkspacePath::try_from(path.as_str()).ok())
            .collect();
        match struo_core::share_read_only_outputs(workspace, outputs).await {
            Ok(saved_bytes) => tracing::debug!(saved_bytes, "shared read-only output files"),
            Err(error) => tracing::warn!(%error, "could not share read-only output files"),
        }
    }
    #[cfg(not(unix))]
    let _ = (outcome, workspace);
}

/// Everything a target build needs that is the same for every target in
/// one graph build.
///
/// Cloned once per spawned build task. Every field is a handle or an
/// `Arc`, so a clone is a few refcount bumps rather than a deep copy of
/// the analyzer or the cache.
struct PendingTargetOutcome {
    pub target: Arc<GraphTarget>,
    pub analysis_key: String,
    pub providers: Vec<SharedProvider>,
    pub providers_by_role: BTreeMap<String, Vec<SharedProvider>>,
    pub observations: struo_frontend::analysis::AnalysisObservations,
    pub declared_inputs: struo_frontend::analysis::DeclaredInputs,
    pub early_input_layers: InputLayers,
    pub own_added: Vec<(String, AvailableInput)>,
    pub outcome: BuildOutcome,
}

#[derive(Clone)]
struct BuildContext {
    warned_targets: Arc<Mutex<HashSet<String>>>,
    pub workspace: PathBuf,
    pub cache: CacheProvider,
    pub analyzer: AnalysisEngine,
    pub module_source_digest: Digest,
    pub tool_paths: Arc<BTreeMap<String, String>>,
    pub source_digest_cache: SourceDigestCache,
    pub analysis_memo: AnalysisMemo,
    pub unchanged: Arc<UnchangedWorkspace>,
    pub changes: Arc<KnownChanges>,
    pub target_outcomes: Arc<TargetOutcomes>,
    pub reuse_target_outcomes: bool,
    pub sandbox: SandboxMode,
    pub resources: Arc<ResourcePool>,
    pub output_observer: Option<Arc<dyn ActionOutputObserver>>,
    /// When set, `build_one` publishes per-target lifecycle events onto
    /// this bus so the terminal reporter (and other subscribers) can
    /// render live per-dependency progress rather than only the
    /// top-level target's phase transitions.
    pub event_bus: Option<struo_core::RunEventBus>,
    pub suppressed_target_lifecycle: Arc<HashSet<String>>,
    pub failure_reported_by_run: Option<Arc<str>>,
    /// Bounded pool of executor slots. Each action acquires a slot
    /// before running and inherits the slot's stable `worker_id` for
    /// its `ActionCompleted` event. Sized to the host's parallel actions
    /// plus the remote request quota, the concurrency the runner allows.
    pub workers: struo_session::bus_events::WorkerSlots,
    pub producers: Producers,
    pub resolved_targets: Arc<Mutex<HashMap<String, Arc<GraphTarget>>>>,
    pub completed_expansions: Arc<Mutex<HashMap<String, Digest>>>,
    pub expansion_budget: Arc<Mutex<scheduler::ExpansionBudget>>,
    pub replay: Option<Arc<deferred_replay::ReplayState>>,
    pub pipeline: Option<Arc<pipeline::Pipeline>>,
    pub pending_outcomes: Arc<Mutex<Vec<PendingTargetOutcome>>>,
    pub retained_targets: Option<Arc<HashSet<String>>>,
}

impl BuildContext {
    fn repair(&self) -> Repair<'_> {
        Repair {
            workspace: &self.workspace,
            cache: &self.cache,
            source_digest_cache: Some(&self.source_digest_cache),
            resources: &self.resources,
            producers: &self.producers,
        }
    }
}

/// Analyse one target, reusing a stored analysis when its recorded answers
/// still hold.
///
/// Reuse is decided in two steps, and both have to pass. The name says the
/// call is the same one: same target definition, same dependency providers,
/// same verb, options, configuration, prelude, and executable. The
/// recorded answers say the host has not moved under it. Either check failing
/// means running the implementation, which is also what happens when there is
/// nothing stored.
#[allow(clippy::too_many_arguments)]
fn analyze_with_memo(
    analyzer: &AnalysisEngine,
    memo: &AnalysisMemo,
    unchanged: &UnchangedWorkspace,
    precomputed_key: Option<&str>,
    target: &GraphTarget,
    workspace: &Path,
    dep_providers: &[SharedProvider],
    dependency_providers: &BTreeMap<String, Vec<SharedProvider>>,
    verb: &str,
) -> Result<struo_frontend::analysis::AnalysisResult> {
    let key = if memo.is_enabled() {
        precomputed_key.map(ToOwned::to_owned).or_else(|| {
            memo.executable_identity().and_then(|identity| {
                analyzer.analysis_key(
                    target,
                    workspace,
                    dep_providers,
                    dependency_providers,
                    verb,
                    identity,
                )
            })
        })
    } else {
        None
    };
    if let Some(analysis) = key.as_deref().and_then(|key| memo.read(key)) {
        let stale = match analyzer.validate_observations(
            workspace,
            &analysis.observations,
            CommandPolicy::Rerun,
            unchanged,
        ) {
            Ok(()) => {
                tracing::trace!(target = %target.label.id, verb, "reused a stored analysis");
                return Ok(analysis);
            }
            Err(stale) => stale,
        };
        tracing::debug!(
            target = %target.label.id,
            verb,
            stale = %stale,
            "stored analysis no longer describes the host"
        );
    }
    let mut analysis = analyzer
        .analyze_target_verb_with_shared_dependency_roles(
            target,
            workspace,
            dep_providers,
            dependency_providers,
            verb,
        )
        .map_err(|error| name_unknown_attributes(workspace, target, error))
        .with_context(|| format!("analysing {}", target.label.id))?;
    if let Some(key) = key.as_deref() {
        memo.write(key, &mut analysis);
    }
    Ok(analysis)
}

fn report_reused_actions(
    bus: &struo_core::RunEventBus,
    target_id: &str,
    actions: &[PerActionOutcome],
    started: i64,
) {
    for action in actions {
        struo_session::bus_events::action_completed(
            bus,
            target_id,
            "build",
            action.index,
            action.identifier.as_deref(),
            action.display_name.as_deref(),
            &action.source_files,
            action.presentation.as_ref(),
            action.history.as_ref(),
            0,
            true,
            action.exit_code,
            started,
            "",
            0,
            0,
            &action.action_digest.to_string(),
            0,
        );
    }
}

#[allow(clippy::too_many_lines)]
async fn build_one(
    context: BuildContext,
    target: Arc<GraphTarget>,
    inputs: DependencyInputs,
) -> Result<(String, BuildOutcome)> {
    let BuildContext {
        warned_targets,
        workspace,
        cache,
        analyzer,
        module_source_digest,
        tool_paths,
        source_digest_cache,
        analysis_memo,
        unchanged,
        changes,
        target_outcomes,
        reuse_target_outcomes,
        sandbox,
        resources,
        output_observer,
        event_bus,
        suppressed_target_lifecycle,
        failure_reported_by_run: _,
        workers,
        producers,
        resolved_targets: _,
        completed_expansions: _,
        expansion_budget: _,
        replay,
        pipeline,
        pending_outcomes,
        retained_targets,
    } = context;
    let DependencyInputs {
        providers,
        providers_by_role,
        action_digests,
        definition_action_digests,
        input_layers,
        early_dependencies,
    } = inputs;
    let borrowed_inputs = input_layers.flatten_borrowed();
    let analyzer = analyzer.pinned();

    ensure_graph_target_valid(&target)?;
    check_execution_attributes(&analyzer, &workspace, &target, &warned_targets)?;
    let target_id = target.label.id.clone();
    let build_started_at = std::time::Instant::now();
    let build_started_at_epoch_ms = struo_session::bus_events::now_ms();
    let already_reported = producers.already_reported(&target_id);
    let publish_lifecycle = !already_reported && !suppressed_target_lifecycle.contains(&target_id);
    if publish_lifecycle && !producers.already_started(&target_id) {
        if let Some(bus) = &event_bus {
            struo_session::bus_events::target_executing(bus, &target_id);
        }
        producers.note_started(&target_id);
    }
    // Names this build: the same target definition, reached through the same
    // dependency outcomes, analysed by the same code against the same
    // configuration. Computed once and used both to look for a recorded
    // outcome and, failing that, for a recorded analysis.
    let analysis_key = analysis_memo
        .executable_identity()
        .and_then(|identity| {
            analyzer.analysis_key(
                &target,
                &workspace,
                &providers,
                &providers_by_role,
                "build",
                identity,
            )
        })
        .map(|key| match producers.local_state() {
            Some(state) => format!("{key}:workspace:{}", state.workspace_key()),
            None => key,
        });
    let outcome_key = analysis_key
        .as_deref()
        .filter(|_| reuse_target_outcomes && !early_dependencies)
        .map(|key| match &definition_action_digests {
            Some((defs, sorted)) => target_outcomes::key_borrowed_split(
                key,
                &action_digests,
                defs,
                *sorted,
                &borrowed_inputs,
            ),
            None => target_outcomes::key_borrowed(key, &action_digests, &borrowed_inputs),
        });
    drop(action_digests);
    drop(definition_action_digests);
    if let Some(key) = &outcome_key {
        let populate_available_inputs = retained_targets
            .as_ref()
            .is_none_or(|retained| retained.contains(&target_id));
        let reused = target_outcomes
            .reuse_with_borrowed_inputs(
                &target,
                key,
                &changes,
                &borrowed_inputs,
                &input_layers,
                &producers,
                &cache,
                Some(&source_digest_cache),
                producers.may_start_over(),
                populate_available_inputs,
                |observations| {
                    if let Some(replay) = &replay {
                        replay.observe(&target_id, observations, &[]);
                    }
                    analyzer.observations_hold(
                        &workspace,
                        observations,
                        CommandPolicy::Rerun,
                        &unchanged,
                    )
                },
            )
            .await;
        if let Some(outcome) = reused {
            if outcome.workspace_local {
                producers.mark_private(&target_id, outcome.result.outputs.keys());
            }
            if target_outcomes.marks_use() {
                let provider = if outcome.workspace_local {
                    cache.local_tier()
                } else {
                    cache.clone()
                };
                provider
                    .mark_actions_used(outcome.cache_keys.iter().copied())
                    .await;
            }
            target_outcomes.carry_forward(&target_id);
            if let Some(bus) = &event_bus {
                let duration_ms =
                    u64::try_from(build_started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
                let was_cached = matches!(outcome.cache_state, struo_core::EvidenceCacheState::Hit);
                if !already_reported {
                    report_reused_actions(
                        bus,
                        &target_id,
                        &outcome.per_action_outcomes,
                        build_started_at_epoch_ms,
                    );
                }
                if publish_lifecycle {
                    struo_session::bus_events::target_completed(
                        bus,
                        &target_id,
                        duration_ms,
                        was_cached,
                        outcome.result.exit_code,
                    );
                }
            }
            return Ok((target_id, outcome));
        }
    }
    tracing::trace!(
        target = %target_id,
        dep_providers = providers.len(),
        dependency_roles = providers_by_role.len(),
        "starting graph target analysis"
    );
    // Cheap refcount bumps so the analyzer task and the action runner
    // both reach the same `GraphTarget` without deep-cloning it.
    let analysis_target = Arc::clone(&target);
    let analysis_workspace = workspace.clone();
    let memo_key = analysis_key.clone();
    let pending_providers = (reuse_target_outcomes && early_dependencies)
        .then(|| (providers.clone(), providers_by_role.clone()));
    let planner = analyzer.clone();
    let mut analysis = tokio::task::spawn_blocking(move || {
        analyze_with_memo(
            &analyzer,
            &analysis_memo,
            &unchanged,
            memo_key.as_deref(),
            &analysis_target,
            &analysis_workspace,
            &providers,
            &providers_by_role,
            "build",
        )
    })
    .await
    .context("joining graph analysis task")??;
    let capture = analysis
        .actions
        .iter()
        .any(struo_frontend::analysis::DeclaredAction::is_workspace_capture);
    let observations = if capture {
        analysis.observations.clone()
    } else {
        std::mem::take(&mut analysis.observations)
    };
    // A result found by a secret's fingerprint must be looked up again with
    // the current credential, so the target's outcome can't stand in for it.
    let requires_action_replay =
        capture
            || analysis.actions.iter().any(|action| {
                action.inherit_parent_env
                    || (!action.secrets.is_empty()
                        && action.secrets.caching
                            == struo_frontend::analysis::SecretCaching::Identity)
                    || matches!(
                action.operation,
                Some(
                    struo_frontend::analysis::DeclaredActionOperation::ExpandActions { .. }
                        | struo_frontend::analysis::DeclaredActionOperation::ExtractArchive { .. }
                        | struo_frontend::analysis::DeclaredActionOperation::ExtractZip { .. }
                )
            )
            });
    if let Some(replay) = &replay {
        replay.observe(&target_id, &observations, &analysis.actions);
    }
    let mut action_inputs = analysis
        .actions
        .iter()
        .map(|action| (action.inputs.clone(), action.input_discovery.clone()))
        .collect::<Vec<_>>();
    tracing::trace!(
        target = %target_id,
        declared_actions = analysis.actions.len(),
        declared_outputs = analysis.declared_outputs.len(),
        "finished graph target analysis"
    );

    let mut outcome = run_declared_actions_with(
        Some(&planner),
        &workspace,
        &cache,
        module_source_digest,
        &target,
        "build",
        analysis,
        borrowed_inputs
            .iter()
            .map(|&(path, input)| (path.to_owned(), input))
            .collect(),
        &tool_paths,
        Some(&source_digest_cache),
        sandbox,
        &resources,
        output_observer.as_deref(),
        event_bus.as_ref(),
        &workers,
        &producers,
        pipeline.as_deref(),
    )
    .await?;
    outcome.input_layer =
        InputLayer::between(&input_layers, &borrowed_inputs, &outcome.available_inputs);
    target_outcomes.note_used(&outcome);
    // The record names what the actions read. That adds files read outside the
    // declared inputs, and leaves out candidates nothing read: editing one of
    // those keeps every action's result.
    let mut discovered_complete = true;
    let mut discovered = Vec::new();
    for (inputs, discovery) in &mut action_inputs {
        let Some((discovery, digest)) = discovery.as_ref().and_then(|discovery| {
            let digest = outcome.result.outputs.get(&discovery.record)?;
            Some((discovery, digest))
        }) else {
            continue;
        };
        match actions::recorded_paths(&cache, digest).await {
            Ok(Some(paths)) => discovered.extend(paths),
            _ => discovered_complete = false,
        }
        *inputs = std::mem::take(inputs).without(&discovery.candidates.iter().collect());
    }
    let mut declared_inputs = struo_frontend::analysis::DeclaredInputs::concat(
        action_inputs.into_iter().map(|(inputs, _)| inputs),
    );
    // Hashing now is safe only for files no action read. A discovered file with
    // no digest may have changed since the action read it.
    if reuse_target_outcomes && !requires_action_replay && discovered_complete {
        let read = discovered.iter().collect::<HashSet<_>>();
        source_digest_cache.cover_files(
            &workspace,
            declared_inputs.iter().filter(|path| !read.contains(path)),
        );
    }
    if !discovered.is_empty() {
        declared_inputs =
            struo_frontend::analysis::DeclaredInputs::concat([declared_inputs, discovered.into()]);
    }
    if let Some(analysis_key_str) = analysis_key.as_deref().filter(|_| reuse_target_outcomes) {
        if !requires_action_replay && discovered_complete {
            if let Some(key) = outcome_key {
                target_outcomes.record_with_inputs(
                    &target,
                    key,
                    &observations,
                    &declared_inputs,
                    &borrowed_inputs,
                    &outcome,
                    &resources,
                );
            } else if let Some((providers, providers_by_role)) = pending_providers {
                let own_added =
                    input_layers::added_inputs(&borrowed_inputs, &outcome.available_inputs)
                        .map(|(path, input)| (path.clone(), *input))
                        .collect();
                let saved_available = std::mem::take(&mut outcome.available_inputs);
                let pending_outcome = outcome.clone();
                outcome.available_inputs = saved_available;
                pending_outcomes
                    .lock()
                    .expect("pending target outcomes lock poisoned")
                    .push(PendingTargetOutcome {
                        target: Arc::clone(&target),
                        analysis_key: analysis_key_str.to_owned(),
                        providers,
                        providers_by_role,
                        observations,
                        declared_inputs,
                        early_input_layers: input_layers,
                        own_added,
                        outcome: pending_outcome,
                    });
            }
        }
    }
    if publish_lifecycle {
        if let Some(bus) = &event_bus {
            let duration_ms =
                u64::try_from(build_started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
            let was_cached = matches!(outcome.cache_state, struo_core::EvidenceCacheState::Hit);
            struo_session::bus_events::target_completed(
                bus,
                &target_id,
                duration_ms,
                was_cached,
                outcome.result.exit_code,
            );
        }
    }
    Ok((target_id, outcome))
}

fn check_execution_attributes(
    analyzer: &AnalysisEngine,
    workspace: &Path,
    target: &GraphTarget,
    warned_targets: &Mutex<HashSet<String>>,
) -> Result<()> {
    let warnings = analyzer
        .check_attributes(target)
        .map_err(|error| name_unknown_attributes(workspace, target, error))
        .with_context(|| format!("analysing {}", target.label.id))?;
    if warnings.is_empty()
        || !warned_targets
            .lock()
            .expect("attribute warnings")
            .insert(target.label.id.clone())
    {
        return Ok(());
    }
    for diagnostic in warnings {
        let warning = format!(
            "warning: {}: {}. {}\n",
            target.label.id,
            diagnostic.message,
            diagnostic.repairs.join("; ")
        );
        struo_session::terminal::output()
            .line(&struo_session::terminal::captured_text(warning.as_bytes()));
    }
    Ok(())
}

/// A misspelled attribute reaches a target kind as a missing one, so its
/// failure never mentions the name that is wrong. Keep both repairs.
fn name_unknown_attributes(
    workspace: &Path,
    target: &GraphTarget,
    mut error: anyhow::Error,
) -> anyhow::Error {
    let Some(failure) = error.downcast_mut::<struo_frontend::analysis::AnalysisFailure>() else {
        return error;
    };
    let Ok(schemas) = struo_frontend::target_kind_schemas_for_workspace(workspace) else {
        return error;
    };
    let Some(schema) = schemas.iter().find(|schema| schema.kind == target.kind) else {
        return error;
    };
    let names = schema.attrs.iter().map(|attr| attr.name.as_str());
    let repairs = target
        .attrs
        .keys()
        .filter(|name| !names.clone().any(|known| known == name.as_str()))
        .filter_map(|name| {
            struo_frontend::nearest_name(name, names.clone()).map(|nearest| {
                format!(
                    "`{}` has no attribute `{name}`. Rename it to `{nearest}`",
                    target.kind
                )
            })
        });
    failure.diagnostic.repairs.extend(repairs);
    error
}

pub fn ensure_graph_target_valid(target: &GraphTarget) -> Result<()> {
    let Some(diagnostic) = target.diagnostics.first() else {
        return Ok(());
    };
    Err(anyhow::Error::new(
        struo_frontend::analysis::AnalysisFailure {
            diagnostic: diagnostic.clone(),
        },
    ))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod handoff_tests {
    use super::*;

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn handoff_retains_uncached_metadata_and_restores_its_outputs_without_seed_reload() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.star"), "").unwrap();
        let cache = CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cas")));
        let digest = cache.put_blob(b"exact parent metadata").await.unwrap();
        std::fs::create_dir(workspace.path().join("metadata-dir")).unwrap();
        let directory_digest = cache
            .put_blob(b"struo.directory_output.v1\n")
            .await
            .unwrap();
        let graph: Vec<GraphTarget> = serde_json::from_value(serde_json::json!([{
            "label": {"package": "", "name": "discovered", "id": "discovered"},
            "kind": "artifact",
            "verbs": []
        }]))
        .unwrap();
        let mut resolved = super::super::configuration::resolve(
            workspace.path(),
            &ConfigurationOverrides::default(),
        )
        .unwrap();
        resolved
            .prepare_build_selection(workspace.path(), SandboxMode::Off)
            .unwrap();
        let parent = BuildSession::new_with_options_with_configuration(
            workspace.path(),
            &cache,
            graph.clone(),
            AnalysisOptions::default(),
            SandboxMode::default(),
            &resolved,
        )
        .await
        .unwrap();
        parent.producers.record_fingerprint(
            "metadata-dir",
            directory_digest,
            actions::legacy_outputs::FingerprintKind::Directory,
            "discovered",
        );
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([
                ("metadata.txt".into(), digest),
                ("metadata-dir".into(), directory_digest),
            ]),
        };
        parent.discovery_outcomes.lock().unwrap().insert(
            "discovered".into(),
            BuildOutcome {
                workspace_local: true,
                provider: serde_json::json!({"discovered": ["unpromised-test"]}).into(),
                action_digest: digest,
                input_digest: None,
                input_fingerprint: None,
                source_digests: None,
                available_inputs: BTreeMap::new(),
                outputs: vec!["metadata.txt".into()],
                cache_tag: "bypass",
                cache_state: EvidenceCacheState::Bypass,
                result,
                cached_results: Vec::new(),
                intermediate_outputs: BTreeSet::new(),
                read_only_outputs: BTreeSet::new(),
                per_action_outcomes: Vec::new(),
                tracked_reads: None,
                cache_keys: Vec::new(),
                input_layer: Some(InputLayer::whole(&BTreeMap::from([(
                    "metadata.txt".to_string(),
                    AvailableInput {
                        blob_digest: digest,
                        same_target: false,
                        materialized: true,
                    },
                )]))),
            },
        );
        let loading = parent.loading.clone();
        let snapshot = serde_json::to_vec(&parent.discovery_handoff().unwrap()).unwrap();
        let mut child_resolved = resolved.clone();
        child_resolved.discovery = serde_json::from_slice(&snapshot).unwrap();
        assert_eq!(child_resolved.load_graph(workspace.path()).unwrap(), graph);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let gate = struo_core::WorkspaceExecutionLease::acquire(workspace.path(), true)
            .await
            .unwrap();
        let child_load = Box::pin(BuildSession::load_workspace_with_configuration(
            workspace.path(),
            &cache,
            SandboxMode::default(),
            &child_resolved,
            &KnownChanges::Unknown,
        ));
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let mut child_load = child_load;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(75), &mut child_load)
                    .await
                    .is_err()
            );
            assert!(
                !workspace.path().join("metadata.txt").exists(),
                "handoff restored outputs before acquiring the workspace gate"
            );
            drop(gate);
        }
        let child = child_load
            .await
            .unwrap()
            .with_resource_limits(ResourceLimits::new(2, 2 * 1024 * 1024 * 1024));
        assert!(child
            .producers
            .has_fingerprint("metadata-dir", directory_digest));
        assert!(child.producers.workspace_target("discovered"));
        assert_eq!(child.loading, loading);
        assert_eq!(
            std::fs::read(workspace.path().join("metadata.txt")).unwrap(),
            b"exact parent metadata"
        );
        assert!(child.performed_uncached_work());
        assert!(child.replay.is_none());
        assert!(workspace.path().join("metadata-dir").is_dir());
        {
            let outcomes = child.discovery_outcomes.lock().unwrap();
            let outcome = &outcomes["discovered"];
            assert_eq!(outcome.cache_tag, EvidenceCacheState::Bypass.as_str());
            assert_eq!(outcome.action_digest, digest);
            assert_eq!(
                outcome.provider["discovered"],
                serde_json::json!(["unpromised-test"])
            );
            let inputs = outcome.resolved_available_inputs();
            assert_eq!(inputs.len(), 1);
            assert_eq!(inputs["metadata.txt"].blob_digest, digest);
            assert!(inputs["metadata.txt"].materialized);
        }
        assert!(resolved.load_graph(workspace.path()).unwrap().is_empty());
        std::fs::write(workspace.path().join("struo.star"), "").unwrap();
        assert!(BuildSession::load_workspace_with_configuration(
            workspace.path(),
            &cache,
            SandboxMode::default(),
            &child_resolved,
            &KnownChanges::default(),
        )
        .await
        .is_err());
    }
}
