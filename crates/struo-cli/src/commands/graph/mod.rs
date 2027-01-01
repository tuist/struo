//! Graph verb commands for build, lint, run, and test.
//!
//! This module owns command orchestration: resolving a target from the
//! workspace graph, checking the requested verb, executing actions
//! declared by target kinds or generic fallback actions, and rendering the result. The legacy
//! verb fallback lives in [`action`].

pub(crate) mod artifacts;
mod contract;
mod discovery;
mod lint;
pub(crate) mod lock;
mod roots;
mod trigger;
mod verification;

pub use contract::{validate_action_contracts, ActionContractValidation};
pub(crate) use discovery::test_inventories;
pub(crate) use roots::build_roots;
pub(crate) use trigger::{trigger_configuration, TriggerBatch};
pub use verification::verify_build;

pub(crate) use struo_engine::analysis::prepare_graph_tools;
pub(crate) use struo_engine::{
    analysis, build_receipt, build_receipt::shared, configuration, resolve_definitions,
    resolve_invocation_configuration, validate_test_child_admission, verb, DefinitionScope,
    InventoryProjection, ResolvedConfiguration,
};

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{anyhow, Context, Result};
use struo_cas::{CacheProvider, Digest};
use struo_core::{EvidenceCacheState, LintSeverity, ResourceLimits, RunEventBus, SandboxMode};
use struo_frontend::analysis::AnalysisOptions;
use struo_frontend::GraphTarget;

use self::lint::{
    lint_provider_output_path, persist_lint_results, validate_lint_provider, write_lint_results,
};
pub use self::verb::load_graph_for_verb_with_configuration;
use self::verb::{
    build_target, build_target_deferring, ensure_verb, record_verb_run, run_target_verb,
    write_record, VerbRunRecord,
};
use crate::bus_events::{self, BusOutputObserver};
use crate::cli::{ColorChoice, Format, Output};
use crate::reporter::{ColorMode, ReporterOptions, TerminalReporter, Verbosity};

/// Capacity of the per-run event bus. Sized so a burst of per-target
/// phase and log events cannot make a slow subscriber drop its own
/// snapshot updates.
const EVENT_BUS_CAPACITY: usize = 1024;

/// The run's local subscribers: the terminal renderer and, when
/// `STRUO_PROGRESS` names a file, the machine-readable progress sink.
struct Reporters {
    terminal: Option<TerminalReporter>,
    progress: Option<crate::progress_file::ProgressFile>,
}

fn spawn_reporter(
    bus: &RunEventBus,
    output: Output,
    command_label: &str,
    command: &str,
    target_id: &str,
) -> Reporters {
    let progress = crate::progress_file::ProgressFile::spawn(bus, command, target_id);
    Reporters {
        terminal: spawn_terminal_reporter(bus, output, command_label),
        progress,
    }
}

fn spawn_terminal_reporter(
    bus: &RunEventBus,
    output: Output,
    command_label: &str,
) -> Option<TerminalReporter> {
    if output.format != Format::Human || output.quiet {
        return None;
    }
    let options = ReporterOptions {
        command_label: command_label.to_string(),
        initial_status: Some("loading graph".to_string()),
        color: match output.color {
            ColorChoice::Auto => ColorMode::Auto,
            ColorChoice::Always => ColorMode::Always,
            ColorChoice::Never => ColorMode::Never,
        },
        verbosity: match output.verbose {
            0 => Verbosity::Normal,
            1 => Verbosity::Verbose,
            _ => Verbosity::ExtraVerbose,
        },
        suppress_panel: false,
        terminal: crate::terminal::Policy::new(output),
    };
    Some(TerminalReporter::spawn(bus, options))
}

pub(crate) async fn build_bootstrap_archives(
    workspace: &Path,
    cache: &CacheProvider,
    limits: ResourceLimits,
) -> Result<std::collections::BTreeMap<String, String>> {
    let configuration = resolve_invocation_configuration(workspace, &[])?;
    let changes = analysis::known_changes(None, None);
    let session = analysis::BuildSession::load_workspace_with_configuration(
        workspace,
        cache,
        SandboxMode::Off,
        &configuration,
        &changes,
    )
    .await?
    .with_resource_limits(limits);
    let outcomes = session
        .build_bare_roots("bootstrap", &["bootstrap".into()])
        .await?;
    let outcome = outcomes
        .into_iter()
        .find(|(target, _)| target.label.id == "bootstrap")
        .and_then(|(_, outcome)| outcome)
        .context("toolchain did not produce outputs")?;
    let archives = outcome
        .provider
        .get("archives")
        .context("toolchain did not supply its archive map")?;
    Ok(serde_json::from_value(archives.clone())?)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn build_script_tools(
    workspace: &Path,
    cache: &CacheProvider,
    sandbox: SandboxMode,
    limits: ResourceLimits,
    mut targets: std::collections::BTreeSet<String>,
    environments: Vec<(&str, &[String])>,
    execution: Option<struo_core::RemoteExecution>,
    bus: Option<&struo_core::RunEventBus>,
) -> Result<std::collections::BTreeMap<String, struo_core::WorkspacePath>> {
    let mut configuration = resolve_invocation_configuration(workspace, &[])?;
    if let Some(execution) = execution {
        configuration = configuration.with_execution(execution)?;
    }
    if !environments.is_empty() {
        let mut seeds = if targets.is_empty() {
            Vec::new()
        } else {
            let (seeds, loading) = configuration.workspace_targets_recorded(workspace)?;
            configuration.loading = loading;
            seeds
        };
        for (id, uses) in environments {
            anyhow::ensure!(
                !seeds.iter().any(|seed| seed.id() == id),
                "script environment `{id}` conflicts with a workspace target"
            );
            seeds.push(struo_frontend::script_environment_target(id, uses));
            targets.insert(id.into());
        }
        configuration.native_targets = Some(seeds);
    }
    let targets = targets.into_iter().collect::<Vec<_>>();
    let changes = analysis::known_changes(None, None);
    let session = analysis::BuildSession::load_workspace_with_configuration_for_targets(
        workspace,
        cache,
        sandbox,
        &configuration,
        &changes,
        &targets,
    )
    .await?
    .with_resource_limits(limits);
    let session = match bus {
        Some(bus) => session.with_event_bus(bus.clone()),
        None => session,
    };
    let packages = targets
        .iter()
        .map(|id| session.target(id))
        .collect::<Result<Vec<_>>>()?;
    for package in &packages {
        artifacts::ensure_artifact_root(package)?;
        ensure_verb(package, "build")?;
    }
    let outcomes = session.build_bare_roots(&targets[0], &targets).await?;
    let requested = targets
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    outcomes
        .into_iter()
        .filter(|(target, _)| requested.contains(&target.label.id))
        .map(|(target, outcome)| {
            let id = &target.label.id;
            let outcome =
                outcome.with_context(|| format!("script tool `{id}` must produce an artifact"))?;
            let path = outcome
                .provider
                .get("artifact_root")
                .and_then(serde_json::Value::as_str)
                .with_context(|| format!("script tool `{id}` does not expose artifact_root"))?;
            anyhow::ensure!(
                outcome.outputs.iter().any(|output| output == path),
                "script tool `{id}` artifact_root must be a declared output"
            );
            let path = struo_core::WorkspacePath::try_from(path)?;
            anyhow::ensure!(
                path.resolve(workspace).is_dir(),
                "script tool `{id}` did not materialize its artifact directory"
            );
            Ok((id.clone(), path))
        })
        .collect()
}

/// The earlier of two watcher positions, or `None` when they cannot be
/// compared because they came from different watcher instances.
fn earliest_position<'a>(
    left: Option<&'a crate::commands::change_tracker::ChangePosition>,
    right: Option<&'a crate::commands::change_tracker::ChangePosition>,
) -> Option<&'a crate::commands::change_tracker::ChangePosition> {
    match (left, right) {
        (Some(left), Some(right)) if left.instance_id == right.instance_id => {
            if left.source_generation.min(left.output_generation)
                <= right.source_generation.min(right.output_generation)
            {
                Some(left)
            } else {
                Some(right)
            }
        }
        // Different instances describe different histories, so neither window
        // covers the other and there is nothing to reuse.
        (Some(_), Some(_)) => None,
        (found, None) | (None, found) => found,
    }
}

#[derive(Debug, Clone, Default)]
pub struct GraphRunOptions {
    pub visible: bool,
    pub arguments: Vec<String>,
}

struct BuildReporters {
    local: Reporters,
    live: crate::live_run_reporter::LiveRunReporter,
}

impl BuildReporters {
    async fn start(
        bus: &RunEventBus,
        workspace: &Path,
        output: Output,
        verb: &str,
        target_id: &str,
        resolved: &ResolvedConfiguration,
    ) -> Self {
        let command_label = if let Some(execution) = &resolved.execution {
            let provider = crate::terminal::captured_text(execution.provider.as_bytes());
            let executor = execution.executor.as_deref().unwrap_or(&execution.provider);
            let executor = crate::terminal::captured_text(executor.as_bytes());
            format!("{verb} {target_id} · {provider} ({executor})")
        } else {
            format!("{verb} {target_id}")
        };
        let local = spawn_reporter(bus, output, &command_label, verb, target_id);
        let live = crate::live_run_reporter::spawn(
            bus,
            workspace,
            struo_core::Xdg::from_env(),
            crate::cache_provider::account(workspace),
            crate::cache_provider::project(workspace),
            output,
        )
        .await;
        bus_events::run_started(bus, target_id, bus_events::now_ms());
        Self { local, live }
    }

    /// Whether a remembered record holds what this run has to report.
    fn can_report(&self, record: &VerbRunRecord) -> bool {
        !self.live.supports(struo_core::DEPENDENCY_INVENTORY_FEATURE)
            || record
                .dependency_inventory
                .as_ref()
                .is_some_and(|inventory| inventory.schema == 1)
    }

    async fn finish(self) {
        finish_live_reporter(self.live).await;
        finish_reporter(self.local).await;
    }
}

/// Report a build that a receipt answered without loading the graph.
async fn finish_receipt_hit(
    bus: &RunEventBus,
    reporters: BuildReporters,
    output: Output,
    target_id: &str,
    started_at: Instant,
    record: &VerbRunRecord,
) -> Result<()> {
    let duration_ms = started_at
        .elapsed()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX);
    if reporters
        .live
        .supports(struo_core::DEPENDENCY_INVENTORY_FEATURE)
    {
        analysis::dependencies::report_record(bus, record).await;
    }
    bus_events::target_finished(bus, target_id, duration_ms, &record.cache, 0);
    write_record(output, record).await?;
    reporters.finish().await;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn build_bare(
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    roots: &[String],
    sandbox: SandboxMode,
    limits: &ResourceLimits,
    resolved: &ResolvedConfiguration,
    projection: Option<&InventoryProjection>,
) -> Result<bool> {
    let Some(run_id) = roots.first() else {
        return Ok(false);
    };
    let changes = analysis::known_changes(None, None);
    let session = analysis::BuildSession::load_workspace_with_configuration(
        workspace, cache, sandbox, resolved, &changes,
    )
    .await?;
    if !session.has_bare_build(roots) {
        return Ok(false);
    }
    for root in roots {
        session.select_compatible_target(root).await?;
    }
    let bus = RunEventBus::new(EVENT_BUS_CAPACITY);
    let reporters = BuildReporters::start(&bus, workspace, output, "build", run_id, resolved).await;
    let session = session
        .with_resource_limits(limits.clone())
        .with_event_bus(bus.clone())
        .with_dependency_reporting(
            reporters
                .live
                .supports(struo_core::DEPENDENCY_INVENTORY_FEATURE),
        )
        .with_output_observer(BusOutputObserver::new(bus.clone(), run_id.clone()));
    let result = async {
        let outcomes = session.build_bare_roots(run_id, roots).await?;
        for (target, outcome) in outcomes {
            let verb = ensure_verb(&target, "build")?;
            let mut record = if let Some(outcome) = outcome {
                verb::build_outcome_record(&target, verb, outcome).0
            } else {
                run_target_verb(workspace, cache, &target, "build", sandbox, &session).await?
            };
            session.report_dependencies(&mut record).await;
            if let Some(projection) = projection {
                session
                    .prepare_build_inventory(&record, projection)?
                    .write()
                    .await?;
            } else {
                write_record(output, &record).await?;
            }
            record_verb_run(workspace, &record).await;
        }
        Ok::<_, anyhow::Error>(true)
    }
    .await;
    bus_events::run_completed(&bus, i32::from(result.is_err()));
    reporters.finish().await;
    result
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn build(
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    target_id: &str,
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    resolved: &configuration::ResolvedConfiguration,
    graph_inventory: Option<&InventoryProjection>,
) -> Result<ExitCode> {
    let started_at = Instant::now();
    let bus = RunEventBus::new(EVENT_BUS_CAPACITY);
    let reporters =
        BuildReporters::start(&bus, workspace, output, "build", target_id, resolved).await;
    bus_events::target_cache_checking(&bus, target_id);
    // Publish captured child output as `LogChunk` events so the terminal
    // reporter and the server-side live reporter can render it.
    let bus_observer: std::sync::Arc<dyn struo_core::ActionOutputObserver> =
        BusOutputObserver::new(bus.clone(), target_id.to_string());
    let xdg = struo_core::Xdg::from_env();
    let resources = crate::dispatch::resource_pool(&resource_limits).unwrap_or_else(|| {
        std::sync::Arc::new(struo_core::ResourcePool::new(resource_limits.clone()))
    });
    let stored_receipt = if graph_inventory.is_some() {
        None
    } else {
        build_receipt::read(
            workspace,
            target_id,
            sandbox,
            &resolved.path_suffix,
            &resources,
        )
        .await
    };
    let sharing = if graph_inventory.is_some() {
        shared::Mode::Off
    } else {
        shared::mode()
    };
    let shared_request = shared::Request {
        workspace,
        target: target_id,
        sandbox,
        configuration_path_suffix: &resolved.path_suffix,
        configuration_digest: resolved.digest,
    };
    if sharing == shared::Mode::On && stored_receipt.is_none() {
        if let Some(record) = shared::restore(shared_request, cache, &xdg, &resources)
            .await
            .filter(|record| reporters.can_report(record))
        {
            finish_receipt_hit(&bus, reporters, output, target_id, started_at, &record).await?;
            shared::continue_in_background(shared::Mode::Off);
            return Ok(ExitCode::SUCCESS);
        }
    }
    let receipt_position = stored_receipt.as_ref().map(build_receipt::position);
    // Two things want to know what moved and they were last written at
    // different moments: this target's receipt, and the workspace's recorded
    // digests. Ask about the window covering both, so one round trip serves
    // them. A window wider than either needs is only ever conservative.
    let digest_position =
        analysis::recorded_digest_position(workspace, resource_limits.memory_bytes);
    let prior_position = earliest_position(receipt_position, digest_position.as_ref());
    let (initial_snapshot, changes, session_result) = if stored_receipt.is_none()
        && digest_position.is_none()
    {
        let changes = analysis::KnownChanges::Unknown;
        let targets = [target_id.to_string()];
        let (initial_snapshot, session_result) = tokio::join!(
            crate::commands::change_tracker::snapshot(workspace, &xdg, &[], None),
            analysis::BuildSession::load_workspace_with_configuration_for_targets(
                workspace, cache, sandbox, resolved, &changes, &targets,
            )
        );
        (initial_snapshot, changes, session_result)
    } else {
        let initial_snapshot =
            crate::commands::change_tracker::snapshot(workspace, &xdg, &[], prior_position).await;
        if let Some(record) = build_receipt::load(
            cache,
            workspace,
            target_id,
            sandbox,
            &resolved.path_suffix,
            initial_snapshot.as_ref(),
            stored_receipt,
        )
        .await
        .filter(|record| reporters.can_report(record))
        {
            finish_receipt_hit(&bus, reporters, output, target_id, started_at, &record).await?;
            if sharing == shared::Mode::Publish {
                shared::publish(shared_request, cache, &xdg, &resources).await;
            }
            return Ok(ExitCode::SUCCESS);
        }
        let changes = analysis::known_changes(initial_snapshot.as_ref(), digest_position.as_ref());
        let session_result = analysis::BuildSession::load_workspace_with_configuration_for_targets(
            workspace,
            cache,
            sandbox,
            resolved,
            &changes,
            &[target_id.to_string()],
        )
        .await;
        (initial_snapshot, changes, session_result)
    };
    let mut session = match session_result {
        Ok(session) => session
            .with_resource_pool(resources)
            .with_event_bus(bus.clone())
            .with_failure_reported_by_run(target_id)
            .with_dependency_reporting(
                reporters
                    .live
                    .supports(struo_core::DEPENDENCY_INVENTORY_FEATURE),
            )
            .with_output_observer(bus_observer.clone()),
        Err(error) => {
            let duration_ms: u64 = started_at
                .elapsed()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX);
            bus_events::target_failed(&bus, target_id, duration_ms);
            reporters.finish().await;
            return Err(error);
        }
    };
    bus_events::target_preparing(&bus, target_id);
    session.with_known_changes(changes);
    let session = session;
    let target = match session.select_compatible_target(target_id).await {
        Ok(target) => target,
        Err(error) => {
            let duration_ms: u64 = started_at
                .elapsed()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX);
            bus_events::target_failed(&bus, target_id, duration_ms);
            reporters.finish().await;
            return Err(error);
        }
    };
    let target = target.as_ref();
    let (record, deferred, selected) =
        match build_target_deferring(workspace, cache, target, &session, sandbox).await {
            Ok(built) => built,
            Err(error) => {
                let duration_ms: u64 = started_at
                    .elapsed()
                    .as_millis()
                    .try_into()
                    .unwrap_or(u64::MAX);
                bus_events::target_failed(&bus, target_id, duration_ms);
                reporters.finish().await;
                return Err(error);
            }
        };
    let inventory = if let Some(projection) = graph_inventory {
        match session.prepare_build_inventory(&record, projection) {
            Ok(inventory) => Some(inventory),
            Err(error) => {
                bus_events::run_completed(&bus, 1);
                reporters.finish().await;
                return Err(error);
            }
        }
    } else {
        None
    };
    record_verb_run(workspace, &record).await;
    // Dependencies can perform mandatory uncached work even when the root's
    // own actions are cache hits. A receipt must never skip that work.
    if record.cache_state == EvidenceCacheState::Bypass || session.performed_uncached_work() {
        build_receipt::clear(workspace, target_id, sandbox, &resolved.path_suffix).await;
        let duration_ms: u64 = started_at
            .elapsed()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX);
        let written = match inventory {
            Some(inventory) => inventory.write().await,
            None => write_record(output, &record).await,
        };
        if written.is_ok() {
            bus_events::target_finished(
                &bus,
                target_id,
                duration_ms,
                &record.cache,
                record.result.exit_code,
            );
        } else {
            bus_events::run_completed(&bus, 1);
        }
        reporters.finish().await;
        written?;
        return Ok(ExitCode::SUCCESS);
    }
    // Where the journal stands, not where it will stand once the platform has
    // finished telling the watcher about the outputs this build just wrote.
    // Waiting for that costs hundreds of milliseconds and buys nothing: the
    // next invocation recognises those writes as ours.
    let final_snapshot = crate::commands::change_tracker::position(
        workspace,
        &xdg,
        &record.outputs,
        initial_snapshot.as_ref().map(|snapshot| &snapshot.position),
    )
    .await;
    let mut receipt_written = false;
    if let Some(final_snapshot) = final_snapshot {
        // The recorded digests now describe the workspace as of this position,
        // which is what the next invocation asks the watcher about.
        session.record_digest_position(Some(final_snapshot.position.clone()));
        let should_write_receipt = initial_snapshot.as_ref().is_some_and(|initial| {
            initial.position.instance_id == final_snapshot.position.instance_id
                && (initial.position.source_generation == final_snapshot.position.source_generation
                    || session.source_changes_match(final_snapshot.source_changes.as_deref()))
        });
        std::thread::scope(|scope| {
            let pos = &final_snapshot.position;
            let initial = initial_snapshot.as_ref();
            let final_snap = &final_snapshot;
            let s = &session;
            let h1 = scope.spawn(move || {
                s.record_resolution(Some(pos));
                s.record_replay_position(initial, final_snap);
            });
            let h2 = scope.spawn(move || s.record_target_outcomes(Some(pos)));
            let h3 = scope.spawn(move || s.flush_source_digest_cache());
            if should_write_receipt {
                let environment = session.observed_environment();
                let host_paths = session.observed_host_paths();
                let source_digests =
                    session.observed_source_digests(final_snapshot.source_changes.as_deref());
                let produced = session.recorded_output_digests(
                    &record
                        .outputs
                        .iter()
                        .chain(selected.keys())
                        .cloned()
                        .collect::<Vec<_>>(),
                );
                build_receipt::store_blocking(
                    workspace,
                    target_id,
                    sandbox,
                    &resolved.path_suffix,
                    resolved.digest,
                    &final_snapshot,
                    build_receipt::Observations {
                        environment: &environment,
                        host_paths: &host_paths,
                        host_answers: session.receipt_host_observations().as_ref(),
                        source_digests: &source_digests,
                        produced: &produced,
                        deferred: &deferred,
                        selected: &selected,
                        actions: session.used_action_digests(),
                    },
                    &record,
                );
            }
            let _ = h1.join();
            let _ = h2.join();
            let _ = h3.join();
        });
        receipt_written = should_write_receipt;
    }
    bus_events::target_capturing(&bus, target_id);
    bus_events::target_publishing(&bus, target_id);
    // The scheduler already fired `TargetCompleted` for the top-level
    // target from `build_one`; publish only the outer `RunCompleted`
    // here to avoid a duplicate completion line.
    let written = match inventory {
        Some(inventory) => inventory.write().await,
        None => write_record(output, &record).await,
    };
    if written.is_ok() {
        bus_events::run_completed(&bus, record.result.exit_code);
        emit_verb_completion_sounds(&record);
    } else {
        bus_events::run_completed(&bus, 1);
    }
    reporters.finish().await;
    written?;
    if receipt_written && sharing == shared::Mode::On {
        shared::continue_in_background(shared::Mode::Publish);
    }
    Ok(ExitCode::SUCCESS)
}

/// Await the terminal reporter's shutdown so its final summary lands
/// before the CLI returns. A no-op when no reporter was spawned.
async fn finish_reporter(reporters: Reporters) {
    if let Some(reporter) = reporters.terminal {
        reporter.finish().await;
    }
    if let Some(progress) = reporters.progress {
        progress.finish().await;
    }
}

/// Await the HTTP run reporter so any pending per-target invocation POST has
/// a chance to complete before the CLI returns. Best-effort - the reporter
/// Drain the live gRPC reporter. Idempotent on a `Some` value.
async fn finish_live_reporter(reporter: crate::live_run_reporter::LiveRunReporter) {
    reporter.finish().await;
}

fn emit_verb_completion_sounds(record: &VerbRunRecord) {
    let action_event = if record.result.exit_code != 0 {
        crate::sound::Event::ActionFailed
    } else if record.cache_state == EvidenceCacheState::Hit {
        crate::sound::Event::ActionCacheHit
    } else {
        crate::sound::Event::ActionExecuted
    };
    crate::sound::emit(action_event);
    crate::sound::emit(if record.result.exit_code == 0 {
        crate::sound::Event::Finished
    } else {
        crate::sound::Event::Failed
    });
}

/// Run static analysis for one target and report whether findings met
/// `fail_on` as a plain bool, so a caller that lints several targets in one
/// invocation can OR the outcomes together and translate the result into a
/// process exit code once.
#[allow(clippy::too_many_arguments)]
pub async fn lint_returning_fails(
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    target_id: &str,
    sandbox: SandboxMode,
    fail_on: LintSeverity,
    resource_limits: ResourceLimits,
    resolved: &configuration::ResolvedConfiguration,
) -> Result<bool> {
    let (graph, loading, observations) = resolved
        .load_graph_with_observations(workspace)
        .context("loading graph")?;
    let mut resolved = resolved.clone();
    resolved.loading = loading;
    resolved.resolution_observations = observations;
    let session = analysis::BuildSession::new_with_options_with_configuration(
        workspace,
        cache,
        graph,
        AnalysisOptions::default(),
        sandbox,
        &resolved,
    )
    .await?
    .with_resource_limits(resource_limits);
    let target = session.select_compatible_target(target_id).await?;
    let target = target.as_ref();
    let verb = ensure_verb(target, "lint")?;
    let outcome = session
        .run_with_analysis_and_provider_validation(target, "lint", validate_lint_provider)
        .await?
        .ok_or_else(|| anyhow!("{} does not implement its lint verb", target.label.id))?;
    let report_path = lint_provider_output_path(target, &outcome.provider, "sarif")?;
    let results_path = lint_provider_output_path(target, &outcome.provider, "results")?;
    let sources = outcome
        .provider
        .pointer("/lint_info/scope/requested")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|source| source.as_str().map(str::to_string))
        .collect::<Vec<_>>();
    let results =
        struo_core::read_sarif_results(target.label.id.as_str(), report_path, workspace, &sources)?;
    persist_lint_results(workspace, results_path, &results).await?;
    let record = VerbRunRecord {
        target: target.label.id.clone(),
        kind: target.kind.clone(),
        verb: verb.name.clone(),
        status: "completed".to_string(),
        action_digest: outcome.action_digest.to_string(),
        cache: outcome.cache_tag.to_string(),
        output_groups: verb.output_groups.clone(),
        required_outputs: verb.requires_outputs.clone(),
        outputs: outcome.outputs,
        test_results: None,
        dependency_inventory: None,
        input_digest: outcome.input_digest,
        input_fingerprint: outcome.input_fingerprint,
        cache_state: outcome.cache_state,
        result: outcome.result,
    };
    record_verb_run(workspace, &record).await;
    write_lint_results(output, &results).await?;
    let fails = results.fails_at(fail_on);
    let action_event = if fails {
        crate::sound::Event::ActionFailed
    } else if record.cache_state == EvidenceCacheState::Hit {
        crate::sound::Event::ActionCacheHit
    } else {
        crate::sound::Event::ActionExecuted
    };
    crate::sound::emit(action_event);
    crate::sound::emit(if fails {
        crate::sound::Event::Failed
    } else {
        crate::sound::Event::Finished
    });
    Ok(fails)
}

#[allow(clippy::too_many_arguments)]
pub async fn test(
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    target_id: &str,
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    resolved: configuration::ResolvedConfiguration,
) -> Result<ExitCode> {
    test_with_filters(
        workspace,
        cache,
        output,
        target_id,
        sandbox,
        &[],
        None,
        resource_limits,
        resolved,
        None,
        false,
        None,
    )
    .await
}

/// `test` named a target that stands for other targets, such as a
/// `test_suite` a resolver emitted, which a test plan runs instead.
#[derive(Debug)]
pub struct ForwardsTo(pub Vec<String>);

impl std::fmt::Display for ForwardsTo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the target stands for {}", self.0.join(", "))
    }
}

impl std::error::Error for ForwardsTo {}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn test_with_filters(
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    target_id: &str,
    sandbox: SandboxMode,
    test_filters: &[String],
    test_batch_id: Option<&str>,
    resource_limits: ResourceLimits,
    mut resolved: configuration::ResolvedConfiguration,
    portable_manifest: Option<&struo_core::TestManifest>,
    units_discovered: bool,
    test_context: Option<struo_events_client::proto::TestRunContext>,
) -> Result<ExitCode> {
    if let Some(batch_id) = test_batch_id {
        if Digest::from_hex(batch_id).is_none() {
            anyhow::bail!("invalid internal test batch identifier");
        }
    }
    let started_at = Instant::now();
    let started_time = std::time::SystemTime::now();
    let bus = RunEventBus::new(EVENT_BUS_CAPACITY);
    let command_label = format!("test {target_id}");
    let reporter = spawn_reporter(&bus, output, &command_label, "test", target_id);
    let live_reporter = crate::live_run_reporter::spawn_with_test_context(
        &bus,
        workspace,
        struo_core::Xdg::from_env(),
        crate::cache_provider::account(workspace),
        crate::cache_provider::project(workspace),
        output,
        test_context,
    )
    .await;
    bus_events::run_started(&bus, target_id, bus_events::now_ms());
    bus_events::target_cache_checking(&bus, target_id);
    let bus_observer: std::sync::Arc<dyn struo_core::ActionOutputObserver> =
        BusOutputObserver::new(bus.clone(), target_id.to_string());
    // Every failure below still ends the run on the bus, so subscribers such
    // as the progress file record the outcome before the error returns.
    let result: Result<ExitCode> = async {
        let requested = [target_id.to_string()];
        let (graph, loading, observations) = resolved
            .load_graph_with_observations_for_targets(workspace, &requested)
            .context("loading graph")?;
        resolved.loading = loading;
        resolved.resolution_observations = observations;
        if !test_filters.is_empty() && !units_discovered {
            let local_manifest;
            let manifest = if let Some(manifest) = portable_manifest {
                manifest
            } else {
                local_manifest = crate::commands::query::test_manifest_record_with_graph(
                    workspace, target_id, &graph,
                )?;
                &local_manifest
            };
            for test_filter in test_filters {
                crate::commands::query::validate_test_unit(manifest, target_id, test_filter)?;
            }
        }
        let discovery_before = if test_filters.is_empty() && resolved.path_suffix.is_empty() {
            let started = std::time::Instant::now();
            let fingerprint =
                crate::commands::query::test_plan::portable::discovery_fingerprint_recorded(
                    workspace,
                    &graph,
                    target_id,
                    resolved.loading.clone(),
                )
                .ok();
            tracing::trace!(
                target_id,
                phase = "before_test",
                elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
                computed = fingerprint.is_some(),
                "portable discovery binding"
            );
            fingerprint
        } else {
            None
        };
        let started = Instant::now();
        let session = analysis::BuildSession::new_with_options_with_configuration(
            workspace,
            cache,
            graph,
            AnalysisOptions {
                test_filters: test_filters.to_vec(),
                test_batch_id: test_batch_id.map(str::to_string),
                requested_targets: requested.to_vec(),
                ..AnalysisOptions::default()
            },
            sandbox,
            &resolved,
        )
        .await?
        .with_resource_limits(resource_limits)
        .with_event_bus(bus.clone())
        .with_dependency_reporting(live_reporter.supports(struo_core::DEPENDENCY_INVENTORY_FEATURE))
        .suppress_target_lifecycle(target_id);
        drop(resolved);
        let session = session.with_output_observer(bus_observer.clone());
        bus_events::target_preparing(&bus, target_id);
        bus_events::target_executing(&bus, target_id);
        // The session suppresses the root's lifecycle, so its scheduler leaves
        // the root out of what it plans; this run executes and completes it.
        bus_events::targets_planned(&bus, 1);
        let target = session.select_compatible_target(target_id).await?;
        let target = target.as_ref();
        if !target.verbs.iter().any(|verb| verb.name == "test") {
            let schemas = struo_frontend::target_kind_schemas_for_workspace(workspace)?;
            let graph = session.graph_target_list();
            let forwarded = struo_frontend::forwarded_in_graph(
                &graph,
                &schemas,
                std::slice::from_ref(&target.label.id),
            );
            if forwarded != [target.label.id.clone()] {
                return Err(ForwardsTo(forwarded).into());
            }
        }
        let test_verb = ensure_verb(target, "test")?;
        if !test_verb.requires_outputs.is_empty()
            && target.verbs.iter().any(|verb| verb.name == "build")
        {
            let build_record = build_target(workspace, cache, target, &session, sandbox).await?;
            record_verb_run(workspace, &build_record).await;
        }
        let report_path = workspace.join(crate::commands::query::test_results_path(target_id)?);
        let modified = || report_path.metadata().and_then(|m| m.modified()).ok();
        let before = modified();
        let test_started = std::time::SystemTime::now();
        let outcome = session.run_with_analysis(target, "test").await;
        if let Err(failure) = outcome {
            let failed_here = discovery_before.is_some() && test_filters.is_empty()
                && failure.downcast_ref::<analysis::ActionExecutionFailure>()
                    .is_some_and(|action| action.target == target_id)
                && modified() != before;
            let report = failed_here.then(|| {
                crate::commands::query::test_results_written_since(workspace, target_id, test_started)
            }).flatten();
            if let Some(results) = report.filter(|results| {
                results["status"] == "failed"
                    && results["summary"]["failed"].as_u64().is_some_and(|count| count > 0)
            }) {
                let _execution_lease = session.execution_lease();
                drop(session);
                if let Err(error) = crate::commands::query::refresh_test_manifest_for_target(
                    workspace, target, discovery_before.as_deref(), Some(&results),
                ) {
                    tracing::debug!(target_id, %error, "could not retain failed test discovery");
                }
            }
            return Err(failure);
        }
        let mut record = if let Some(outcome) = outcome? {
            let analysis::BuildOutcome {
                provider,
                action_digest,
                input_digest,
                input_fingerprint,
                outputs,
                cache_tag,
                cache_state,
                result,
                ..
            } = outcome;
            let test_results = declared_test_results(&provider, "test")?;
            VerbRunRecord {
                target: target.label.id.clone(),
                kind: target.kind.clone(),
                verb: test_verb.name.clone(),
                status: "completed".to_string(),
                action_digest: action_digest.to_string(),
                cache: cache_tag.to_string(),
                output_groups: test_verb.output_groups.clone(),
                required_outputs: test_verb.requires_outputs.clone(),
                outputs,
                test_results,
                dependency_inventory: None,
                input_digest,
                input_fingerprint,
                cache_state,
                result,
            }
        } else {
            run_target_verb(workspace, cache, target, "test", sandbox, &session).await?
        };
        session.report_dependencies(&mut record).await;
        tracing::trace!(
            target_id,
            elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
            "test execution session"
        );
        // Release analysis reservations before fresh discovery, but keep the outputs guarded.
        let _execution_lease = session.execution_lease();
        drop(session);
        let test_results = apply_test_results(workspace, &mut record)?.or_else(|| {
            crate::commands::query::test_results_value(workspace, target_id)
                .inspect_err(|error| {
                    tracing::debug!(error = %error, target = target_id, "could not load test results for the run event stream");
                })
                .ok()
        });
        if test_filters.is_empty() {
            crate::commands::query::refresh_test_manifest_for_target(
                workspace,
                target,
                discovery_before.as_deref(),
                test_results.as_ref(),
            )
            .context("persisting test manifest")?;
        }
        record_verb_run(workspace, &record).await;
        // Fan the normalized test-results blob out as
        // `TestSuiteStarted` / `TestCaseCompleted` / `TestSuiteCompleted`
        // events on the bus so the server projector can persist per-case
        // rows. These cases are retrospective because this runner supplies a
        // report only after execution. Streaming-capable runners publish live
        // starts and completions directly from their output observer.
        tracing::debug!(
            has_test_results = test_results.is_some(),
            target = target_id,
            "publishing test results"
        );
        if let Some(results) = &test_results {
            let n = results
                .get("cases")
                .and_then(serde_json::Value::as_array)
                .map_or(0, std::vec::Vec::len);
            tracing::debug!(cases = n, target = target_id, "publishing test cases");
            publish_test_results_events(&bus, target_id, results).await;
        }
        let duration_ms: u64 = started_at
            .elapsed()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX);
        bus_events::target_capturing(&bus, target_id);
        bus_events::target_publishing(&bus, target_id);
        bus_events::target_finished(
            &bus,
            target_id,
            duration_ms,
            &record.cache,
            record.result.exit_code,
        );
        write_record(output, &record).await?;
        emit_verb_completion_sounds(&record);
        Ok(if record.result.exit_code == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        })
    }
    .await;
    if result
        .as_ref()
        .is_err_and(|error| error.downcast_ref::<ForwardsTo>().is_some())
    {
        // The test plan that runs the forwarded targets reports them; this
        // run only ends.
        bus_events::run_completed(&bus, 0);
    } else if result.is_err() {
        let duration_ms: u64 = started_at
            .elapsed()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX);
        bus_events::target_failed(&bus, target_id, duration_ms);
    }
    finish_live_reporter(live_reporter).await;
    finish_reporter(reporter).await;
    result.map_err(|error| explain_failed_tests(workspace, target_id, started_time, output, error))
}

/// Says which tests failed when this run wrote results before it failed. The
/// command that ran them stays in structured errors and the session log.
fn explain_failed_tests(
    workspace: &Path,
    target_id: &str,
    started: std::time::SystemTime,
    output: Output,
    error: anyhow::Error,
) -> anyhow::Error {
    if error.downcast_ref::<ForwardsTo>().is_some() {
        return error;
    }
    let failed = crate::commands::query::test_results_written_since(workspace, target_id, started)
        .map_or_default(|results| crate::commands::test_schedule::render_failed_tests(&results));
    if failed.is_empty() {
        return error;
    }
    tracing::info!(target = target_id, error = %format!("{error:#}"), "tests failed");
    if output.format == Format::Human {
        return anyhow!(
            "tests failed in `{target_id}`\n\n{failed}\n\
             Run `struo query test-results {target_id} --format json` for the full report"
        );
    }
    error.context(format!("running tests; these failed:\n{failed}"))
}

// Fan the normalized `struo.test_results.v1` blob out onto the event
// bus. Emits one `TestSuiteStarted` (with the total case count),
// one `TestCaseCompleted` per attempt of each case, and a closing
// `TestSuiteCompleted` with the aggregated totals.
//
// Retrospective results carry their own case, suite, and attempt identity.
// They do not invent a start time when the test runner only exposes a report.
//
// A report can hold thousands of cases, far more than the bus ring, so the
// events go out paced to the slowest subscriber rather than in one burst
// that would overrun it.
async fn publish_test_results_events(
    bus: &struo_core::RunEventBus,
    target_id: &str,
    results: &serde_json::Value,
) {
    use struo_core::{RunEvent, TestCaseResult, TestTotals};

    let cases = results.get("cases").and_then(serde_json::Value::as_array);
    let case_count = cases.map_or(0, std::vec::Vec::len);
    let summary_count = |field: &str| {
        results["summary"][field]
            .as_u64()
            .map_or(0, |count| u32::try_from(count).unwrap_or(u32::MAX))
    };

    let mut events = Vec::with_capacity(case_count + 2);
    events.push(RunEvent::TestSuiteStarted {
        at_epoch_ms: bus_events::now_ms(),
        target_id: target_id.to_string(),
        planned_case_count: Some(if case_count == 0 {
            summary_count("total")
        } else {
            u32::try_from(case_count).unwrap_or(u32::MAX)
        }),
    });

    let mut totals = TestTotals::default();
    if let Some(cases) = cases {
        for case in cases {
            let case_id = case
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let name = case
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(case_id);
            let suite_id = case
                .get("suite")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let attempts = case.get("attempts").and_then(serde_json::Value::as_array);
            if attempts.is_none() || case_id.is_empty() {
                continue;
            }
            for (idx, attempt) in attempts.unwrap().iter().enumerate() {
                let status = attempt
                    .get("status")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("passed");
                let result = match status {
                    "failed" | "fail" | "failure" => TestCaseResult::Failed,
                    "skipped" | "ignored" | "pending" => TestCaseResult::Skipped,
                    "errored" | "error" => TestCaseResult::Errored,
                    "timed_out" | "timeout" => TestCaseResult::TimedOut,
                    "cancelled" | "canceled" => TestCaseResult::Cancelled,
                    "passed" | "pass" | "ok" => TestCaseResult::Passed,
                    _ => TestCaseResult::Unknown,
                };
                let duration = attempt
                    .get("duration_ms")
                    .and_then(serde_json::Value::as_i64);
                let failure_message = attempt
                    .get("failure")
                    .and_then(|v| v.get("message"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string);
                match result {
                    TestCaseResult::Unknown => totals.unknown += 1,
                    TestCaseResult::Passed => totals.passed += 1,
                    TestCaseResult::Failed => totals.failed += 1,
                    TestCaseResult::Skipped => totals.skipped += 1,
                    TestCaseResult::Errored => totals.errored += 1,
                    TestCaseResult::TimedOut => totals.timed_out += 1,
                    TestCaseResult::Cancelled => totals.cancelled += 1,
                }
                events.push(RunEvent::TestCaseCompleted {
                    at_epoch_ms: bus_events::now_ms(),
                    target_id: target_id.to_string(),
                    case_id: case_id.to_string(),
                    name: name.to_string(),
                    suite_id: suite_id.to_string(),
                    attempt: u32::try_from(idx + 1).unwrap_or(u32::MAX),
                    result,
                    duration_ms: duration.unwrap_or_default(),
                    duration_known: duration.is_some(),
                    failure_message,
                });
            }
        }
    }

    if case_count == 0 {
        totals.passed = summary_count("passed").saturating_add(summary_count("flaky"));
        totals.failed = summary_count("failed");
        totals.skipped = summary_count("skipped");
    }
    events.push(RunEvent::TestSuiteCompleted {
        at_epoch_ms: bus_events::now_ms(),
        target_id: target_id.to_string(),
        totals,
    });
    bus.publish_all(events).await;
}

fn declared_test_results(provider: &serde_json::Value, verb: &str) -> Result<Option<String>> {
    let declared = provider.pointer("/test_info/outputs/results");
    let path = declared.and_then(serde_json::Value::as_str);
    if verb == "test" && declared.is_some() && path.is_none() {
        anyhow::bail!("test_info.outputs.results must be a path string");
    }
    Ok(path.map(str::to_string))
}

pub(super) fn test_results_passed(results: &serde_json::Value, allow_unknown: bool) -> bool {
    results["status"] == "passed"
        && results["summary"]["failed"] == 0
        && results["cases"].as_array().is_some_and(|cases| {
            cases.iter().all(|case| {
                match case["status"].as_str() {
                    Some("passed" | "flaky" | "skipped" | "pending" | "todo" | "disabled") => true,
                    // Whole targets can list unobserved cases; batches require evidence.
                    Some("unknown") => allow_unknown,
                    _ => false,
                }
            })
        })
}

fn apply_test_results(
    workspace: &Path,
    record: &mut VerbRunRecord,
) -> Result<Option<serde_json::Value>> {
    let report = record
        .test_results
        .as_deref()
        .map(|path| {
            crate::commands::query::test_results_value_at(
                workspace,
                &record.target,
                Some(path),
                &[],
            )
        })
        .transpose()?;
    if record.result.exit_code == 0
        && report
            .as_ref()
            .is_some_and(|results| !test_results_passed(results, true))
    {
        record.result.exit_code = 1;
    }
    if record.result.exit_code != 0 {
        record.status = "failed".to_string();
    }
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
pub async fn run(
    workspace: &Path,
    cache: &CacheProvider,
    graph: Vec<GraphTarget>,
    output: Output,
    target_id: &str,
    options: GraphRunOptions,
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    resolved: &configuration::ResolvedConfiguration,
) -> Result<ExitCode> {
    let session = analysis::BuildSession::new_with_options_with_configuration(
        workspace,
        cache,
        graph,
        AnalysisOptions {
            run_visible: options.visible,
            run_arguments: options.arguments,
            ..AnalysisOptions::default()
        },
        sandbox,
        resolved,
    )
    .await?
    .with_resource_limits(resource_limits);
    // Outside CI, a run without an event is a program in the foreground, which
    // can stay open for hours.
    if resolved.event.is_none() && !struo_events_client::environment::is_ci() {
        return Box::pin(run_in(
            session, workspace, cache, output, target_id, sandbox,
        ))
        .await;
    }
    // A run for an event is automation, so it shows its targets like a build
    // does. Other runs on CI only report them, as scripts read what they print.
    let reported = Output {
        quiet: output.quiet || resolved.event.is_none(),
        ..output
    };
    let started_at = Instant::now();
    let bus = RunEventBus::new(EVENT_BUS_CAPACITY);
    let reporters =
        BuildReporters::start(&bus, workspace, reported, "run", target_id, resolved).await;
    let session = session
        .with_event_bus(bus.clone())
        .with_output_observer(BusOutputObserver::new(bus.clone(), target_id));
    let result = Box::pin(run_in(
        session, workspace, cache, output, target_id, sandbox,
    ))
    .await;
    let exit_code = i32::from(result.is_err());
    if resolved.event.is_none() {
        let duration_ms = u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        bus_events::target_completed(&bus, target_id, duration_ms, false, exit_code);
    }
    bus_events::run_completed(&bus, exit_code);
    reporters.finish().await;
    result
}

async fn run_in(
    session: analysis::BuildSession,
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    target_id: &str,
    sandbox: SandboxMode,
) -> Result<ExitCode> {
    let target = session.select_compatible_target(target_id).await?;
    let target = target.as_ref();
    let run_verb = ensure_verb(target, "run")?;
    if !run_verb.requires_outputs.is_empty() && target.verbs.iter().any(|verb| verb.name == "build")
    {
        let build_record = build_target(workspace, cache, target, &session, sandbox).await?;
        record_verb_run(workspace, &build_record).await;
    }
    let record = if let Some(outcome) = session.run_with_analysis(target, "run").await? {
        let analysis::BuildOutcome {
            action_digest,
            input_digest,
            input_fingerprint,
            outputs,
            cache_tag,
            cache_state,
            result,
            ..
        } = outcome;
        VerbRunRecord {
            target: target.label.id.clone(),
            kind: target.kind.clone(),
            verb: run_verb.name.clone(),
            status: "completed".to_string(),
            action_digest: action_digest.to_string(),
            cache: cache_tag.to_string(),
            output_groups: run_verb.output_groups.clone(),
            required_outputs: run_verb.requires_outputs.clone(),
            outputs,
            test_results: None,
            dependency_inventory: None,
            input_digest,
            input_fingerprint,
            cache_state,
            result,
        }
    } else {
        run_target_verb(workspace, cache, target, "run", sandbox, &session).await?
    };
    record_verb_run(workspace, &record).await;
    write_record(output, &record).await?;
    if output.format == Format::Human {
        verb::write_program_output(workspace, &record).await?;
    }
    emit_verb_completion_sounds(&record);
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::verb::{graph_supports, render_human};
    use super::*;
    use struo_cas::ActionResult;
    use struo_frontend::{TargetLabel, Verb};

    #[tokio::test]
    async fn summary_only_results_publish_counts_without_case_events() {
        let bus = struo_core::RunEventBus::new(16);
        let mut receiver = bus.subscribe();
        let results = serde_json::json!({
            "cases": [],
            "summary": {"total": 7, "passed": 2, "failed": 3, "skipped": 1, "flaky": 1}
        });
        publish_test_results_events(&bus, "tests", &results).await;
        assert!(matches!(
            receiver.try_recv().unwrap(),
            struo_core::RunEvent::TestSuiteStarted {
                planned_case_count: Some(7),
                ..
            }
        ));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            struo_core::RunEvent::TestSuiteCompleted {
                totals: struo_core::TestTotals {
                    passed: 3,
                    failed: 3,
                    skipped: 1,
                    ..
                },
                ..
            }
        ));
    }

    #[tokio::test]
    async fn retrospective_cases_preserve_unknown_status_and_attempt_identity() {
        let bus = struo_core::RunEventBus::new(16);
        let mut receiver = bus.subscribe();
        let results = serde_json::json!({
            "cases": [{
                "id": "parser::case",
                "name": "case",
                "suite": "parser",
                "attempts": [{"status": "unknown"}, {"status": "passed"}]
            }]
        });
        publish_test_results_events(&bus, "tests", &results).await;
        assert!(matches!(
            receiver.try_recv().unwrap(),
            struo_core::RunEvent::TestSuiteStarted {
                planned_case_count: Some(1),
                ..
            }
        ));
        assert!(
            matches!(receiver.try_recv().unwrap(), struo_core::RunEvent::TestCaseCompleted {
            case_id, name, suite_id, attempt: 1, result: struo_core::TestCaseResult::Unknown, ..
        } if case_id == "parser::case" && name == "case" && suite_id == "parser")
        );
        assert!(matches!(
            receiver.try_recv().unwrap(),
            struo_core::RunEvent::TestCaseCompleted {
                attempt: 2,
                result: struo_core::TestCaseResult::Passed,
                ..
            }
        ));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            struo_core::RunEvent::TestSuiteCompleted {
                totals: struo_core::TestTotals {
                    unknown: 1,
                    passed: 1,
                    ..
                },
                ..
            }
        ));
    }

    #[tokio::test]
    async fn case_events_carry_runner_durations_and_failure_messages() {
        let bus = struo_core::RunEventBus::new(16);
        let mut receiver = bus.subscribe();
        let results = serde_json::json!({
            "cases": [
                {
                    "id": "tests::slow",
                    "name": "slow",
                    "suite": "tests",
                    "attempts": [{"status": "passed", "duration_ms": 125}]
                },
                {
                    "id": "tests::broken",
                    "name": "broken",
                    "suite": "tests",
                    "attempts": [{"status": "failed", "duration_ms": 0, "failure": {"message": "greeting changed"}}]
                },
                {
                    "id": "tests::ignored",
                    "name": "ignored",
                    "suite": "tests",
                    "attempts": [{"status": "skipped"}]
                }
            ]
        });
        publish_test_results_events(&bus, "tests", &results).await;
        assert!(matches!(
            receiver.try_recv().unwrap(),
            struo_core::RunEvent::TestSuiteStarted { .. }
        ));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            struo_core::RunEvent::TestCaseCompleted {
                duration_ms: 125,
                duration_known: true,
                failure_message: None,
                ..
            }
        ));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            struo_core::RunEvent::TestCaseCompleted {
                result: struo_core::TestCaseResult::Failed,
                duration_ms: 0,
                duration_known: true,
                failure_message: Some(message),
                ..
            } if message == "greeting changed"
        ));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            struo_core::RunEvent::TestCaseCompleted {
                result: struo_core::TestCaseResult::Skipped,
                duration_known: false,
                failure_message: None,
                ..
            }
        ));
    }

    fn action_result() -> ActionResult {
        ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::new(),
        }
    }

    fn graph_target(kind: &str, verbs: &[&str]) -> GraphTarget {
        GraphTarget {
            deferred: None,
            definition_deps: std::sync::Arc::default(),
            generated_by: None,
            label: TargetLabel {
                package: "apps/ios".to_string(),
                name: "App".to_string(),
                id: "apps/ios/App".to_string(),
            },
            kind: kind.to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: Vec::new(),
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: BTreeMap::new(),
            attrs: BTreeMap::new(),
            verbs: verbs
                .iter()
                .map(|name| Verb {
                    name: (*name).to_string(),
                    output_groups: Vec::new(),
                    requires_outputs: Vec::new(),
                })
                .collect(),
            providers: Vec::new(),
            tools: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    #[test]
    fn lint_provider_requires_structured_output_paths() {
        let target = graph_target("custom_lint", &["lint"]);
        let provider = serde_json::json!({
            "lint_info": {
                "outputs": {
                    "sarif": ".struo/out/lint/report.sarif"
                }
            }
        });

        let error = validate_lint_provider(&target, &provider).unwrap_err();
        let failure = error
            .downcast_ref::<struo_frontend::analysis::AnalysisFailure>()
            .expect("structured analysis failure");

        assert_eq!(failure.diagnostic.code, "invalid_lint_provider_output");
        assert_eq!(failure.diagnostic.target.as_deref(), Some("apps/ios/App"));
        assert_eq!(
            failure.diagnostic.attribute.as_deref(),
            Some("lint_info.outputs.results")
        );
        assert!(!failure.diagnostic.repairs.is_empty());
    }

    #[test]
    fn ensure_verb_returns_matching_verb() {
        let target = graph_target("custom_application", &["build", "run"]);
        let verb = ensure_verb(&target, "run").unwrap();
        assert_eq!(verb.name, "run");
    }

    #[test]
    fn graph_supports_finds_a_verb_in_a_preloaded_graph() {
        let graph = vec![graph_target("custom_application", &["build", "run"])];

        assert!(graph_supports(&graph, "apps/ios/App", "run"));
        assert!(!graph_supports(&graph, "apps/ios/App", "test"));
        assert!(!graph_supports(&graph, "apps/ios/Missing", "run"));
    }

    #[test]
    fn unsupported_verb_lists_available_verbs() {
        let target = graph_target("custom_application", &["build", "run"]);
        let err = ensure_verb(&target, "test").unwrap_err().to_string();
        assert!(err.contains("does not expose `test`"));
        assert!(err.contains("Available verbs: build, run"));
    }

    #[test]
    fn unsupported_verb_reports_when_none_declared() {
        let target = graph_target("mystery", &[]);
        let err = ensure_verb(&target, "build").unwrap_err().to_string();
        assert!(err.contains("does not expose any verbs"));
    }

    #[test]
    fn render_human_includes_requires_and_paths() {
        let record = VerbRunRecord {
            target: "apps/ios/App".to_string(),
            kind: "custom_application".to_string(),
            verb: "run".to_string(),
            status: "completed".to_string(),
            action_digest: "deadbeef".to_string(),
            cache: "miss".to_string(),
            output_groups: vec!["default".to_string()],
            required_outputs: vec!["bundle".to_string()],
            outputs: vec![".struo/out/apps/ios/App/run".to_string()],
            test_results: None,
            dependency_inventory: None,
            input_digest: None,
            input_fingerprint: None,
            cache_state: EvidenceCacheState::Miss,
            result: action_result(),
        };

        let rendered = render_human(&record);

        assert!(
            rendered.contains("struo: run apps/ios/App (custom_application) cache miss, exit=0")
        );
        assert!(rendered.contains("outputs: default"));
        assert!(rendered.contains("requires: bundle"));
        assert!(rendered.contains("  .struo/out/apps/ios/App/run"));
    }

    #[test]
    fn render_human_reports_no_output_groups() {
        let record = VerbRunRecord {
            target: "apps/ios/App".to_string(),
            kind: "custom_application".to_string(),
            verb: "build".to_string(),
            status: "completed".to_string(),
            action_digest: "deadbeef".to_string(),
            cache: "hit".to_string(),
            output_groups: Vec::new(),
            required_outputs: Vec::new(),
            outputs: Vec::new(),
            test_results: None,
            dependency_inventory: None,
            input_digest: None,
            input_fingerprint: None,
            cache_state: EvidenceCacheState::Hit,
            result: action_result(),
        };

        let rendered = render_human(&record);

        assert!(rendered.contains("outputs: none"));
        assert!(!rendered.contains("requires:"));
        assert!(!rendered.contains("paths:"));
    }
}
