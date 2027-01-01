use std::collections::{BTreeMap, HashMap, HashSet};

use rustc_hash::{FxHashMap, FxHashSet};
use std::io::{self, BufWriter, Write};

use serde::Serialize;
use struo_cas::Digest;
use struo_core::ResourcePermit;
use struo_frontend::analysis::ExpandedGraph;
use struo_frontend::deferred_graph::DeferredExpansion;

use super::super::graph_plan;
use super::state::Waits;
use super::{
    build_reporting_failure, materialize_completed, replaces_local_outputs, Arc, BuildOutcome,
    BuildScheduler, BuildState, Context, GraphTarget, JoinSet, Ordering, Result, Reverse,
};

mod partial_readiness;
mod reverse_deps;

#[cfg(test)]
mod publication_tests;

#[cfg(test)]
mod readiness_tests;

use partial_readiness::PartialReadiness;
use reverse_deps::ReverseDepIndex;

const DEFERRED_PRIORITY_BIAS: usize = 1 << 20;

struct ExpandedCompletion {
    target: Arc<GraphTarget>,
    result: ExpandedGraph,
    fingerprint: Digest,
    permit: ResourcePermit,
    producers: Vec<String>,
    remember: Option<Box<super::deferred_cache::Remember>>,
    remote: Option<(Digest, Vec<u8>)>,
}

enum Completion {
    Built(String, Box<BuildOutcome>),
    Failed(String, anyhow::Error),
    Expanded(Box<ExpandedCompletion>),
}

struct RunningTasks {
    builds: JoinSet<Result<Completion>>,
    expansions: JoinSet<Result<ExpandedCompletion>>,
}

impl RunningTasks {
    fn new() -> Self {
        Self {
            builds: JoinSet::new(),
            expansions: JoinSet::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.builds.is_empty() && self.expansions.is_empty()
    }

    fn holding(&self, window: &super::super::window::Window) -> usize {
        window.holding(self.builds.len()) + self.expansions.len()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.builds.len() + self.expansions.len()
    }

    #[cfg(test)]
    async fn join_next(&mut self) -> Option<Result<Result<Completion>, tokio::task::JoinError>> {
        if self.is_empty() {
            return None;
        }
        tokio::select! {
            biased;
            joined = self.builds.join_next(), if !self.builds.is_empty() => {
                joined
            }
            joined = self.expansions.join_next(), if !self.expansions.is_empty() => {
                joined.map(|item| item.map(|result| result.map(|expanded| Completion::Expanded(Box::new(expanded)))))
            }
        }
    }

    #[cfg(test)]
    fn try_join_next(&mut self) -> Option<Result<Result<Completion>, tokio::task::JoinError>> {
        if let Some(joined) = self.builds.try_join_next() {
            return Some(joined);
        }
        self.expansions.try_join_next().map(|joined| {
            joined.map(|result| result.map(|expanded| Completion::Expanded(Box::new(expanded))))
        })
    }

    #[cfg(test)]
    async fn shutdown(&mut self) {
        self.builds.shutdown().await;
        self.expansions.shutdown().await;
    }
}

/// Bound concurrent Starlark deferred-graph evaluations so many large
/// continuation heaps do not peak simultaneously while keeping compiler workers
/// fed in parallel.
const MAX_CONCURRENT_EXPANSIONS: usize = 4;

fn optional_producer(target: &GraphTarget, id: &str) -> bool {
    target.deferred.as_ref().is_some_and(|dep| {
        dep.request.fallback.is_some()
            && dep.request.after.iter().any(|producer| producer == id)
            && !target.definition_ids().any(|definition| definition == id)
    })
}

struct DeferredState {
    targets: HashMap<String, Arc<GraphTarget>>,
    reachable: HashSet<String>,
    partial_requests: PartialReadiness,
    builds: BuildState,
    active: HashSet<String>,
    expanded: HashMap<String, Digest>,
    expanding: HashSet<String>,
    /// Ready full-expansion targets waiting for one of the concurrent
    /// expansion slots, kept separate from `builds.ready` so queued expansions
    /// never block regular build actions.
    pending_expansions: std::collections::BinaryHeap<(usize, Reverse<String>)>,
    /// Deferred targets skipped while another promise of the same expansion was
    /// already running, re-checked once an expansion settles.
    waiting_on_expansion: Vec<String>,
    /// In a run that only settles promises, what the unsettled ones still
    /// depend on. Other targets wait, so discovery never builds a target just
    /// because its definition settled. `None` admits every reachable target.
    demanded: Option<HashSet<String>>,
    /// Targets that may start once their dependencies' ready outputs exist.
    /// Deferred promises never qualify: their expansions read completed
    /// producer outcomes.
    eligible: HashSet<String>,
    /// Whether every reachable target has passed validation against `targets`.
    validated: bool,
    /// Compact bipartite reverse dependency index (`dep_id -> dependent_ids`),
    /// built lazily after the first expansion succeeds so builds that settle in
    /// zero or one expansion never allocate it.
    reverse_deps: Option<ReverseDepIndex>,
    /// Completed targets whose transitive dependency closure is already
    /// completed and immutable, so cycle validation stops at them.
    completed_acyclic: FxHashSet<String>,
    /// Shared `definition_deps` lists already proven acyclic (every member in
    /// `completed_acyclic`), keeping their `Arc`s alive so addresses stay unique.
    acyclic_def_deps: FxHashSet<usize>,
    acyclic_def_keep_alive: Vec<Arc<Vec<Arc<String>>>>,
    scan_cache: Arc<super::deferred_inputs::RootScanCache>,
    /// Producers an expansion has asked to have on disk, so expansions that
    /// share one restore it once and all wait for it.
    restored_producers: HashMap<String, Arc<tokio::sync::OnceCell<()>>>,
}

impl BuildScheduler<'_> {
    fn init_deferred_state(
        &mut self,
    ) -> Result<(
        DeferredState,
        tokio::sync::mpsc::Receiver<super::super::pipeline::EarlyTarget>,
    )> {
        let targets = self.targets.clone();
        let mut reachable = self.reachable.clone();
        extend_reachable(
            &targets,
            &HashSet::new(),
            &mut reachable,
            self.reachable.iter().cloned().collect(),
            &self.context.analyzer,
            self.resolving.is_none(),
        )?;
        let builds = BuildState::new(
            &targets,
            &reachable,
            &reachable,
            std::mem::take(&mut self.completed),
            Waits::new(self.context.analyzer.roles_without_waiting()),
        )?;
        let eligible = targets
            .iter()
            .filter(|(_, target)| self.accepts_ready_dependencies(target))
            .map(|(id, _)| id.clone())
            .collect::<HashSet<_>>();
        let completed_producers = super::collect_completed_producers(
            &targets,
            eligible.iter().filter(|id| reachable.contains(*id)),
        );
        let (pipeline, ready_outputs) =
            super::super::pipeline::Pipeline::new(targets.len(), completed_producers);
        self.context.pipeline = Some(Arc::new(pipeline));
        let state = DeferredState {
            partial_requests: PartialReadiness::new(&targets, &reachable, &builds.outcomes),
            targets,
            reachable,
            builds,
            active: HashSet::new(),
            expanded: self
                .context
                .completed_expansions
                .lock()
                .expect("completed expansions lock")
                .clone(),
            expanding: HashSet::new(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            demanded: None,
            eligible,
            validated: false,
            reverse_deps: None,
            completed_acyclic: FxHashSet::default(),
            acyclic_def_deps: FxHashSet::default(),
            acyclic_def_keep_alive: Vec::new(),
            scan_cache: Arc::default(),
            restored_producers: HashMap::new(),
        };
        validate_keys(&state.targets)?;
        Ok((state, ready_outputs))
    }

    pub(super) async fn run_deferred(mut self) -> Result<HashMap<String, BuildOutcome>> {
        let (mut state, mut ready_outputs) = self.init_deferred_state()?;
        if let Some(bus) = &self.context.event_bus {
            graph_plan::publish(
                bus,
                &state.targets,
                &state.reachable,
                self.root_id,
                self.retained,
            );
        }
        let mut running = RunningTasks::new();
        let mut remembering = JoinSet::<()>::new();
        let remember_slots = Arc::new(tokio::sync::Semaphore::new(2));
        let mut publishing = JoinSet::<()>::new();
        loop {
            while remembering.try_join_next().is_some() {}
            while publishing.try_join_next().is_some() {}
            if let Some(promises) = &mut self.resolving {
                while promises.last().is_some_and(|id| {
                    state
                        .targets
                        .get(id)
                        .is_some_and(|target| target.deferred.is_none())
                }) {
                    promises.pop();
                }
                if promises.is_empty() {
                    return Ok(self.finish(state, remembering, publishing).await);
                }
            }
            state.schedule_ready(&self, &mut running)?;
            if state.builds.completed == state.reachable.len() {
                return Ok(self.finish(state, remembering, publishing).await);
            }
            if running.is_empty() {
                anyhow::bail!("cyclic or unresolved deferred graph promises");
            }
            let joined = tokio::select! {
                biased;
                event = ready_outputs.recv() => {
                    let event = event.context("output readiness channel closed")?;
                    state.builds.record_early(event, &state.eligible)?;
                    continue;
                }
                joined = running.builds.join_next(), if !running.builds.is_empty() => {
                    joined
                        .expect("non-empty builds join set")
                }
                joined = running.expansions.join_next(), if !running.expansions.is_empty() => {
                    joined
                        .expect("non-empty expansions join set")
                        .map(|result| result.map(|expanded| Completion::Expanded(Box::new(expanded))))
                }
                () = self.window.yielded() => continue,
            };
            match joined.context("joining deferred graph task")?? {
                Completion::Failed(id, error) => {
                    let mut consumers = state
                        .reachable
                        .iter()
                        .filter(|name| state.targets[*name].dependency_ids().any(|dep| dep == &id))
                        .peekable();
                    let optional = consumers.peek().is_some()
                        && consumers.all(|name| optional_producer(&state.targets[name], &id));
                    if !optional
                        || id == self.root_id
                        || self.retained.contains(&id)
                        || error.is::<tokio::task::JoinError>()
                    {
                        return Err(error);
                    }
                    state.active.remove(&id);
                    state.builds.record_failed_probe(id, error)?;
                }
                Completion::Built(id, outcome) => {
                    state.active.remove(&id);
                    if super::super::has_uncached_actions(
                        outcome.cache_state,
                        &outcome.per_action_outcomes,
                    ) {
                        self.uncached_work.store(true, Ordering::Relaxed);
                    }
                    state.record_completion(&id, *outcome)?;
                }
                Completion::Expanded(expanded) => {
                    self.record_expanded(
                        &mut state,
                        *expanded,
                        &mut remembering,
                        &remember_slots,
                        &mut publishing,
                    )?;
                }
            }
        }
    }

    fn record_expanded(
        &self,
        state: &mut DeferredState,
        expanded: ExpandedCompletion,
        remembering: &mut JoinSet<()>,
        remember_slots: &Arc<tokio::sync::Semaphore>,
        publishing: &mut JoinSet<()>,
    ) -> Result<()> {
        let ExpandedCompletion {
            target,
            result,
            fingerprint,
            permit,
            producers,
            remember,
            remote,
        } = expanded;
        if producers.is_empty()
            && target
                .deferred
                .as_ref()
                .is_some_and(|dep| dep.request.fallback.is_some())
        {
            self.uncached_work.store(true, Ordering::Relaxed);
            if let Some(replay) = &self.context.replay {
                replay.invalidate();
            }
        }
        if let Some(remember) = remember {
            remember.write_on(remembering, Arc::clone(remember_slots));
        }
        if let Some((key, folded)) = remote {
            self.publish_remote(publishing, key, folded);
        }
        state.apply_expansion(self, &target, result, fingerprint, &producers)?;
        drop(permit);
        if let Some(replay) = &self.context.replay {
            if let Some((key, folded)) = replay.store(&self.context.workspace, &state.targets) {
                self.publish_remote(publishing, key, folded);
            }
        }
        Ok(())
    }

    fn publish_remote(&self, publishing: &mut JoinSet<()>, key: Digest, folded: Vec<u8>) {
        if !self.context.cache.has_remote() {
            return;
        }
        let cache = self.context.cache.clone();
        publishing.spawn(super::super::deferred_replay::publish_remote(
            cache, key, folded,
        ));
    }
}

impl BuildScheduler<'_> {
    async fn finish(
        &self,
        mut state: DeferredState,
        mut remembering: JoinSet<()>,
        mut publishing: JoinSet<()>,
    ) -> HashMap<String, BuildOutcome> {
        while remembering.join_next().await.is_some() {}
        state.builds.flush_pending_outcomes(
            &state.reachable,
            &self.context.pending_outcomes,
            &self.context.target_outcomes,
            &self.context.resources,
        );
        if let Some((key, folded)) = self.finish_replay(&state) {
            self.publish_remote(&mut publishing, key, folded);
        }
        while publishing.join_next().await.is_some() {}
        state.builds.outcomes
    }

    fn finish_replay(&self, state: &DeferredState) -> Option<(Digest, Vec<u8>)> {
        let replay = self.context.replay.as_ref()?;
        replay.finish(
            &self.context.analyzer,
            &self.context.workspace,
            &state.targets,
        )
    }
}

impl DeferredState {
    fn record_completion(&mut self, id: &str, outcome: BuildOutcome) -> Result<()> {
        self.builds.record_completion(id, outcome)?;
        self.partial_requests.complete(id);
        let acyclic = self.targets.get(id).is_some_and(|target| {
            let direct_acyclic = target
                .deps
                .iter()
                .chain(target.dependency_edges.values().flatten())
                .all(|dep| self.completed_acyclic.contains(dep));
            if !direct_acyclic {
                return false;
            }
            if target.definition_deps.is_empty() {
                return true;
            }
            let ptr = Arc::as_ptr(&target.definition_deps) as usize;
            if self.acyclic_def_deps.contains(&ptr) {
                return true;
            }
            let defs_acyclic = target
                .definition_ids()
                .all(|dep| self.completed_acyclic.contains(dep));
            if defs_acyclic {
                self.acyclic_def_deps.insert(ptr);
                self.acyclic_def_keep_alive
                    .push(Arc::clone(&target.definition_deps));
            }
            defs_acyclic
        });
        if acyclic {
            self.completed_acyclic.insert(id.to_owned());
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn schedule_ready(
        &mut self,
        scheduler: &BuildScheduler<'_>,
        running: &mut RunningTasks,
    ) -> Result<()> {
        while running.expansions.len() < MAX_CONCURRENT_EXPANSIONS
            && running.holding(&scheduler.window) < scheduler.max_in_flight
            && scheduler
                .context
                .expansion_budget
                .lock()
                .expect("expansion budget lock")
                .partial_available()
        {
            let Some((target, partial)) = self.partial_requests.pop() else {
                break;
            };
            let key = target.deferred.as_ref().expect("deferred request").id();
            if !self.expanding.contains(&key) && !self.expanded.contains_key(&key) {
                self.schedule_expansion(
                    scheduler,
                    target,
                    partial,
                    DEFERRED_PRIORITY_BIAS,
                    running,
                )?;
            }
        }
        while running.expansions.len() < MAX_CONCURRENT_EXPANSIONS
            && running.holding(&scheduler.window) < scheduler.max_in_flight
        {
            let Some((critical_depth, Reverse(target_id))) = self.pending_expansions.pop() else {
                break;
            };
            if self.active.contains(&target_id) || self.builds.outcomes.contains_key(&target_id) {
                continue;
            }
            let Some(target) = self.targets.get(&target_id).cloned() else {
                continue;
            };
            if let Some(expansion) = target.deferred.as_ref() {
                if self.expanding.contains(&expansion.id()) {
                    self.waiting_on_expansion.push(target_id);
                    continue;
                }
                self.schedule_expansion(
                    scheduler,
                    target,
                    false,
                    critical_depth.saturating_add(DEFERRED_PRIORITY_BIAS),
                    running,
                )?;
            }
        }
        while running.holding(&scheduler.window) < scheduler.max_in_flight {
            let Some((_, critical_depth, Reverse(target_id))) = self.builds.ready.pop() else {
                break;
            };
            if self.active.contains(&target_id) || self.builds.outcomes.contains_key(&target_id) {
                continue;
            }
            if self
                .demanded
                .as_ref()
                .is_some_and(|demanded| !demanded.contains(&target_id))
            {
                self.waiting_on_expansion.push(target_id);
                continue;
            }
            let target = Arc::clone(
                self.targets
                    .get(&target_id)
                    .context("missing deferred target")?,
            );
            if let Some(expansion) = target.deferred.as_ref() {
                if self.expanding.contains(&expansion.id()) {
                    self.waiting_on_expansion.push(target_id);
                    continue;
                }
                if running.expansions.len() >= MAX_CONCURRENT_EXPANSIONS {
                    self.pending_expansions
                        .push((critical_depth, Reverse(target_id)));
                    continue;
                }
                self.schedule_expansion(
                    scheduler,
                    target,
                    false,
                    critical_depth.saturating_add(DEFERRED_PRIORITY_BIAS),
                    running,
                )?;
                continue;
            }
            let inputs = self.builds.dependency_inputs(&target, &self.reachable)?;
            self.active.insert(target_id.clone());
            let context = scheduler.context.clone();
            let retained = scheduler.retained.contains(&target_id);
            running
                .builds
                .spawn(scheduler.window.hold(struo_core::with_scheduling_priority(
                    critical_depth,
                    async move {
                        let (id, outcome) =
                            match build_reporting_failure(context.clone(), target, inputs).await {
                                Ok(built) => built,
                                Err(error) => return Ok(Completion::Failed(target_id, error)),
                            };
                        let materialize = retained
                            || outcome.provider.materialize_before_dependent_analysis()
                            || replaces_local_outputs(&context, &outcome);
                        if materialize {
                            if let Err(error) = materialize_completed(&context, &id, &outcome).await
                            {
                                return Ok(Completion::Failed(id, error));
                            }
                        }
                        if let Some(pipeline) = &context.pipeline {
                            pipeline.complete(&id, &outcome, materialize)?;
                        }
                        Ok(Completion::Built(id, Box::new(outcome)))
                    },
                )));
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn schedule_expansion(
        &mut self,
        scheduler: &BuildScheduler<'_>,
        target: Arc<GraphTarget>,
        partial: bool,
        priority: usize,
        running: &mut RunningTasks,
    ) -> Result<()> {
        let expansion = target
            .deferred
            .as_ref()
            .context("missing deferred request")?;
        let key = expansion.id();
        if self.expanding.contains(&key) {
            return Ok(());
        }
        anyhow::ensure!(
            !self.expanded.contains_key(&key),
            "deferred expansion `{key}` repeated without fulfilling its promises; use a new key for a convergence round"
        );
        if !scheduler
            .context
            .expansion_budget
            .lock()
            .expect("expansion budget lock")
            .try_reserve(partial)?
        {
            return Ok(());
        }
        let failed = expansion
            .request
            .after
            .iter()
            .any(|id| self.builds.failed_probes.contains_key(id));
        let outputs = if failed {
            BTreeMap::new()
        } else {
            self.completed_producer_outputs(expansion)?
        };
        self.expanding.insert(key);
        if !partial {
            self.waiting_on_expansion.push(target.label.id.clone());
        }
        let digests = outputs
            .keys()
            .map(|id| {
                let outcome = &self.builds.outcomes[id];
                (id.clone(), outcome.result.outputs.clone())
            })
            .collect::<BTreeMap<_, _>>();
        let mut completed = outputs.keys().cloned().collect::<Vec<_>>();
        let restore = self.producers_to_restore(outputs.keys());
        let context = scheduler.context.clone();
        let engine = scheduler.context.analyzer.clone();
        let memo = scheduler.context.analysis_memo.clone();
        // A callback can copy private bytes into this and later requests.
        let cache = if scheduler.context.producers.has_private_targets() {
            scheduler.context.cache.local_tier()
        } else {
            scheduler.context.cache.clone()
        };
        let workspace = scheduler.context.workspace.clone();
        let deferred_target = target.clone();
        let resources = scheduler.context.resources.clone();
        let producers = scheduler.context.producers.clone();
        let scan_cache = Arc::clone(&self.scan_cache);
        running.expansions.spawn(async move {
            let restored = restore_producers(&context, restore).await;
            producers.ensure_memory_admission(
                &resources,
                &struo_core::ResourceRequest::new(1, super::deferred_inputs::MEMORY_BYTES),
            )?;
            let permit = resources
                .acquire_required_with_priority(
                    struo_core::ResourceRequest::new(1, super::deferred_inputs::MEMORY_BYTES),
                    priority,
                )
                .await?;
            let attempt = async {
                anyhow::ensure!(!failed, "optional producer failed");
                restored?;
                let (inputs, fingerprint) = gather_expansion_inputs(
                    workspace.clone(), Arc::clone(&deferred_target), outputs, digests, scan_cache,
                ).await?;
                let step = super::deferred_cache::evaluate_with_cache(
                    engine.clone(), memo, cache, workspace.clone(), Arc::clone(&deferred_target), inputs,
                ).await?;
                Ok::<_, anyhow::Error>((step, fingerprint))
            }.await;
            let (step, fingerprint) = match attempt {
                Ok(result) => result,
                Err(error) if error.is::<tokio::task::JoinError>() => return Err(error),
                Err(error) => {
                    let expansion = deferred_target.deferred.as_ref().expect("deferred request");
                    let Some(callback) = expansion.request.fallback.clone() else { return Err(error) };
                    tracing::debug!(target = %target.label.id, "falling back from speculative expansion");
                    completed.clear();
                    let fingerprint = expansion_fingerprint(expansion)?;
                    let mut fallback = (*deferred_target).clone();
                    let request = &mut Arc::make_mut(fallback.deferred.as_mut().unwrap()).request;
                    request.implementation = callback;
                    request.after.clear();
                    request.read.clear();
                    request.fallback = None;
                    let expanded = tokio::task::spawn_blocking(move || {
                        engine.expand_graph_owned(&workspace, &fallback, serde_json::json!({"inputs": {}, "outputs": {}, "digests": {}}))
                    }).await??;
                    (super::deferred_cache::EvaluatedStep { expanded, remember: None, remote: None }, fingerprint)
                }
            };
            permit.release_cpu_slots();
            Ok(ExpandedCompletion {
                target,
                result: step.expanded,
                fingerprint,
                permit,
                producers: completed,
                remember: step.remember,
                remote: step.remote,
            })
        });
        Ok(())
    }

    fn producers_to_restore<'a>(
        &mut self,
        producers: impl Iterator<Item = &'a String>,
    ) -> Vec<ProducerToRestore> {
        producers
            .filter_map(|id| {
                let restored = self.restored_producers.entry(id.clone()).or_default();
                (!restored.initialized()).then(|| ProducerToRestore {
                    id: id.clone(),
                    outcome: self.builds.outcomes[id].clone(),
                    restored: Arc::clone(restored),
                })
            })
            .collect()
    }

    fn completed_producer_outputs(
        &self,
        expansion: &struo_frontend::deferred_graph::DeferredExpansion,
    ) -> Result<BTreeMap<String, Vec<String>>> {
        expansion
            .request
            .after
            .iter()
            .filter(|id| !expansion.request.after_any || self.builds.outcomes.contains_key(*id))
            .map(|id| {
                let outcome = self
                    .builds
                    .outcomes
                    .get(id)
                    .with_context(|| format!("missing completed producer `{id}`"))?;
                Ok((id.clone(), outcome.outputs.clone()))
            })
            .collect()
    }

    #[allow(clippy::too_many_lines)]
    fn apply_expansion(
        &mut self,
        scheduler: &BuildScheduler<'_>,
        target: &GraphTarget,
        result: ExpandedGraph,
        fingerprint: Digest,
        producers: &[String],
    ) -> Result<()> {
        let expansion = target
            .deferred
            .as_ref()
            .context("missing deferred request")?;
        let key = expansion.id();
        self.expanding.remove(&key);
        if let Some(replay) = &scheduler.context.replay {
            replay.expanded(
                producers,
                &result.observations,
                &self.targets,
                &self.builds.outcomes,
            );
        }
        let additions = self.expansion_additions(target, result.targets, producers)?;
        // Apply the additions in place and put back what they replaced if the
        // expanded graph does not hold, instead of copying the whole graph for
        // every expansion.
        let previous_targets = additions
            .iter()
            .filter_map(|(id, added)| {
                self.targets
                    .insert(id.clone(), Arc::clone(added))
                    .map(|previous| (id.as_str(), previous))
            })
            .collect::<FxHashMap<_, _>>();
        // A target becomes reachable only through a target this expansion
        // added or replaced: every other reachable target already had each of
        // its dependencies resolved, and a replaced target was a reachable
        // deferred promise.
        let mut newly_reachable = FxHashSet::default();
        let checked = extend_reachable(
            &self.targets,
            &self.reachable,
            &mut newly_reachable,
            additions
                .keys()
                .filter(|id| self.reachable.contains(*id))
                .cloned()
                .collect(),
            &scheduler.context.analyzer,
            scheduler.resolving.is_none(),
        )
        .and_then(|()| self.validate_expansion(scheduler, &additions, &newly_reachable))
        .and_then(|()| {
            anyhow::ensure!(
                self.targets.len() <= 100_000,
                "deferred graph exceeds 100000 targets"
            );
            validate_keys(&self.targets)
        });
        if let Err(error) = checked {
            restore_targets(&mut self.targets, &additions, &previous_targets);
            return Err(error);
        }
        self.validated = true;
        self.expanded.insert(key.clone(), fingerprint);
        let changed = additions
            .keys()
            .filter(|id| self.reachable.contains(*id) && !newly_reachable.contains(*id))
            .chain(&newly_reachable)
            .cloned()
            .collect::<Vec<_>>();
        let replaced = additions
            .keys()
            .filter(|id| self.reachable.contains(*id))
            .filter_map(|id| previous_targets.get(id.as_str()).cloned())
            .collect::<Vec<_>>();
        if !self.builds.failed_probes.is_empty() {
            for id in &changed {
                for dep in self.targets[id].dependency_ids() {
                    if optional_producer(&self.targets[id], dep) {
                        continue;
                    }
                    if let Some(error) = self.builds.failed_probes.remove(dep) {
                        return Err(error);
                    }
                }
            }
        }
        self.reachable.extend(newly_reachable.iter().cloned());
        self.demanded = scheduler
            .resolving
            .as_ref()
            .map(|promises| unsettled_dependencies(&self.targets, promises));
        for (_, Reverse(target_id)) in self.pending_expansions.drain() {
            self.builds.ready.push((true, 0, Reverse(target_id)));
        }
        for target_id in self.waiting_on_expansion.drain(..) {
            self.builds.ready.push((true, 0, Reverse(target_id)));
        }
        self.builds.apply_expansion(
            &self.targets,
            &self.reachable,
            &newly_reachable,
            &changed,
            &replaced,
        )?;
        let mut producers = Vec::new();
        let mut seen_producers = FxHashSet::default();
        let mut seen_def_deps = FxHashSet::default();
        for id in &changed {
            let target = &self.targets[id];
            if scheduler.accepts_ready_dependencies(target) {
                self.eligible.insert(id.clone());
                for dep in target
                    .deps
                    .iter()
                    .chain(target.dependency_edges.values().flatten())
                {
                    if seen_producers.insert(dep.as_str()) {
                        producers.push(dep.clone());
                    }
                }
                if !target.definition_deps.is_empty()
                    && seen_def_deps.insert(Arc::as_ptr(&target.definition_deps) as usize)
                {
                    for dep in target.definition_ids() {
                        if seen_producers.insert(dep.as_str()) {
                            producers.push(dep.clone());
                        }
                    }
                }
            } else {
                self.eligible.remove(id);
            }
        }
        if let Some(pipeline) = &scheduler.context.pipeline {
            pipeline.add_completed_producers(producers);
        }
        if let Some(bus) = &scheduler.context.event_bus {
            graph_plan::publish_changed(bus, &self.targets, &self.reachable, &changed);
        }
        let has_partial_changes = changed.iter().any(|id| {
            self.targets[id]
                .deferred
                .as_ref()
                .is_some_and(|deferred| deferred.request.after_any)
        });
        if !self.partial_requests.is_empty() || has_partial_changes {
            self.partial_requests = PartialReadiness::new(
                &self.targets,
                self.demanded.as_ref().unwrap_or(&self.reachable),
                &self.builds.outcomes,
            );
        }
        if let Some(reverse_deps) = &mut self.reverse_deps {
            let mut new_deps = Vec::new();
            let mut old_deps = Vec::new();
            for (id, added) in &additions {
                let previous = previous_targets.get(id.as_str()).map(Arc::as_ref);
                reverse_deps.record_target_with_scratch(
                    id,
                    added,
                    previous,
                    &mut new_deps,
                    &mut old_deps,
                );
            }
        } else if self
            .targets
            .values()
            .any(|target| target.deferred.is_some())
        {
            self.reverse_deps = Some(ReverseDepIndex::from_targets(&self.targets));
        }
        scheduler
            .context
            .resolved_targets
            .lock()
            .expect("resolved graph lock")
            .extend(additions);
        scheduler
            .context
            .completed_expansions
            .lock()
            .expect("completed expansions lock")
            .insert(key, fingerprint);
        Ok(())
    }

    fn validate_expansion(
        &self,
        scheduler: &BuildScheduler<'_>,
        additions: &FxHashMap<String, Arc<GraphTarget>>,
        newly_reachable: &FxHashSet<String>,
    ) -> Result<()> {
        // Once the reachable graph holds, an expansion can change the
        // diagnostics only of the targets it adds or replaces, of the targets
        // that depend on those, and of the targets it makes reachable; any
        // cycle it closes passes through one of the targets it adds. Already-
        // validated dependents only need cross-target checks (dependencies,
        // visibility, and target-typed attributes), not schema or source checks.
        let mut direct = Vec::new();
        let mut dependents = Vec::new();
        let full_validation = !self.validated || self.reverse_deps.is_none();
        if full_validation {
            direct.reserve(self.targets.len());
            for target in self.targets.values() {
                direct.push(target.as_ref());
            }
        } else {
            let reverse_deps = self
                .reverse_deps
                .as_ref()
                .expect("reverse_deps checked above");
            direct.reserve(additions.len() + newly_reachable.len());
            let mut direct_ids = FxHashSet::default();
            for id in additions.keys().chain(newly_reachable.iter()) {
                if direct_ids.insert(id.as_str()) {
                    if let Some(target) = self.targets.get(id) {
                        direct.push(target.as_ref());
                    }
                }
            }
            reverse_deps.visit_dependents_of(additions.keys().map(String::as_str), |owner_id| {
                if direct_ids.contains(owner_id) {
                    return;
                }
                if let Some(target) = self.targets.get(owner_id) {
                    dependents.push(target.as_ref());
                }
            });
        }
        direct.sort_unstable_by(|left, right| left.label.id.cmp(&right.label.id));
        let validated = self.validated;
        if let Some(diagnostic) = scheduler
            .context
            .analyzer
            .validate_expansion_targets(
                &scheduler.context.workspace,
                &self.targets,
                &direct,
                &dependents,
                &|id| validated && self.completed_acyclic.contains(id),
            )
            .into_iter()
            .find(|diagnostic| {
                diagnostic.target.as_ref().is_none_or(|id| {
                    if self.reachable.contains(id) || newly_reachable.contains(id) {
                        return true;
                    }
                    // A target's own diagnostics fail it when it is built, so
                    // an added target this build does not reach only fails
                    // the expansion through checks across targets.
                    additions
                        .get(id)
                        .is_some_and(|target| !target.diagnostics.contains(diagnostic))
                })
            })
        {
            return Err(struo_frontend::analysis::AnalysisFailure { diagnostic }.into());
        }
        Ok(())
    }

    fn expansion_additions(
        &self,
        target: &GraphTarget,
        emitted_targets: Vec<GraphTarget>,
        producers: &[String],
    ) -> Result<FxHashMap<String, Arc<GraphTarget>>> {
        let expansion = target
            .deferred
            .as_ref()
            .context("missing deferred request")?;
        let key = expansion.id();
        let mut additions = FxHashMap::default();
        let mut fingerprints = FxHashMap::default();
        let mut shared_definitions = FxHashSet::default();
        let producer_ids: Vec<_> = producers.iter().cloned().map(Arc::new).collect();
        for mut emitted in emitted_targets {
            let id = emitted.label.id.clone();
            if let Some(request) = emitted.deferred.as_deref() {
                if let Some(completed) = self.expanded.get(&request.id()) {
                    let fingerprint = match fingerprints.entry(std::ptr::from_ref(request)) {
                        std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            *entry.insert(expansion_fingerprint(request)?)
                        }
                    };
                    anyhow::ensure!(
                        fingerprint == *completed,
                        "conflicting expansion key `{}`; converge requests before publishing targets",
                        request.id()
                    );
                    anyhow::ensure!(
                        self.targets.contains_key(&id),
                        "completed expansion lost promised target `{id}`"
                    );
                    continue;
                }
            }
            if let Some(previous) = self.targets.get(&id) {
                if emitted.definition_deps.is_empty()
                    && previous.eq_ignoring_definition_deps(&emitted)
                {
                    continue;
                }
                anyhow::ensure!(
                    previous
                        .deferred
                        .as_deref()
                        .is_some_and(|previous| same_expansion(previous, expansion)),
                    "deferred expansion `{key}` conflicts with existing target `{id}`"
                );
                anyhow::ensure!(
                    !self.active.contains(&id) && !self.builds.outcomes.contains_key(&id),
                    "deferred expansion `{key}` cannot change started target `{id}`"
                );
            }
            let direct = emitted
                .deps
                .iter()
                .chain(emitted.dependency_edges.values().flatten())
                .map(String::as_str)
                .collect::<FxHashSet<_>>();
            let inherited = target
                .definition_deps
                .iter()
                .chain(&producer_ids)
                .filter(|dependency| !direct.contains(dependency.as_str()))
                .cloned();
            let mut definition_deps =
                Arc::unwrap_or_clone(std::mem::take(&mut emitted.definition_deps));
            definition_deps.extend(inherited);
            definition_deps.sort();
            definition_deps.dedup();
            emitted.definition_deps = if let Some(shared) = shared_definitions.get(&definition_deps)
            {
                Arc::clone(shared)
            } else {
                let shared = Arc::new(definition_deps);
                shared_definitions.insert(Arc::clone(&shared));
                shared
            };
            additions.insert(id, Arc::new(emitted));
        }
        Ok(additions)
    }
}

struct ProducerToRestore {
    id: String,
    outcome: BuildOutcome,
    restored: Arc<tokio::sync::OnceCell<()>>,
}

/// Put on disk what an expansion is about to read. An expansion reads its
/// producers' files directly, while an action restores its own inputs.
async fn restore_producers(
    context: &super::BuildContext,
    producers: Vec<ProducerToRestore>,
) -> Result<()> {
    futures::future::try_join_all(producers.iter().map(|producer| {
        producer
            .restored
            .get_or_try_init(|| materialize_completed(context, &producer.id, &producer.outcome))
    }))
    .await?;
    Ok(())
}

async fn gather_expansion_inputs(
    workspace: std::path::PathBuf,
    deferred_target: Arc<GraphTarget>,
    outputs: BTreeMap<String, Vec<String>>,
    digests: BTreeMap<String, BTreeMap<String, struo_cas::Digest>>,
    scan_cache: Arc<super::deferred_inputs::RootScanCache>,
) -> Result<(Arc<serde_json::Value>, Digest)> {
    tokio::task::spawn_blocking(move || -> Result<_> {
        let mut inputs = super::deferred_inputs::gather_with_cache(
            &workspace,
            &deferred_target,
            &outputs,
            &digests,
            Some(&scan_cache),
        )?;
        inputs["digests"] = serde_json::to_value(digests)?;
        let fingerprint = expansion_fingerprint(
            deferred_target
                .deferred
                .as_ref()
                .context("missing deferred request")?,
        )?;
        Ok((Arc::new(inputs), fingerprint))
    })
    .await?
}

fn expansion_fingerprint(expansion: &DeferredExpansion) -> Result<Digest> {
    struct EqualFloats;
    impl serde_json::ser::Formatter for EqualFloats {
        fn write_f64<W: Write + ?Sized>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
            serde_json::ser::CompactFormatter
                .write_f64(writer, if value == 0.0 { 0.0 } else { value })
        }
    }

    let request = &expansion.request;
    let struo_frontend::deferred_graph::DeferredGraph {
        key,
        after,
        after_any,
        fallback,
        implementation,
        promises,
        build_deps,
        selectors,
        args,
        read,
        read_if_contains,
        follow_directory_links,
    } = request;
    let mut hasher = blake3::Hasher::new();
    let mut writer = BufWriter::with_capacity(16 * 1024, &mut hasher);
    writer.write_all(b"[")?;
    {
        let mut ser = serde_json::Serializer::with_formatter(&mut writer, EqualFloats);
        expansion.owner.serialize(&mut ser)?;
    }
    writer.write_all(b",")?;
    {
        let mut ser = serde_json::Serializer::with_formatter(&mut writer, EqualFloats);
        key.serialize(&mut ser)?;
    }
    writer.write_all(b",")?;
    {
        let mut ser = serde_json::Serializer::with_formatter(&mut writer, EqualFloats);
        after.serialize(&mut ser)?;
    }
    writer.write_all(b",")?;
    {
        let mut ser = serde_json::Serializer::with_formatter(&mut writer, EqualFloats);
        after_any.serialize(&mut ser)?;
    }
    writer.write_all(b",")?;
    {
        let mut ser = serde_json::Serializer::with_formatter(&mut writer, EqualFloats);
        implementation.serialize(&mut ser)?;
    }
    writer.write_all(b",")?;
    {
        let mut ser = serde_json::Serializer::with_formatter(&mut writer, EqualFloats);
        promises.serialize(&mut ser)?;
    }
    writer.write_all(b",")?;
    {
        let mut ser = serde_json::Serializer::with_formatter(&mut writer, EqualFloats);
        build_deps.serialize(&mut ser)?;
    }
    writer.write_all(b",")?;
    {
        let mut ser = serde_json::Serializer::with_formatter(&mut writer, EqualFloats);
        selectors.serialize(&mut ser)?;
    }
    writer.write_all(b",")?;
    writer.write_all(&args.canonical_json())?;
    writer.write_all(b",")?;
    {
        let mut ser = serde_json::Serializer::with_formatter(&mut writer, EqualFloats);
        read.serialize(&mut ser)?;
    }
    if !read_if_contains.is_empty() {
        writer.write_all(b",")?;
        serde_json::to_writer(&mut writer, read_if_contains)?;
    }
    if *follow_directory_links {
        writer.write_all(b",true")?;
    }
    if let Some(callback) = fallback {
        writer.write_all(b",")?;
        serde_json::to_writer(&mut writer, callback)?;
    }
    writer.write_all(b"]")?;
    writer.flush()?;
    drop(writer);
    Ok(Digest::from_bytes(*hasher.finalize().as_bytes()))
}

fn same_expansion(left: &DeferredExpansion, right: &DeferredExpansion) -> bool {
    std::ptr::eq(left, right) || left == right
}

fn validate_keys(targets: &HashMap<String, Arc<GraphTarget>>) -> Result<()> {
    // Promises of one expansion share its request, so derive each distinct
    // request's key once instead of once per target.
    let mut seen = FxHashSet::default();
    let mut keys = FxHashMap::default();
    for target in targets.values() {
        let Some(expansion) = target.deferred.as_deref() else {
            continue;
        };
        if !seen.insert(std::ptr::from_ref(expansion)) {
            continue;
        }
        if let Some(previous) = keys.insert(expansion.id(), expansion) {
            anyhow::ensure!(
                same_expansion(previous, expansion),
                "conflicting expansion key `{}`; converge requests before publishing targets",
                expansion.id()
            );
        }
    }
    Ok(())
}

/// Undo inserting `additions` into `targets`.
fn restore_targets(
    targets: &mut HashMap<String, Arc<GraphTarget>>,
    additions: &FxHashMap<String, Arc<GraphTarget>>,
    previous: &FxHashMap<&str, Arc<GraphTarget>>,
) {
    for id in additions.keys() {
        match previous.get(id.as_str()) {
            Some(previous) => {
                targets.insert(id.clone(), Arc::clone(previous));
            }
            None => {
                targets.remove(id);
            }
        }
    }
}

/// The still deferred targets among `promises` and everything they depend on.
fn unsettled_dependencies(
    targets: &HashMap<String, Arc<GraphTarget>>,
    promises: &[String],
) -> HashSet<String> {
    let mut demanded = HashSet::new();
    let mut seen_def_deps = FxHashSet::default();
    let mut pending = promises
        .iter()
        .filter(|id| {
            targets
                .get(*id)
                .is_some_and(|target| target.deferred.is_some())
        })
        .collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        if !demanded.insert(id.clone()) {
            continue;
        }
        let Some(target) = targets.get(id) else {
            continue;
        };
        pending.extend(
            target
                .deps
                .iter()
                .chain(target.dependency_edges.values().flatten()),
        );
        if seen_def_deps.insert(Arc::as_ptr(&target.definition_deps) as usize) {
            pending.extend(target.definition_ids());
        }
    }
    demanded
}

/// Add to `reachable` every target reachable from `pending` that has work.
fn extend_reachable<S: std::hash::BuildHasher>(
    targets: &HashMap<String, Arc<GraphTarget>>,
    known: &HashSet<String>,
    reachable: &mut HashSet<String, S>,
    mut pending: Vec<String>,
    analyzer: &struo_frontend::analysis::AnalysisEngine,
    include_build_deps: bool,
) -> Result<()> {
    let mut seen_def_deps = FxHashSet::default();
    while let Some(id) = pending.pop() {
        let target = targets
            .get(&id)
            .with_context(|| format!("unresolved promised target `{id}`"))?;
        super::super::ensure_graph_target_valid(target)?;
        let build_deps = target
            .deferred
            .as_deref()
            .filter(|_| include_build_deps)
            .and_then(|expansion| expansion.request.build_deps.get(&target.label.name))
            .into_iter()
            .flatten();
        let def_deps = if !target.definition_deps.is_empty()
            && seen_def_deps.insert(Arc::as_ptr(&target.definition_deps) as usize)
        {
            Some(target.definition_ids())
        } else {
            None
        };
        for dependency in target
            .deps
            .iter()
            .chain(target.dependency_edges.values().flatten())
            .chain(def_deps.into_iter().flatten())
            .chain(build_deps)
        {
            let target = targets.get(dependency).with_context(|| {
                format!("unresolved promised target `{dependency}` required by `{id}`")
            })?;
            if (target.deferred.is_some() || analyzer.target_kind_has_impl(&target.kind))
                && !known.contains(dependency)
                && reachable.insert(dependency.clone())
            {
                pending.push(dependency.clone());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn failed_probe_is_optional_only_until_the_fallback_requires_it() {
        for required in [false, true] {
            let workspace = tempfile::tempdir().unwrap();
            let module = r#"
def _seed(ctx):
    return {"targets": [{"name": name, "kind": "record"} for name in ["good", "bad"]], "deferred": [
        defer_graph(key = "probe", after = ["./good", "./bad"], implementation = "accept", fallback = "recover", args = {"required": "REQUIRED"}, promises = {"chosen": "product"}),
    ]}
def _record(ctx):
    if ctx["label"]["name"] == "bad":
        fail("unavailable candidate")
    write_path(declare_output("metadata"), "done")
    return {}
def accept(ctx):
    fail("unexpected successful batch")
def recover(ctx):
    if ctx["inputs"] or ctx["after"] or ctx["outputs"]:
        fail("leaked partial batch")
    return {"deferred": [defer_graph(key = "later", after = ["./bad"], implementation = "accept", fallback = "again", args = ctx["args"], promises = {"chosen": "product"})]}
def again(ctx):
    return {"deferred": [defer_graph(key = "retry", after = ["./" + ctx["args"]["required"]], implementation = "finish", promises = {"chosen": "product"})]}
def finish(ctx):
    if sorted(ctx["inputs"]) != ["good"]:
        fail("missing required producer")
    return {"targets": [{"name": "chosen", "kind": "product"}]}
record = target_kind(verbs = [verb("build", [])], impl = _record)
product = target_kind()
project = target_kind(resolver = _seed)
"#;
            std::fs::write(
                workspace.path().join("module.star"),
                module.replace("REQUIRED", if required { "bad" } else { "good" }),
            )
            .unwrap();
            std::fs::write(workspace.path().join("struo.star"), "load(\"module.star\", \"project\")\nmodules(paths = [\"module.star\"])\nproject(name = \"root\")\n").unwrap();
            let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
            let cache = struo_cas::CacheProvider::open_local(workspace.path().join(".struo/cache"));
            let session = crate::analysis::BuildSession::new_with_options(
                workspace.path(),
                &cache,
                graph.clone(),
                struo_frontend::analysis::AnalysisOptions::default(),
                struo_core::SandboxMode::default(),
            )
            .await
            .unwrap();
            let target = graph
                .iter()
                .find(|target| target.label.id == "chosen")
                .unwrap();
            let result = session.resolve_definition(target).await;
            if required {
                let error = result.unwrap_err();
                assert!(
                    format!("{error:#}").contains("unavailable candidate"),
                    "{error:#}"
                );
            } else {
                assert!(result.unwrap().deferred.is_none());
                assert!(session.performed_uncached_work());
            }
        }
    }

    /// `evict` loses what the cache said it had for `probe`, which can't be
    /// made again either.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_expansion_falls_back_when_an_optional_producer_cannot_be_restored() {
        let workspace = tempfile::tempdir().unwrap();
        let module = r#"
def _seed(ctx):
    return {"targets": [{"name": "probe", "kind": "probe"}, {"name": "evict", "kind": "evict", "deps": ["./probe"]}], "deferred": [
        defer_graph(key = "choose", after = ["./probe", "./evict"], implementation = "accept", fallback = "recover", promises = {"chosen": "product"}),
    ]}
def _probe(ctx):
    out = declare_output("value")
    run_action(argv = ["/bin/sh", "-c", "[ ! -f lost ] && printf '%040000d' 0 > \"$1\"", "sh", out], outputs = [out])
    return {}
def _evict(ctx):
    out = declare_output("done")
    run_action(
        argv = ["/bin/sh", "-c", "if [ -f evict ]; then find .struo/cache/cas -type f -size +20k -delete; touch lost; fi; : > \"$1\"", "sh", out],
        outputs = [out],
        cacheable = False,
        sandbox = "off",
    )
    return {}
def accept(ctx):
    return {"targets": [{"name": "chosen", "kind": "product", "attrs": {"route": "accepted"}}]}
def recover(ctx):
    return {"targets": [{"name": "chosen", "kind": "product", "attrs": {"route": "recovered"}}]}
probe = target_kind(verbs = [verb("build", [])], providers = ["probe"], impl = _probe)
evict = target_kind(verbs = [verb("build", [])], deps = [dep("deps", ["probe"])], impl = _evict)
product = target_kind(attrs = [attr("route", "string")])
project = target_kind(resolver = _seed)
"#;
        std::fs::write(workspace.path().join("module.star"), module).unwrap();
        std::fs::write(workspace.path().join("struo.star"), "load(\"module.star\", \"project\")\nmodules(paths = [\"module.star\"])\nproject(name = \"root\")\n").unwrap();
        let output = workspace.path().join(".struo/out/probe/value");
        let store = workspace.path().join(".struo/cache");
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        for route in ["accepted", "recovered"] {
            let cache = struo_cas::CacheProvider::open_local(&store);
            let session = crate::analysis::BuildSession::new_with_options(
                workspace.path(),
                &cache,
                graph.clone(),
                struo_frontend::analysis::AnalysisOptions::default(),
                struo_core::SandboxMode::default(),
            )
            .await
            .unwrap();
            let target = graph.iter().find(|target| target.label.id == "chosen");
            let chosen = session.resolve_definition(target.unwrap()).await.unwrap();
            assert_eq!(
                chosen.attrs["route"],
                struo_frontend::AttrValue::String(route.into())
            );
            if route == "accepted" {
                std::fs::write(workspace.path().join("evict"), "").unwrap();
                // Reading this old copy would accept what the cache lost.
                std::fs::write(&output, "old").unwrap();
            } else {
                assert!(workspace.path().join("lost").exists());
            }
        }
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn scheduled_snapshots_keep_provenance_and_cancelled_admission_charges() {
        use crate::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::AnalysisOptions;

        let resources = Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, 2 << 30),
        ));
        Box::pin(struo_frontend::analysis::with_analysis_resources(resources, async {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("module.star"), r#"
def _seed(ctx):
    return {"targets": [{"name": "left", "kind": "record"}, {"name": "right", "kind": "record"}], "deferred": [defer_graph(key = "shared", after = ["./left", "./right"], after_any = True, implementation = "complete", promises = {"first": "product", "alias": "product"})]}
def _record(ctx):
    return {}
def complete(ctx):
    ready = ",".join(sorted(ctx["inputs"].keys()))
    return {"targets": [{"name": "first", "kind": "product", "attrs": {"ready": ready}}, {"name": "alias", "kind": "product", "attrs": {"ready": ready}}]}
record = target_kind(verbs = [verb("build", [])], impl = _record)
product = target_kind(attrs = [attr("ready", "string")])
project = target_kind(resolver = _seed)
"#).unwrap();
        std::fs::write(workspace.path().join("struo.star"), r#"load("module.star", "project")

modules(
    paths = ["module.star"],
)

project(
    name = "root",
)
"#).unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let session = BuildSession::new_with_options(
            workspace.path(),
            &cache,
            graph,
            AnalysisOptions::default(),
            struo_core::SandboxMode::default(),
        )
        .await
        .unwrap();
        let targets = session.graph_targets();
        let left = session
            .build_with_analysis(&targets["left"])
            .await
            .unwrap()
            .unwrap();
        let right = session
            .build_with_analysis(&targets["right"])
            .await
            .unwrap()
            .unwrap();
        assert!(left.outputs.is_empty());
        assert!(right.outputs.is_empty());
        let reachable: HashSet<String> = ["left", "right", "first", "alias"]
            .into_iter()
            .map(String::from)
            .collect();
        let mut builds = BuildState::new(
            &targets,
            &reachable,
            &reachable,
            HashMap::new(),
            Waits::default(),
        ).unwrap();
        builds.record_completion("left", left).unwrap();
        let mut state = DeferredState {
            partial_requests: PartialReadiness::new(&targets, &reachable, &builds.outcomes),
            targets: targets.clone(),
            reachable: reachable.clone(),
            builds,
            active: HashSet::from(["right".into()]),
            expanded: HashMap::new(),
            expanding: HashSet::new(),
            eligible: HashSet::new(),
            validated: false,
            reverse_deps: None,
            completed_acyclic: FxHashSet::default(),
            acyclic_def_deps: FxHashSet::default(),
            acyclic_def_keep_alive: Vec::new(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            demanded: None,
            scan_cache: Arc::default(),
            restored_producers: HashMap::new(),
        };
        let mut scheduler = BuildScheduler::new(
            "first",
            session.build_context(),
            &targets,
            &reachable,
            &reachable,
            &session.uncached_work,
        );
        scheduler.max_in_flight = 1;
        let mut running = RunningTasks::new();
        state.schedule_ready(&scheduler, &mut running).unwrap();
        assert_eq!(running.len(), 1);
        state.record_completion("right", right).unwrap();
        state.schedule_ready(&scheduler, &mut running).unwrap();
        let Completion::Expanded(expanded) =
            running.join_next().await.unwrap().unwrap().unwrap()
        else {
            panic!("expected the shared expansion");
        };
        let ExpandedCompletion {
            target,
            result,
            fingerprint,
            permit,
            producers,
            ..
        } = *expanded;
        assert_eq!(target.label.id, "alias");
        assert_eq!(producers, ["left"]);
        state
            .apply_expansion(&scheduler, &target, result, fingerprint, &producers)
            .unwrap();
        drop(permit);
        for name in ["first", "alias"] {
            assert!(state.targets[name].definition_ids().eq(["left"]));
            assert_eq!(
                state.targets[name].attrs["ready"],
                struo_frontend::AttrValue::String("left".into())
            );
        }
        state.targets = targets.clone();
        state.expanded.clear();
        {
            let mut budget = session.expansion_budget.lock().unwrap();
            for _ in 0..1024 {
                assert!(budget.try_reserve(false).unwrap());
            }
        }
        let error = state
            .schedule_expansion(&scheduler, targets["first"].clone(), false, 0, &mut running)
            .unwrap_err();
        assert!(error.to_string().contains("1024 full-snapshot"));
        {
            let mut budget = session.expansion_budget.lock().unwrap();
            for _ in 0..1022 {
                assert!(budget.try_reserve(true).unwrap());
            }
        }
        state.builds.outcomes.remove("right");
        let memory = super::super::deferred_inputs::MEMORY_BYTES;
        let resources = session.resources.clone();
        assert!(resources.limits().memory_bytes > 0);
        let mut held = Vec::new();
        while let Some(permit) = resources.try_reserve_memory(memory) {
            held.push(permit);
        }
        state
            .schedule_expansion(&scheduler, targets["first"].clone(), true, 0, &mut running)
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !resources.has_queued_memory_pressure() {
                if let Some(result) = running.try_join_next() {
                    match result {
                        Ok(Err(error)) => panic!("expansion failed before admission: {error:#}"),
                        Ok(Ok(_)) => panic!("expansion bypassed held memory"),
                        Err(error) => panic!("expansion task failed: {error}"),
                    }
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the expansion must wait on memory admission");
        let probe = workspace.path().to_owned();
        std::thread::spawn(move || struo_frontend::load_graph_workspace(&probe))
            .join()
            .unwrap()
            .unwrap();
        running.shutdown().await;
        drop(held);
        assert!(!resources.has_queued_memory_pressure());
        state.expanding.clear();
        drop(scheduler);
        let scheduler = BuildScheduler::new(
            "first",
            session.build_context(),
            &targets,
            &reachable,
            &reachable,
            &session.uncached_work,
        );
        state
            .schedule_expansion(&scheduler, targets["first"].clone(), true, 0, &mut running)
            .unwrap();
        assert!(
            running.is_empty(),
            "cancellation refunded a partial attempt"
        );
        assert!(!session
            .expansion_budget
            .lock()
            .unwrap()
            .try_reserve(true)
            .unwrap());
        drop(scheduler);
        drop(state);
        drop(session);
        assert!(resources
            .try_reserve_memory(resources.limits().memory_bytes - 1024)
            .is_some());
        }))
        .await;
    }

    #[test]
    fn matching_expansion_keys_allow_shared_or_equal_requests_but_reject_conflicts() {
        let request: DeferredExpansion = serde_json::from_value(serde_json::json!({
            "owner": {"package": "", "name": "owner", "id": "owner"},
            "request": {"key": "discover", "after": [], "implementation": "discover",
                "promises": {"a": "product", "b": "product"}, "args": {"source": "original"}}
        }))
        .unwrap();
        let target = |name: &str, request: Arc<DeferredExpansion>| {
            let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
                "label": {"package": "", "name": name, "id": name},
                "kind": "product", "verbs": []
            }))
            .unwrap();
            target.deferred = Some(request);
            Arc::new(target)
        };
        let shared = Arc::new(request.clone());
        let mut targets = HashMap::from([
            ("a".into(), target("a", shared.clone())),
            ("b".into(), target("b", shared)),
        ]);
        validate_keys(&targets).unwrap();
        targets.insert("b".into(), target("b", Arc::new(request.clone())));
        validate_keys(&targets).unwrap();
        let mut changed = request;
        let mut changed_args = changed.request.args.to_value();
        changed_args["source"] = "changed".into();
        changed.request.args =
            struo_frontend::deferred_graph::DeferredArgs::from_value(&changed_args);
        targets.insert("b".into(), target("b", Arc::new(changed)));
        assert!(validate_keys(&targets)
            .unwrap_err()
            .to_string()
            .contains("conflicting expansion key"));
    }

    #[test]
    fn completed_request_fingerprint_preserves_structural_equality() {
        let reference: DeferredExpansion = serde_json::from_value(serde_json::json!({
            "owner": {"package": "", "name": "owner", "id": "owner"},
            "request": {
                "key": "discover", "after": [], "implementation": "discover",
                "promises": {"result": "product"},
                "args": {"array": [{"left": 7, "right": 0.0}, 2]}
            }
        }))
        .unwrap();
        for args in [
            serde_json::json!({"array": [{"right": -0.0, "left": 7}, 2]}),
            serde_json::json!({"array": [2, {"right": 0.0, "left": 7}]}),
            serde_json::json!({"array": [{"right": 0, "left": 7}, 2]}),
        ] {
            let mut other = reference.clone();
            other.request.args = struo_frontend::deferred_graph::DeferredArgs::from_value(&args);
            assert_eq!(
                reference == other,
                expansion_fingerprint(&reference).unwrap()
                    == expansion_fingerprint(&other).unwrap()
            );
        }
        let mut other = reference.clone();
        other
            .request
            .read
            .insert("producer".into(), vec!["data".into()]);
        assert_ne!(
            expansion_fingerprint(&reference).unwrap(),
            expansion_fingerprint(&other).unwrap()
        );
        other = reference.clone();
        other
            .request
            .build_deps
            .insert("result".into(), vec!["dependency".into()]);
        assert_ne!(
            expansion_fingerprint(&reference).unwrap(),
            expansion_fingerprint(&other).unwrap()
        );
    }

    #[tokio::test]
    async fn the_window_admits_work_that_reserves_no_cpu_slot() {
        use crate::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::AnalysisOptions;

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.star"), "").unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let session = BuildSession::new_with_options(
            workspace.path(),
            &cache,
            graph,
            AnalysisOptions::default(),
            struo_core::SandboxMode::default(),
        )
        .await
        .unwrap()
        .with_resource_limits(
            struo_core::ResourceLimits::new(1, 4 << 30).with_default_action_memory_bytes(1 << 30),
        );
        let targets = HashMap::new();
        let reachable = HashSet::new();
        let scheduler = BuildScheduler::new(
            "root",
            session.build_context(),
            &targets,
            &reachable,
            &reachable,
            &session.uncached_work,
        );
        assert_eq!(scheduler.max_in_flight, 4);
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn apply_expansion_rolls_back_targets_on_cycle_error() {
        use crate::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::{AnalysisOptions, ExpandedGraph};
        use struo_frontend::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};
        use struo_frontend::GraphTarget;

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.star"), "").unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let session = BuildSession::new_with_options(
            workspace.path(),
            &cache,
            graph,
            AnalysisOptions::default(),
            struo_core::SandboxMode::default(),
        )
        .await
        .unwrap();

        let make_target = |id: &str, deps: &[&str]| {
            let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
                "label": {"id": id, "name": id, "package": "."},
                "kind": "custom",
                "verbs": [],
            }))
            .unwrap();
            target.deps = deps.iter().map(|dep| (*dep).to_string()).collect();
            target
        };

        let mut promise = make_target("promise", &[]);
        promise.deferred = Some(Arc::new(DeferredExpansion {
            owner: promise.label.clone(),
            request: DeferredGraph {
                key: "expand".into(),
                after: Vec::new(),
                after_any: false,
                fallback: None,
                implementation: "expand".into(),
                promises: BTreeMap::from([("promise".into(), "custom".into())]),
                build_deps: BTreeMap::new(),
                selectors: BTreeMap::new(),
                args: DeferredArgs::from(serde_json::json!({})),
                read: BTreeMap::new(),
                read_if_contains: BTreeMap::new(),
                follow_directory_links: false,
            },
        }));
        let root = make_target("root", &["promise"]);
        let targets = HashMap::from([
            ("root".to_string(), Arc::new(root)),
            ("promise".to_string(), Arc::new(promise.clone())),
        ]);
        let reachable = targets.keys().cloned().collect::<HashSet<_>>();
        let builds = BuildState::new(
            &targets,
            &reachable,
            &reachable,
            HashMap::new(),
            Waits::default(),
        )
        .unwrap();
        let mut state = DeferredState {
            partial_requests: PartialReadiness::new(&targets, &reachable, &builds.outcomes),
            targets: targets.clone(),
            reachable: reachable.clone(),
            builds,
            active: HashSet::new(),
            expanded: HashMap::new(),
            expanding: HashSet::new(),
            eligible: HashSet::new(),
            validated: false,
            reverse_deps: None,
            completed_acyclic: FxHashSet::default(),
            acyclic_def_deps: FxHashSet::default(),
            acyclic_def_keep_alive: Vec::new(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            demanded: None,
            scan_cache: Arc::default(),
            restored_producers: HashMap::new(),
        };
        let scheduler = BuildScheduler::new(
            "root",
            session.build_context(),
            &targets,
            &reachable,
            &reachable,
            &session.uncached_work,
        );

        // Expansion replaces `promise` and introduces a brand-new `cycle_a` that
        // cycles with `promise`.
        let bad_result = ExpandedGraph {
            targets: vec![
                make_target("promise", &["cycle_a"]),
                make_target("cycle_a", &["promise"]),
            ],
            observations: struo_frontend::analysis::AnalysisObservations::default(),
        };
        let err = state
            .apply_expansion(
                &scheduler,
                &promise,
                bad_result,
                Digest::of_bytes(b"fp"),
                &[],
            )
            .unwrap_err();
        assert!(
            format!("{err:#}").contains("cycle"),
            "expected cycle error, got: {err:#}"
        );
        // Rollback must remove newly inserted `cycle_a` and restore original `promise`.
        assert_eq!(state.targets.len(), 2);
        assert!(!state.targets.contains_key("cycle_a"));
        assert!(state.targets["promise"].deferred.is_some());
        assert!(state.targets["promise"].deps.is_empty());
    }

    #[test]
    fn reverse_dep_index_diffs_replacements_and_deduplicates_edges() {
        use struo_frontend::GraphTarget;

        let make = |id: &str, deps: &[&str], def_deps: &[&str]| {
            let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
                "label": {"id": id, "name": id, "package": "."},
                "kind": "custom",
                "verbs": [],
            }))
            .unwrap();
            target.deps = deps.iter().map(|d| (*d).to_string()).collect();
            target.definition_deps = Arc::new(
                def_deps
                    .iter()
                    .map(|d| Arc::new((*d).to_string()))
                    .collect(),
            );
            Arc::new(target)
        };

        let a = make("a", &["shared", "old_dep"], &["shared"]);
        let b = make("b", &["shared"], &[]);
        let targets = HashMap::from([("a".to_string(), Arc::clone(&a)), ("b".to_string(), b)]);
        let mut index = ReverseDepIndex::from_targets(&targets);

        let names_of = |index: &ReverseDepIndex, dep: &str| index.dependents_of_names(dep);
        // Duplicate `shared` across `deps` and `definition_deps` is recorded once.
        assert_eq!(names_of(&index, "shared"), vec!["a", "b"]);
        assert_eq!(names_of(&index, "old_dep"), vec!["a"]);

        // Replacing `a` drops `old_dep`, keeps `shared`, and adds `new_dep`.
        let a_next = make("a", &["shared", "new_dep"], &[]);
        let mut new_deps = Vec::new();
        let mut old_deps = Vec::new();
        index.record_target_with_scratch("a", &a_next, Some(&a), &mut new_deps, &mut old_deps);
        assert_eq!(names_of(&index, "shared"), vec!["a", "b"]);
        assert!(names_of(&index, "old_dep").is_empty());
        assert_eq!(names_of(&index, "new_dep"), vec!["a"]);
    }

    #[tokio::test]
    async fn validate_expansion_catches_dependent_visibility_error_after_initial_validation() {
        use crate::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::{AnalysisOptions, ExpandedGraph};
        use struo_frontend::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};
        use struo_frontend::GraphTarget;

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.star"), "").unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let session = BuildSession::new_with_options(
            workspace.path(),
            &cache,
            graph,
            AnalysisOptions::default(),
            struo_core::SandboxMode::default(),
        )
        .await
        .unwrap();

        let make = |id: &str, pkg: &str, deps: &[&str], visibility: &[&str]| {
            let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
                "label": {"id": id, "name": id, "package": pkg},
                "kind": "custom",
                "verbs": [],
                "visibility": visibility,
            }))
            .unwrap();
            target.deps = deps.iter().map(|d| (*d).to_string()).collect();
            target
        };

        let mut promise = make("pkg_b:lib", "pkg_b", &[], &["public"]);
        promise.deferred = Some(Arc::new(DeferredExpansion {
            owner: promise.label.clone(),
            request: DeferredGraph {
                key: "expand_b".into(),
                after: Vec::new(),
                after_any: false,
                fallback: None,
                implementation: "expand".into(),
                promises: BTreeMap::from([("pkg_b:lib".into(), "custom".into())]),
                build_deps: BTreeMap::new(),
                selectors: BTreeMap::new(),
                args: DeferredArgs::from(serde_json::json!({})),
                read: BTreeMap::new(),
                read_if_contains: BTreeMap::new(),
                follow_directory_links: false,
            },
        }));
        let consumer = make("pkg_a:app", "pkg_a", &["pkg_b:lib"], &["public"]);
        let targets = HashMap::from([
            ("pkg_a:app".to_string(), Arc::new(consumer)),
            ("pkg_b:lib".to_string(), Arc::new(promise.clone())),
        ]);
        let reachable = targets.keys().cloned().collect::<HashSet<_>>();
        let builds = BuildState::new(
            &targets,
            &reachable,
            &reachable,
            HashMap::new(),
            Waits::default(),
        )
        .unwrap();
        let mut state = DeferredState {
            partial_requests: PartialReadiness::new(&targets, &reachable, &builds.outcomes),
            targets: targets.clone(),
            reachable: reachable.clone(),
            builds,
            active: HashSet::new(),
            expanded: HashMap::new(),
            expanding: HashSet::new(),
            eligible: HashSet::new(),
            validated: true,
            reverse_deps: Some(ReverseDepIndex::from_targets(&targets)),
            completed_acyclic: FxHashSet::default(),
            acyclic_def_deps: FxHashSet::default(),
            acyclic_def_keep_alive: Vec::new(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            demanded: None,
            scan_cache: Arc::default(),
            restored_producers: HashMap::new(),
        };
        let scheduler = BuildScheduler::new(
            "pkg_a:app",
            session.build_context(),
            &targets,
            &reachable,
            &reachable,
            &session.uncached_work,
        );

        // Expansion narrows `pkg_b:lib` to private; already-validated `pkg_a:app`
        // must be re-checked via `reverse_deps` and fail visibility validation.
        let narrowed = ExpandedGraph {
            targets: vec![make("pkg_b:lib", "pkg_b", &[], &["private"])],
            observations: struo_frontend::analysis::AnalysisObservations::default(),
        };
        let err = state
            .apply_expansion(&scheduler, &promise, narrowed, Digest::of_bytes(b"fp"), &[])
            .unwrap_err();
        assert!(
            format!("{err:#}").contains("not visible"),
            "expected visibility error on dependent, got: {err:#}"
        );
    }

    fn test_deferred_state(
        targets: &HashMap<String, Arc<GraphTarget>>,
        reachable: &HashSet<String>,
    ) -> DeferredState {
        let builds = BuildState::new(
            targets,
            reachable,
            reachable,
            HashMap::new(),
            Waits::default(),
        )
        .unwrap();
        DeferredState {
            partial_requests: PartialReadiness::new(targets, reachable, &builds.outcomes),
            targets: targets.clone(),
            reachable: reachable.clone(),
            builds,
            active: HashSet::new(),
            expanded: HashMap::new(),
            expanding: HashSet::new(),
            eligible: HashSet::new(),
            validated: true,
            reverse_deps: Some(ReverseDepIndex::from_targets(targets)),
            completed_acyclic: FxHashSet::default(),
            acyclic_def_deps: FxHashSet::default(),
            acyclic_def_keep_alive: Vec::new(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            demanded: None,
            scan_cache: Arc::default(),
            restored_producers: HashMap::new(),
        }
    }

    #[tokio::test]
    async fn newly_reachable_after_any_promise_rebuilds_partial_readiness() {
        use crate::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::{AnalysisOptions, ExpandedGraph};
        use struo_frontend::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(
            workspace.path().join("module.star"),
            "custom = target_kind(deps = [dep(\"deps\", [])])\n",
        )
        .unwrap();
        std::fs::write(
            workspace.path().join("struo.star"),
            r#"modules(
    paths = ["module.star"],
)
"#,
        )
        .unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let session = BuildSession::new_with_options(
            workspace.path(),
            &cache,
            graph,
            AnalysisOptions::default(),
            struo_core::SandboxMode::default(),
        )
        .await
        .unwrap();

        let make = |id: &str, deps: &[&str]| {
            let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
                "label": {"id": id, "name": id, "package": ""},
                "kind": "custom", "verbs": [], "visibility": ["public"],
            }))
            .unwrap();
            target.deps = deps.iter().map(|d| (*d).to_string()).collect();
            target
        };
        let make_deferred =
            |target: &GraphTarget, key: &str, after: Vec<String>, after_any: bool| {
                Arc::new(DeferredExpansion {
                    owner: target.label.clone(),
                    request: DeferredGraph {
                        key: key.to_string(),
                        after,
                        after_any,
                        fallback: None,
                        implementation: "expand".to_string(),
                        promises: BTreeMap::from([(target.label.id.clone(), "custom".to_string())]),
                        build_deps: BTreeMap::new(),
                        selectors: BTreeMap::new(),
                        args: DeferredArgs::from(serde_json::json!({})),
                        read: BTreeMap::new(),
                        read_if_contains: BTreeMap::new(),
                        follow_directory_links: false,
                    },
                })
            };
        let producer = make("producer", &[]);
        let mut root = make("root", &[]);
        root.deferred = Some(make_deferred(&root, "root_expand", Vec::new(), false));
        let mut partial_promise = make("part", &["producer"]);
        partial_promise.deferred = Some(make_deferred(
            &partial_promise,
            "part_expand",
            vec!["producer".to_string()],
            true,
        ));
        let targets = HashMap::from([
            ("root".to_string(), Arc::new(root.clone())),
            ("part".to_string(), Arc::new(partial_promise)),
            ("producer".to_string(), Arc::new(producer)),
        ]);
        let reachable = HashSet::from(["root".to_string()]);
        let mut state = test_deferred_state(&targets, &reachable);
        assert!(state.partial_requests.is_empty());
        let scheduler = BuildScheduler::new(
            "root",
            session.build_context(),
            &targets,
            &reachable,
            &reachable,
            &session.uncached_work,
        );
        let expanded = ExpandedGraph {
            targets: vec![make("root", &["part"])],
            observations: struo_frontend::analysis::AnalysisObservations::default(),
        };
        state
            .apply_expansion(&scheduler, &root, expanded, Digest::of_bytes(b"fp"), &[])
            .unwrap();
        assert!(
            !state.partial_requests.is_empty(),
            "existing after_any promise becoming reachable must rebuild partial_requests"
        );
        assert_eq!(state.partial_requests.complete("producer"), 1);
    }

    #[tokio::test]
    async fn self_repeating_promise_requeues_and_reports_repeat_error() {
        use crate::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::{AnalysisOptions, ExpandedGraph};
        use struo_frontend::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};
        use struo_frontend::GraphTarget;

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.star"), "").unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let session = BuildSession::new_with_options(
            workspace.path(),
            &cache,
            graph,
            AnalysisOptions::default(),
            struo_core::SandboxMode::default(),
        )
        .await
        .unwrap();

        let mut promise: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"id": "loop", "name": "loop", "package": ""},
            "kind": "custom",
            "verbs": [],
            "visibility": ["public"],
        }))
        .unwrap();
        promise.deferred = Some(Arc::new(DeferredExpansion {
            owner: promise.label.clone(),
            request: DeferredGraph {
                key: "loop_expand".to_string(),
                after: Vec::new(),
                after_any: false,
                fallback: None,
                implementation: "expand".to_string(),
                promises: BTreeMap::from([("loop".to_string(), "custom".to_string())]),
                build_deps: BTreeMap::new(),
                selectors: BTreeMap::new(),
                args: DeferredArgs::from(serde_json::json!({})),
                read: BTreeMap::new(),
                read_if_contains: BTreeMap::new(),
                follow_directory_links: false,
            },
        }));
        let targets = HashMap::from([("loop".to_string(), Arc::new(promise.clone()))]);
        let reachable = HashSet::from(["loop".to_string()]);
        let builds = BuildState::new(
            &targets,
            &reachable,
            &reachable,
            HashMap::new(),
            Waits::default(),
        )
        .unwrap();
        let mut state = DeferredState {
            partial_requests: PartialReadiness::new(&targets, &reachable, &builds.outcomes),
            targets: targets.clone(),
            reachable: reachable.clone(),
            builds,
            active: HashSet::new(),
            expanded: HashMap::new(),
            expanding: HashSet::new(),
            eligible: HashSet::new(),
            validated: true,
            reverse_deps: Some(ReverseDepIndex::from_targets(&targets)),
            completed_acyclic: FxHashSet::default(),
            acyclic_def_deps: FxHashSet::default(),
            acyclic_def_keep_alive: Vec::new(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            demanded: None,
            scan_cache: Arc::default(),
            restored_producers: HashMap::new(),
        };
        let scheduler = BuildScheduler::new(
            "loop",
            session.build_context(),
            &targets,
            &reachable,
            &reachable,
            &session.uncached_work,
        );
        // Simulate popping `loop` and starting its full expansion (as `schedule_expansion` does).
        assert!(state.builds.ready.pop().is_some());
        state.expanding.insert("loop_expand".to_string());
        state.waiting_on_expansion.push("loop".to_string());
        let repeated = ExpandedGraph {
            targets: vec![promise.clone()],
            observations: struo_frontend::analysis::AnalysisObservations::default(),
        };
        state
            .apply_expansion(&scheduler, &promise, repeated, Digest::of_bytes(b"fp"), &[])
            .unwrap();
        let mut running = RunningTasks::new();
        let err = state.schedule_ready(&scheduler, &mut running).unwrap_err();
        assert!(
            format!("{err:#}").contains("repeated without fulfilling its promises"),
            "expected repeated-expansion diagnostic, got: {err:#}"
        );
    }
}
