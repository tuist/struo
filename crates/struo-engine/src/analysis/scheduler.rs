use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{Context, Result};
use struo_frontend::GraphTarget;
use tokio::task::JoinSet;

use super::{build_one, materialize_cached_outputs, BuildContext, BuildOutcome};
use state::BuildState;

mod deferred;
mod deferred_budget;
mod deferred_cache;
mod deferred_inputs;
pub(in crate::analysis) use deferred_inputs::MEMORY_BYTES as EXPANSION_MEMORY_BYTES;
mod ranking;
mod state;

pub(super) use deferred_budget::ExpansionBudget;
pub(super) use state::DependencyInputs;

pub(super) struct BuildScheduler<'a> {
    root_id: &'a str,
    context: BuildContext,
    targets: &'a HashMap<String, Arc<GraphTarget>>,
    reachable: &'a HashSet<String>,
    retained: &'a HashSet<String>,
    uncached_work: &'a AtomicBool,
    /// Ready targets beyond this window wait without allocating task state.
    /// Action admission separately bounds processes, memory, and named slots.
    max_in_flight: usize,
    window: Arc<super::window::Window>,
    /// The promises this run settles, instead of building every reachable
    /// target. It ends once none of them is deferred.
    resolving: Option<Vec<String>>,
    completed: HashMap<String, BuildOutcome>,
    graph_digest: Option<struo_cas::Digest>,
    /// Whether the caller goes on to read more than the retained outputs.
    read_later: bool,
}

impl<'a> BuildScheduler<'a> {
    pub(super) fn new(
        root_id: &'a str,
        context: BuildContext,
        targets: &'a HashMap<String, Arc<GraphTarget>>,
        reachable: &'a HashSet<String>,
        retained: &'a HashSet<String>,
        uncached_work: &'a AtomicBool,
    ) -> Self {
        let base = context.producers.max_parallel_work(&context.resources);
        let max_in_flight = if context.cache.has_remote() {
            base.saturating_mul(4).clamp(32, 128)
        } else {
            base
        };
        Self {
            root_id,
            context,
            targets,
            reachable,
            retained,
            uncached_work,
            max_in_flight,
            window: Arc::default(),
            resolving: None,
            completed: HashMap::new(),
            graph_digest: None,
            read_later: false,
        }
    }

    pub(super) fn with_graph_digest(mut self, digest: Option<struo_cas::Digest>) -> Self {
        self.graph_digest = digest;
        self
    }

    pub(super) fn read_later(mut self, read_later: bool) -> Self {
        self.read_later = read_later;
        self
    }

    pub(super) fn resolving(mut self, promises: Vec<String>) -> Self {
        self.resolving = Some(promises);
        self
    }

    pub(super) fn with_completed(mut self, outcomes: &HashMap<String, BuildOutcome>) -> Self {
        self.completed = outcomes
            .iter()
            .filter(|(id, _)| self.reachable.contains(*id))
            .map(|(id, outcome)| (id.clone(), outcome.clone()))
            .collect();
        self
    }

    pub(super) async fn run(mut self) -> Result<HashMap<String, BuildOutcome>> {
        if self.reachable.iter().any(|id| {
            self.targets
                .get(id)
                .is_some_and(|target| target.deferred.is_some())
        }) {
            return Box::pin(self.run_deferred()).await;
        }
        // Dependencies that a restore left in the cache are rarely read again,
        // and asking the cache about each one costs a request per edit. Only
        // reading one shows that it is gone, and then its producer is unknown,
        // so the build starts over and looks every dependency up.
        // Once it has ended, it can no longer do that for what is read later.
        self.context.producers = self
            .context
            .producers
            .for_build(self.completed.is_empty() && !self.read_later);
        if let Some(bus) = &self.context.event_bus {
            let suppressed = &self.context.suppressed_target_lifecycle;
            let count = self
                .reachable
                .iter()
                .filter(|id| !suppressed.contains(*id))
                .count();
            struo_session::bus_events::targets_planned(bus, count);
            super::graph_plan::publish(
                bus,
                self.targets,
                self.reachable,
                self.root_id,
                self.retained,
            );
        }
        let mut running = JoinSet::new();
        match self.run_settled(&mut running).await {
            Err(error)
                if self.context.producers.may_start_over()
                    && super::actions::lookup_may_recover(&error) =>
            {
                tracing::debug!(
                    error = %format!("{error:#}"),
                    "a dependency left in the cache could not be read; looking every one up"
                );
                running.shutdown().await;
                self.context.producers.start_over().await;
                self.context.analyzer.forget_disk();
                // The watcher spoke before the first run wrote anything.
                self.context.changes = Arc::default();
                self.context.unchanged = Arc::new(self.context.changes.unchanged_workspace());
                self.context
                    .source_digest_cache
                    .with_known_changes(Arc::clone(&self.context.changes));
                self.context.source_digest_cache.forget_source_stamps();
                self.graph_digest = None;
                self.window = Arc::default();
                self.context
                    .pending_outcomes
                    .lock()
                    .expect("pending outcomes lock")
                    .clear();
                self.run_settled(&mut running).await
            }
            result => result,
        }
    }

    async fn run_settled(
        &mut self,
        running: &mut JoinSet<Result<(String, BuildOutcome)>>,
    ) -> Result<HashMap<String, BuildOutcome>> {
        // Only graph expansion consumes replay observations. Other roots in
        // this session may still be deferred, so clear just this build's copy.
        self.context.replay = None;
        if let Some(outcome) = self.try_run_from_snapshot(running).await? {
            return Ok(outcome);
        }
        let mut state = Box::new(BuildState::new(
            self.targets,
            self.reachable,
            self.retained,
            std::mem::take(&mut self.completed),
            state::Waits::new(self.context.analyzer.roles_without_waiting()),
        )?);
        if let Some(changed) = self.context.changes.sources() {
            state.prioritize_changed_sources(self.targets, self.reachable, changed);
        }
        let eligible = self
            .targets
            .iter()
            .filter(|(_, target)| self.accepts_ready_dependencies(target))
            .map(|(id, _)| id.clone())
            .collect::<HashSet<_>>();
        let completed_producers = collect_completed_producers(
            self.targets,
            eligible.iter().filter(|id| self.reachable.contains(*id)),
        );
        let (pipeline, mut ready_outputs) =
            super::pipeline::Pipeline::new(self.reachable.len(), completed_producers);
        self.context.pipeline = Some(Arc::new(pipeline));

        self.spawn_ready(&mut state, running)?;
        while state.completed < self.reachable.len() {
            if running.is_empty() {
                anyhow::bail!(
                    "cycle detected while building graph target `{}`",
                    self.root_id
                );
            }

            let joined = tokio::select! {
                event = ready_outputs.recv() => {
                    let event = event.context("output readiness channel closed")?;
                    state.record_early(event, &eligible)?;
                    self.spawn_ready(&mut state, running)?;
                    continue;
                }
                () = self.window.yielded() => {
                    self.spawn_ready(&mut state, running)?;
                    continue;
                }
                joined = running.join_next() => joined.context("build task set ended unexpectedly")?,
            };
            let (target_id, outcome) = joined.context("joining graph build task")??;
            tracing::trace!(
                target = %target_id,
                cache = outcome.cache_tag,
                outputs = outcome.outputs.len(),
                completed = state.completed + 1,
                total = self.reachable.len(),
                "completed graph target build task"
            );
            if super::has_uncached_actions(outcome.cache_state, &outcome.per_action_outcomes) {
                self.uncached_work.store(true, Ordering::Relaxed);
            }
            state.record_settled(&target_id, outcome, self.retained.contains(&target_id))?;
            self.spawn_ready(&mut state, running)?;
        }

        state.flush_pending_outcomes(
            self.reachable,
            &self.context.pending_outcomes,
            &self.context.target_outcomes,
            &self.context.resources,
        );
        Ok(state.outcomes)
    }

    async fn try_run_from_snapshot(
        &mut self,
        running: &mut JoinSet<Result<(String, BuildOutcome)>>,
    ) -> Result<Option<HashMap<String, BuildOutcome>>> {
        if self.retained.len() != 1
            || !self.retained.contains(self.root_id)
            || !self.reachable.contains(self.root_id)
            || self.reachable.len() < 2
            || !self.completed.is_empty()
            || !self.context.reuse_target_outcomes
        {
            self.graph_digest = None;
            return Ok(None);
        }
        let Some(graph) = self.graph_digest else {
            return Ok(None);
        };
        let Some((inputs, unchecked)) = self.context.target_outcomes.restore_dependencies(
            &self.context,
            graph,
            self.root_id,
            self.targets,
            self.reachable,
        ) else {
            return Ok(None);
        };
        let root = Arc::clone(&self.targets[self.root_id]);
        let check = async {
            let Some(unchanged) = unchecked.check().await else {
                return false;
            };
            for id in self.reachable.iter().filter(|id| *id != self.root_id) {
                self.context.producers.note_reported(id);
            }
            self.context
                .target_outcomes
                .keep_dependencies(&self.context, unchanged)
                .await;
            true
        };
        let joined = if let Some(answer) = self.context.producers.start_unchecked() {
            // Checking thousands of dependencies takes a while, and they have
            // rarely changed, so the root starts at once. What it makes counts
            // only once the answer is in.
            self.spawn(running, root, inputs, 0);
            let mut check = std::pin::pin!(async {
                answer.send_replace(Some(check.await));
            });
            let early = tokio::select! {
                joined = running.join_next() => Some(joined),
                () = &mut check => None,
            };
            if early.is_some() {
                check.await;
            }
            // The caller stops a root that is still running.
            self.context.producers.dependencies_checked().await?;
            match early {
                Some(joined) => joined,
                None => running.join_next().await,
            }
        } else {
            if !check.await {
                return Ok(None);
            }
            self.spawn(running, root, inputs, 0);
            running.join_next().await
        };
        let joined = joined.context("missing root task")?;
        let (id, outcome) = joined.context("joining graph build task")??;
        if super::has_uncached_actions(outcome.cache_state, &outcome.per_action_outcomes) {
            self.uncached_work.store(true, Ordering::Relaxed);
        }
        Ok(Some(HashMap::from([(id, outcome)])))
    }

    fn accepts_ready_dependencies(&self, target: &GraphTarget) -> bool {
        target.deferred.is_none()
            && self
                .context
                .analyzer
                .target_kind_accepts_ready_dependencies(&target.kind)
    }

    fn spawn_ready(
        &self,
        state: &mut BuildState,
        running: &mut JoinSet<Result<(String, BuildOutcome)>>,
    ) -> Result<()> {
        while self.window.holding(running.len()) < self.max_in_flight {
            let Some((_, critical_depth, Reverse(target_id))) = state.ready.pop() else {
                break;
            };
            if state.outcomes.contains_key(&target_id) {
                continue;
            }
            let target = Arc::clone(
                self.targets
                    .get(&target_id)
                    .with_context(|| format!("target `{target_id}` vanished from graph"))?,
            );
            let inputs = state.dependency_inputs(&target, self.reachable)?;
            if target_id == self.root_id
                && !inputs.early_dependencies
                && state.completed + 1 == self.reachable.len()
            {
                if let Some(graph) = self.graph_digest {
                    self.context.target_outcomes.snapshot_dependencies(
                        &self.context,
                        graph,
                        &target,
                        self.reachable,
                        &inputs,
                    );
                }
            }
            if target_id != self.root_id
                && !self
                    .context
                    .suppressed_target_lifecycle
                    .contains(&target_id)
                && !self.context.producers.already_reported(&target_id)
                && !self.context.producers.already_started(&target_id)
            {
                if let Some(bus) = &self.context.event_bus {
                    struo_session::bus_events::target_queued(bus, &target_id);
                }
            }
            tracing::trace!(
                target = %target_id,
                deps = inputs.providers.len(),
                critical_depth,
                running_after_spawn = running.len() + 1,
                "spawning graph target build task"
            );

            self.spawn(running, target, inputs, critical_depth);
        }
        Ok(())
    }

    fn spawn(
        &self,
        running: &mut JoinSet<Result<(String, BuildOutcome)>>,
        target: Arc<GraphTarget>,
        inputs: DependencyInputs,
        critical_depth: usize,
    ) {
        let target_id = target.label.id.clone();
        let context = self.context.clone();
        let build = build_reporting_failure(self.context.clone(), target, inputs);
        let materialize = self.retained.contains(&target_id);
        // Restoration stays in the task so unrelated completions can be joined.
        running.spawn(self.window.hold(struo_core::with_scheduling_priority(
            critical_depth,
            async move {
                let bus = context.event_bus.clone();
                let finish = Box::pin(async {
                    let (target_id, outcome) = build.await?;
                    let materialize = materialize
                        || outcome.provider.materialize_before_dependent_analysis()
                        || replaces_local_outputs(&context, &outcome);
                    if materialize {
                        materialize_completed(&context, &target_id, &outcome).await?;
                    }
                    if let Some(pipeline) = &context.pipeline {
                        pipeline.complete(&target_id, &outcome, materialize)?;
                    }
                    Ok((target_id, outcome))
                });
                struo_session::bus_events::observe_target_transfers(
                    bus.as_ref(),
                    &target_id,
                    finish,
                )
                .await
            },
        )));
    }
}

/// `build_one` reports a target that finishes. This also reports the one that
/// stops the build, so subscribers can tell it from the targets it stopped.
pub(super) async fn build_reporting_failure(
    context: BuildContext,
    target: Arc<GraphTarget>,
    inputs: DependencyInputs,
) -> Result<(String, BuildOutcome)> {
    let id = &target.label.id;
    let run_reports_failure = context.failure_reported_by_run.as_deref() == Some(id);
    let suppressed = context.suppressed_target_lifecycle.contains(id);
    let bus = context.event_bus.clone().filter(|_| !suppressed);
    let producers = context.producers.clone();
    let started_at = std::time::Instant::now();
    let mut result = build_one(context, Arc::clone(&target), inputs).await;
    if result.is_err() {
        // A dependency that changed explains the failure better.
        if let Err(changed) = producers.dependencies_checked().await {
            result = Err(changed);
        }
    }
    if result.is_ok() {
        producers.note_reported(id);
    }
    if let (Err(error), Some(bus)) = (&result, bus) {
        if producers.may_start_over() && super::actions::lookup_may_recover(error) {
            return result;
        }
        if producers.already_reported(id) {
            struo_session::bus_events::target_executing(&bus, id);
        }
        if run_reports_failure {
            return result;
        }
        let duration_ms = u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        struo_session::bus_events::target_completed(&bus, id, duration_ms, false, 1);
    }
    result
}

fn collect_completed_producers<'a>(
    targets: &HashMap<String, Arc<GraphTarget>>,
    eligible_ids: impl IntoIterator<Item = &'a String>,
) -> HashSet<String> {
    let mut producers = HashSet::new();
    let mut seen_def_deps = rustc_hash::FxHashSet::default();
    for id in eligible_ids {
        let target = &targets[id];
        for dep in target
            .deps
            .iter()
            .chain(target.dependency_edges.values().flatten())
        {
            if !producers.contains(dep) {
                producers.insert(dep.clone());
            }
        }
        if !target.definition_deps.is_empty()
            && seen_def_deps.insert(Arc::as_ptr(&target.definition_deps) as usize)
        {
            for dep in target.definition_ids() {
                if !producers.contains(dep) {
                    producers.insert(dep.clone());
                }
            }
        }
    }
    producers
}

// A dependency can have multiple outputs but only one reader. Leaving the
// others from a previous build would invalidate its outcome on every edit.
fn replaces_local_outputs(context: &BuildContext, outcome: &BuildOutcome) -> bool {
    !context.cache.has_remote()
        && outcome.cached_results.iter().any(|result| {
            result.outputs.iter().any(|(path, digest)| {
                context
                    .source_digest_cache
                    .recorded_output_digest(path)
                    .is_some_and(|previous| previous != *digest)
                    && context.workspace.join(path).symlink_metadata().is_ok()
            })
        })
}

async fn materialize_completed(
    context: &BuildContext,
    target_id: &str,
    outcome: &BuildOutcome,
) -> Result<()> {
    let started_at_ms = struo_session::bus_events::now_ms();
    let started_at = std::time::Instant::now();
    materialize_cached_outputs(outcome, context.repair())
        .await
        .with_context(|| format!("materializing outputs for {target_id}"))?;
    if let Some(bus) = &context.event_bus {
        // Reporting acquires a lane only after restoration has finished.
        let worker = context.workers.acquire().await;
        struo_session::bus_events::target_phase_completed(
            bus,
            target_id,
            "materialize_outputs",
            worker.worker_id(),
            started_at_ms,
            u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX),
        );
    }
    Ok(())
}
