use std::collections::{BTreeMap, HashMap, HashSet};

use rustc_hash::{FxHashMap, FxHashSet};
use std::io::{self, BufWriter, Write};

use serde::Serialize;
use struo_cas::Digest;
use struo_core::ResourcePermit;
use struo_frontend::analysis::ExpandedGraph;
use struo_frontend::deferred_graph::DeferredExpansion;

use super::state::Waits;
use super::{
    build_one, materialize_completed, Arc, BuildOutcome, BuildScheduler, BuildState, Context,
    GraphTarget, JoinSet, Ordering, Result, Reverse,
};

mod partial_readiness;

#[cfg(test)]
mod publication_tests;

#[cfg(test)]
mod readiness_tests;

use partial_readiness::PartialReadiness;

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
    Expanded(Box<ExpandedCompletion>),
}

struct RunningTasks {
    builds: JoinSet<Result<(String, Box<BuildOutcome>)>>,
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
                joined.map(|item| item.map(|result| result.map(|(id, outcome)| Completion::Built(id, outcome))))
            }
            joined = self.expansions.join_next(), if !self.expansions.is_empty() => {
                joined.map(|item| item.map(|result| result.map(|expanded| Completion::Expanded(Box::new(expanded)))))
            }
        }
    }

    #[cfg(test)]
    fn try_join_next(&mut self) -> Option<Result<Result<Completion>, tokio::task::JoinError>> {
        if let Some(joined) = self.builds.try_join_next() {
            return Some(
                joined.map(|result| result.map(|(id, outcome)| Completion::Built(id, outcome))),
            );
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
    /// Targets that may start once their dependencies' ready outputs exist.
    /// Deferred promises never qualify: their expansions read completed
    /// producer outcomes.
    eligible: HashSet<String>,
    /// Whether every reachable target has passed validation against `targets`.
    validated: bool,
    /// Compact interned reverse dependency index (`dep_id -> [dependent_id]`)
    /// used to find already-validated dependents of an expansion without
    /// scanning the whole graph.
    reverse_deps: ReverseDepIndex,
    /// Completed targets whose transitive dependency closure is already
    /// completed and immutable, so cycle validation stops at them.
    completed_acyclic: FxHashSet<String>,
    scan_cache: Arc<super::deferred_inputs::RootScanCache>,
}

#[derive(Default)]
struct ReverseDepIndex {
    names: Vec<Arc<str>>,
    ids: FxHashMap<Arc<str>, u32>,
    dependents: Vec<Vec<u32>>,
}

impl ReverseDepIndex {
    fn from_targets(targets: &HashMap<String, Arc<GraphTarget>>) -> Self {
        let mut index = Self::default();
        index.names.reserve(targets.len());
        index.ids.reserve(targets.len());
        index.dependents.reserve(targets.len());
        let mut scratch = Vec::new();
        for (id, target) in targets {
            index.record_target_with_scratch(id, target, None, &mut scratch, &mut Vec::new());
        }
        index
    }

    fn intern(&mut self, id: &str) -> u32 {
        if let Some(&idx) = self.ids.get(id) {
            return idx;
        }
        let idx = u32::try_from(self.names.len()).expect("target count exceeds u32");
        let name: Arc<str> = Arc::from(id);
        self.names.push(Arc::clone(&name));
        self.dependents.push(Vec::new());
        self.ids.insert(name, idx);
        idx
    }

    fn collect_unique_dep_ids(&mut self, target: &GraphTarget, out: &mut Vec<u32>) {
        out.clear();
        for dep in target.dependency_ids() {
            out.push(self.intern(dep));
        }
        out.sort_unstable();
        out.dedup();
    }

    fn record_target_with_scratch(
        &mut self,
        id: &str,
        target: &GraphTarget,
        previous: Option<&GraphTarget>,
        new_deps: &mut Vec<u32>,
        old_deps: &mut Vec<u32>,
    ) {
        let owner = self.intern(id);
        self.collect_unique_dep_ids(target, new_deps);
        let Some(previous) = previous else {
            for &dep in new_deps.iter() {
                self.dependents[dep as usize].push(owner);
            }
            return;
        };
        old_deps.clear();
        for dep in previous.dependency_ids() {
            if let Some(&idx) = self.ids.get(dep.as_str()) {
                old_deps.push(idx);
            }
        }
        old_deps.sort_unstable();
        old_deps.dedup();

        // Two-pointer diff over sorted dep lists avoids touching unchanged
        // high-fanout edges when a promise is replaced by its lowered target.
        let mut i = 0;
        let mut j = 0;
        while i < old_deps.len() && j < new_deps.len() {
            match old_deps[i].cmp(&new_deps[j]) {
                std::cmp::Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                std::cmp::Ordering::Less => {
                    let list = &mut self.dependents[old_deps[i] as usize];
                    if let Some(pos) = list.iter().position(|&entry| entry == owner) {
                        list.swap_remove(pos);
                    }
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    self.dependents[new_deps[j] as usize].push(owner);
                    j += 1;
                }
            }
        }
        for &dep in &old_deps[i..] {
            let list = &mut self.dependents[dep as usize];
            if let Some(pos) = list.iter().position(|&entry| entry == owner) {
                list.swap_remove(pos);
            }
        }
        for &dep in &new_deps[j..] {
            self.dependents[dep as usize].push(owner);
        }
    }

    fn dependents_of(&self, dep_id: &str) -> &[u32] {
        self.ids
            .get(dep_id)
            .map_or(&[], |&idx| self.dependents[idx as usize].as_slice())
    }

    fn name(&self, idx: u32) -> &str {
        &self.names[idx as usize]
    }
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
            !self.resolve_only,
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
        let completed_producers = eligible
            .iter()
            .filter(|id| reachable.contains(*id))
            .flat_map(|id| targets[id].dependency_ids())
            .cloned()
            .collect();
        let (pipeline, ready_outputs) =
            super::super::pipeline::Pipeline::new(targets.len(), completed_producers);
        self.context.pipeline = Some(Arc::new(pipeline));
        let reverse_deps = ReverseDepIndex::from_targets(&targets);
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
            eligible,
            validated: false,
            reverse_deps,
            completed_acyclic: FxHashSet::default(),
            scan_cache: Arc::default(),
        };
        validate_keys(&state.targets)?;
        Ok((state, ready_outputs))
    }

    pub(super) async fn run_deferred(mut self) -> Result<HashMap<String, BuildOutcome>> {
        let (mut state, mut ready_outputs) = self.init_deferred_state()?;
        let mut running = RunningTasks::new();
        let mut remembering = JoinSet::<()>::new();
        let remember_slots = Arc::new(tokio::sync::Semaphore::new(2));
        let mut publishing = JoinSet::<()>::new();
        loop {
            while remembering.try_join_next().is_some() {}
            while publishing.try_join_next().is_some() {}
            if self.resolve_only
                && state
                    .targets
                    .get(self.root_id)
                    .is_some_and(|target| target.deferred.is_none())
            {
                return Ok(self.finish(state, remembering, publishing).await);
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
                        .map(|result| result.map(|(id, outcome)| Completion::Built(id, outcome)))
                }
                joined = running.expansions.join_next(), if !running.expansions.is_empty() => {
                    joined
                        .expect("non-empty expansions join set")
                        .map(|result| result.map(|expanded| Completion::Expanded(Box::new(expanded))))
                }
                () = self.window.yielded() => continue,
            };
            match joined.context("joining deferred graph task")?? {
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
        if self.targets.get(id).is_some_and(|target| {
            target
                .dependency_ids()
                .all(|dep| self.completed_acyclic.contains(dep))
        }) {
            self.completed_acyclic.insert(id.to_owned());
        }
        Ok(())
    }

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
            running
                .builds
                .spawn(scheduler.window.hold(struo_core::with_scheduling_priority(
                    critical_depth,
                    async move {
                        let (id, outcome) = build_one(context.clone(), target, inputs).await?;
                        materialize_completed(&context, &id, &outcome).await?;
                        if let Some(pipeline) = &context.pipeline {
                            pipeline.complete(&id, &outcome, true)?;
                        }
                        Ok((id, Box::new(outcome)))
                    },
                )));
        }
        Ok(())
    }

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
        let outputs = self.completed_producer_outputs(expansion)?;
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
        let completed = outputs.keys().cloned().collect();
        let engine = scheduler.context.analyzer.clone();
        let memo = scheduler.context.analysis_memo.clone();
        let cache = scheduler.context.cache.clone();
        let workspace = scheduler.context.workspace.clone();
        let deferred_target = target.clone();
        let resources = scheduler.context.resources.clone();
        let producers = scheduler.context.producers.clone();
        let scan_cache = Arc::clone(&self.scan_cache);
        running.expansions.spawn(async move {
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
            let (inputs, fingerprint) = gather_expansion_inputs(
                workspace.clone(),
                Arc::clone(&deferred_target),
                outputs,
                digests,
                scan_cache,
            )
            .await?;
            let step = super::deferred_cache::evaluate_with_cache(
                engine,
                memo,
                cache,
                workspace,
                deferred_target,
                inputs,
            )
            .await?;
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
                result.observations,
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
            !scheduler.resolve_only,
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
        self.reachable.extend(newly_reachable.iter().cloned());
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
        for id in &changed {
            if scheduler.accepts_ready_dependencies(&self.targets[id]) {
                self.eligible.insert(id.clone());
                producers.extend(self.targets[id].dependency_ids().cloned());
            } else {
                self.eligible.remove(id);
            }
        }
        if let Some(pipeline) = &scheduler.context.pipeline {
            pipeline.add_completed_producers(producers);
        }
        let has_partial_changes = changed.iter().any(|id| {
            self.targets[id]
                .deferred
                .as_ref()
                .is_some_and(|deferred| deferred.request.after_any)
        });
        if !self.partial_requests.is_empty() || has_partial_changes {
            self.partial_requests =
                PartialReadiness::new(&self.targets, &self.reachable, &self.builds.outcomes);
        }
        let mut new_deps = Vec::new();
        let mut old_deps = Vec::new();
        for (id, added) in &additions {
            let previous = previous_targets.get(id.as_str()).map(Arc::as_ref);
            self.reverse_deps.record_target_with_scratch(
                id,
                added,
                previous,
                &mut new_deps,
                &mut old_deps,
            );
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
        if self.validated {
            direct.reserve(additions.len() + newly_reachable.len());
            let mut direct_ids = FxHashSet::default();
            for id in additions.keys().chain(newly_reachable.iter()) {
                if direct_ids.insert(id.as_str()) {
                    if let Some(target) = self.targets.get(id) {
                        direct.push(target.as_ref());
                    }
                }
            }
            let mut seen_dependents = FxHashSet::default();
            for added_id in additions.keys() {
                for &owner_idx in self.reverse_deps.dependents_of(added_id.as_str()) {
                    if !seen_dependents.insert(owner_idx) {
                        continue;
                    }
                    let owner_id = self.reverse_deps.name(owner_idx);
                    if direct_ids.contains(owner_id) {
                        continue;
                    }
                    if let Some(target) = self.targets.get(owner_id) {
                        if target
                            .dependency_ids()
                            .any(|dependency| additions.contains_key(dependency))
                        {
                            dependents.push(target.as_ref());
                        }
                    }
                }
            }
        } else {
            direct.reserve(self.targets.len());
            for target in self.targets.values() {
                direct.push(target.as_ref());
            }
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
        implementation,
        promises,
        build_deps,
        selectors,
        args,
        read,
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

/// Add to `reachable` every target reachable from `pending` that has work.
fn extend_reachable<S: std::hash::BuildHasher>(
    targets: &HashMap<String, Arc<GraphTarget>>,
    known: &HashSet<String>,
    reachable: &mut HashSet<String, S>,
    mut pending: Vec<String>,
    analyzer: &struo_frontend::analysis::AnalysisEngine,
    include_build_deps: bool,
) -> Result<()> {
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
        for dependency in target.dependency_ids().chain(build_deps) {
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
    #[allow(clippy::too_many_lines)]
    async fn scheduled_snapshots_keep_provenance_and_cancelled_admission_charges() {
        use crate::commands::graph::analysis::BuildSession;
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
record = target_kind(capabilities = [capability("build", [])], impl = _record)
product = target_kind(attrs = [attr("ready", "string")])
project = target_kind(resolver = _seed)
"#).unwrap();
        std::fs::write(workspace.path().join("struo.toml"), "[modules]\npaths = [\"module.star\"]\n[[target]]\nname = \"root\"\nkind = \"project\"\n").unwrap();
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
            reverse_deps: ReverseDepIndex::from_targets(&targets),
            completed_acyclic: FxHashSet::default(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            scan_cache: Arc::default(),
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
                "kind": "product", "capabilities": []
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
        use crate::commands::graph::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::AnalysisOptions;

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.toml"), "").unwrap();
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
        use crate::commands::graph::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::{AnalysisOptions, ExpandedGraph};
        use struo_frontend::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};
        use struo_frontend::GraphTarget;

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.toml"), "").unwrap();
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
                "capabilities": [],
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
                implementation: "expand".into(),
                promises: BTreeMap::from([("promise".into(), "custom".into())]),
                build_deps: BTreeMap::new(),
                selectors: BTreeMap::new(),
                args: DeferredArgs::from(serde_json::json!({})),
                read: BTreeMap::new(),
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
            reverse_deps: ReverseDepIndex::from_targets(&targets),
            completed_acyclic: FxHashSet::default(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            scan_cache: Arc::default(),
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
                "capabilities": [],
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

        let names_of = |index: &ReverseDepIndex, dep: &str| {
            let mut names = index
                .dependents_of(dep)
                .iter()
                .map(|&idx| index.name(idx).to_string())
                .collect::<Vec<_>>();
            names.sort();
            names
        };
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
        use crate::commands::graph::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::{AnalysisOptions, ExpandedGraph};
        use struo_frontend::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};
        use struo_frontend::GraphTarget;

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.toml"), "").unwrap();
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
                "capabilities": [],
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
                implementation: "expand".into(),
                promises: BTreeMap::from([("pkg_b:lib".into(), "custom".into())]),
                build_deps: BTreeMap::new(),
                selectors: BTreeMap::new(),
                args: DeferredArgs::from(serde_json::json!({})),
                read: BTreeMap::new(),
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
            reverse_deps: ReverseDepIndex::from_targets(&targets),
            completed_acyclic: FxHashSet::default(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            scan_cache: Arc::default(),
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
            reverse_deps: ReverseDepIndex::from_targets(targets),
            completed_acyclic: FxHashSet::default(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            scan_cache: Arc::default(),
        }
    }

    #[tokio::test]
    async fn newly_reachable_after_any_promise_rebuilds_partial_readiness() {
        use crate::commands::graph::analysis::BuildSession;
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
            workspace.path().join("struo.toml"),
            "[modules]\npaths = [\"module.star\"]\n",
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
                "kind": "custom", "capabilities": [], "visibility": ["public"],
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
                        implementation: "expand".to_string(),
                        promises: BTreeMap::from([(target.label.id.clone(), "custom".to_string())]),
                        build_deps: BTreeMap::new(),
                        selectors: BTreeMap::new(),
                        args: DeferredArgs::from(serde_json::json!({})),
                        read: BTreeMap::new(),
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
        use crate::commands::graph::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::{AnalysisOptions, ExpandedGraph};
        use struo_frontend::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};
        use struo_frontend::GraphTarget;

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.toml"), "").unwrap();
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
            "capabilities": [],
            "visibility": ["public"],
        }))
        .unwrap();
        promise.deferred = Some(Arc::new(DeferredExpansion {
            owner: promise.label.clone(),
            request: DeferredGraph {
                key: "loop_expand".to_string(),
                after: Vec::new(),
                after_any: false,
                implementation: "expand".to_string(),
                promises: BTreeMap::from([("loop".to_string(), "custom".to_string())]),
                build_deps: BTreeMap::new(),
                selectors: BTreeMap::new(),
                args: DeferredArgs::from(serde_json::json!({})),
                read: BTreeMap::new(),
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
            reverse_deps: ReverseDepIndex::from_targets(&targets),
            completed_acyclic: FxHashSet::default(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            scan_cache: Arc::default(),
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
