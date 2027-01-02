use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::{Context, Result};
use struo_cas::{CacheProvider, Digest};
use struo_core::{ActionOutputObserver, ResourcePool, ResourceRequest, SandboxMode, WorkspacePath};
use struo_frontend::analysis::{
    AnalysisResult, DeclaredAction, DeclaredActionOperation, SharedProvider,
};
use struo_frontend::GraphTarget;

use super::{
    ahead, expose_target_tools, pending_outputs, run_declared_action, scheduling, AvailableInput,
    BuildOutcome, DeclaredActionRun, DeclaredActionsState, Producers, Repair, ResolvePhase,
    SourceDigestCache, WorkerLease, EVIDENCE_FLUSH_BATCH_SIZE,
};

fn artifact_limits(
    actions: &[DeclaredAction],
    sandbox: SandboxMode,
    local: bool,
) -> Result<VecDeque<BTreeMap<String, u32>>> {
    let mut limits = VecDeque::from(vec![BTreeMap::<String, u32>::new(); actions.len()]);
    let has_output = |action: &DeclaredAction, path: &str| {
        action.outputs.iter().any(|output| {
            WorkspacePath::try_from(output.as_str()).is_ok_and(|output| output.as_str() == path)
        })
    };
    for (index, action) in actions.iter().enumerate() {
        let Some(DeclaredActionOperation::ExpandActions { read_artifacts, .. }) = &action.operation
        else {
            continue;
        };
        for (path, limit) in read_artifacts {
            anyhow::ensure!(
                action.inputs.iter().any(|input| input == path),
                "planner artifact `{path}` must be a declared input"
            );
            let producer = actions[..index]
                .iter()
                .rposition(|producer| has_output(producer, path))
                .with_context(|| {
                    format!("planner artifact `{path}` has no eligible preceding producer")
                })?;
            limits[producer]
                .entry(path.clone())
                .and_modify(|current| *current = (*current).max(*limit))
                .or_insert(*limit);
        }
    }
    for (action, limits) in actions.iter().zip(&limits) {
        anyhow::ensure!(
            !action.private_artifact_outputs || !limits.is_empty(),
            "private_artifact_outputs requires selection by expand_actions(read_artifacts = ...)"
        );
        if let Some(path) = limits.keys().next() {
            anyhow::ensure!(
                    local && !action.cacheable && !action.intermediate && action.operation.is_none()
                        && super::lowering::effective_sandbox(action.sandbox.as_deref(), sandbox)? == SandboxMode::Off
                        && !super::lowering::effective_network(action.network.as_deref())?.is_denied()
                        && (action.private_artifact_outputs || action.stdout.is_none() && action.stderr.is_none())
                        && action.arg_files.is_empty() && !action.inherit_parent_env,
                    "planner artifact `{path}` needs an eligible uncached local command with sandbox off, unrestricted network, and no intermediate outputs, unsupported redirects, argument files, or inherited environment"
                );
        }
    }
    Ok(limits)
}

fn planner_artifact_request(limits: &BTreeMap<String, u32>) -> ResourceRequest {
    let bytes = limits.values().map(|&n| u64::from(n)).sum::<u64>();
    ResourceRequest::new(1, 8 * 1024 * 1024 + 8 * bytes)
}

/// [`run_declared_actions_with`] with producers known only to this target.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(in crate::analysis) fn run_declared_actions<'a>(
    analyzer: Option<&'a struo_frontend::analysis::AnalysisEngine>,
    workspace: &'a Path,
    cache: &'a CacheProvider,
    module_source_digest: Digest,
    target: &'a GraphTarget,
    verb: &'a str,
    analysis: AnalysisResult,
    _dep_action_digests: &'a [(String, Digest)],
    dependency_inputs: &'a BTreeMap<String, AvailableInput>,
    tool_paths: &'a BTreeMap<String, String>,
    source_digest_cache: Option<&'a SourceDigestCache>,
    sandbox: SandboxMode,
    resources: &'a Arc<ResourcePool>,
    output_observer: Option<&'a dyn ActionOutputObserver>,
    event_bus: Option<&'a struo_core::RunEventBus>,
    workers: &'a struo_session::bus_events::WorkerSlots,
) -> Pin<Box<dyn Future<Output = Result<BuildOutcome>> + Send + 'a>> {
    Box::pin(async move {
        let producers = Producers::default();
        run_declared_actions_with(
            analyzer,
            workspace,
            cache,
            module_source_digest,
            target,
            verb,
            analysis,
            dependency_inputs.clone(),
            tool_paths,
            source_digest_cache,
            sandbox,
            resources,
            output_observer,
            event_bus,
            workers,
            &producers,
            None,
        )
        .await
    })
}

/// Materialise each declared action through the action cache, then
/// fold the analysis provider directly into the build outcome.
///
/// Returns a boxed future intentionally because the concrete future
/// captures declared action state and cache execution state. Boxing at
/// this boundary keeps parent graph futures small enough for
/// `clippy::large_futures` and centralizes the allocation.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(in crate::analysis) fn run_declared_actions_with<'a>(
    analyzer: Option<&'a struo_frontend::analysis::AnalysisEngine>,
    workspace: &'a Path,
    cache: &'a CacheProvider,
    module_source_digest: Digest,
    target: &'a GraphTarget,
    verb: &'a str,
    analysis: AnalysisResult,
    dependency_inputs: BTreeMap<String, AvailableInput>,
    tool_paths: &'a BTreeMap<String, String>,
    source_digest_cache: Option<&'a SourceDigestCache>,
    sandbox: SandboxMode,
    resources: &'a Arc<ResourcePool>,
    output_observer: Option<&'a dyn ActionOutputObserver>,
    event_bus: Option<&'a struo_core::RunEventBus>,
    workers: &'a struo_session::bus_events::WorkerSlots,
    producers: &'a Producers,
    pipeline: Option<&'a super::super::pipeline::Pipeline>,
) -> Pin<Box<dyn Future<Output = Result<BuildOutcome>> + Send + 'a>> {
    Box::pin(async move {
        // The caller's observer names the requested target, not the dependency
        // whose actions run here.
        let target_observer =
            output_observer.and_then(|observer| observer.for_target(&target.label.id));
        let output_observer = target_observer.as_deref().or(output_observer);
        producers.report_to(event_bus, workers);
        producers.place(target)?;
        // Decides only when outputs are released to dependents. Each step decides
        // on its own whether its result is private.
        let workspace_local = analysis.actions.iter().any(|action| {
            action.local_state.is_some()
                || (producers.local_state().is_some()
                    && matches!(
                        action.operation,
                        Some(DeclaredActionOperation::ExpandActions { .. })
                    ))
        }) || target
            .dependency_ids()
            .any(|id| producers.workspace_target(id));
        if workspace_local {
            producers.mark_workspace_target(&target.label.id);
        }
        let repair = Repair {
            workspace,
            cache,
            source_digest_cache,
            resources,
            producers,
        };
        let AnalysisResult {
            mut actions,
            provider,
            observations,
            ..
        } = analysis;
        let observations = &observations;
        let local_tools = producers
            .execution()
            .map(struo_core::Executor::from_binding)
            .transpose()?
            .is_none_or(|executor| executor == struo_core::Executor::Local);
        let mut artifact_limits = artifact_limits(&actions, sandbox, local_tools)?;
        for action in &actions {
            if let Some(DeclaredActionOperation::ExpandActions { read_artifacts, .. }) =
                &action.operation
            {
                if !read_artifacts.is_empty() {
                    let request = planner_artifact_request(read_artifacts);
                    let budget = resources.limits().memory_bytes;
                    if budget != 0 && request.memory_bytes > budget {
                        return Err(struo_core::Error::PrivateArtifactMemory {
                            required: request.memory_bytes,
                        }
                        .into());
                    }
                    producers.ensure_memory_admission(resources, &request)?;
                }
            }
        }
        let lint_report = provider
            .pointer("/lint_info/outputs/sarif")
            .and_then(serde_json::Value::as_str)
            .filter(|_| verb == "lint")
            .map(str::to_owned);
        let lint_report = lint_report.as_deref();
        let user_command = provider.get("user_command") == Some(&serde_json::Value::Bool(true));
        producers.follow_restored(target, user_command);
        let provider = SharedProvider::from(provider);
        if let Some(pipeline) = pipeline {
            pipeline.register(
                &target.label.id,
                provider.clone(),
                &actions,
                workspace_local,
            )?;
        }
        if local_tools {
            expose_target_tools(workspace, target, &mut actions, Some(tool_paths)).await?;
        }
        tracing::trace!(
            target = %target.label.id,
            declared_actions = actions.len(),
            "running declared graph actions"
        );
        let mut state = DeclaredActionsState::new(dependency_inputs);
        // A single-action target is fully represented by the caller's
        // verb-level record. Multi-action targets need per-action
        // success evidence so individual streams and outputs stay visible.
        let record_success_evidence = actions.len() > 1
            || actions.iter().any(|action| {
                matches!(
                    action.operation,
                    Some(DeclaredActionOperation::ExpandActions { .. })
                )
            });

        let mut pending = VecDeque::from(actions);
        let mut producer_artifacts = BTreeMap::<String, Digest>::new();
        let mut planner = analyzer.cloned();
        let mut index = 0;
        let mut ahead = ahead::Ahead::default();
        while let Some(declared) = pending.pop_front() {
            if let Some(DeclaredActionOperation::ExpandActions { read_artifacts, .. }) =
                &declared.operation
            {
                artifact_limits.pop_front();
                for path in read_artifacts.keys() {
                    anyhow::ensure!(
                        producer_artifacts.contains_key(path),
                        "planner input `{path}` has no successful local regular file capture"
                    );
                }
                let workspace_inputs = || {
                    declared
                        .inputs
                        .iter()
                        .filter(|path| !read_artifacts.contains_key(*path))
                };
                if let Some(pipeline) = pipeline {
                    state.available_inputs.extend(
                        pipeline
                            .inputs(&target.label.id, workspace_inputs().map(String::as_str))
                            .await?,
                    );
                }
                if let Some(inputs) =
                    super::unmaterialized_input_paths(workspace_inputs(), &state.available_inputs)
                {
                    repair.restore(&inputs).await?;
                }
                let permit = if read_artifacts.is_empty() {
                    resources.acquire(ResourceRequest::default()).await
                } else {
                    let request = planner_artifact_request(read_artifacts);
                    producers.ensure_memory_admission(resources, &request)?;
                    resources.acquire_required(request).await?
                };
                if planner.is_none() {
                    anyhow::bail!("deferred actions require the target's analysis engine");
                }
                let engine = planner.take().context("missing action planner")?;
                let expansion_target = target.clone();
                let expansion_workspace = workspace.to_path_buf();
                let mut artifacts = BTreeMap::new();
                let CacheProvider::Local(local) = cache.local_tier() else {
                    unreachable!()
                };
                for (path, limit) in read_artifacts {
                    let digest = producer_artifacts.get(path).with_context(|| {
                        format!(
                            "planner input `{path}` has no successful local regular file capture"
                        )
                    })?;
                    let bytes = local
                        .get_blob_bounded(digest, *limit as usize, permit.clone())
                        .await
                        .with_context(|| format!("verifying captured planner input `{path}`"))?
                        .with_context(|| {
                            format!(
                                "captured planner input `{path}` exceeds its {limit} byte limit"
                            )
                        })?;
                    let text = String::from_utf8(bytes)
                        .with_context(|| format!("captured planner input `{path}` is not UTF-8"))?;
                    artifacts.insert(path.clone(), (digest.to_string(), text));
                }
                let (engine, expansion) = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    let result = engine.expand_actions_with_artifacts(
                        &expansion_target,
                        &expansion_workspace,
                        &declared,
                        &artifacts,
                    );
                    (engine, result)
                })
                .await?;
                planner = Some(engine);
                let expansion = expansion?;
                let mut expanded = expansion.actions;
                anyhow::ensure!(
                    expanded.iter().all(|action| !action.is_workspace_capture()),
                    "cacheable read-only workspace captures must be declared during target analysis, not deferred expansion"
                );
                anyhow::ensure!(
                    expanded
                        .iter()
                        .all(|action| action.ready_outputs.is_empty()),
                    "ready_outputs must be declared during target analysis, not deferred expansion"
                );
                anyhow::ensure!(
                    expanded.iter().all(|action| !action.private_artifact_outputs),
                    "private_artifact_outputs must be selected during target analysis, not deferred expansion"
                );
                if local_tools {
                    expose_target_tools(workspace, target, &mut expanded, Some(tool_paths)).await?;
                }
                for action in expanded.into_iter().rev() {
                    pending.push_front(action);
                    artifact_limits.push_front(BTreeMap::new());
                }
                continue;
            }
            let batch = scheduling::take_batch(
                declared,
                &mut pending,
                resources.limits().max_parallel_actions(),
            );
            let batch_limits = artifact_limits.drain(..batch.len()).collect::<Vec<_>>();
            if let Some(pipeline) = pipeline {
                let inputs = pipeline
                    .inputs(
                        &target.label.id,
                        batch
                            .iter()
                            .flat_map(|action| action.inputs.iter().map(String::as_str)),
                    )
                    .await?;
                state.available_inputs.extend(inputs);
            }
            let input_digests = batch
                .iter()
                .map(|action| state.input_action_digests(action))
                .collect::<Vec<_>>();
            let mut found = batch.iter().map(|_| None).collect::<Vec<_>>();
            let waits =
                batch.len() > 1 && pending_outputs::batch_needs_restore(workspace, &state, &batch);
            let looked_up =
                waits && !pending_outputs::batch_writes_into_waiting(workspace, &state, &batch);
            if looked_up {
                let available_inputs = &state.available_inputs;
                found = futures::future::join_all(batch.iter().enumerate().map(
                    |(offset, declared)| {
                        let input_action_digests = &input_digests[offset];
                        let artifact_paths = &batch_limits[offset];
                        async move {
                            // Discovered inputs are checked against the files
                            // on disk, so those have to be there first.
                            if declared.input_discovery.is_some() {
                                return None;
                            }
                            Box::pin(run_declared_action(DeclaredActionRun {
                                phase: ResolvePhase::Lookup,
                                observations,
                                workspace,
                                cache,
                                module_source_digest,
                                target_id: &target.label.id,
                                verb,
                                index: index + offset,
                                declared: declared.clone(),
                                input_action_digests,
                                available_inputs,
                                source_digest_cache,
                                prior_cached_results: super::PendingResults::default(),
                                record_success_evidence,
                                artifact_paths,
                                sandbox,
                                resources,
                                output_observer,
                                producers,
                                worker: None,
                                pipeline,
                                lint_report,
                            }))
                            .await
                            .transpose()
                        }
                    },
                ))
                .await;
            }
            if waits {
                // Restored without a permit: a lost input may need its
                // producer to run again, which needs capacity of its own.
                let missed = batch
                    .iter()
                    .zip(&found)
                    .filter(|(_, found)| found.is_none())
                    .map(|(action, _)| action)
                    .collect::<Vec<_>>();
                pending_outputs::restore_batch(&repair, &mut state, missed).await?;
            }
            for action in &batch {
                state.outputs.extend(action.outputs.iter().cloned());
            }
            let count = batch.len();
            let prior_cached_results = if count == 1 {
                state.pending()
            } else {
                super::PendingResults::default()
            };
            let (announce, announced) = tokio::sync::mpsc::unbounded_channel();
            ahead.follow(
                &ahead::Upcoming {
                    workspace,
                    cache,
                    producers,
                    sandbox,
                    target_id: &target.label.id,
                    verb,
                    available_inputs: &state.available_inputs,
                },
                &batch,
                &pending,
                announced,
            )?;
            let outcomes = struo_core::with_remote_outputs(
                announce,
                futures::future::join_all(batch.into_iter().zip(found).enumerate().map(
                    |(offset, (declared, found))| {
                        let input_action_digests = &input_digests[offset];
                        let available_inputs = &state.available_inputs;
                        let artifact_paths = &batch_limits[offset];
                        Box::pin(async move {
                            // A hit found before the batch ran took its time
                            // in the lookup.
                            let looked_up_ms = match &found {
                                Some(Ok(outcome)) => outcome.prepare_ms + outcome.execute_ms,
                                _ => 0,
                            };
                            let start_at = struo_session::bus_events::now_ms() - looked_up_ms;
                            let started = std::time::Instant::now();
                            // Struo's own file plumbing still runs, but isn't
                            // reported as an action or a cache hit unless it
                            // fails, so a failure still names what broke.
                            let reported = !declared
                                .operation
                                .as_ref()
                                .is_some_and(DeclaredActionOperation::is_bookkeeping);
                            let repeats = producers.already_reported(&target.label.id);
                            let policy = super::CachedResultPolicy::for_action(&declared, count);
                            let identifier = declared.identifier.clone();
                            let display_name = declared.display_name.clone();
                            let source_files = declared.source_files.clone();
                            let presentation = declared.presentation.clone();
                            let history = declared.history.clone();
                            let action_index = u32::try_from(index + offset).unwrap_or(u32::MAX);
                            let worker = WorkerLease::new(workers, |worker_id| {
                                if let Some(bus) = event_bus.filter(|_| reported && !repeats) {
                                    struo_session::bus_events::action_attempt_started(
                                        bus,
                                        &target.label.id,
                                        verb,
                                        action_index,
                                        worker_id,
                                    );
                                }
                            });
                            if let Some(observer) = output_observer {
                                let message = format!(
                                    "\n$ {} ({})\n",
                                    target.label.id,
                                    identifier.as_deref().unwrap_or("<anonymous>")
                                );
                                observer.observe(
                                    struo_core::ActionOutputStream::Stdout,
                                    message.as_bytes(),
                                );
                            }
                            let phase = if looked_up && declared.input_discovery.is_none() {
                                ResolvePhase::AfterMiss
                            } else {
                                ResolvePhase::Whole
                            };
                            let run: futures::future::BoxFuture<'_, _> =
                                Box::pin(run_declared_action(DeclaredActionRun {
                                    phase,
                                    observations,
                                    workspace,
                                    cache,
                                    module_source_digest,
                                    target_id: &target.label.id,
                                    verb,
                                    index: index + offset,
                                    declared,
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
                                    worker: Some(&worker),
                                    pipeline,
                                    lint_report,
                                }));
                            let outcome = match found {
                                Some(outcome) => outcome,
                                None => run.await.and_then(|outcome| {
                                    outcome.context("an executed action has no outcome")
                                }),
                            };
                            if let (Some(pipeline), Ok(outcome)) = (pipeline, &outcome) {
                                pipeline
                                    .action_complete(
                                        &target.label.id,
                                        &outcome.result.outputs,
                                        outcome.cache_state != struo_core::EvidenceCacheState::Hit,
                                    )
                                    .await?;
                            }
                            let worker_id = worker.claim().await.to_string();
                            let duration_ms = u64::try_from(started.elapsed().as_millis())
                                .unwrap_or(u64::MAX)
                                .saturating_add(looked_up_ms.unsigned_abs());
                            let (exit_code, was_cached, prepare_ms, execute_ms, cache_key) =
                                match &outcome {
                                    Ok(outcome) => (
                                        outcome.result.exit_code,
                                        outcome.cache_state == struo_core::EvidenceCacheState::Hit,
                                        outcome.prepare_ms,
                                        outcome.execute_ms,
                                        outcome.digest.to_string(),
                                    ),
                                    Err(error) => error
                                        .downcast_ref::<super::ActionExecutionFailure>()
                                        .map_or((1, false, 0, 0, String::new()), |failure| {
                                            (
                                                failure.exit_code,
                                                failure.was_cached,
                                                0,
                                                0,
                                                String::new(),
                                            )
                                        }),
                                };
                            let failed = outcome.is_err() || exit_code != 0;
                            let starts_over = producers.may_start_over()
                                && outcome.as_ref().is_err_and(super::lookup_may_recover);
                            let news = failed || (reported && !(repeats && was_cached));
                            if let Some(bus) = event_bus.filter(|_| news && !starts_over) {
                                // A reported action announced its start when
                                // it took its lane.
                                if !reported || repeats {
                                    struo_session::bus_events::action_attempt_started(
                                        bus,
                                        &target.label.id,
                                        verb,
                                        action_index,
                                        &worker_id,
                                    );
                                }
                                struo_session::bus_events::action_attempt_completed(
                                    bus,
                                    &target.label.id,
                                    verb,
                                    action_index,
                                    duration_ms,
                                    was_cached,
                                    exit_code,
                                );
                                struo_session::bus_events::action_completed(
                                    bus,
                                    &target.label.id,
                                    verb,
                                    action_index,
                                    identifier.as_deref(),
                                    display_name.as_deref(),
                                    &source_files,
                                    presentation.as_ref(),
                                    history.as_ref(),
                                    duration_ms,
                                    was_cached,
                                    exit_code,
                                    start_at,
                                    &worker_id,
                                    prepare_ms,
                                    execute_ms,
                                    &cache_key,
                                    1,
                                );
                            }
                            outcome.map(|outcome| {
                                let retained = reported.then(|| super::PerActionOutcome {
                                    action_digest: outcome.digest,
                                    identifier,
                                    display_name,
                                    source_files,
                                    presentation,
                                    history,
                                    index: action_index,
                                    cache_state: outcome.cache_state,
                                    duration_ms: i64::try_from(duration_ms).unwrap_or(i64::MAX),
                                    exit_code,
                                });
                                (outcome, retained, policy)
                            })
                        })
                    },
                )),
            )
            .await;
            let mut failure = None;
            for outcome in outcomes {
                match outcome {
                    Ok((outcome, retained, policy)) => {
                        producer_artifacts.retain(|path, _| {
                            !policy
                                .touched
                                .iter()
                                .any(|touched| touched.conflicts_with_artifact(path))
                        });
                        producer_artifacts.extend(
                            outcome
                                .artifacts
                                .iter()
                                .map(|(path, digest)| (path.clone(), *digest)),
                        );
                        state.record(outcome, !record_success_evidence, retained, &policy);
                    }
                    Err(error) if failure.is_none() => failure = Some(error),
                    Err(_) => {}
                }
            }
            if let Some(error) = failure {
                let records = state.take_evidence_records();
                struo_session::commands::evidence::append_records(workspace, &records).await;
                return Err(error);
            }
            index += count;
            if state.evidence_records.len() >= EVIDENCE_FLUSH_BATCH_SIZE {
                let records = state.take_evidence_records();
                struo_session::commands::evidence::append_records(workspace, &records).await;
            }
        }

        let records = state.take_evidence_records();
        struo_session::commands::evidence::append_records(workspace, &records).await;
        let mut outcome = state.finish(&target.label.id, provider);
        outcome.workspace_local = producers.private_target(&target.label.id);
        Ok(outcome)
    })
}
