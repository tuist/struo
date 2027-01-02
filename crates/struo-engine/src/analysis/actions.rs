use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use serde::Serialize;
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{
    validate_action_contract_with_options, workspace_mise_command, workspace_prepared_tool_env,
    workspace_tool_env_with_executables, Action, ActionContractOptions, ActionOutputObserver,
    EvidenceCacheState, EvidenceRecord, EvidenceSubject, FilesystemOperation, InputDigestBuilder,
    InputFingerprintComponent, InputFingerprintManifest, ResourcePool, SandboxMode, WorkspacePath,
};
use struo_frontend::analysis::{
    AnalysisObservations, AnalysisResult, DeclaredAction, DeclaredActionOperation, DeclaredArgFile,
    DeclaredInputDiscovery, DeclaredPreparePathMode, SharedProvider,
};
use struo_frontend::GraphTarget;

#[cfg(test)]
use struo_core::ResourceRequest;

use super::output_state;
use super::source_digest_cache::SourceDigestCache;
use super::{AvailableInput, BuildOutcome, PerActionOutcome};

mod ahead;
mod completed_outputs;
mod discovered_inputs;
pub(crate) use discovered_inputs::outputs_hold_checkout;
mod input_sets;
pub(super) mod legacy_outputs;
mod lint_report;
mod local_reuse;
mod lowering;
mod output_locks;
mod pending_outputs;
mod preparation;
mod provider;
mod readiness;
mod recovery;
mod remote_lookup;
mod restored;
mod runner;

use self::legacy_outputs::capture_step;
mod scheduling;
mod secret_grants;
mod source_check;
mod uncached;
mod uncached_process;
pub(super) mod warm_up;
mod worker_lease;

#[cfg(test)]
use uncached::{capture_uncached_outputs, capture_uncached_outputs_admitted, run_uncached_action};

pub(super) use self::discovered_inputs::recorded_paths;
use self::lowering::{
    available_outputs_of, declared_action_inputs, declared_arg_file_format_name,
    declared_to_action, enclosing_available_output, ensure_output_parent_dirs,
    generated_input_children, materialize_declared_arg_files, missing_declared_inputs,
    prepare_declared_action_with_inputs, resolve_available_input, workspace_path,
};
pub(super) use self::recovery::{lookup_may_recover, Producers, Repair};
pub(super) use self::runner::run_declared_actions_with;
pub(super) use self::worker_lease::WorkerLease;

const FAILURE_OUTPUT_LIMIT: usize = 16 * 1024;
const EVIDENCE_FLUSH_BATCH_SIZE: usize = 128;

/// Which part of resolving an action a call does. A batch with inputs waiting
/// to be put on disk is looked up first, so only its misses restore theirs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ResolvePhase {
    /// Look the action up, and run it on a miss.
    Whole,
    /// Only look it up. A miss has no outcome.
    Lookup,
    /// Like `Lookup`, in this machine's cache only. What another process just
    /// stored is there, while a remote answer fetched earlier can be older.
    LocalLookup,
    /// Run it: a lookup just missed.
    AfterMiss,
    /// Only work out its key. There is no outcome.
    Key,
}

impl ResolvePhase {
    const fn only_looks_up(self) -> bool {
        matches!(self, Self::Lookup | Self::LocalLookup)
    }
}

#[derive(Clone)]
struct DeclaredActionRun<'a> {
    phase: ResolvePhase,
    observations: &'a struo_frontend::analysis::AnalysisObservations,
    workspace: &'a Path,
    cache: &'a CacheProvider,
    module_source_digest: Digest,
    target_id: &'a str,
    verb: &'a str,
    index: usize,
    declared: DeclaredAction,
    input_action_digests: &'a [(String, Digest)],
    available_inputs: &'a BTreeMap<String, AvailableInput>,
    source_digest_cache: Option<&'a SourceDigestCache>,
    prior_cached_results: PendingResults<'a>,
    record_success_evidence: bool,
    artifact_paths: &'a BTreeMap<String, u32>,
    sandbox: SandboxMode,
    resources: &'a Arc<ResourcePool>,
    output_observer: Option<&'a dyn ActionOutputObserver>,
    producers: &'a Producers,
    worker: Option<&'a WorkerLease<'a>>,
    pipeline: Option<&'a super::pipeline::Pipeline>,
    lint_report: Option<&'a str>,
}

struct DeclaredActionOutcome {
    digest: Digest,
    input_digest: Option<Digest>,
    input_fingerprint: InputFingerprintManifest,
    cache_state: EvidenceCacheState,
    /// What stands for the action in the keys of later ones when a source
    /// changed while it ran, so its own key does not say what it did.
    later_key: Option<Digest>,
    result: ActionResult,
    artifacts: BTreeMap<String, Digest>,
    evidence_record: Option<EvidenceRecord>,
    restored_outputs: pending_outputs::Restoration,
    /// The host's answers for every path an uncached action that tracks its
    /// reads touched, or `None` when it does not track them or its record is
    /// incomplete.
    tracked_reads: Option<AnalysisObservations>,
    /// Wall time spent hashing inputs and building the action digest
    /// (the "prepare" phase). Rendered as
    /// a distinct sub-span so cache-hit runs still show what
    /// consumed the wall clock instead of a 1 ms dash.
    prepare_ms: i64,
    /// Wall time spent inside cache probe + (on a miss) command
    /// execution. On a hit this is dominated by the remote `GetActionResult`
    /// round-trip; on a miss it's the command itself plus output upload.
    execute_ms: i64,
}

struct DeclaredActionsState {
    action_digests: Vec<Digest>,
    prior_actions_digest: Option<Digest>,
    input_digests: Vec<Digest>,
    input_fingerprints: Vec<InputFingerprintManifest>,
    available_inputs: BTreeMap<String, AvailableInput>,
    aggregate_cache_state: Option<EvidenceCacheState>,
    outputs: Vec<String>,
    result: ActionResult,
    cached_results: Vec<ActionResult>,
    /// Cache hits whose outputs are intermediate: restored only before an
    /// action that may read them without declaring them runs.
    pending_intermediate: Vec<ActionResult>,
    intermediate_outputs: BTreeSet<String>,
    read_only_outputs: BTreeSet<String>,
    evidence_records: Vec<EvidenceRecord>,
    per_action_outcomes: Vec<PerActionOutcome>,
    /// The tracked reads of every uncached action so far, or `None` once one
    /// ran without a complete record.
    tracked_reads: Option<AnalysisObservations>,
}

impl DeclaredActionsState {
    fn new(available_inputs: BTreeMap<String, AvailableInput>) -> Self {
        Self {
            action_digests: Vec::new(),
            prior_actions_digest: None,
            input_digests: Vec::new(),
            input_fingerprints: Vec::new(),
            available_inputs,
            aggregate_cache_state: None,
            outputs: Vec::new(),
            result: ActionResult {
                exit_code: 0,
                stdout: None,
                stderr: None,
                outputs: BTreeMap::new(),
            },
            cached_results: Vec::new(),
            pending_intermediate: Vec::new(),
            intermediate_outputs: BTreeSet::new(),
            read_only_outputs: BTreeSet::new(),
            evidence_records: Vec::new(),
            per_action_outcomes: Vec::new(),
            tracked_reads: Some(AnalysisObservations::default()),
        }
    }

    fn input_action_digests(&self, declared: &DeclaredAction) -> Vec<(String, Digest)> {
        let mut input_digests = Vec::new();
        if declared.depends_on_prior_actions {
            if let Some(digest) = self.prior_actions_digest {
                input_digests.push(("same-target:prior-actions".to_string(), digest));
            }
        }
        input_digests
    }

    fn record(
        &mut self,
        mut outcome: DeclaredActionOutcome,
        streams: bool,
        per_action: Option<PerActionOutcome>,
        policy: &CachedResultPolicy,
    ) {
        pending_outputs::mark_restored(self, &outcome.restored_outputs);
        self.per_action_outcomes.extend(per_action);
        if outcome.cache_state == EvidenceCacheState::Bypass {
            self.tracked_reads = self
                .tracked_reads
                .take()
                .zip(outcome.tracked_reads.take())
                .map(|(mut all, reads)| {
                    all.absorb(reads);
                    all
                });
        }
        // Later actions may read what this one left without declaring it. Its
        // key stands for that, unless it ran on sources the key does not name.
        self.prior_actions_digest = Some(extend_prior_actions_digest(
            self.prior_actions_digest,
            self.action_digests.len(),
            outcome.later_key.unwrap_or(outcome.digest),
        ));
        self.action_digests.push(outcome.digest);
        output_state::prune_replaced_descendants(
            &mut self.available_inputs,
            &outcome.result.outputs,
        );
        output_state::prune_replaced_descendants(&mut self.result.outputs, &outcome.result.outputs);
        self.available_inputs
            .extend(outcome.result.outputs.iter().map(|(path, digest)| {
                (
                    path.clone(),
                    AvailableInput {
                        blob_digest: *digest,
                        same_target: true,
                        materialized: outcome.cache_state != EvidenceCacheState::Hit,
                    },
                )
            }));
        self.input_digests.extend(outcome.input_digest);
        self.aggregate_cache_state = Some(
            self.aggregate_cache_state
                .map_or(outcome.cache_state, |current| {
                    aggregate_declared_action_cache_state(current, outcome.cache_state)
                }),
        );
        if streams {
            self.result.stdout = outcome.result.stdout;
            self.result.stderr = outcome.result.stderr;
        }
        self.result.outputs.extend(
            outcome
                .result
                .outputs
                .iter()
                .map(|(path, digest)| (path.clone(), *digest)),
        );
        for path in outcome.result.outputs.keys() {
            if policy.intermediate {
                self.intermediate_outputs.insert(path.clone());
            } else {
                self.intermediate_outputs.remove(path);
            }
            if policy.read_only {
                self.read_only_outputs.insert(path.clone());
            } else {
                self.read_only_outputs.remove(path);
            }
        }
        if outcome.cache_state != EvidenceCacheState::Hit {
            output_state::forget_replaced_materializations(
                &mut self.available_inputs,
                &policy.touched,
                &outcome.result.outputs,
            );
        }
        track_cached_result(&mut self.cached_results, &outcome, policy, false);
        track_cached_result(&mut self.pending_intermediate, &outcome, policy, true);
        self.input_fingerprints.push(outcome.input_fingerprint);
        self.evidence_records.extend(outcome.evidence_record);
    }

    /// The pending results the scheduler restores to disk before running an
    /// action under `policy`.
    pub(super) fn pending(&self) -> PendingResults<'_> {
        PendingResults {
            restored_at_end: &self.cached_results,
            intermediate: &self.pending_intermediate,
        }
    }

    fn take_evidence_records(&mut self) -> Vec<EvidenceRecord> {
        std::mem::take(&mut self.evidence_records)
    }

    fn finish(mut self, target_id: &str, provider: SharedProvider) -> BuildOutcome {
        deduplicate_outputs(&mut self.outputs);
        let cache_state = self
            .aggregate_cache_state
            .unwrap_or(EvidenceCacheState::Hit);
        let source_digests = self
            .input_fingerprints
            .iter()
            .flat_map(|fingerprint| &fingerprint.components)
            .filter(|component| component.category == "source")
            .try_fold(BTreeMap::new(), |mut sources, component| {
                if sources
                    .insert(component.label.clone(), component.digest)
                    .is_some_and(|previous| previous != component.digest)
                {
                    return None;
                }
                Some(sources)
            });
        let input_digest = compose_target_input_digest(&self.input_digests);
        let input_fingerprint =
            compose_target_input_fingerprint(input_digest, self.input_fingerprints);
        BuildOutcome {
            workspace_local: false,
            provider,
            action_digest: compose_target_action_digest(target_id, &self.action_digests),
            cache_keys: self.action_digests,
            input_digest,
            input_fingerprint,
            source_digests,
            available_inputs: self.available_inputs,
            outputs: self.outputs,
            cache_tag: cache_state.as_str(),
            cache_state,
            result: self.result,
            cached_results: self.cached_results,
            intermediate_outputs: self.intermediate_outputs,
            read_only_outputs: self.read_only_outputs,
            per_action_outcomes: self.per_action_outcomes,
            tracked_reads: self.tracked_reads,
            input_layer: None,
        }
    }
}

#[derive(Clone)]
struct DeclaredActionContext<'a> {
    phase: ResolvePhase,
    workspace: &'a Path,
    cache: &'a CacheProvider,
    input_cache: &'a CacheProvider,
    module_source_digest: Digest,
    input_action_digests: &'a [(String, Digest)],
    source_digest_cache: Option<&'a SourceDigestCache>,
    available_inputs: &'a BTreeMap<String, AvailableInput>,
    prior_cached_results: PendingResults<'a>,
    target_id: &'a str,
    verb: &'a str,
    index: usize,
    identifier: &'a str,
    argv: &'a [String],
    arg_files: &'a [DeclaredArgFile],
    input_fingerprint: InputFingerprintManifest,
    record_success_evidence: bool,
    resources: &'a Arc<ResourcePool>,
    output_observer: Option<&'a dyn ActionOutputObserver>,
    producers: &'a Producers,
    worker: Option<&'a WorkerLease<'a>>,
    input_discovery: Option<&'a DeclaredInputDiscovery>,
    pipeline: Option<&'a super::pipeline::Pipeline>,
    /// The result may depend on compiler state, so it stays on this machine.
    private: bool,
    /// Where the target's lint provider says the report is.
    lint_report: Option<&'a str>,
    /// The key of the same step with or without its state, which writes the
    /// same outputs.
    other_form: Option<Digest>,
}

impl DeclaredActionContext<'_> {
    fn repair(&self) -> Repair<'_> {
        Repair {
            workspace: self.workspace,
            cache: self.input_cache,
            source_digest_cache: self.source_digest_cache,
            resources: self.resources,
            producers: self.producers,
        }
    }

    /// Take a worker lane once the action is admitted, so a lane is never
    /// held by an action still queued for capacity or for its lock.
    async fn claim_worker(&self) {
        if let Some(worker) = self.worker {
            worker.claim().await;
        }
    }
}

/// A command that ran and exited with a status that is not a success.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct ActionExecutionFailure {
    message: String,
    /// The target the command belongs to.
    pub target: String,
    exit_code: i32,
    was_cached: bool,
}

struct DeclaredActionFailure<'a> {
    cache: &'a CacheProvider,
    identifier: &'a str,
    index: usize,
    target: &'a str,
    hint: Option<&'a str>,
    argv: &'a [String],
    arg_files: &'a [DeclaredArgFile],
    result: &'a ActionResult,
    ready_outputs: &'a [struo_frontend::analysis::DeclaredReadyOutput],
}

#[derive(Debug, Serialize)]
pub struct DeclaredActionValidation {
    pub index: usize,
    pub identifier: String,
    pub ran: bool,
    pub valid: bool,
    pub exit_code: i32,
    pub diagnostics: Vec<struo_frontend::Diagnostic>,
    pub limitations: Vec<String>,
    pub host_reads: Vec<String>,
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) async fn validate_declared_actions(
    workspace: &Path,
    cache: &CacheProvider,
    module_source_digest: Digest,
    target: &GraphTarget,
    analysis: AnalysisResult,
    available_inputs: &BTreeMap<String, AvailableInput>,
    selected_index: Option<usize>,
) -> Result<Vec<DeclaredActionValidation>> {
    let mut actions = analysis.actions;
    expose_target_tools(workspace, target, &mut actions, None).await?;
    if let Some(index) = selected_index {
        if index >= actions.len() {
            anyhow::bail!(
                "action index {index} is out of range for target `{}` with {} actions",
                target.label.id,
                actions.len()
            );
        }
    }

    let mut action_digests = Vec::new();
    let mut prior_actions_digest = None;
    let mut validations = Vec::new();
    for (index, declared) in actions.iter().enumerate() {
        let is_selected = selected_index.is_none_or(|selected| selected == index);
        if matches!(
            declared.operation,
            Some(DeclaredActionOperation::ExpandActions { .. })
        ) {
            if !is_selected {
                continue;
            }
            validations.push(DeclaredActionValidation {
                index,
                identifier: declared.identifier.clone().unwrap_or_default(),
                ran: false,
                valid: true,
                exit_code: 0,
                diagnostics: Vec::new(),
                limitations: vec![
                    "Deferred actions require their planning inputs to be built first.".to_string(),
                ],
                host_reads: Vec::new(),
            });
            continue;
        }
        let mut input_action_digests = Vec::new();
        if declared.depends_on_prior_actions {
            if let Some(digest) = prior_actions_digest {
                input_action_digests.push(("same-target:prior-actions".to_string(), digest));
            }
        }
        let missing_inputs = missing_declared_inputs(workspace, declared);
        if !missing_inputs.is_empty() {
            if is_selected {
                let identifier = declared
                    .identifier
                    .clone()
                    .unwrap_or_else(|| format!("action-{index}"));
                let mut diagnostics = Vec::new();
                let mut deferred = Vec::new();
                for input in missing_inputs {
                    let dependency_output = enclosing_available_output(available_inputs, &input)
                        .is_some_and(|(path, output)| path == &input || !output.materialized);
                    let prior_output = actions[..index].iter().any(|prior| {
                        use DeclaredActionOperation as Op;
                        let may_contain_files = matches!(
                            prior.operation,
                            None | Some(
                                Op::CopyPath { .. }
                                    | Op::LinkPath { .. }
                                    | Op::MaterializeHostTree { .. }
                                    | Op::ExtractArchive { .. }
                                    | Op::GitAcquire { .. }
                                    | Op::ExpandActions { .. }
                            )
                        );
                        prior.outputs.iter().any(|path| {
                            WorkspacePath::try_from(path.as_str()).is_ok_and(|output| {
                                output.as_str() == input
                                    || contains(&input, output.as_str())
                                    || (may_contain_files && contains(output.as_str(), &input))
                            })
                        })
                    });
                    if dependency_output || prior_output {
                        deferred.push(input);
                    } else {
                        diagnostics.push(
                            struo_frontend::Diagnostic::new(
                                "missing_input",
                                format!("action `{identifier}` ({index}): declared input `{input}` does not exist"),
                            )
                            .with_target(&target.label.id)
                            .with_attribute("inputs")
                            .with_repair(format!("Restore `{input}` or correct the input path")),
                        );
                    }
                }
                let mut limitations = Vec::new();
                if !deferred.is_empty() {
                    limitations.push(format!(
                        "action not validated in isolation: consumes inputs produced by prior actions or dependencies ({})",
                        deferred.join(", ")
                    ));
                }
                validations.push(DeclaredActionValidation {
                    index,
                    identifier,
                    ran: false,
                    valid: diagnostics.is_empty(),
                    exit_code: 0,
                    diagnostics,
                    limitations,
                    host_reads: Vec::new(),
                });
            }
            continue;
        }
        let action = declared_to_action(
            workspace,
            declared,
            module_source_digest,
            &input_action_digests,
            SandboxMode::Inputs,
        )?;
        prior_actions_digest = Some(extend_prior_actions_digest(
            prior_actions_digest,
            action_digests.len(),
            action.digest(),
        ));
        action_digests.push(action.digest());
        if !is_selected {
            continue;
        }

        let create_dirs = declared
            .create_dirs
            .iter()
            .map(|path| workspace_path(path, "create_dirs entry"))
            .collect::<Result<Vec<_>>>()?;
        let clean_paths = declared
            .clean_paths
            .iter()
            .map(|path| workspace_path(path, "clean_paths entry"))
            .collect::<Result<Vec<_>>>()?;
        let inline_files = declared
            .arg_files
            .iter()
            .map(|file| {
                Ok((
                    workspace_path(&file.path, "arg_files path")?,
                    lowering::declared_arg_file_content(file)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let report = validate_action_contract_with_options(
            &action,
            workspace,
            cache,
            &ActionContractOptions {
                clean_paths,
                create_dirs,
                inline_files,
                trace_helper: struo_host_tree::program::helper().ok(),
            },
        )
        .await
        .with_context(|| format!("validating action {index} for target `{}`", target.label.id))?;
        let identifier = declared
            .identifier
            .clone()
            .unwrap_or_else(|| format!("action-{index}"));
        let mut diagnostics = report
            .diagnostics
            .into_iter()
            .map(|diagnostic| {
                let attribute = match diagnostic.operation {
                    FilesystemOperation::Read
                    | FilesystemOperation::Modify
                    | FilesystemOperation::Delete
                    | FilesystemOperation::Access => "inputs",
                    FilesystemOperation::Write => "outputs",
                };
                let traced = diagnostic.code != "trace_unavailable";
                let mut converted = struo_frontend::Diagnostic::new(
                    diagnostic.code,
                    format!("action `{identifier}` ({index}): {}", diagnostic.message),
                )
                .with_target(target.label.id.clone());
                // A trace that could not run names no attribute to repair.
                if traced {
                    converted = converted.with_attribute(attribute);
                }
                for repair in diagnostic.repairs {
                    converted = converted.with_repair(repair);
                }
                converted
            })
            .collect::<Vec<_>>();
        if report.exit_code != 0 && diagnostics.is_empty() {
            diagnostics.push(
                struo_frontend::Diagnostic::new(
                    "action_execution_failed",
                    format!(
                        "action `{identifier}` ({index}) exited with code {} before its filesystem contract could be validated",
                        report.exit_code
                    ),
                )
                .with_target(target.label.id.clone())
                .with_repair(
                    "Inspect the action output, repair the command failure, and validate again",
                ),
            );
        }
        validations.push(DeclaredActionValidation {
            index,
            identifier,
            ran: true,
            valid: report.valid,
            exit_code: report.exit_code,
            diagnostics,
            limitations: report.limitations,
            host_reads: report.host_reads,
        });
    }
    Ok(validations)
}

#[cfg(test)]
pub(super) use runner::run_declared_actions;

fn extend_prior_actions_digest(
    prior: Option<Digest>,
    index: usize,
    action_digest: Digest,
) -> Digest {
    let mut builder = InputDigestBuilder::new(b"struo.prior_actions.v1\0");
    if let Some(prior) = prior {
        builder.push_keyed(b"prior", &prior);
    }
    builder.push_keyed(format!("action:{index}").as_bytes(), &action_digest);
    builder.finish()
}

/// How an action's result affects the cached outputs still waiting to be put on
/// disk when the target finishes.
pub(super) struct CachedResultPolicy {
    /// The action's outputs are only read by later actions of the target.
    pub(super) intermediate: bool,
    /// Nothing writes into the action's outputs once it finishes.
    pub(super) read_only: bool,
    /// The action restored every waiting output before it ran, if it ran.
    pub(super) restores_prior: bool,
    /// Paths the action writes, cleans, removes, or creates when it runs.
    pub(super) touched: Vec<TouchedPath>,
}

/// Cache hits whose outputs aren't on disk yet.
#[derive(Clone, Copy, Default)]
pub(super) struct PendingResults<'a> {
    /// Restored when the target finishes.
    pub(super) restored_at_end: &'a [ActionResult],
    /// Intermediate outputs, restored only before an action that may read
    /// them without declaring them.
    pub(super) intermediate: &'a [ActionResult],
}

impl<'a> PendingResults<'a> {
    fn all(self) -> impl DoubleEndedIterator<Item = &'a ActionResult> {
        self.restored_at_end.iter().chain(self.intermediate)
    }
}

/// A path an action changes when it runs.
pub(super) enum TouchedPath {
    /// Written, cleaned, or removed: whatever was at or under it is replaced.
    Replaced(String),
    /// Created as a directory: what is already under it stays.
    Created(String),
}

impl TouchedPath {
    fn path(&self) -> &str {
        let (Self::Replaced(path) | Self::Created(path)) = self;
        path
    }

    fn conflicts_with_artifact(&self, pending: &str) -> bool {
        let (path, replaces) = match self {
            Self::Replaced(path) => (path, true),
            Self::Created(path) => (path, false),
        };
        WorkspacePath::try_from(path.as_str()).is_ok_and(|path| {
            let path = path.as_str();
            if replaces {
                path.is_empty() || paths_overlap(pending, path)
            } else {
                pending == path || contains(pending, path)
            }
        })
    }

    /// Whether restoring `pending` after the action ran would undo some of
    /// what the action did.
    fn conflicts_with(&self, pending: &str) -> bool {
        match self {
            Self::Replaced(path) => paths_overlap(pending, path),
            Self::Created(path) => pending == path || contains(pending, path),
        }
    }
}

impl CachedResultPolicy {
    pub(super) fn for_action(declared: &DeclaredAction, batch_size: usize) -> Self {
        Self {
            intermediate: declared.intermediate,
            read_only: declared.read_only_outputs,
            restores_prior: batch_size == 1 && declared.depends_on_prior_actions,
            touched: touched_paths(declared),
        }
    }
}

/// Paths an action writes, cleans, removes, or creates when it runs.
fn touched_paths(declared: &DeclaredAction) -> Vec<TouchedPath> {
    let mut paths = declared
        .outputs
        .iter()
        .chain(&declared.clean_paths)
        .chain(&declared.stdout)
        .chain(&declared.stderr)
        .chain(declared.arg_files.iter().map(|file| &file.path))
        .cloned()
        .map(TouchedPath::Replaced)
        .chain(
            declared
                .create_dirs
                .iter()
                .cloned()
                .map(TouchedPath::Created),
        )
        .collect::<Vec<_>>();
    match &declared.operation {
        Some(DeclaredActionOperation::PreparePath {
            path,
            mode: DeclaredPreparePathMode::Remove | DeclaredPreparePathMode::Unlink,
        }) => paths.push(TouchedPath::Replaced(path.clone())),
        Some(DeclaredActionOperation::PreparePath {
            path,
            mode: DeclaredPreparePathMode::Directory,
        }) => paths.push(TouchedPath::Created(path.clone())),
        _ => {}
    }
    paths
}

/// Whether `outer` is a directory above `inner`.
fn contains(outer: &str, inner: &str) -> bool {
    inner
        .strip_prefix(outer)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether one path is the other or contains it.
fn paths_overlap(left: &str, right: &str) -> bool {
    left == right || contains(left, right) || contains(right, left)
}

/// The waiting outputs that would undo part of what the action does if they
/// were restored after it ran.
fn overlapping_results<'a>(
    results: impl Iterator<Item = &'a ActionResult>,
    touched: &[TouchedPath],
) -> Vec<ActionResult> {
    results
        .filter_map(|result| {
            let outputs = result
                .outputs
                .iter()
                .filter(|(path, _)| touched.iter().any(|touched| touched.conflicts_with(path)))
                .map(|(path, digest)| (path.clone(), *digest))
                .collect::<BTreeMap<_, _>>();
            (!outputs.is_empty()).then_some(ActionResult {
                exit_code: 0,
                stdout: None,
                stderr: None,
                outputs,
            })
        })
        .collect()
}

/// Keep one list of pending cache hits current after `outcome`: the outputs
/// restored when the target finishes, or, with `intermediate`, the ones
/// restored only for an action that may read them undeclared.
fn track_cached_result(
    cached_results: &mut Vec<ActionResult>,
    outcome: &DeclaredActionOutcome,
    policy: &CachedResultPolicy,
    intermediate: bool,
) {
    if outcome.cache_state != EvidenceCacheState::Hit {
        if policy.restores_prior {
            cached_results.clear();
            return;
        }
        // The action restored the waiting outputs it overlaps before it ran
        // and then changed them, so they must not be restored again over
        // what it left.
        for result in cached_results.iter_mut() {
            result.outputs.retain(|path, _| {
                !policy
                    .touched
                    .iter()
                    .any(|touched| touched.conflicts_with(path))
            });
        }
    }
    // A later output replaces an earlier one at the same path, so restoring
    // the earlier result when the target finishes would put stale bytes back.
    for result in cached_results.iter_mut() {
        output_state::prune_replaced_descendants(&mut result.outputs, &outcome.result.outputs);
        result
            .outputs
            .retain(|path, _| !outcome.result.outputs.contains_key(path));
    }
    cached_results.retain(|result| !result.outputs.is_empty());
    if outcome.cache_state == EvidenceCacheState::Hit
        && policy.intermediate == intermediate
        && !outcome.result.outputs.is_empty()
    {
        cached_results.push(outcome.result.clone());
    }
}

fn deduplicate_outputs(outputs: &mut Vec<String>) {
    outputs.sort();
    outputs.dedup();
}

async fn expose_target_tools(
    workspace: &Path,
    target: &GraphTarget,
    actions: &mut [DeclaredAction],
    resolved_paths: Option<&BTreeMap<String, String>>,
) -> Result<()> {
    if !actions.iter().any(needs_tool_environment) {
        return Ok(());
    }
    let ambient = super::graph_tools::ambient_tools(target);
    let tools = ambient
        .clone()
        .map(|tool| tool.name.as_str())
        .collect::<BTreeSet<_>>();
    if tools.is_empty() {
        return Ok(());
    }
    let executables = ambient
        .flat_map(|tool| tool.executables.iter().map(String::as_str))
        .collect::<BTreeSet<_>>();
    let Some(prefix) = workspace_mise_command(workspace)
        .await
        .context("building graph tool execution command")?
    else {
        return Ok(());
    };
    let tools = tools.into_iter().collect::<Vec<_>>();
    let executables = executables.into_iter().collect::<Vec<_>>();
    let tool_env = if let Some(resolved_paths) = resolved_paths {
        let paths = executables
            .iter()
            .filter_map(|executable| {
                resolved_paths
                    .get(*executable)
                    .map(PathBuf::from)
                    .or_else(|| host_executable_path(executable))
            })
            .collect::<Vec<_>>();
        workspace_prepared_tool_env(workspace, &tools, &paths)
            .context("building prepared graph tool execution environment")?
    } else {
        workspace_tool_env_with_executables(workspace, &tools, &executables, &[])
            .await
            .context("building graph tool execution environment")?
    };
    apply_tool_execution(&prefix, &tool_env, actions);
    Ok(())
}

pub(super) fn host_executable_path(executable: &str) -> Option<PathBuf> {
    let paths = env::var_os("PATH")?;
    let path_ext = env::var_os("PATHEXT");
    host_executable_path_in(executable, &paths, path_ext.as_deref())
}

fn host_executable_path_in(
    executable: &str,
    paths: &OsStr,
    path_ext: Option<&OsStr>,
) -> Option<PathBuf> {
    let candidates = if cfg!(windows) && Path::new(executable).extension().is_none() {
        let extensions = path_ext
            .and_then(OsStr::to_str)
            .unwrap_or(".COM;.EXE;.BAT;.CMD");
        extensions
            .split(';')
            .map(str::trim)
            .filter(|extension| !extension.is_empty())
            .flat_map(|extension| {
                [
                    format!("{executable}{extension}"),
                    format!("{executable}{}", extension.to_ascii_lowercase()),
                ]
            })
            .collect::<Vec<_>>()
    } else {
        vec![executable.to_string()]
    };
    env::split_paths(paths)
        .flat_map(|directory| {
            candidates
                .iter()
                .map(move |candidate| directory.join(candidate))
        })
        .find(|candidate| candidate.is_file() && !struo_core::is_mise_shim(candidate))
}

fn needs_tool_environment(action: &DeclaredAction) -> bool {
    action.operation.is_none() && !action.env.contains_key(struo_core::TOOL_SANDBOX_POLICY)
}

fn apply_tool_execution(
    prefix: &[String],
    tool_env: &BTreeMap<String, String>,
    actions: &mut [DeclaredAction],
) {
    for action in actions {
        if !needs_tool_environment(action) {
            continue;
        }
        action.argv.prepend(prefix);
        for (key, value) in tool_env {
            // The tool environment now contributes a curated PATH. A target
            // kind may already have set a PATH the action needs at execution
            // time, such as the Windows rustc runtime and proc-macro directories
            // that let rustc load its DLLs, or a JDK bin directory. Merge the two
            // so those entries survive instead of being overwritten, keeping the
            // action's own directories ahead of the mise-derived ones.
            if key == "PATH" {
                if let Some(existing) = action.env.get(key) {
                    let merged = merge_paths(existing, value);
                    action.env.insert(key.clone(), merged);
                    continue;
                }
            }
            action.env.insert(key.clone(), value.clone());
        }
        if action.sandbox.as_deref() == Some("read-only-workspace") {
            for (key, directory) in [
                ("MISE_STATE_DIR", "mise-state"),
                ("MISE_CACHE_DIR", "mise-cache"),
            ] {
                action.env.insert(
                    key.into(),
                    struo_core::private_path(directory).expect("static private path"),
                );
            }
        }
    }
}

/// Merge two `PATH` values, keeping `primary` entries first and appending the
/// entries from `secondary` that are not already present. This preserves the
/// directories a target kind places on an action's PATH when the tool
/// environment contributes its own PATH.
fn merge_paths(primary: &str, secondary: &str) -> String {
    if primary.is_empty() {
        return secondary.to_string();
    }
    if secondary.is_empty() {
        return primary.to_string();
    }
    let mut seen = BTreeSet::new();
    let mut ordered = Vec::new();
    for entry in env::split_paths(primary).chain(env::split_paths(secondary)) {
        if seen.insert(entry.clone()) {
            ordered.push(entry);
        }
    }
    match env::join_paths(ordered) {
        Ok(joined) => joined.to_string_lossy().into_owned(),
        // join_paths only fails when an entry contains the platform path
        // separator, which a real PATH directory cannot. Keep the action's own
        // PATH rather than dropping it.
        Err(_) => primary.to_string(),
    }
}

fn aggregate_declared_action_cache_state(
    current: EvidenceCacheState,
    next: EvidenceCacheState,
) -> EvidenceCacheState {
    match (current, next) {
        // An uncacheable action (Bypass) makes the whole target uncacheable:
        // a target that must re-run any action cannot be reported as a
        // reused cache hit, so Bypass dominates the aggregate.
        (EvidenceCacheState::Bypass, _) | (_, EvidenceCacheState::Bypass) => {
            EvidenceCacheState::Bypass
        }
        (EvidenceCacheState::Miss, _) | (_, EvidenceCacheState::Miss) => EvidenceCacheState::Miss,
        (EvidenceCacheState::Hit, EvidenceCacheState::Hit) => EvidenceCacheState::Hit,
    }
}

/// Resolve one declared action. Only [`ResolvePhase::Lookup`] returns no
/// outcome, for an action without a reusable result.
///
/// A command that can also run without its state looks for a shared result
/// first, then for one this machine built with state. It skips the first lookup
/// when it reads private bytes, because no other machine has results for them.
/// On a miss it uses the state only in a checkout that resolved it before:
/// state pays off when the same step is rebuilt, and a first build is worth
/// more as a result everyone can share.
#[allow(clippy::too_many_lines)]
async fn run_declared_action<'a>(
    mut run: DeclaredActionRun<'a>,
) -> Result<Option<DeclaredActionOutcome>> {
    let reads_private = run.producers.reads_private(run.target_id, &run.declared);
    anyhow::ensure!(
        run.declared.sandbox.as_deref() != Some("read-only-workspace")
            || run.declared.local_state.is_none(),
        "read-only-workspace cannot use managed local state"
    );
    let Some(state) = run
        .declared
        .local_state
        .clone()
        .filter(|state| !state.args.is_empty())
    else {
        // The original workspace is visible beyond the declared inputs. Keep
        // captures on this machine, even when a shared cache is configured.
        let private = reads_private
            || run.declared.local_state.is_some()
            || run.declared.is_workspace_capture();
        return Box::pin(run_planned_action(run, private, None, None)).await;
    };
    let producers = run.producers;
    let phase = run.phase;
    let mut shareable = run.clone();
    shareable.declared.local_state = None;
    if let (Some(directory), Some(link)) = (&state.output_dir, &state.output_link) {
        // Compilers also put temporary files beside their outputs, so what the
        // command as declared says about the directory goes through the link too.
        let argv = run
            .declared
            .argv
            .iter()
            .map(|arg| match arg.strip_prefix(directory.as_str()) {
                Some(rest) if rest.is_empty() || run.declared.outputs.contains(arg) => {
                    format!("{link}{rest}")
                }
                _ => arg.clone(),
            })
            .collect();
        run.declared.argv = argv;
    }
    for arg in state.args {
        run.declared.argv.push(arg);
    }
    let resolve = |run: &DeclaredActionRun<'a>, phase, private| {
        let mut run = run.clone();
        run.phase = phase;
        async move {
            let mut key = None;
            let outcome = Box::pin(run_planned_action(run, private, None, Some(&mut key))).await?;
            anyhow::Ok((outcome, key))
        }
    };
    // Another process can build the other form of this action while this one
    // waits for the outputs both write. Compiling again would replace files
    // that the other process is already reading, so reuse its result.
    let execute = |run: &DeclaredActionRun<'a>,
                   private,
                   other: &DeclaredActionRun<'a>,
                   other_private,
                   other_key| {
        let mut run = run.clone();
        run.phase = ResolvePhase::AfterMiss;
        let other = resolve(other, ResolvePhase::LocalLookup, other_private);
        async move {
            match Box::pin(run_planned_action(run.clone(), private, other_key, None)).await {
                Err(error) if error.is::<local_reuse::OtherFormBuilt>() => {}
                outcome => return outcome,
            }
            if let (Some(outcome), _) = other.await? {
                return Ok(Some(outcome));
            }
            Box::pin(run_planned_action(run, private, None, None)).await
        }
    };
    let (mut outcome, mut shareable_key, mut state_key) = (None, None, None);
    if phase != ResolvePhase::AfterMiss {
        if !reads_private {
            (outcome, shareable_key) = resolve(&shareable, ResolvePhase::Lookup, false).await?;
        }
        if outcome.is_none() {
            (outcome, state_key) = resolve(&run, ResolvePhase::Lookup, true).await?;
        }
        if outcome.is_none() && phase == ResolvePhase::Lookup {
            return Ok(None);
        }
    }
    let manager = producers.optional_state();
    if outcome.is_none() && manager.is_some_and(|manager| manager.has_built(&state.path)) {
        if shareable_key.is_none() {
            (_, shareable_key) = resolve(&shareable, ResolvePhase::Key, reads_private).await?;
        }
        outcome = match execute(&run, true, &shareable, reads_private, shareable_key).await {
            Err(error) if error.is::<local_reuse::StateUnavailable>() => {
                tracing::warn!(error = %format!("{error:#}"), target = %run.target_id, "building without local execution state");
                None
            }
            outcome => outcome?,
        };
    }
    if outcome.is_none() {
        if state_key.is_none() {
            (_, state_key) = resolve(&run, ResolvePhase::Key, true).await?;
        }
        outcome = execute(&shareable, reads_private, &run, true, state_key).await?;
    }
    if manager.is_some_and(|manager| !manager.has_built(&state.path)) {
        warm_up::request(run.workspace, &run.declared);
    }
    if let Some(Err(error)) = manager.map(|manager| manager.mark_built(&state.path)) {
        tracing::warn!(error = %format!("{error:#}"), "could not record a local build");
    }
    Ok(outcome)
}

#[allow(clippy::too_many_lines)]
async fn run_planned_action(
    run: DeclaredActionRun<'_>,
    private: bool,
    other_form: Option<Digest>,
    key: Option<&mut Option<Digest>>,
) -> Result<Option<DeclaredActionOutcome>> {
    let DeclaredActionRun {
        phase,
        observations,
        workspace,
        cache,
        module_source_digest,
        target_id,
        verb,
        index,
        mut declared,
        input_action_digests,
        available_inputs,
        source_digest_cache,
        prior_cached_results,
        record_success_evidence,
        artifact_paths,
        sandbox,
        resources,
        output_observer,
        producers,
        worker,
        pipeline,
        lint_report,
    } = run;
    let identifier_for_error = declared
        .identifier
        .clone()
        .unwrap_or_else(|| "<anonymous>".to_string());
    let cacheable = declared.cacheable;
    if let Some(state) = &declared.local_state {
        producers.register_state_owner(&state.path, target_id, index)?;
    }
    tracing::trace!(
        target = %target_id,
        action_index = index,
        identifier = %identifier_for_error,
        cacheable,
        inputs = declared.inputs.len(),
        outputs = declared.outputs.len(),
        "preparing declared graph action"
    );
    let prepare_started = std::time::Instant::now();
    if let Some(DeclaredActionOperation::ExtractZip {
        source,
        destination,
    }) = &declared.operation
    {
        struo_core::validate_local_zip_paths(
            workspace,
            &workspace_path(source, "ZIP input")?,
            &workspace_path(destination, "ZIP output")?,
        )?;
    }
    let secrets_stay_local =
        secret_cache_identity(workspace, target_id, verb, index, &mut declared, producers).await?;
    let input_cache = cache;
    let local_cache = cache.local_tier();
    let cache = if private || secrets_stay_local || phase == ResolvePhase::LocalLookup {
        &local_cache
    } else {
        cache
    };
    if private {
        local_reuse::scope_action(&mut declared)?;
    }
    if declared.private_artifact_outputs {
        let mut action = lowering::lower_command(&declared, None, sandbox)?;
        if let Action::RunCommand { remote, .. } = &mut action {
            *remote = producers.execution_for(target_id).map(Box::new);
        }
        let paths = |paths: &[String]| {
            paths
                .iter()
                .map(|path| workspace_path(path, "private artifact setup path"))
                .collect::<Result<Vec<_>>>()
        };
        let limits = artifact_paths
            .iter()
            .map(|(path, &limit)| Ok((workspace_path(path, "private artifact output")?, limit)))
            .collect::<Result<_>>()?;
        struo_core::Runner::validate_workspace_private_artifacts(
            &action,
            &paths(&declared.clean_paths)?,
            &paths(&declared.create_dirs)?,
            &limits,
        )?;
    }
    preparation::restore_generated_directories(
        &Repair {
            workspace,
            cache: input_cache,
            source_digest_cache,
            resources,
            producers,
        },
        &declared,
        available_inputs,
    )
    .await?;
    let preparation = producers
        .executors(resources)?
        .acquire_materialization()
        .await;
    if let Some(inputs) = unmaterialized_inputs_for(&declared, available_inputs) {
        producers
            .verify_fingerprints(workspace, &inputs, &preparation)
            .await
            .with_context(|| {
                format!(
                    "validating inputs for action {index} for {target_id} ({identifier_for_error})"
                )
            })?;
    }
    let input_discovery = discovered_inputs::active(&declared, sandbox, producers)?;
    let keyed = input_discovery.map(|discovery| discovered_inputs::keyed(&declared, discovery));
    let prepared = prepare_declared_action_with_inputs(
        workspace,
        keyed.as_ref().unwrap_or(&declared),
        module_source_digest,
        input_action_digests,
        available_inputs,
        source_digest_cache,
        sandbox,
    )
    .with_context(|| format!("building action {index} for {target_id} ({identifier_for_error})"))?;
    let stale_capture = declared.is_workspace_capture() && !observations.capture_inputs_hold();
    if stale_capture && phase.only_looks_up() {
        return Ok(None);
    }
    let cacheable = cacheable && !stale_capture;
    // Before anything can read what the command writes. A cacheable one is
    // marked once it is certain to run, since it can still reuse a result
    // without private bytes.
    if private && !cacheable {
        producers.mark_private(target_id, &declared.outputs);
    }
    let mut action = prepared.action;
    // A remote worker pins its own roots when the action is placed, so only
    // a local run hashes this host's installations, under the preparation
    // permit.
    let runs_locally = match producers.execution() {
        Some(execution) => {
            struo_core::Executor::from_binding(execution)? == struo_core::Executor::Local
        }
        None => true,
    };
    if runs_locally && lowering::needs_host_pin(&action) {
        action = tokio::task::spawn_blocking(move || {
            lowering::pin_toolchain_roots_to_host(&mut action);
            action
        })
        .await
        .context("pinning toolchain roots to this host")?;
    }
    drop(preparation);
    let prepare_ms = i64::try_from(prepare_started.elapsed().as_millis()).unwrap_or(i64::MAX);
    if let Action::RunCommand { remote, inputs, .. } = &mut action {
        // A command that names a machine runs there, wherever others run.
        anyhow::ensure!(
            declared.machine.is_none() || !producers.is_placed(target_id),
            "a command of `{target_id}` names a `machine`, so its exec_properties can't choose another"
        );
        if let Some(execution) = producers
            .execution_for(target_id)
            .filter(|_| declared.machine.is_none())
        {
            *remote = Some(Box::new(execution.clone()));
            if struo_core::Executor::from_binding(&execution)? != struo_core::Executor::Local {
                anyhow::ensure!(
                    !declared.inherit_parent_env,
                    "provider execution requires an explicitly declared environment"
                );
                *inputs = declared_action_inputs(&declared)?;
                if declared.depends_on_prior_actions {
                    inputs.extend(
                        available_inputs
                            .iter()
                            .filter(|(_, input)| input.same_target)
                            .map(|(path, _)| workspace_path(path, "prior action output"))
                            .collect::<Result<Vec<_>>>()?,
                    );
                    inputs.sort_by(|left, right| left.as_str().cmp(right.as_str()));
                    inputs.dedup();
                }
            }
        }
    }
    action.validate_workspace_paths(workspace)?;
    struo_core::resolve_executor(&action)?;
    if declared.local_state.is_some() {
        anyhow::ensure!(
            private
                && cacheable
                && declared.operation.is_none()
                && struo_core::resolve_executor(&action)? == struo_core::Executor::Local
                && matches!(
                    &action,
                    Action::RunCommand {
                        sandbox: SandboxMode::Off,
                        ..
                    }
                ),
            "managed local state requires a cacheable local command with sandbox off"
        );
    }
    let context = DeclaredActionContext {
        phase,
        workspace,
        cache,
        input_cache,
        module_source_digest,
        input_action_digests,
        source_digest_cache,
        available_inputs,
        prior_cached_results,
        target_id,
        verb,
        index,
        identifier: &identifier_for_error,
        argv: &declared.argv,
        arg_files: &declared.arg_files,
        input_fingerprint: prepared.input_fingerprint,
        record_success_evidence,
        resources,
        output_observer,
        producers,
        worker,
        input_discovery,
        pipeline,
        private,
        lint_report,
        other_form,
    };

    let execute_started = std::time::Instant::now();
    // Each placement has its own key, so a group the guard rejects is
    // retried under the next group's key, starting with its cache lookup.
    let mut rejected = Vec::new();
    let mut outcome = None;
    let placements = struo_core::toolchain_placements(&action)?;
    if let (Some(key), Some(first)) = (key, placements.first()) {
        *key = Some(first.digest());
    }
    if phase == ResolvePhase::Key {
        return Ok(None);
    }
    for placed in placements {
        let mut context = context.clone();
        // Only the first placement was looked up before the miss.
        if phase == ResolvePhase::AfterMiss && !rejected.is_empty() {
            context.phase = ResolvePhase::Whole;
        }
        let attempt = if cacheable {
            Box::pin(run_cacheable_declared_action(
                context,
                placed.clone(),
                &declared,
            ))
            .await
        } else {
            let restored_outputs = preparation::restore(&context, &declared).await?;
            run_uncacheable_declared_action(context, placed.clone(), &declared, artifact_paths)
                .await
                .map(|mut outcome| {
                    outcome.restored_outputs = restored_outputs;
                    Some(outcome)
                })
        };
        match attempt {
            Err(error) if is_toolchain_unavailable(&error) => {
                struo_core::exclude_toolchain_placement(&placed);
                tracing::debug!(target = %target_id, action_index = index, error = %format!("{error:#}"), "toolchain_roots group rejected; trying the next one");
                rejected.push(format!("{error:#}"));
            }
            attempt => {
                outcome = Some(attempt);
                break;
            }
        }
    }
    let outcome = outcome.unwrap_or_else(|| {
        Err(anyhow::anyhow!(
            "toolchain_unavailable: no toolchain_roots group has a matching toolchain for action {index} of {target_id} ({identifier_for_error}): {}",
            rejected.join("; ")
        ))
    });
    let execute_ms = i64::try_from(execute_started.elapsed().as_millis()).unwrap_or(i64::MAX);
    tracing::debug!(
        target = %target_id,
        action_index = index,
        identifier = %identifier_for_error,
        prepare_ms,
        execute_ms,
        "finished declared action phases"
    );
    outcome.map(|outcome| {
        outcome.map(|mut o| {
            if private {
                producers.mark_private(target_id, o.result.outputs.keys());
            }
            o.prepare_ms = prepare_ms;
            o.execute_ms = execute_ms;
            o
        })
    })
}

/// Prepares a cached action's secrets for its cache key, and says whether
/// its results must stay in this machine's cache. With `identity`, each
/// marker gains the value's fingerprint, so the key changes with the
/// credential; results are shared only when every machine computes the same
/// fingerprints. With `local`, the key leaves the secret out, so results stay
/// on this machine, where nobody without the credential can reuse them. With
/// `never`, the action is uncached, and the outputs it stores still stay on
/// this machine, since they can hold what only the credential could fetch.
async fn secret_cache_identity(
    workspace: &Path,
    target_id: &str,
    verb: &str,
    index: usize,
    declared: &mut DeclaredAction,
    producers: &Producers,
) -> Result<bool> {
    use struo_frontend::analysis::SecretCaching;
    if declared.secrets.is_empty() {
        return Ok(false);
    }
    anyhow::ensure!(
        producers.execution().is_none(),
        "action {index} of {target_id} uses secrets, so it can't run on a remote execution provider; Struo never sends a secret to another machine"
    );
    match declared.secrets.caching {
        SecretCaching::Never | SecretCaching::Local => Ok(true),
        SecretCaching::Identity => {
            let broker = producers.secret_broker(workspace).map_err(|reason| {
                anyhow::anyhow!("secrets are unavailable in this run: {reason}")
            })?;
            let subject = struo_core::AccessSubject::Action {
                target_id: target_id.to_owned(),
                verb: verb.to_owned(),
                action_index: u32::try_from(index).unwrap_or(u32::MAX),
                attempt: 1,
            };
            for (variable, spec) in &declared.secrets.by_variable {
                let fingerprint = broker
                    .fingerprint(spec, subject.clone())
                    .await
                    .map_err(|error| anyhow::anyhow!("{error}"))?;
                declared.env.insert(
                    variable.clone(),
                    struo_core::secret_marker_with_fingerprint(&spec.name, &fingerprint),
                );
            }
            Ok(broker.fingerprint_scope() == struo_core::FingerprintScope::Machine)
        }
    }
}

fn is_toolchain_unavailable(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<struo_core::Error>()
            .is_some_and(struo_core::Error::is_toolchain_unavailable)
    })
}

#[cfg(test)]
async fn prepare_declared_command_paths(workspace: &Path, declared: &DeclaredAction) -> Result<()> {
    if declared.operation.is_some() {
        return Ok(());
    }
    prepare_command_setup(workspace, &declared.clean_paths, &declared.create_dirs).await
}

#[cfg(test)]
async fn prepare_command_setup(
    workspace: &Path,
    clean_paths: &[String],
    create_dirs: &[String],
) -> Result<()> {
    for path in clean_paths {
        let path = workspace_path(path, "clean_paths entry")?;
        remove_declared_path_if_exists(&path.resolve(workspace), path.as_str()).await?;
    }
    for path in create_dirs {
        let path = workspace_path(path, "create_dirs entry")?;
        tokio::fs::create_dir_all(path.resolve(workspace))
            .await
            .with_context(|| format!("creating declared command directory `{}`", path.as_str()))?;
    }
    Ok(())
}

async fn prepare_command_setup_admitted(
    workspace: &Path,
    clean_paths: &[String],
    create_dirs: &[String],
    lease: &struo_core::ExecutionPermit,
) -> Result<()> {
    let paths = clean_paths
        .iter()
        .map(|path| (path, struo_core::PreparePathMode::Remove))
        .chain(
            create_dirs
                .iter()
                .map(|path| (path, struo_core::PreparePathMode::Directory)),
        );
    for (path, mode) in paths {
        struo_core::Runner::prepare_path_admitted(
            &workspace_path(path, "command preparation path")?,
            mode,
            workspace,
            lease.clone(),
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
async fn remove_declared_path_if_exists(abs: &Path, label: &str) -> Result<()> {
    let metadata = match tokio::fs::symlink_metadata(abs).await {
        Ok(metadata) => metadata,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(source).with_context(|| format!("reading declared command path `{label}`"));
        }
    };
    let result = if metadata.is_dir() && !metadata.file_type().is_symlink() {
        tokio::fs::remove_dir_all(abs).await
    } else {
        tokio::fs::remove_file(abs).await
    };
    result.with_context(|| format!("removing declared command path `{label}`"))
}

async fn run_cacheable_declared_action(
    context: DeclaredActionContext<'_>,
    action: Action,
    declared: &DeclaredAction,
) -> Result<Option<DeclaredActionOutcome>> {
    let Some((outcome, restored_outputs)) = Box::pin(resolve_cacheable_declared_action(
        &context, &action, declared,
    ))
    .await?
    else {
        return Ok(None);
    };
    let exit_code = outcome.result.exit_code;
    if exit_code != 0 {
        record_declared_action_evidence(
            &context,
            &action,
            outcome.action,
            EvidenceCacheState::from(outcome.cache),
            &outcome.result,
        )
        .await;
        let mut message = declared_action_failure_message(DeclaredActionFailure {
            cache: context.cache,
            identifier: context.identifier,
            index: context.index,
            target: context.target_id,
            hint: missing_program_hint(&action, exit_code),
            argv: context.argv,
            arg_files: context.arg_files,
            result: &outcome.result,
            ready_outputs: &declared.ready_outputs,
        })
        .await;
        if matches!(outcome.cache, struo_core::CacheState::Miss) {
            append_redirected_output(context.workspace, &mut message, declared).await;
            restored::explain(&context, &mut message);
        }
        return Err(ActionExecutionFailure {
            message,
            target: context.target_id.to_owned(),
            exit_code,
            was_cached: matches!(outcome.cache, struo_core::CacheState::Hit),
        }
        .into());
    }
    // A hit's outputs stay pending, and the ordered restore writes them back
    // after any repair, so only an execution's writes can be overwritten.
    if matches!(outcome.cache, struo_core::CacheState::Miss) {
        context.producers.note_written(&outcome.result.outputs);
    }
    record_producer(&context, &action, outcome.action, declared, &outcome.result);
    let cache_tag = struo_session::commands::util::cache_tag(outcome.cache);
    // The next build has to run this command again, so nothing that covers the
    // whole target may stand in for it.
    let later_key = (outcome.cache != struo_core::CacheState::Hit)
        .then(|| context.producers.later_key(outcome.action))
        .flatten();
    let cache_state = if later_key.is_some() {
        EvidenceCacheState::Bypass
    } else {
        EvidenceCacheState::from(outcome.cache)
    };
    tracing::debug!(
        target = %context.target_id,
        action_index = context.index,
        identifier = %context.identifier,
        cache = cache_tag,
        action_digest = %outcome.action,
        "completed cacheable declared graph action"
    );
    let evidence_record = context
        .record_success_evidence
        .then(|| {
            declared_action_evidence_record(
                context.target_id,
                context.verb,
                &action,
                outcome.action,
                &context.input_fingerprint,
                cache_state,
                &outcome.result,
            )
        })
        .flatten();
    Ok(Some(DeclaredActionOutcome {
        digest: outcome.action,
        input_digest: action.input_digest(),
        input_fingerprint: context.input_fingerprint,
        cache_state,
        later_key,
        result: outcome.result,
        artifacts: BTreeMap::new(),
        evidence_record,
        restored_outputs,
        tracked_reads: None,
        // The outer `run_declared_action` fills these in after
        // observing prepare + execute spans from the outside.
        prepare_ms: 0,
        execute_ms: 0,
    }))
}

/// Remember how this action produced its outputs, so a later restore that
/// finds their bytes gone can run it again.
fn record_producer(
    context: &DeclaredActionContext<'_>,
    action: &Action,
    digest: Digest,
    declared: &DeclaredAction,
    result: &ActionResult,
) {
    if result.outputs.is_empty() {
        return;
    }
    let inputs = source_check::keyed(context);
    let action = match context.producers.store_action(action, digest, &inputs) {
        Ok(action) => action,
        Err(error) => {
            tracing::warn!(%digest, error = %error, "could not keep action for recovery");
            return;
        }
    };
    let mut inputs = prior_results_for(context.prior_cached_results, declared)
        .into_iter()
        .flat_map(|result| result.outputs)
        .collect::<BTreeMap<_, _>>();
    for input in &declared.inputs {
        inputs.extend(
            enclosing_available_output(context.available_inputs, input)
                .into_iter()
                .chain(generated_input_children(context.available_inputs, input))
                .map(|(path, input)| (path.clone(), input.blob_digest)),
        );
    }
    inputs.extend(
        pending_outputs::outputs_read_by(declared, context.available_inputs)
            .into_iter()
            .map(|(path, input)| (path.clone(), input.blob_digest)),
    );
    if declared.depends_on_prior_actions {
        inputs.extend(
            context
                .available_inputs
                .iter()
                .filter(|(_, input)| input.same_target)
                .map(|(path, input)| (path.clone(), input.blob_digest)),
        );
    }
    inputs.retain(|path, _| !result.outputs.contains_key(path));
    context.producers.record(recovery::Producer {
        target_id: context.target_id.to_string(),
        verb: context.verb.to_string(),
        index: context.index,
        identifier: context.identifier.to_string(),
        report: recovery::ProducerReport {
            reported: !declared
                .operation
                .as_ref()
                .is_some_and(DeclaredActionOperation::is_bookkeeping),
            identifier: declared.identifier.clone(),
            display_name: declared.display_name.clone(),
            source_files: declared.source_files.clone(),
            presentation: declared.presentation.clone(),
            history: declared.history.clone(),
        },
        action,
        setup: declared
            .operation
            .is_none()
            .then(|| recovery::CommandSetup {
                arg_files: declared.arg_files.clone(),
                clean_paths: declared.clean_paths.clone(),
                create_dirs: declared.create_dirs.clone(),
                cwd: declared.cwd.clone(),
                input_discovery: context.input_discovery.cloned(),
                rewritten_inputs: declared.rewritten_inputs.clone(),
            }),
        inputs,
        outputs: result.outputs.clone(),
    });
}

type ResolveActionFuture<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<
                Output = Result<(struo_core::Outcome, pending_outputs::Restoration)>,
            > + Send
            + 'a,
    >,
>;

fn resolve_fetch_response_action<'a>(
    context: &'a DeclaredActionContext<'a>,
    action: &'a Action,
) -> ResolveActionFuture<'a> {
    Box::pin(async move {
        if matches!(
            action,
            Action::FetchResponse {
                cache_only: false,
                ..
            }
        ) {
            let recalled = if context.producers.may_start_over() {
                struo_core::recall_retained_observation(action, context.workspace, context.cache)
                    .await
            } else {
                None
            };
            let result = if recalled.is_some() {
                recalled
            } else {
                let found = struo_core::lookup_retained_observation(action, context.cache).await?;
                if let Some(found) = &found {
                    struo_core::remember_retained_observation(
                        action,
                        context.workspace,
                        context.cache,
                        found,
                    )
                    .await;
                }
                found
            };
            if let Some(result) = result {
                context.claim_worker().await;
                return Ok((
                    struo_core::Outcome {
                        action: action.digest(),
                        result,
                        cache: struo_core::CacheState::Hit,
                    },
                    pending_outputs::Restoration::default(),
                ));
            }
        }
        super::window::yield_place();
        let resources = context.producers.executors(context.resources)?;
        context
            .producers
            .ensure_memory_admission(context.resources, action.resource_request())?;
        // Downloads take their transfer slot before a permit and a worker
        // lane, so a fetch must not hold a lane while it waits for one.
        let slot = struo_core::transfer_slot().await;
        context.claim_worker().await;
        let outcome = struo_core::Runner::with_cache(
            context.cache.clone(),
            context.workspace,
            struo_core::RunOpts::default(),
        )
        .with_executor_resources(resources.clone())
        .with_transfer_slot(slot)
        .run(action)
        .await?;
        if let Some(cache) = context.source_digest_cache {
            cache.record_outputs(&outcome.result, context.workspace);
        }
        // An older answer would send the next build to content that is gone.
        struo_core::remember_retained_observation(
            action,
            context.workspace,
            context.cache,
            &outcome.result,
        )
        .await;
        Ok((outcome, pending_outputs::Restoration::default()))
    })
}

#[allow(clippy::too_many_lines)]
async fn resolve_cacheable_declared_action(
    context: &DeclaredActionContext<'_>,
    action: &Action,
    declared: &DeclaredAction,
) -> Result<Option<(struo_core::Outcome, pending_outputs::Restoration)>> {
    if matches!(action, Action::FetchResponse { .. }) {
        if context.phase.only_looks_up() {
            return Ok(None);
        }
        return resolve_fetch_response_action(context, action)
            .await
            .map(Some);
    }
    // clean_paths and create_dirs model the command's own filesystem
    // setup, so they must only run when the command actually executes.
    // A cache hit does not run command setup. Removing a clean_paths entry on
    // a hit could delete an unrelated path with no command left to recreate it.
    let action_digest = action.digest();
    // Old consumers could cache manifest text under these unchanged input digests.
    let reusable =
        !legacy_outputs::reads_fingerprints(declared, context.available_inputs, context.producers);
    if !reusable {
        tracing::debug!(target = %context.target_id, action_index = context.index, %action_digest,
            "fingerprint-only input prevents action-cache reuse");
    }
    let local_tier = context.cache.local_tier();
    let local_context = DeclaredActionContext {
        cache: &local_tier,
        ..context.clone()
    };
    let local_context = &local_context;
    let executor = struo_core::resolve_executor(action)?;
    let overlaps = reusable
        && context.phase == ResolvePhase::Whole
        && remote_lookup::is_remote_execution_api(executor)
        && remote_lookup::overlaps(context, declared);
    if reusable && context.phase != ResolvePhase::AfterMiss {
        let probed = if overlaps { local_context } else { context };
        if let Some(outcome) = probe_cached_action(probed, action_digest).await? {
            context.claim_worker().await;
            return Ok(Some((outcome, pending_outputs::Restoration::default())));
        }
    }
    if context.phase.only_looks_up() {
        return Ok(None);
    }
    action.validate_execution_policy()?;
    // Inputs go on disk before admission: restoring one can mean running its
    // producer again, which needs capacity of its own.
    let restored_outputs = preparation::restore(context, declared).await?;
    if matches!(
        action,
        Action::Download { .. } | Action::DownloadFile { .. }
    ) {
        super::window::yield_place();
    }
    let resources = context.producers.executors(context.resources)?;
    if executor.resource_domain() == struo_core::ResourceDomain::Host {
        context
            .producers
            .ensure_memory_admission(context.resources, action.resource_request())?;
    }
    context.producers.invalidate_verified_outputs(
        declared
            .outputs
            .iter()
            .chain(&declared.clean_paths)
            .map(String::as_str),
    );
    if let Some(cache) = context.source_digest_cache {
        cache.forget_outputs(
            declared
                .outputs
                .iter()
                .chain(&declared.clean_paths)
                .map(String::as_str),
        );
    }
    let outcome = recovery::with_deduplicated_action_lock_and_permit(
        context.workspace,
        action_digest,
        discovered_inputs::in_flight_key(context, action_digest),
        declared
            .outputs
            .iter()
            .chain(&declared.clean_paths)
            .map(String::as_str),
        action.resource_request(),
        || async {
            let transfer = matches!(
                action,
                Action::Download { .. } | Action::DownloadFile { .. }
            );
            let slot = if transfer {
                Some(struo_core::transfer_slot().await)
            } else {
                None
            };
            let permit = resources.acquire(executor, action.resource_request()).await;
            match slot {
                Some(slot) => permit.with_lifetime_owner(slot),
                None => permit,
            }
        },
        |lease| async move {
            // Another task or process may have produced the result since the
            // probe above, and may have released the lock before this one
            // tried it while this one waited for capacity.
            action.validate_workspace_paths(context.workspace)?;
            // Work on this machine leaves its result in the local tier, and the
            // remote tier was already probed before waiting for capacity (or
            // will be raced concurrently when `overlaps` is set). Checking the
            // remote tier again here doubles remote lookup traffic on every miss.
            if reusable {
                if let Some(outcome) = probe_cached_action(local_context, action_digest).await? {
                    context.claim_worker().await;
                    return Ok(outcome);
                }
                if let Some(other) = context.other_form {
                    let other_context = DeclaredActionContext {
                        phase: ResolvePhase::LocalLookup,
                        ..local_context.clone()
                    };
                    if probe_cached_action(&other_context, other).await?.is_some() {
                        return Err(local_reuse::OtherFormBuilt.into());
                    }
                }
            }
            context.claim_worker().await;
            let (running, stopped) = tokio::sync::oneshot::channel::<()>();
            let executed = Box::pin(execute_declared_cache_miss(
                context,
                action,
                declared,
                lease.with_lifetime_owner(running),
            ));
            if !overlaps {
                return executed.await;
            }
            let first =
                remote_lookup::first_result(probe_cached_action(context, action_digest), executed)
                    .await?;
            if first.cache == struo_core::CacheState::Hit {
                // The abandoned execution may still be installing outputs on
                // a blocking thread, which must not race the hit's own.
                let _ = stopped.await;
            }
            Ok(first)
        },
    )
    .await
    .with_context(|| {
        format!(
            "running action {} for {} ({})",
            context.index, context.target_id, context.identifier
        )
    })?;
    if outcome.cache == struo_core::CacheState::Miss {
        if let Some(cache) = context.source_digest_cache {
            cache.record_outputs(&outcome.result, context.workspace);
        }
    }
    Ok(Some((outcome, restored_outputs)))
}

/// Reuse only a fully available result. An unavailable cache skips reuse;
/// refusals, corruption, and local failures still stop execution.
async fn probe_cached_action(
    context: &DeclaredActionContext<'_>,
    action_digest: Digest,
) -> Result<Option<struo_core::Outcome>> {
    let started = std::time::Instant::now();
    let mut availability_ms = 0;
    let probe = || {
        format!(
            "probing cache for action {} for {} ({})",
            context.index, context.target_id, context.identifier
        )
    };
    // Earlier discovered variants are fetched only once the main key cannot
    // be reused, so a warm hit costs one lookup.
    let mut keys = vec![action_digest];
    let mut variants_loaded = context.input_discovery.is_none();
    let mut next = 0;
    loop {
        let Some(&key) = keys.get(next) else {
            if variants_loaded {
                break;
            }
            variants_loaded = true;
            keys.extend(discovered_inputs::variants(context.cache, &action_digest).await);
            continue;
        };
        next += 1;
        let elsewhere = restored::unknown_here(context, &key).await;
        let cache_unavailable = |error: &struo_cas::Error| {
            let unavailable = error.is_unavailable();
            if unavailable {
                tracing::warn!(target = %context.target_id, action_index = context.index,
                    %action_digest, error = %error,
                    "cache unavailable; executing the action instead of reusing it");
            }
            unavailable
        };
        let lookup_started = std::time::Instant::now();
        let hit = match context.cache.lookup_action_result_lazy(&key).await {
            Err(error) if cache_unavailable(&error) => return Ok(None),
            hit => hit.with_context(probe)?,
        };
        availability_ms += lookup_started.elapsed().as_millis();
        let Some(hit) = hit else {
            continue;
        };
        // Comparing sources comes first because it is cheap. An output the
        // last build left to store later has to be read whole to answer whether
        // it is available, and after an edit its result is of no use anyway.
        let valid = match context.input_discovery {
            Some(discovery) => match discovered_inputs::still_valid(
                context.workspace,
                context.cache,
                context.source_digest_cache,
                discovery,
                &hit.result,
            )
            .await
            {
                Err(error) if cache_unavailable(&error) => return Ok(None),
                valid => valid.with_context(probe)?,
            },
            None => true,
        };
        if !valid {
            continue;
        }
        let available_started = std::time::Instant::now();
        let available = match result_available(context, &hit).await {
            Err(error) if cache_unavailable(&error) => return Ok(None),
            available => available.with_context(probe)?,
        };
        availability_ms += available_started.elapsed().as_millis();
        let result = hit.result;
        if available && lint_report::check(context, &result).await.is_ok() {
            context.cache.use_validated_result(&key, &result);
            if elsewhere {
                context.producers.note_restored(context.target_id);
            }
            // A reused earlier variant is the most recent one again, so the
            // edits that follow push out older results before this one.
            if let Some(discovery) = context.input_discovery.filter(|_| key != action_digest) {
                if let Err(error) =
                    discovered_inputs::remember(context.cache, &action_digest, discovery, &result)
                        .await
                {
                    tracing::debug!(target = context.target_id, identifier = context.identifier,
                        %error, "could not mark a reused variant as recent");
                }
            }
            return Ok(Some(struo_core::Outcome {
                action: action_digest,
                result,
                cache: struo_core::CacheState::Hit,
            }));
        }
    }
    tracing::debug!(
        target = context.target_id,
        identifier = context.identifier,
        candidates = next,
        availability_ms,
        validation_ms = started.elapsed().as_millis() - availability_ms,
        "no reusable cached action variant"
    );
    Ok(None)
}

/// Whether every blob the cached result names is available.
async fn result_available(
    context: &DeclaredActionContext<'_>,
    hit: &struo_cas::LazyActionCacheHit,
) -> struo_cas::Result<bool> {
    if hit.blobs_available {
        return Ok(true);
    }
    if hit.remote_unchecked && hit.result.exit_code == 0 {
        // Remote outputs are verified and recovered lazily via `ProducerRegistry`
        // if evicted, while non-empty stdout/stderr streams must be readable now.
        let empty = Digest::of_bytes(b"");
        for digest in hit.result.stdout.iter().chain(hit.result.stderr.iter()) {
            if *digest != empty && !context.cache.has_blob(digest).await? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    action_result_blobs_present(
        &hit.result,
        context.workspace,
        context.cache,
        context.source_digest_cache,
        context.phase == ResolvePhase::LocalLookup,
    )
    .await
}

async fn action_result_blobs_present(
    result: &ActionResult,
    workspace: &Path,
    cache: &CacheProvider,
    source_digest_cache: Option<&SourceDigestCache>,
    written_elsewhere: bool,
) -> struo_cas::Result<bool> {
    for digest in result.stdout.iter().chain(result.stderr.iter()) {
        if !cache.has_blob(digest).await? {
            return Ok(false);
        }
    }
    for (relative, digest) in &result.outputs {
        // The question here is only whether this result can be reused, which
        // holds as soon as the bytes are available from somewhere. Ask in
        // increasing order of cost. The store on this machine answers with one
        // file existence check; describing the output on disk means walking it,
        // which for a directory output costs orders of magnitude more; asking a
        // remote tier costs a round trip.
        if cache.has_local_blob(digest).await? {
            continue;
        }
        if source_digest_cache
            .is_some_and(|digests| digests.output_matches(workspace, relative, *digest))
        {
            continue;
        }
        // A large output is stored only after the build that wrote it. This
        // process has no current description of it, so read it.
        if written_elsewhere {
            if let Some(digests) = source_digest_cache.cloned() {
                let (workspace, relative, digest) =
                    (workspace.to_path_buf(), relative.clone(), *digest);
                let matches = tokio::task::spawn_blocking(move || {
                    digests.verify_output(&workspace, &relative, digest)
                })
                .await
                .unwrap_or(false);
                if matches {
                    continue;
                }
            }
        }
        if !cache.has_blob(digest).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The kind of a declared action, as remote execution reports it: the first
/// segment of its identifier after the target label (`elixir-compile` for
/// `atlas/app:elixir-compile:atlas`), or the verb when the identifier
/// does not start with the label.
fn action_mnemonic(target_id: &str, identifier: &str, verb: &str) -> String {
    identifier
        .strip_prefix(target_id)
        .and_then(|rest| rest.strip_prefix(':'))
        .and_then(|rest| rest.split(':').next())
        .filter(|kind| !kind.is_empty())
        .unwrap_or(verb)
        .to_string()
}

/// Run a cache miss whose inputs are on disk, holding its lock and permit.
#[allow(clippy::too_many_lines)]
async fn execute_declared_cache_miss(
    context: &DeclaredActionContext<'_>,
    action: &Action,
    declared: &DeclaredAction,
    lease: struo_core::ExecutionPermit,
) -> Result<struo_core::Outcome> {
    context.cache.cancel_unclaimed_prefetches();
    let started = std::time::Instant::now();
    let check = source_check::begin(context, declared, &lease).await?;
    preparation::setup(context, action, declared, &lease).await?;
    let setup_ms = started.elapsed().as_millis();
    // `Reading` checks discovered candidates and keeps the result out of the
    // cache when one changed, so saving a source does not stop the build. A
    // command that requires state has no such fallback and checks them all.
    let keyed = context
        .input_discovery
        .filter(|_| !local_reuse::requires_state(declared))
        .map(|discovery| discovered_inputs::keyed(declared, discovery));
    let validated = keyed.as_ref().unwrap_or(declared);
    // Stateless captures use SourceCheck below: edits bypass publication
    // without invalidating any managed state or failing the build.
    let validation = (context.private && !declared.is_workspace_capture())
        .then(|| local_reuse::before_execution(context, validated))
        .transpose()?;
    let inputs_ms = started.elapsed().as_millis() - setup_ms;
    let state = local_reuse::begin(context, declared).await?;
    if context.private {
        context
            .producers
            .mark_private(context.target_id, &declared.outputs);
    }
    tracing::debug!(
        target = context.target_id,
        identifier = context.identifier,
        setup_ms,
        inputs_ms,
        state_ms = started.elapsed().as_millis() - setup_ms - inputs_ms,
        "prepared declared action execution"
    );
    let reading = context
        .input_discovery
        .map(|discovery| {
            discovered_inputs::begin(context.workspace, context.source_digest_cache, discovery)
        })
        .transpose()?;
    let local = struo_core::resolve_executor(action)? == struo_core::Executor::Local;
    let label = struo_cas::request_metadata::ActionLabel {
        mnemonic: action_mnemonic(context.target_id, context.identifier, context.verb),
        target: context.target_id.to_string(),
    };
    let mut result = struo_cas::request_metadata::with_action(
        label,
        local_reuse::execute(context, action, declared, lease.clone(), state.as_ref()),
    )
    .await
    .with_context(|| {
        format!(
            "executing action {} for {} ({})",
            context.index, context.target_id, context.identifier
        )
    })?;
    if !local {
        provider::replay_output(
            &result,
            context.cache,
            context.output_observer,
            context.workspace,
            &lease,
            &declared.ready_outputs,
        )
        .await?;
    }
    let action_digest = action.digest();
    if let (0, Some(discovery), Some(reading)) =
        (result.exit_code, context.input_discovery, &reading)
    {
        discovered_inputs::record(
            context.workspace,
            context.cache,
            context.source_digest_cache,
            declared.cwd.as_deref(),
            discovery,
            reading,
            &mut result,
        )
        .await
        .with_context(|| {
            format!(
                "recording discovered inputs of action {} for {} ({})",
                context.index, context.target_id, context.identifier
            )
        })?;
    }
    if let (0, Some(expected)) = (result.exit_code, validation) {
        if let Err(error) =
            local_reuse::complete(context, action, validated, &mut result, &lease, expected).await
        {
            // An input changed while the command ran. The result is lost, but
            // the state may not be.
            local_reuse::commit_intact(declared, state, 0).await?;
            return Err(explain_missing_output(error, result.stderr, context.cache).await);
        }
    }
    if result.exit_code != 0 {
        local_reuse::commit_intact(declared, state, result.exit_code).await?;
    } else {
        lint_report::check(context, &result).await?;
        let required = local_reuse::requires_state(declared);
        let store = store_result(context, action_digest, check, &result, &lease);
        let commit = local_reuse::commit(declared, state);
        if required {
            // Losing the state fails the action, so a result stored first
            // would turn that failure into a cache hit on the next build.
            commit.await?;
            store.await?;
        } else {
            // Each waits for the disk, and neither needs the other.
            let (stored, committed) = futures::join!(store, commit);
            stored?;
            committed?;
        }
    }
    Ok(struo_core::Outcome {
        action: action_digest,
        result,
        cache: struo_core::CacheState::Miss,
    })
}

/// Keep the result of a command that ran, unless its sources changed meanwhile.
async fn store_result(
    context: &DeclaredActionContext<'_>,
    action_digest: Digest,
    check: struo_core::SourceCheck,
    result: &ActionResult,
    lease: &struo_core::ExecutionPermit,
) -> Result<()> {
    if context.private {
        context
            .producers
            .mark_private(context.target_id, result.outputs.keys());
    }
    let identity = (context.target_id, context.identifier);
    let digests = context.source_digest_cache;
    let mut later_key =
        source_check::key_for_later_actions(digests, check, action_digest, identity, lease).await?;
    if !discovered_inputs::cacheable(context.input_discovery, result) {
        later_key = struo_core::unrepeatable_digest();
    }
    let keyed = later_key == action_digest;
    if !keyed {
        context.producers.note_unkeyed(action_digest, later_key);
    }
    if !keyed {
        return Ok(());
    }
    // Both finish even when one fails, so a result kept here is also queued for
    // the remote cache.
    let (stored, remembered) = futures::join!(
        async {
            let stored = context.cache.put_action_result(&action_digest, result);
            stored.await.map_err(anyhow::Error::from)
        },
        async {
            match context.input_discovery {
                Some(discovery) => {
                    discovered_inputs::remember(context.cache, &action_digest, discovery, result)
                        .await
                }
                None => Ok(()),
            }
        },
    );
    if let (Err(_), Err(error)) = (&stored, &remembered) {
        tracing::warn!(
            action_digest = %action_digest,
            error = %format!("{error:#}"),
            "could not remember discovered inputs either"
        );
    }
    stored.and(remembered).with_context(|| {
        format!(
            "caching action {} for {} ({})",
            context.index, context.target_id, context.identifier
        )
    })?;
    Ok(())
}

/// The cached outputs still waiting to be put on disk that the action can
/// observe before it runs.
///
/// An action that depends on the ones before it may read any of them. One
/// that doesn't declares what it reads, which `unmaterialized_inputs_for`
/// selects, so only the outputs it is about to write over, clean, or remove
/// come back first, leaving the rest for the target's end.
fn prior_results_for(pending: PendingResults<'_>, declared: &DeclaredAction) -> Vec<ActionResult> {
    if declared.depends_on_prior_actions {
        pending.all().cloned().collect()
    } else {
        overlapping_results(pending.all(), &touched_paths(declared))
    }
}

/// The outputs of other actions the action declares reading that aren't on
/// disk yet.
fn unmaterialized_inputs_for(
    declared: &DeclaredAction,
    available_inputs: &BTreeMap<String, AvailableInput>,
) -> Option<ActionResult> {
    unmaterialized_input_paths(declared.inputs.iter(), available_inputs)
}

fn unmaterialized_input_paths<'a>(
    inputs: impl Iterator<Item = &'a String>,
    available_inputs: &BTreeMap<String, AvailableInput>,
) -> Option<ActionResult> {
    let required = inputs
        .flat_map(|input| available_outputs_of(available_inputs, input))
        .collect::<BTreeMap<_, _>>();
    let outputs = outputs_to_restore(required.into_iter(), |_| false);
    (!outputs.is_empty()).then_some(ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs,
    })
}

/// The outputs in `required`, ordered by path, that have to be written to disk.
/// Writing a directory replaces what later outputs left inside it, so those are
/// written again even when they were on disk.
fn outputs_to_restore<'a>(
    required: impl Iterator<Item = (&'a String, &'a AvailableInput)>,
    in_place: impl Fn(&str) -> bool,
) -> BTreeMap<String, Digest> {
    let mut outputs = BTreeMap::new();
    for (path, input) in required {
        let replaced = Path::new(path)
            .ancestors()
            .skip(1)
            .filter_map(Path::to_str)
            .any(|parent| outputs.contains_key(parent));
        if replaced || !(input.materialized || in_place(path)) {
            outputs.insert(path.clone(), input.blob_digest);
        }
    }
    outputs
}

#[cfg(test)]
async fn materialize_prior_cached_results(
    workspace: &Path,
    cache: &CacheProvider,
    results: &[ActionResult],
    digests: Option<&SourceDigestCache>,
) -> Result<()> {
    let resources = Arc::new(ResourcePool::new(struo_core::ResourceLimits::default()));
    let producers = Producers::default();
    let repair = Repair {
        workspace,
        cache,
        source_digest_cache: digests,
        resources: &resources,
        producers: &producers,
    };
    super::materialization::restore_recovering(results, repair).await
}

/// Put an action's outputs back on disk, skipping the ones already there.
///
/// Deciding "already there" is the whole cost: the restore primitive answers it
/// by reading every byte of every output, which for a link step means hashing
/// every library it links against. The recorded descriptions answer it from
/// metadata, and from the watcher when one is running.
async fn restore_outputs(
    workspace: &Path,
    cache: &CacheProvider,
    result: &ActionResult,
    source_digest_cache: Option<&SourceDigestCache>,
    lease: struo_core::ExecutionPermit,
) -> Result<()> {
    match source_digest_cache {
        Some(digests) => digests
            .materialize_outputs(result, workspace, cache, Some(lease))
            .await
            .map_err(anyhow::Error::from),
        None => struo_core::materialize_outputs_admitted(result, workspace, cache, lease)
            .await
            .map_err(anyhow::Error::from),
    }
}

#[allow(clippy::too_many_lines)]
async fn run_uncacheable_declared_action(
    context: DeclaredActionContext<'_>,
    mut action: Action,
    declared: &DeclaredAction,
    artifact_paths: &BTreeMap<String, u32>,
) -> Result<DeclaredActionOutcome> {
    if !declared.private_artifact_outputs {
        action.validate_execution_policy()?;
    }
    let resources = context.producers.executors(context.resources)?;
    let executor = struo_core::resolve_executor(&action)?;
    let requested: BTreeMap<_, _> = declared
        .outputs
        .iter()
        .filter_map(|path| WorkspacePath::try_from(path.as_str()).ok())
        .filter_map(|path| {
            Some((
                path.as_str().to_owned(),
                *artifact_paths.get(path.as_str())?,
            ))
        })
        .collect();
    let mut request = action.resource_request().clone();
    if !requested.is_empty() {
        let required = 8 * 1024 * 1024 + 4 * requested.values().map(|&n| u64::from(n)).sum::<u64>();
        if request.memory_bytes == 0 {
            request.memory_bytes = context.resources.limits().undeclared_memory_bytes();
        }
        request.memory_bytes = request.memory_bytes.max(required);
        let budget = context.resources.limits().memory_bytes;
        if budget != 0 && request.memory_bytes > budget {
            return Err(struo_core::Error::PrivateArtifactMemory { required }.into());
        }
        if let (false, Action::RunCommand { sandbox, .. }) =
            (declared.private_artifact_outputs, &mut action)
        {
            *sandbox = sandbox.stronger(SandboxMode::CopiedInputs);
        }
    }
    if declared.machine.is_none() && executor.resource_domain() == struo_core::ResourceDomain::Host
    {
        context
            .producers
            .ensure_memory_admission(context.resources, &request)?;
    }
    let machine_permit = match &declared.machine {
        None => None,
        Some(machine) => {
            if let Some(permit) = context.producers.machines().permit(&machine.name) {
                Some(permit)
            } else {
                anyhow::ensure!(
                    machine.image.is_some(),
                    "machine `{}` is not running; depend on the action that starts it",
                    machine.name
                );
                // Commands on the machines this one waits for need places.
                super::window::yield_place();
                Some(
                    context
                        .producers
                        .acquire_machine(resources, &request)
                        .await?,
                )
            }
        }
    };
    let acquire = || async {
        match &machine_permit {
            Some(permit) => permit.clone(),
            None => resources.acquire(executor, &request).await,
        }
    };
    let action_digest = action.digest();
    let run = |requested: BTreeMap<String, u32>| {
        recovery::with_action_lock_and_permit(
            context.workspace,
            action_digest,
            declared
                .outputs
                .iter()
                .chain(&declared.clean_paths)
                .map(String::as_str),
            &request,
            acquire,
            |lease| {
                let context = &context;
                let action = &action;
                async move {
                    context.claim_worker().await;
                    let check = source_check::begin(context, declared, &lease).await?;
                    if !requested.is_empty() {
                        let paths = declared
                            .outputs
                            .iter()
                            .chain(&declared.clean_paths)
                            .chain(&declared.create_dirs)
                            .cloned()
                            .collect::<Vec<_>>();
                        let workspace = context.workspace.to_path_buf();
                        lease
                            .run_blocking(move || {
                                for path in paths {
                                    let path = WorkspacePath::try_from(path.as_str())?;
                                    uncached::validate_artifact_parent(&workspace, path.as_str())?;
                                }
                                Ok::<_, anyhow::Error>(())
                            })
                            .await??;
                    }
                    if !declared.private_artifact_outputs {
                        preparation::setup(context, action, declared, &lease).await?;
                    }
                    let mut artifacts = BTreeMap::new();
                    let execution = uncached::execute_declared(
                        context,
                        action,
                        declared,
                        &lease,
                        &requested,
                        &mut artifacts,
                    );
                    let started = std::time::SystemTime::now();
                    let (result, reads) = if declared.track_reads {
                        let (result, reads) = struo_core::track_reads(execution).await;
                        (result?, reads)
                    } else {
                        (execution.await?, None)
                    };
                    let reads = match reads {
                        Some(reads) if result.exit_code == 0 => {
                            let workspace = context.workspace.to_path_buf();
                            let written = declared
                                .outputs
                                .iter()
                                .chain(&declared.clean_paths)
                                .chain(&declared.create_dirs)
                                .map(|path| workspace.join(path))
                                .collect::<Vec<_>>();
                            let untracked = declared.untracked_entries.clone();
                            lease
                                .run_blocking(move || {
                                    let state = workspace.join(".struo");
                                    struo_frontend::analysis::tracked_read_observations(
                                        &reads,
                                        &untracked,
                                        started,
                                        |path| {
                                            path.starts_with(&state)
                                                || written.iter().any(|w| path.starts_with(w))
                                        },
                                    )
                                })
                                .await?
                        }
                        _ => None,
                    };
                    let action = (context.target_id, context.identifier);
                    let later_key = source_check::key_for_later_actions(
                        context.source_digest_cache,
                        check,
                        action_digest,
                        action,
                        &lease,
                    )
                    .await?;
                    if later_key != action_digest {
                        context.producers.note_unkeyed(action_digest, later_key);
                    }
                    Ok((result, artifacts, reads))
                }
            },
        )
    };
    // An action without outputs exists for its side effect, so each
    // declaration runs it. An action that tracks its reads runs for each
    // declaration too, so each one has its own record.
    let (result, artifacts, tracked_reads) = if declared.outputs.is_empty()
        || !requested.is_empty()
        || declared.track_reads
        || declared.machine.is_some()
    {
        run(requested).await
    } else {
        context
            .producers
            .run_uncached_once(context.workspace, action_digest, || async {
                run(requested).await.map(|(result, _, _)| result)
            })
            .await
            .map(|result| (result, BTreeMap::new(), None))
    }
    .with_context(|| {
        format!(
            "executing action {} for {} ({})",
            context.index, context.target_id, context.identifier
        )
    })?;
    if result.exit_code != 0 {
        return Err(uncacheable_action_failure(
            &context,
            &action,
            action_digest,
            declared,
            &result,
        )
        .await);
    }
    lint_report::check(&context, &result).await?;
    tracing::debug!(
        target = %context.target_id,
        action_index = context.index,
        identifier = %context.identifier,
        action_digest = %action_digest,
        "completed uncached declared graph action"
    );
    context.producers.note_written(&result.outputs);
    let evidence_record = context
        .record_success_evidence
        .then(|| {
            declared_action_evidence_record(
                context.target_id,
                context.verb,
                &action,
                action_digest,
                &context.input_fingerprint,
                EvidenceCacheState::Bypass,
                &result,
            )
        })
        .flatten();
    Ok(DeclaredActionOutcome {
        digest: action_digest,
        input_digest: action.input_digest(),
        input_fingerprint: context.input_fingerprint,
        cache_state: EvidenceCacheState::Bypass,
        later_key: context.producers.later_key(action_digest),
        result,
        artifacts,
        evidence_record,
        restored_outputs: pending_outputs::Restoration::default(),
        // Preparing a path removes or creates its operand and reads nothing
        // else, so it has a complete record with no reads.
        tracked_reads: tracked_reads.or_else(|| {
            matches!(
                declared.operation,
                Some(DeclaredActionOperation::PreparePath { .. })
            )
            .then(AnalysisObservations::default)
        }),
        prepare_ms: 0,
        execute_ms: 0,
    })
}

async fn uncacheable_action_failure(
    context: &DeclaredActionContext<'_>,
    action: &Action,
    action_digest: Digest,
    declared: &DeclaredAction,
    result: &ActionResult,
) -> anyhow::Error {
    record_declared_action_evidence(
        context,
        action,
        action_digest,
        EvidenceCacheState::Bypass,
        result,
    )
    .await;
    let mut message = declared_action_failure_message(DeclaredActionFailure {
        cache: context.cache,
        identifier: context.identifier,
        index: context.index,
        target: context.target_id,
        hint: missing_program_hint(action, result.exit_code),
        argv: context.argv,
        arg_files: context.arg_files,
        result,
        ready_outputs: &declared.ready_outputs,
    })
    .await;
    append_redirected_output(context.workspace, &mut message, declared).await;
    if !declared.secrets.is_empty() {
        // The message quotes the captured output, which holds whatever the
        // command printed, secrets included.
        message = match context.producers.secret_broker(context.workspace) {
            Ok(broker) => broker.redact(&message),
            Err(_) => format!(
                "{} ({}) failed for {} with exit code {}; its output is withheld because it may hold secrets",
                context.identifier, context.index, context.target_id, result.exit_code
            ),
        };
    }
    restored::explain(context, &mut message);
    ActionExecutionFailure {
        message,
        target: context.target_id.to_owned(),
        exit_code: result.exit_code,
        was_cached: false,
    }
    .into()
}

async fn record_declared_action_evidence(
    context: &DeclaredActionContext<'_>,
    action: &Action,
    action_digest: Digest,
    cache: EvidenceCacheState,
    result: &ActionResult,
) {
    if let Some(record) = declared_action_evidence_record(
        context.target_id,
        context.verb,
        action,
        action_digest,
        &context.input_fingerprint,
        cache,
        result,
    ) {
        struo_session::commands::evidence::append_records(context.workspace, &[record]).await;
    }
}

fn declared_action_evidence_record(
    target_id: &str,
    verb: &str,
    action: &Action,
    action_digest: Digest,
    input_fingerprint: &InputFingerprintManifest,
    cache: EvidenceCacheState,
    result: &ActionResult,
) -> Option<EvidenceRecord> {
    match EvidenceRecord::from_action_result_with_fingerprint(
        EvidenceSubject::target(target_id, verb),
        action_digest,
        action.input_digest(),
        Some(input_fingerprint.clone()),
        cache,
        result,
    ) {
        Ok(record) => Some(record),
        Err(error) => {
            tracing::warn!(
                %error,
                target = target_id,
                verb,
                "failed to construct evidence record"
            );
            None
        }
    }
}

pub fn missing_program_hint(action: &Action, exit_code: i32) -> Option<&'static str> {
    let Action::RunCommand { env, .. } = action else {
        return None;
    };
    (exit_code == 127 && (env.contains_key(struo_core::TOOL_SANDBOX_POLICY)
        || env.get("PATH").is_some_and(|path| path.starts_with(struo_core::EXECUTION_ROOT_MARKER))))
        .then_some("Isolated scripts cannot search the host PATH. Declare the missing command with `# struo use` or bind a target with `# struo tool` and call it through its root variable.")
}

async fn declared_action_failure_message(failure: DeclaredActionFailure<'_>) -> String {
    let DeclaredActionFailure {
        cache,
        identifier,
        index,
        target,
        hint,
        argv,
        arg_files,
        result,
        ready_outputs,
    } = failure;
    let exit_code = result.exit_code;
    let mut message =
        format!("{identifier} ({index}) failed for {target} with exit code {exit_code}");
    if let Some(hint) = hint {
        let _ = write!(message, "\n{hint}");
    }
    append_declared_argv(&mut message, argv);
    append_declared_arg_files(&mut message, arg_files);
    append_captured_output(
        cache,
        &mut message,
        "stdout",
        result.stdout.as_ref(),
        readiness::rendered_field(ready_outputs, "stdout"),
    )
    .await;
    append_captured_output(
        cache,
        &mut message,
        "stderr",
        result.stderr.as_ref(),
        readiness::rendered_field(ready_outputs, "stderr"),
    )
    .await;
    message
}

fn append_declared_argv(message: &mut String, argv: &[String]) {
    if argv.is_empty() {
        return;
    }

    message.push_str("\n\nargv:");
    append_arg_file_arg_list(message, "first args", argv.iter().take(32));
    let start = argv.len().saturating_sub(16);
    if start > 32 {
        append_arg_file_arg_list(message, "last args", argv.iter().skip(start));
    }
}

fn append_declared_arg_files(message: &mut String, arg_files: &[DeclaredArgFile]) {
    if arg_files.is_empty() {
        return;
    }

    message.push_str("\n\narg files:");
    for arg_file in arg_files {
        let _ = write!(
            message,
            "\n{} [{}], {} args",
            arg_file.path,
            declared_arg_file_format_name(arg_file.format),
            arg_file.args.len()
        );
        append_arg_file_arg_list(message, "first args", arg_file.args.iter().take(32));
        let start = arg_file.args.len().saturating_sub(16);
        if start > 32 {
            append_arg_file_arg_list(message, "last args", arg_file.args.iter().skip(start));
        }
    }
}

fn append_arg_file_arg_list<'a>(
    message: &mut String,
    label: &str,
    mut args: impl Iterator<Item = &'a String>,
) {
    let Some(first_arg) = args.next() else {
        return;
    };

    let _ = write!(message, "\n{label}:");
    let _ = write!(message, "\n  {first_arg}");
    for arg in args {
        let _ = write!(message, "\n  {arg}");
    }
}

/// Quotes the end of the files the command's output went to, and names them,
/// because nothing else reports what the command printed.
async fn append_redirected_output(
    workspace: &Path,
    message: &mut String,
    declared: &DeclaredAction,
) {
    let mut paths = [declared.stdout.as_deref(), declared.stderr.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    paths.dedup();
    for path in paths {
        match read_tail(&workspace.join(path)).await {
            Ok(bytes) if bytes.is_empty() => {}
            Ok(bytes) => {
                let _ = write!(
                    message,
                    "\n\noutput ({path}):\n{}",
                    String::from_utf8_lossy(&bytes)
                );
            }
            Err(error) => tracing::debug!(path, %error, "no redirected command output to show"),
        }
    }
}

async fn read_tail(path: &Path) -> std::io::Result<Vec<u8>> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let mut file = tokio::fs::File::open(path).await?;
    let length = file.metadata().await?.len();
    let start = length.saturating_sub(FAILURE_OUTPUT_LIMIT as u64);
    file.seek(std::io::SeekFrom::Start(start)).await?;
    let mut bytes = Vec::new();
    file.take(FAILURE_OUTPUT_LIMIT as u64)
        .read_to_end(&mut bytes)
        .await?;
    Ok(bytes)
}

async fn append_captured_output(
    cache: &CacheProvider,
    message: &mut String,
    name: &str,
    digest: Option<&Digest>,
    rendered_field: Option<&str>,
) {
    let Some(digest) = digest else {
        return;
    };
    let (bytes, truncated) = match cache
        .read_blob_limited(digest, FAILURE_OUTPUT_LIMIT as u64, true)
        .await
    {
        Ok(output) => output,
        Err(err) => {
            tracing::warn!(
                output = name,
                digest = %digest,
                error = %err,
                "failed to read captured declared action output"
            );
            return;
        }
    };
    if bytes.is_empty() {
        return;
    }
    let prefix = if truncated {
        format!("last {FAILURE_OUTPUT_LIMIT} bytes of ")
    } else {
        String::new()
    };
    message.push_str("\n\n");
    message.push_str(&prefix);
    message.push_str(name);
    message.push_str(":\n");
    if let Some(field) = rendered_field {
        message.push_str(&String::from_utf8_lossy(&readiness::render(&bytes, field)));
    } else {
        message.push_str(&String::from_utf8_lossy(&bytes));
    }
}

async fn render_execution_error(error: struo_core::Error, cache: &CacheProvider) -> anyhow::Error {
    let (stdout, stderr) = match &error {
        struo_core::Error::RejectedZeroExitCode { stdout, stderr, .. } => (stdout, stderr),
        struo_core::Error::MissingOutput { stderr, .. } => (&None, stderr),
        _ => return error.into(),
    };
    let mut message = String::new();
    append_captured_output(cache, &mut message, "stdout", stdout.as_ref(), None).await;
    append_captured_output(cache, &mut message, "stderr", stderr.as_ref(), None).await;
    let error = anyhow::Error::new(error);
    if message.is_empty() {
        error
    } else {
        error.context(message.trim_start().to_owned())
    }
}

/// A command that exits with an accepted code but writes no output usually
/// says why on stderr.
async fn explain_missing_output(
    error: anyhow::Error,
    stderr: Option<Digest>,
    cache: &CacheProvider,
) -> anyhow::Error {
    let Some(struo_core::Error::MissingOutput { path, .. }) = error.downcast_ref() else {
        return error;
    };
    let path = path.clone();
    render_execution_error(struo_core::Error::MissingOutput { path, stderr }, cache).await
}

fn compose_target_action_digest(target_id: &str, action_digests: &[Digest]) -> Digest {
    match action_digests {
        [] => Digest::of_bytes(format!("empty:{target_id}").as_bytes()),
        [digest] => *digest,
        _ => {
            let mut builder = InputDigestBuilder::new(b"struo.target.actions.v1\0");
            builder.push_bytes(target_id.as_bytes());
            for (index, digest) in action_digests.iter().enumerate() {
                let key = format!("action:{index}");
                builder.push_keyed(key.as_bytes(), digest);
            }
            builder.finish()
        }
    }
}

fn compose_target_input_digest(input_digests: &[Digest]) -> Option<Digest> {
    match input_digests {
        [] => None,
        [digest] => Some(*digest),
        _ => {
            let mut builder = InputDigestBuilder::new(b"struo.target.inputs.v1\0");
            for (index, digest) in input_digests.iter().enumerate() {
                let key = format!("input:{index}");
                builder.push_keyed(key.as_bytes(), digest);
            }
            Some(builder.finish())
        }
    }
}

fn compose_target_input_fingerprint(
    input_digest: Option<Digest>,
    input_fingerprints: Vec<InputFingerprintManifest>,
) -> Option<InputFingerprintManifest> {
    let input_digest = input_digest?;
    match input_fingerprints.as_slice() {
        [fingerprint] if fingerprint.input_digest == input_digest => {
            input_fingerprints.into_iter().next()
        }
        [] | [_] => None,
        _ => {
            let components = input_fingerprints
                .into_iter()
                .enumerate()
                .flat_map(|(index, fingerprint)| {
                    fingerprint.components.into_iter().map(move |component| {
                        InputFingerprintComponent::new(
                            component.category,
                            format!("action:{index}:{}", component.label),
                            component.digest,
                        )
                    })
                })
                .collect();
            Some(InputFingerprintManifest::new(input_digest, components))
        }
    }
}

#[cfg(test)]
mod tests;
