use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use rustc_hash::{FxHashMap, FxHashSet};
use struo_cas::Digest;
use struo_core::ResourcePool;
use struo_frontend::analysis::SharedProvider;
use struo_frontend::GraphTarget;

use super::super::input_layers::{InputLayer, InputLayers};
use super::super::target_outcomes::{self, TargetOutcomes};
use super::super::PendingTargetOutcome;
use super::ranking::{critical_depths, DefGroupRank};
use super::BuildOutcome;

mod inputs;

pub(in super::super) type SharedActionDigests = (Arc<[(String, Digest)]>, bool);

pub(in super::super) struct DependencyInputs {
    pub providers: Vec<SharedProvider>,
    pub providers_by_role: BTreeMap<String, Vec<SharedProvider>>,
    pub action_digests: Vec<(String, Digest)>,
    /// Shared `(dep_id, digest)` list for `target.definition_deps` when served
    /// from a compressed definition group, plus whether it is already sorted in
    /// `target_outcomes` key order.
    pub definition_action_digests: Option<SharedActionDigests>,
    /// What the dependencies make available, flattened by the task that
    /// builds the target instead of on the scheduler's thread.
    pub input_layers: InputLayers,
    pub early_dependencies: bool,
}

#[cfg(test)]
impl DependencyInputs {
    pub(super) fn all_action_digests(&self) -> Vec<(String, Digest)> {
        let mut all = self.action_digests.clone();
        if let Some((defs, _)) = &self.definition_action_digests {
            all.extend(defs.iter().cloned());
        }
        all
    }
}

struct EarlyOutcome {
    provider: SharedProvider,
    layer: Arc<InputLayer>,
}

struct SettledDefGroup {
    reachable_len: usize,
    layers: Vec<Arc<InputLayer>>,
    action_digests: Arc<[(String, Digest)]>,
    sorted: bool,
}

struct DefGroup {
    deps: Arc<Vec<Arc<String>>>,
    /// Reachable, uncompleted deps still blocking this group.
    remaining_deps: usize,
    /// Interned label IDs of uncompleted targets waiting on this group.
    members: Vec<u32>,
    /// Uncompleted reachable targets that have not yet called `dependency_inputs`.
    /// While `> 0`, this group holds one reader slot on each reachable dep in `deps`.
    group_readers: usize,
    /// Set if a definition dep publishes an early output, falling back to
    /// direct per-target edges for that group.
    expanded: bool,
    pending_refs_marked: bool,
    settled_cache: Option<SettledDefGroup>,
}

/// The dependency roles whose targets start without waiting for them. A build
/// still reaches those dependencies and finishes only after they complete;
/// the target only gives up their providers, outputs and action digests.
#[derive(Clone, Default)]
pub(in super::super) struct Waits(Arc<FxHashMap<String, FxHashSet<String>>>);

impl Waits {
    pub(in super::super) fn new(roles: HashSet<(String, String)>) -> Self {
        let mut by_kind = FxHashMap::<String, FxHashSet<String>>::default();
        for (kind, role) in roles {
            by_kind.entry(kind).or_default().insert(role);
        }
        Self(Arc::new(by_kind))
    }

    fn on_role(&self, target: &GraphTarget, role: &str) -> bool {
        self.0
            .get(target.kind.as_str())
            .is_none_or(|roles| !roles.contains(role))
    }

    /// The direct (non-definition) dependencies `target` waits for before it builds.
    fn direct_dependency_ids<'a>(
        &'a self,
        target: &'a GraphTarget,
    ) -> impl Iterator<Item = &'a String> {
        target.deps.iter().chain(
            target
                .dependency_edges
                .iter()
                .filter(move |(role, _)| self.on_role(target, role))
                .flat_map(|(_, ids)| ids),
        )
    }

    /// The dependencies `target` waits for before it builds.
    pub(in super::super) fn dependency_ids<'a>(
        &'a self,
        target: &'a GraphTarget,
    ) -> impl Iterator<Item = &'a String> {
        self.direct_dependency_ids(target)
            .chain(target.definition_ids())
    }
}

pub(super) struct BuildState {
    waits: Waits,
    remaining_deps: FxHashMap<String, usize>,
    labels: Vec<Arc<str>>,
    label_ids: FxHashMap<Arc<str>, u32>,
    /// Outgoing edges from uncompleted targets to their dependents. Cleared
    /// once a target completes, so finished producers retain no edge vectors.
    dependents: FxHashMap<String, Vec<u32>>,
    /// Shared `definition_deps` groups compressed into bipartite
    /// `dep -> group -> members` edges so thousands of targets sharing one
    /// `Arc<Vec<Arc<String>>>` do not expand into millions of edges.
    def_groups: Vec<DefGroup>,
    def_group_by_ptr: FxHashMap<usize, usize>,
    dep_to_groups: FxHashMap<String, Vec<usize>>,
    critical_depths: FxHashMap<String, usize>,
    remaining_readers: FxHashMap<String, usize>,
    early: FxHashMap<String, EarlyOutcome>,
    /// The layers each unfinished target was scheduled with, which its early
    /// output is placed on.
    scheduled: FxHashMap<String, InputLayers>,
    definition_inputs: inputs::DefinitionGroups,
    incomplete_dependencies: FxHashSet<String>,
    released: FxHashMap<String, FxHashSet<Arc<str>>>,
    completed_dep_meta: FxHashMap<String, (SharedProvider, Digest, Arc<InputLayer>)>,
    /// Dependencies read by at least one pipelined target that started with
    /// early outputs; their `completed_dep_meta` must stay alive until
    /// `flush_pending_outcomes` reconciles those targets.
    pending_dep_refs: FxHashSet<String>,
    deferred_ids: FxHashSet<String>,
    pub(super) ready: BinaryHeap<(bool, usize, Reverse<String>)>,
    pub(super) outcomes: HashMap<String, BuildOutcome>,
    pub(super) completed: usize,
}

impl BuildState {
    fn intern_label(&mut self, target_id: &str) -> Result<u32> {
        if let Some(&id) = self.label_ids.get(target_id) {
            return Ok(id);
        }
        let label = u32::try_from(self.labels.len())?;
        let arc: Arc<str> = Arc::from(target_id);
        self.labels.push(Arc::clone(&arc));
        self.label_ids.insert(arc, label);
        Ok(label)
    }

    fn ensure_def_group(&mut self, deps: &Arc<Vec<Arc<String>>>) -> usize {
        let ptr = Arc::as_ptr(deps) as usize;
        if let Some(&group_id) = self.def_group_by_ptr.get(&ptr) {
            return group_id;
        }
        let group_id = self.def_groups.len();
        self.def_groups.push(DefGroup {
            deps: Arc::clone(deps),
            remaining_deps: 0,
            members: Vec::new(),
            group_readers: 0,
            expanded: false,
            pending_refs_marked: false,
            settled_cache: None,
        });
        self.def_group_by_ptr.insert(ptr, group_id);
        group_id
    }

    fn wire_initial_def_groups(
        def_groups: &mut [DefGroup],
        target_groups: Vec<(String, u32, usize)>,
        outcomes: &HashMap<String, BuildOutcome>,
        remaining_readers: &mut FxHashMap<String, usize>,
        remaining_deps: &mut FxHashMap<String, usize>,
        dep_to_groups: &mut FxHashMap<String, Vec<usize>>,
    ) -> Option<FxHashMap<String, usize>> {
        let mut ranking_extra: Option<FxHashMap<String, usize>> =
            (!outcomes.is_empty()).then(|| remaining_readers.clone());
        for (group_id, group) in def_groups.iter_mut().enumerate() {
            for dep_id in group.deps.iter() {
                let Some(readers) = remaining_readers.get_mut(dep_id.as_str()) else {
                    continue;
                };
                if group.group_readers > 0 {
                    *readers += 1;
                    if !outcomes.contains_key(dep_id.as_str()) {
                        group.remaining_deps += 1;
                        dep_to_groups
                            .entry(dep_id.to_string())
                            .or_default()
                            .push(group_id);
                    }
                }
                if let Some(extra) = &mut ranking_extra {
                    *extra.get_mut(dep_id.as_str()).expect("reachable dep") += 1;
                }
            }
        }
        for (target_id, label, group_id) in target_groups {
            if def_groups[group_id].remaining_deps > 0 {
                *remaining_deps
                    .get_mut(&target_id)
                    .expect("reachable target") += 1;
                def_groups[group_id].members.push(label);
            }
        }
        ranking_extra
    }

    fn completed_dep_meta_from_outcomes(
        outcomes: &HashMap<String, BuildOutcome>,
    ) -> FxHashMap<String, (SharedProvider, Digest, Arc<InputLayer>)> {
        outcomes
            .iter()
            .map(|(target_id, outcome)| {
                let layer = outcome
                    .input_layer
                    .clone()
                    .unwrap_or_else(|| InputLayer::whole(&outcome.available_inputs));
                (
                    target_id.clone(),
                    (outcome.provider.clone(), outcome.action_digest, layer),
                )
            })
            .collect()
    }

    fn initial_ready_queue(
        remaining_deps: &FxHashMap<String, usize>,
        outcomes: &HashMap<String, BuildOutcome>,
        deferred_ids: &FxHashSet<String>,
        critical_depths: &FxHashMap<String, usize>,
    ) -> BinaryHeap<(bool, usize, Reverse<String>)> {
        remaining_deps
            .iter()
            .filter(|(id, count)| **count == 0 && !outcomes.contains_key(*id))
            .map(|(target_id, _)| {
                (
                    deferred_ids.contains(target_id),
                    critical_depths.get(target_id).copied().unwrap_or(1),
                    Reverse(target_id.clone()),
                )
            })
            .collect()
    }

    fn register_initial_def_group(
        definition_deps: &Arc<Vec<Arc<String>>>,
        def_groups: &mut Vec<DefGroup>,
        def_group_by_ptr: &mut FxHashMap<usize, usize>,
        group_total_consumers: &mut Vec<usize>,
    ) -> usize {
        let ptr = Arc::as_ptr(definition_deps) as usize;
        let group_id = *def_group_by_ptr.entry(ptr).or_insert_with(|| {
            let id = def_groups.len();
            def_groups.push(DefGroup {
                deps: Arc::clone(definition_deps),
                remaining_deps: 0,
                members: Vec::new(),
                group_readers: 0,
                expanded: false,
                pending_refs_marked: false,
                settled_cache: None,
            });
            group_total_consumers.push(0);
            id
        });
        group_total_consumers[group_id] += 1;
        group_id
    }

    fn compute_initial_depths(
        targets: &HashMap<String, Arc<GraphTarget>>,
        waits: &Waits,
        ranking_readers: &FxHashMap<String, usize>,
        def_groups: &[DefGroup],
        group_total_consumers: &[usize],
        def_group_by_ptr: &FxHashMap<usize, usize>,
    ) -> Result<FxHashMap<String, usize>> {
        let rank_groups: Vec<DefGroupRank<'_>> = def_groups
            .iter()
            .zip(group_total_consumers.iter())
            .map(|(group, &consumers)| DefGroupRank {
                deps: &group.deps,
                consumers,
            })
            .collect();
        critical_depths(
            ranking_readers,
            |id| waits.direct_dependency_ids(&targets[id]),
            |id| {
                let target = &targets[id];
                (!target.definition_deps.is_empty())
                    .then(|| def_group_by_ptr[&(Arc::as_ptr(&target.definition_deps) as usize)])
            },
            &rank_groups,
        )
    }

    pub(super) fn new(
        targets: &HashMap<String, Arc<GraphTarget>>,
        reachable: &HashSet<String>,
        retained: &HashSet<String>,
        outcomes: HashMap<String, BuildOutcome>,
        waits: Waits,
    ) -> Result<Self> {
        let mut labels = Vec::with_capacity(reachable.len());
        let mut label_ids =
            FxHashMap::with_capacity_and_hasher(reachable.len(), rustc_hash::FxBuildHasher);
        let mut dependents: FxHashMap<String, Vec<u32>> = reachable
            .iter()
            .filter(|id| !outcomes.contains_key(*id))
            .map(|id| (id.clone(), Vec::new()))
            .collect();
        let mut remaining_readers: FxHashMap<String, usize> =
            reachable.iter().map(|id| (id.clone(), 0)).collect();
        let mut remaining_deps = FxHashMap::default();
        let mut def_groups: Vec<DefGroup> = Vec::new();
        let mut def_group_by_ptr: FxHashMap<usize, usize> = FxHashMap::default();
        let mut group_total_consumers: Vec<usize> = Vec::new();
        let mut target_groups: Vec<(String, u32, usize)> = Vec::new();
        let mut deferred_ids = FxHashSet::default();

        for target_id in reachable {
            let target = targets
                .get(target_id)
                .with_context(|| format!("target `{target_id}` vanished from graph"))?;
            if target.deferred.is_some() {
                deferred_ids.insert(target_id.clone());
            }
            let label = u32::try_from(labels.len())?;
            let arc: Arc<str> = Arc::from(target_id.as_str());
            labels.push(Arc::clone(&arc));
            label_ids.insert(arc, label);
            let mut dep_count = 0;
            for dep_id in waits.direct_dependency_ids(target) {
                let Some(readers) = remaining_readers.get_mut(dep_id) else {
                    continue;
                };
                *readers += 1;
                if let Some(dep_dependents) = dependents.get_mut(dep_id) {
                    dep_count += 1;
                    dep_dependents.push(label);
                }
            }
            if !target.definition_deps.is_empty() {
                let group_id = Self::register_initial_def_group(
                    &target.definition_deps,
                    &mut def_groups,
                    &mut def_group_by_ptr,
                    &mut group_total_consumers,
                );
                if !outcomes.contains_key(target_id) {
                    def_groups[group_id].group_readers += 1;
                    target_groups.push((target_id.clone(), label, group_id));
                }
            }
            remaining_deps.insert(target_id.clone(), dep_count);
        }

        let mut dep_to_groups = FxHashMap::default();
        let ranking_extra = Self::wire_initial_def_groups(
            &mut def_groups,
            target_groups,
            &outcomes,
            &mut remaining_readers,
            &mut remaining_deps,
            &mut dep_to_groups,
        );
        let critical_depths = Self::compute_initial_depths(
            targets,
            &waits,
            ranking_extra.as_ref().unwrap_or(&remaining_readers),
            &def_groups,
            &group_total_consumers,
            &def_group_by_ptr,
        )?;
        for target_id in retained {
            *remaining_readers.entry(target_id.clone()).or_default() += 1;
        }
        let ready =
            Self::initial_ready_queue(&remaining_deps, &outcomes, &deferred_ids, &critical_depths);
        let completed_dep_meta = Self::completed_dep_meta_from_outcomes(&outcomes);

        Ok(Self {
            waits,
            remaining_deps,
            labels,
            label_ids,
            dependents,
            def_groups,
            def_group_by_ptr,
            dep_to_groups,
            critical_depths,
            remaining_readers,
            early: FxHashMap::default(),
            scheduled: FxHashMap::default(),
            definition_inputs: inputs::DefinitionGroups::default(),
            incomplete_dependencies: FxHashSet::default(),
            released: FxHashMap::default(),
            completed_dep_meta,
            pending_dep_refs: FxHashSet::default(),
            deferred_ids,
            ready,
            completed: outcomes.len(),
            outcomes,
        })
    }

    /// Boost the scheduling priority of targets whose declared sources moved
    /// (and their transitive prerequisites) so incremental builds start
    /// recompiling affected leaves immediately instead of replaying unrelated
    /// unchanged dependency chains first.
    pub(super) fn prioritize_changed_sources(
        &mut self,
        targets: &HashMap<String, Arc<GraphTarget>>,
        reachable: &HashSet<String>,
        changed_sources: &std::collections::BTreeSet<String>,
    ) {
        if changed_sources.is_empty() {
            return;
        }
        let mut queue: Vec<&str> = Vec::new();
        let mut boosted: FxHashSet<&str> = FxHashSet::default();
        for target_id in reachable {
            let Some(target) = targets.get(target_id) else {
                continue;
            };
            if target_matches_changed_source(target, changed_sources)
                && boosted.insert(target_id.as_str())
            {
                queue.push(target_id.as_str());
            }
        }
        if boosted.is_empty() || boosted.len() >= reachable.len() {
            return;
        }
        // Only boost when the edit touches a narrow slice of the graph; when
        // every target is affected, the base critical depth is already optimal.
        let mut seen_def_groups: FxHashSet<usize> = FxHashSet::default();
        while let Some(target_id) = queue.pop() {
            let Some(target) = targets.get(target_id) else {
                continue;
            };
            for dep_id in self.waits.direct_dependency_ids(target) {
                if reachable.contains(dep_id) && boosted.insert(dep_id.as_str()) {
                    if boosted.len() >= reachable.len() {
                        return;
                    }
                    queue.push(dep_id.as_str());
                }
            }
            if !target.definition_deps.is_empty()
                && seen_def_groups.insert(Arc::as_ptr(&target.definition_deps) as usize)
            {
                for dep_id in target.definition_ids() {
                    if reachable.contains(dep_id) && boosted.insert(dep_id.as_str()) {
                        if boosted.len() >= reachable.len() {
                            return;
                        }
                        queue.push(dep_id.as_str());
                    }
                }
            }
        }
        let bump = self
            .critical_depths
            .values()
            .copied()
            .max()
            .unwrap_or(1)
            .saturating_add(1);
        for target_id in &boosted {
            if let Some(depth) = self.critical_depths.get_mut(*target_id) {
                *depth = depth.saturating_add(bump);
            }
        }
        self.ready = self
            .remaining_deps
            .iter()
            .filter(|(id, count)| **count == 0 && !self.outcomes.contains_key(*id))
            .map(|(target_id, _)| {
                (
                    self.deferred_ids.contains(target_id),
                    self.critical_depths.get(target_id).copied().unwrap_or(1),
                    Reverse(target_id.clone()),
                )
            })
            .collect();
    }

    /// Bring the state up to date after a deferred expansion, instead of
    /// rebuilding it for the whole graph. `changed` names the targets the
    /// expansion added or replaced that are now reachable, and the targets it
    /// made reachable; every new edge into a newly reachable target starts at
    /// one of them. `replaced` holds the earlier declarations of the changed
    /// targets that were already reachable. Critical depths only grow here,
    /// so an edge a replacement drops can leave a producer ranked higher than a
    /// rebuild would; ranking orders work and does not gate it.
    pub(super) fn apply_expansion(
        &mut self,
        targets: &HashMap<String, Arc<GraphTarget>>,
        reachable: &HashSet<String>,
        newly_reachable: &FxHashSet<String>,
        changed: &[String],
        replaced: &[Arc<GraphTarget>],
    ) -> Result<()> {
        for group in &mut self.def_groups {
            group.settled_cache = None;
        }
        if !newly_reachable.is_empty() {
            let to_expand: Vec<usize> = self
                .def_groups
                .iter()
                .enumerate()
                .filter(|(_, group)| {
                    !group.expanded
                        && group.group_readers > 0
                        && group
                            .deps
                            .iter()
                            .any(|dep_id| newly_reachable.contains(dep_id.as_str()))
                })
                .map(|(id, _)| id)
                .collect();
            for group_id in to_expand {
                self.expand_def_group(group_id)?;
            }
        }

        self.detach_replaced_targets(reachable, newly_reachable, replaced)?;
        self.attach_changed_targets(targets, reachable, newly_reachable, changed)?;
        self.propagate_critical_depths(targets, reachable, changed);
        self.rebuild_ready_queue(changed, replaced);
        Ok(())
    }

    fn decrement_reader(
        remaining_readers: &mut FxHashMap<String, usize>,
        dep_id: &str,
    ) -> Result<()> {
        let readers = remaining_readers
            .get_mut(dep_id)
            .with_context(|| format!("missing reader count for `{dep_id}`"))?;
        *readers = readers
            .checked_sub(1)
            .with_context(|| format!("dependency `{dep_id}` was already read"))?;
        Ok(())
    }

    fn detach_replaced_targets(
        &mut self,
        reachable: &HashSet<String>,
        newly_reachable: &FxHashSet<String>,
        replaced: &[Arc<GraphTarget>],
    ) -> Result<()> {
        let replaced_labels = replaced
            .iter()
            .filter_map(|target| self.label_ids.get(target.label.id.as_str()).copied())
            .collect::<FxHashSet<_>>();
        let mut stale = FxHashSet::default();
        let mut stale_groups = FxHashSet::default();
        for previous in replaced {
            anyhow::ensure!(
                !self.outcomes.contains_key(&previous.label.id),
                "replaced target `{}` already completed",
                previous.label.id
            );
            self.remaining_deps.remove(&previous.label.id);
            for dep_id in self.waits.direct_dependency_ids(previous) {
                if !reachable.contains(dep_id) || newly_reachable.contains(dep_id) {
                    continue;
                }
                Self::decrement_reader(&mut self.remaining_readers, dep_id)?;
                if !self.outcomes.contains_key(dep_id) {
                    stale.insert(dep_id.as_str());
                }
            }
            if !previous.definition_deps.is_empty() {
                let ptr = Arc::as_ptr(&previous.definition_deps) as usize;
                let group_id = self.def_group_by_ptr.get(&ptr).copied();
                if let Some(group_id) = group_id.filter(|&id| !self.def_groups[id].expanded) {
                    stale_groups.insert(group_id);
                    let group = &mut self.def_groups[group_id];
                    group.group_readers =
                        group.group_readers.checked_sub(1).with_context(|| {
                            format!(
                                "definition group for `{}` had no remaining readers",
                                previous.label.id
                            )
                        })?;
                    if group.group_readers == 0 {
                        let deps = Arc::clone(&group.deps);
                        group.remaining_deps = 0;
                        group.members.clear();
                        for dep_id in deps.iter() {
                            if !reachable.contains(dep_id.as_str())
                                || newly_reachable.contains(dep_id.as_str())
                            {
                                continue;
                            }
                            Self::decrement_reader(&mut self.remaining_readers, dep_id.as_str())?;
                            if let Some(groups) = self.dep_to_groups.get_mut(dep_id.as_str()) {
                                groups.retain(|&id| id != group_id);
                            }
                        }
                    }
                } else {
                    for dep_id in previous.definition_ids() {
                        if !reachable.contains(dep_id) || newly_reachable.contains(dep_id) {
                            continue;
                        }
                        Self::decrement_reader(&mut self.remaining_readers, dep_id)?;
                        if !self.outcomes.contains_key(dep_id) {
                            stale.insert(dep_id.as_str());
                        }
                    }
                }
            }
        }
        let single_replaced = (replaced_labels.len() == 1)
            .then(|| replaced_labels.iter().next().copied())
            .flatten();
        for dep_id in stale {
            let Some(dependents) = self.dependents.get_mut(dep_id) else {
                continue;
            };
            if let Some(single) = single_replaced {
                dependents.retain(|&id| id != single);
            } else {
                dependents.retain(|&id| !replaced_labels.contains(&id));
            }
        }
        for group_id in stale_groups {
            let members = &mut self.def_groups[group_id].members;
            if let Some(single) = single_replaced {
                members.retain(|&id| id != single);
            } else {
                members.retain(|&id| !replaced_labels.contains(&id));
            }
        }
        Ok(())
    }

    fn attach_changed_targets(
        &mut self,
        targets: &HashMap<String, Arc<GraphTarget>>,
        reachable: &HashSet<String>,
        newly_reachable: &FxHashSet<String>,
        changed: &[String],
    ) -> Result<()> {
        for target_id in changed {
            let target = targets
                .get(target_id)
                .with_context(|| format!("target `{target_id}` vanished from graph"))?;
            if target.deferred.is_some() {
                self.deferred_ids.insert(target_id.clone());
            } else {
                self.deferred_ids.remove(target_id);
            }
            let label = self.intern_label(target_id)?;
            let uncompleted = !self.outcomes.contains_key(target_id);
            if uncompleted {
                self.dependents.entry(target_id.clone()).or_default();
            }
            self.remaining_readers.entry(target_id.clone()).or_default();
            let mut dep_count = 0;
            for dep_id in self
                .waits
                .direct_dependency_ids(target)
                .filter(|dep_id| reachable.contains(*dep_id))
            {
                *self.remaining_readers.entry(dep_id.clone()).or_default() += 1;
                if !self.outcomes.contains_key(dep_id) {
                    dep_count += 1;
                    self.dependents
                        .entry(dep_id.clone())
                        .or_default()
                        .push(label);
                }
            }
            if !target.definition_deps.is_empty() {
                let group_id = self.ensure_def_group(&target.definition_deps);
                if !self.def_groups[group_id].expanded
                    && self.def_groups[group_id].group_readers == 0
                    && !self.early.is_empty()
                    && self.def_groups[group_id]
                        .deps
                        .iter()
                        .any(|dep_id| self.early.contains_key(dep_id.as_str()))
                {
                    self.def_groups[group_id].expanded = true;
                }
                if self.def_groups[group_id].expanded {
                    for dep_id in target
                        .definition_ids()
                        .filter(|dep_id| reachable.contains(*dep_id))
                    {
                        *self.remaining_readers.entry(dep_id.clone()).or_default() += 1;
                        if !self.outcomes.contains_key(dep_id) {
                            dep_count += 1;
                            self.dependents
                                .entry(dep_id.clone())
                                .or_default()
                                .push(label);
                        }
                    }
                } else if uncompleted {
                    if self.def_groups[group_id].group_readers == 0 {
                        let deps = Arc::clone(&self.def_groups[group_id].deps);
                        let mut rem = 0;
                        for dep_id in deps
                            .iter()
                            .filter(|dep_id| reachable.contains(dep_id.as_str()))
                        {
                            *self
                                .remaining_readers
                                .entry(dep_id.to_string())
                                .or_default() += 1;
                            if !self.outcomes.contains_key(dep_id.as_str()) {
                                rem += 1;
                                self.dep_to_groups
                                    .entry(dep_id.to_string())
                                    .or_default()
                                    .push(group_id);
                            }
                        }
                        self.def_groups[group_id].remaining_deps = rem;
                    }
                    let group = &mut self.def_groups[group_id];
                    group.group_readers += 1;
                    if group.remaining_deps > 0 {
                        dep_count += 1;
                        group.members.push(label);
                    }
                }
            }
            self.remaining_deps.insert(target_id.clone(), dep_count);
            if newly_reachable.contains(target_id) {
                *self.remaining_readers.entry(target_id.clone()).or_default() += 1;
            }
        }
        Ok(())
    }

    fn rebuild_ready_queue(&mut self, changed: &[String], replaced: &[Arc<GraphTarget>]) {
        let replaced_ids = replaced
            .iter()
            .map(|target| target.label.id.as_str())
            .collect::<FxHashSet<_>>();
        let old_ready = std::mem::take(&mut self.ready);
        let mut seen = FxHashSet::with_capacity_and_hasher(
            old_ready.len().saturating_add(changed.len()),
            rustc_hash::FxBuildHasher,
        );
        for (_, _, Reverse(target_id)) in old_ready {
            if replaced_ids.contains(target_id.as_str())
                || self.outcomes.contains_key(&target_id)
                || self.remaining_deps.get(&target_id).copied() != Some(0)
                || !seen.insert(target_id.clone())
            {
                continue;
            }
            let deferred = self.deferred_ids.contains(&target_id);
            let depth = self.critical_depths.get(&target_id).copied().unwrap_or(1);
            self.ready.push((deferred, depth, Reverse(target_id)));
        }
        for target_id in changed {
            if self.outcomes.contains_key(target_id)
                || self.remaining_deps.get(target_id).copied() != Some(0)
                || !seen.insert(target_id.clone())
            {
                continue;
            }
            let deferred = self.deferred_ids.contains(target_id);
            let depth = self.critical_depths.get(target_id).copied().unwrap_or(1);
            self.ready
                .push((deferred, depth, Reverse(target_id.clone())));
        }
    }

    fn propagate_critical_depths(
        &mut self,
        targets: &HashMap<String, Arc<GraphTarget>>,
        reachable: &HashSet<String>,
        changed: &[String],
    ) {
        // `critical_depths` satisfies `depth[dep] >= depth[target] + 1` for
        // every pre-existing edge. Only edges out of `changed` (or nodes whose
        // depth actually increased) can tighten a dependency's depth. Driving
        // updates with a min-heap visits upstream nodes before downstream ones,
        // avoiding quadratic re-relaxation on reverse-ordered chains and
        // stopping as soon as a dependency already meets or exceeds the
        // propagated depth.
        let max_depth = reachable.len();
        let mut heap: BinaryHeap<Reverse<(usize, &str)>> = BinaryHeap::with_capacity(changed.len());
        let mut propagated_def_depth: FxHashMap<usize, usize> = FxHashMap::default();
        for target_id in changed {
            let direct_max = self
                .dependents
                .get(target_id)
                .into_iter()
                .flatten()
                .filter_map(|&id| self.critical_depths.get(&*self.labels[id as usize]))
                .copied()
                .max();
            let group_max = self
                .dep_to_groups
                .get(target_id)
                .into_iter()
                .flatten()
                .flat_map(|&group_id| self.def_groups[group_id].members.iter())
                .filter_map(|&id| self.critical_depths.get(&*self.labels[id as usize]))
                .copied()
                .max();
            let from_dependents = direct_max
                .into_iter()
                .chain(group_max)
                .max()
                .map_or(1, |depth| depth.saturating_add(1));
            let depth = self.critical_depths.entry(target_id.clone()).or_insert(1);
            *depth = (*depth).max(from_dependents);
            heap.push(Reverse((*depth, target_id.as_str())));
        }
        while let Some(Reverse((depth, target_id))) = heap.pop() {
            if self
                .critical_depths
                .get(target_id)
                .is_some_and(|&current| depth < current)
            {
                continue;
            }
            let next = depth.saturating_add(1);
            if next > max_depth {
                continue;
            }
            let target = &targets[target_id];
            for dep in self
                .waits
                .direct_dependency_ids(target)
                .filter(|dep_id| reachable.contains(*dep_id))
            {
                if let Some(current) = self.critical_depths.get_mut(dep) {
                    if next > *current {
                        *current = next;
                        heap.push(Reverse((next, dep.as_str())));
                    }
                } else {
                    self.critical_depths.insert(dep.clone(), next);
                    heap.push(Reverse((next, dep.as_str())));
                }
            }
            if !target.definition_deps.is_empty() {
                let ptr = Arc::as_ptr(&target.definition_deps) as usize;
                let entry = propagated_def_depth.entry(ptr).or_insert(0);
                if next > *entry {
                    *entry = next;
                    for dep in target
                        .definition_ids()
                        .filter(|dep_id| reachable.contains(*dep_id))
                    {
                        if let Some(current) = self.critical_depths.get_mut(dep) {
                            if next > *current {
                                *current = next;
                                heap.push(Reverse((next, dep.as_str())));
                            }
                        } else {
                            self.critical_depths.insert(dep.clone(), next);
                            heap.push(Reverse((next, dep.as_str())));
                        }
                    }
                }
            }
        }
    }

    /// Only an expanding graph can add new readers or need a completed
    /// producer's full result. Settled dependencies use `completed_dep_meta`.
    pub(super) fn record_settled(
        &mut self,
        target_id: &str,
        outcome: BuildOutcome,
        retain: bool,
    ) -> Result<()> {
        self.record_completion(target_id, outcome)?;
        if !retain {
            self.outcomes.remove(target_id);
        }
        Ok(())
    }

    pub(super) fn record_completion(
        &mut self,
        target_id: &str,
        mut outcome: BuildOutcome,
    ) -> Result<()> {
        self.early.remove(target_id);
        self.scheduled.remove(target_id);
        let had_layer = outcome.input_layer.is_some();
        let layer = outcome
            .input_layer
            .get_or_insert_with(|| InputLayer::whole(&outcome.available_inputs))
            .clone();
        if had_layer {
            outcome.available_inputs = BTreeMap::new();
        }
        self.completed_dep_meta.insert(
            target_id.to_string(),
            (outcome.provider.clone(), outcome.action_digest, layer),
        );
        self.outcomes.insert(target_id.to_string(), outcome);
        self.completed += 1;
        self.release_dependents(target_id, None)
    }

    /// Record target outcomes for pipelined targets that started while one or
    /// more dependencies had only published early outputs. Once the build
    /// settles, every dependency has its final provider, action digest, and
    /// input layer; if the early providers and inputs still match, the target
    /// outcome is recorded under its final settled key so the next invocation
    /// can reuse it directly.
    pub(super) fn flush_pending_outcomes(
        &mut self,
        reachable: &HashSet<String>,
        pending: &Mutex<Vec<PendingTargetOutcome>>,
        target_outcomes: &TargetOutcomes,
        resources: &Arc<ResourcePool>,
    ) {
        let mut items =
            std::mem::take(&mut *pending.lock().expect("pending outcomes lock poisoned"));
        if items.is_empty() {
            return;
        }
        // Higher critical depth means strictly upstream in the DAG, so sorting
        // descending processes every dependency before any of its dependents
        // and propagates full settled layers down transitive pipelined chains.
        items.sort_by_key(|item| {
            Reverse(
                self.critical_depths
                    .get(&item.target.label.id)
                    .copied()
                    .unwrap_or(0),
            )
        });
        for mut item in items {
            let Some((final_action_digests, final_input_layers)) =
                self.collect_settled_inputs(&item, reachable)
            else {
                continue;
            };
            let final_dep_inputs = final_input_layers.flatten_borrowed();
            let early_dep_inputs = item.early_input_layers.flatten_borrowed();
            let early_matches = early_dep_inputs.iter().all(|(path, early_input)| {
                final_dep_inputs
                    .binary_search_by_key(path, |entry| entry.0)
                    .is_ok_and(|index| {
                        let final_input = &final_dep_inputs[index].1;
                        final_input.blob_digest == early_input.blob_digest
                            && final_input.same_target == early_input.same_target
                    })
            });
            if !early_matches {
                continue;
            }
            let mut merged_available: BTreeMap<_, _> = final_dep_inputs
                .iter()
                .map(|&(path, input)| (path.to_owned(), input))
                .collect();
            for (path, input) in &item.own_added {
                merged_available.insert(path.clone(), *input);
            }
            item.outcome.available_inputs = merged_available;
            let settled_layer = InputLayer::above(&final_input_layers, item.own_added);
            if let Some(stored) = self.outcomes.get_mut(&item.target.label.id) {
                stored.available_inputs = BTreeMap::new();
                stored.input_layer = Some(Arc::clone(&settled_layer));
            }
            self.completed_dep_meta.insert(
                item.target.label.id.clone(),
                (
                    item.outcome.provider.clone(),
                    item.outcome.action_digest,
                    settled_layer,
                ),
            );
            let key = target_outcomes::key_borrowed(
                &item.analysis_key,
                &final_action_digests,
                &final_dep_inputs,
            );
            target_outcomes.record_with_inputs(
                &item.target,
                key,
                &item.observations,
                &item.declared_inputs,
                &final_dep_inputs,
                &item.outcome,
                resources,
            );
        }
    }

    fn collect_settled_inputs(
        &mut self,
        item: &PendingTargetOutcome,
        reachable: &HashSet<String>,
    ) -> Option<(Vec<(String, Digest)>, InputLayers)> {
        let mut final_providers = Vec::with_capacity(item.providers.len());
        let mut final_providers_by_role = BTreeMap::new();
        let mut final_action_digests = Vec::new();
        let mut final_layers = Vec::new();
        for dep_id in item
            .target
            .deps
            .iter()
            .filter(|dep_id| reachable.contains(*dep_id))
        {
            let (provider, digest, layer) = self.completed_dep_meta.get(dep_id)?;
            final_providers.push(provider.clone());
            final_action_digests.push((dep_id.clone(), *digest));
            final_layers.push(Arc::clone(layer));
        }
        if final_providers != item.providers {
            return None;
        }
        for (role, dep_ids) in &item.target.dependency_edges {
            if !self.waits.on_role(&item.target, role) {
                continue;
            }
            let mut role_providers = Vec::new();
            for dep_id in dep_ids.iter().filter(|dep_id| reachable.contains(*dep_id)) {
                let (provider, digest, layer) = self.completed_dep_meta.get(dep_id)?;
                role_providers.push(provider.clone());
                final_action_digests.push((dep_id.clone(), *digest));
                final_layers.push(Arc::clone(layer));
            }
            final_providers_by_role.insert(role.clone(), role_providers);
        }
        if final_providers_by_role != item.providers_by_role {
            return None;
        }
        let mut definitions = Vec::new();
        for dep_id in item
            .target
            .definition_ids()
            .filter(|dep_id| reachable.contains(*dep_id))
        {
            let (_, digest, layer) = self.completed_dep_meta.get(dep_id)?;
            final_action_digests.push((dep_id.clone(), *digest));
            definitions.push(Arc::clone(layer));
            self.definition_inputs
                .push_chunk(&mut definitions, *digest, &mut final_layers);
        }
        self.definition_inputs
            .finish(definitions, &mut final_layers);
        Some((final_action_digests, InputLayers::new(final_layers)))
    }

    pub(super) fn record_early(
        &mut self,
        event: super::super::pipeline::EarlyTarget,
        eligible: &HashSet<String>,
    ) -> Result<()> {
        if self.outcomes.contains_key(&event.target_id) {
            return Ok(());
        }
        // A target whose last reader took its outcome is no longer scheduled.
        let Some(below) = self.scheduled.get(&event.target_id) else {
            return Ok(());
        };
        let layer = InputLayer::above(below, [(event.path, event.input)]);
        self.early.insert(
            event.target_id.clone(),
            EarlyOutcome {
                provider: event.provider,
                layer,
            },
        );
        if let Some(groups) = self.dep_to_groups.get(&event.target_id).cloned() {
            for group_id in groups {
                self.expand_def_group(group_id)?;
            }
        }
        self.release_dependents(&event.target_id, Some(eligible))
    }

    /// De-compress a shared `definition_deps` group into per-target edges. Only
    /// triggered if a definition dependency emits an early output or if a graph
    /// expansion makes a previously unreachable member of the group reachable.
    fn expand_def_group(&mut self, group_id: usize) -> Result<()> {
        if self.def_groups[group_id].expanded {
            return Ok(());
        }
        self.def_groups[group_id].expanded = true;
        self.def_groups[group_id].settled_cache = None;
        let deps = Arc::clone(&self.def_groups[group_id].deps);
        let members = std::mem::take(&mut self.def_groups[group_id].members);
        let group_readers = std::mem::replace(&mut self.def_groups[group_id].group_readers, 0);
        let had_pending = self.def_groups[group_id].remaining_deps > 0;
        self.def_groups[group_id].remaining_deps = 0;

        let mut uncompleted_deps = Vec::new();
        for dep_id in deps.iter() {
            if let Some(groups) = self.dep_to_groups.get_mut(dep_id.as_str()) {
                groups.retain(|&id| id != group_id);
            }
            if self.dependents.contains_key(dep_id.as_str()) {
                uncompleted_deps.push(dep_id.as_str());
            }
            if group_readers > 0 {
                if let Some(readers) = self.remaining_readers.get_mut(dep_id.as_str()) {
                    *readers = readers
                        .checked_sub(1)
                        .with_context(|| format!("dependency `{dep_id}` had no group reader"))?
                        + group_readers;
                }
            }
        }
        if had_pending && !members.is_empty() {
            for &member in &members {
                let member_id = &self.labels[member as usize];
                let remaining = self
                    .remaining_deps
                    .get_mut(member_id.as_ref())
                    .with_context(|| format!("missing dependency count for `{member_id}`"))?;
                *remaining = *remaining - 1 + uncompleted_deps.len();
            }
            for dep_id in uncompleted_deps {
                if let Some(dependents) = self.dependents.get_mut(dep_id) {
                    dependents.extend(members.iter().copied());
                }
            }
        }
        Ok(())
    }

    fn decrement_dependent(&mut self, index: u32) -> Result<()> {
        let next_id = &self.labels[index as usize];
        let remaining = self
            .remaining_deps
            .get_mut(next_id.as_ref())
            .with_context(|| format!("missing dependency count for `{next_id}`"))?;
        *remaining -= 1;
        if *remaining == 0 {
            self.ready.push((
                self.deferred_ids.contains(next_id.as_ref()),
                self.critical_depths
                    .get(next_id.as_ref())
                    .copied()
                    .unwrap_or(1),
                Reverse(next_id.to_string()),
            ));
        }
        Ok(())
    }

    fn release_dependents(
        &mut self,
        target_id: &str,
        eligible: Option<&HashSet<String>>,
    ) -> Result<()> {
        let mut released = Vec::new();
        let next_targets = if eligible.is_none() {
            self.dependents.remove(target_id)
        } else {
            self.dependents.get(target_id).cloned()
        };
        if let Some(next_targets) = next_targets {
            for index in next_targets {
                let next_id = &self.labels[index as usize];
                if eligible.is_some_and(|eligible| !eligible.contains(next_id.as_ref()))
                    || self
                        .released
                        .get(target_id)
                        .is_some_and(|released| released.contains(next_id))
                {
                    continue;
                }
                if eligible.is_some() {
                    released.push(Arc::clone(next_id));
                }
                self.decrement_dependent(index)?;
            }
        }
        if eligible.is_none() {
            self.released.remove(target_id);
            if let Some(groups) = self.dep_to_groups.remove(target_id) {
                for group_id in groups {
                    let group = &mut self.def_groups[group_id];
                    if group.expanded || group.remaining_deps == 0 {
                        continue;
                    }
                    group.remaining_deps -= 1;
                    if group.remaining_deps == 0 {
                        let members = std::mem::take(&mut group.members);
                        for index in members {
                            self.decrement_dependent(index)?;
                        }
                    }
                }
            }
        } else if !released.is_empty() {
            self.released
                .entry(target_id.to_string())
                .or_default()
                .extend(released);
        }

        Ok(())
    }
}

fn target_matches_changed_source(
    target: &GraphTarget,
    changed_sources: &std::collections::BTreeSet<String>,
) -> bool {
    let package = target.label.package.as_str();
    for src in &target.srcs {
        let full = if package.is_empty() || src.starts_with(".struo/") {
            std::borrow::Cow::Borrowed(src.as_str())
        } else {
            std::borrow::Cow::Owned(format!("{package}/{src}"))
        };
        if changed_sources.contains(full.as_ref()) {
            return true;
        }
        if let Some(prefix) = glob_static_prefix(full.as_ref()) {
            let mut cursor = changed_sources.range(prefix.to_owned()..);
            if let Some(candidate) = cursor.next() {
                if candidate == prefix
                    || candidate
                        .strip_prefix(prefix)
                        .is_some_and(|rest| prefix.ends_with('/') || rest.starts_with('/'))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn glob_static_prefix(pattern: &str) -> Option<&str> {
    let wild = pattern.find(['*', '?', '[', '{'])?;
    let before = &pattern[..wild];
    let slash = before.rfind('/')?;
    let dir = &before[..=slash];
    (!dir.is_empty()).then_some(dir)
}

#[cfg(test)]
mod tests;
