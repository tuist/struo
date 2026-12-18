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
use super::ranking::critical_depths;
use super::BuildOutcome;

mod inputs;

pub(in super::super) struct DependencyInputs {
    pub providers: Vec<SharedProvider>,
    pub providers_by_role: BTreeMap<String, Vec<SharedProvider>>,
    pub action_digests: Vec<(String, Digest)>,
    /// What the dependencies make available, flattened by the task that
    /// builds the target instead of on the scheduler's thread.
    pub input_layers: InputLayers,
    pub early_dependencies: bool,
}

struct EarlyOutcome {
    provider: SharedProvider,
    layer: Arc<InputLayer>,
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

    /// The dependencies `target` waits for before it builds.
    pub(in super::super) fn dependency_ids<'a>(
        &'a self,
        target: &'a GraphTarget,
    ) -> impl Iterator<Item = &'a String> {
        target
            .deps
            .iter()
            .chain(
                target
                    .dependency_edges
                    .iter()
                    .filter(move |(role, _)| self.on_role(target, role))
                    .flat_map(|(_, ids)| ids),
            )
            .chain(target.definition_ids())
    }
}

pub(super) struct BuildState {
    waits: Waits,
    remaining_deps: FxHashMap<String, usize>,
    labels: Vec<Arc<str>>,
    dependents: FxHashMap<String, Vec<u32>>,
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
    pub(super) fn new(
        targets: &HashMap<String, Arc<GraphTarget>>,
        reachable: &HashSet<String>,
        retained: &HashSet<String>,
        outcomes: HashMap<String, BuildOutcome>,
        waits: Waits,
    ) -> Result<Self> {
        let mut labels = Vec::with_capacity(reachable.len());
        let mut dependents: FxHashMap<String, Vec<u32>> = reachable
            .iter()
            .map(|id| (id.clone(), Vec::new()))
            .collect();
        let mut remaining_deps = FxHashMap::default();
        for target_id in reachable {
            let target = targets
                .get(target_id)
                .with_context(|| format!("target `{target_id}` vanished from graph"))?;
            let label = u32::try_from(labels.len())?;
            labels.push(Arc::from(target_id.as_str()));
            let mut dep_count = 0;
            for dep_id in waits.dependency_ids(target) {
                let Some(dependents) = dependents.get_mut(dep_id) else {
                    continue;
                };
                dep_count += usize::from(!outcomes.contains_key(dep_id));
                dependents.push(label);
            }
            remaining_deps.insert(target_id.clone(), dep_count);
        }

        let mut remaining_readers = dependents
            .iter()
            .map(|(target_id, deps)| (target_id.clone(), deps.len()))
            .collect::<FxHashMap<_, _>>();
        let critical_depths =
            critical_depths(&remaining_readers, |id| waits.dependency_ids(&targets[id]))?;
        for target_id in retained {
            *remaining_readers.entry(target_id.clone()).or_default() += 1;
        }

        let deferred_ids = reachable
            .iter()
            .filter(|id| {
                targets
                    .get(*id)
                    .is_some_and(|target| target.deferred.is_some())
            })
            .cloned()
            .collect::<FxHashSet<_>>();
        let ready = remaining_deps
            .iter()
            .filter(|(id, count)| **count == 0 && !outcomes.contains_key(*id))
            .map(|(target_id, _)| {
                (
                    deferred_ids.contains(target_id),
                    critical_depths.get(target_id).copied().unwrap_or(1),
                    Reverse(target_id.clone()),
                )
            })
            .collect();

        let completed_dep_meta = outcomes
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
            .collect();

        Ok(Self {
            waits,
            remaining_deps,
            labels,
            dependents,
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
        let mut queue = Vec::new();
        let mut boosted = FxHashSet::default();
        for target_id in reachable {
            let Some(target) = targets.get(target_id) else {
                continue;
            };
            if target_matches_changed_source(target, changed_sources)
                && boosted.insert(target_id.clone())
            {
                queue.push(target_id.clone());
            }
        }
        if boosted.is_empty() {
            return;
        }
        // Only boost when the edit touches a narrow slice of the graph; when
        // every target is affected, the base critical depth is already optimal.
        while let Some(target_id) = queue.pop() {
            let Some(target) = targets.get(&target_id) else {
                continue;
            };
            for dep_id in self.waits.dependency_ids(target) {
                if reachable.contains(dep_id) && boosted.insert(dep_id.clone()) {
                    queue.push(dep_id.clone());
                }
            }
        }
        if boosted.len() >= reachable.len() {
            return;
        }
        let bump = self
            .critical_depths
            .values()
            .copied()
            .max()
            .unwrap_or(1)
            .saturating_add(1);
        for target_id in &boosted {
            if let Some(depth) = self.critical_depths.get_mut(target_id) {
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
        let replaced_ids = replaced
            .iter()
            .map(|target| target.label.id.as_str())
            .collect::<FxHashSet<_>>();
        let mut stale = FxHashSet::default();
        for previous in replaced {
            anyhow::ensure!(
                !self.outcomes.contains_key(&previous.label.id),
                "replaced target `{}` already completed",
                previous.label.id
            );
            self.remaining_deps.remove(&previous.label.id);
            stale.extend(self.waits.dependency_ids(previous).map(String::as_str));
        }
        let single_replaced = (replaced_ids.len() == 1)
            .then(|| replaced_ids.iter().next().copied())
            .flatten();
        for dep_id in stale {
            let Some(dependents) = self.dependents.get_mut(dep_id) else {
                continue;
            };
            let before = dependents.len();
            if let Some(single) = single_replaced {
                dependents.retain(|&id| &*self.labels[id as usize] != single);
            } else {
                dependents.retain(|&id| !replaced_ids.contains(&*self.labels[id as usize]));
            }
            let removed = before - dependents.len();
            if removed > 0 {
                let readers = self
                    .remaining_readers
                    .get_mut(dep_id)
                    .with_context(|| format!("missing reader count for `{dep_id}`"))?;
                *readers = readers
                    .checked_sub(removed)
                    .with_context(|| format!("dependency `{dep_id}` was already read"))?;
            }
        }

        for target_id in changed {
            let target = targets
                .get(target_id)
                .with_context(|| format!("target `{target_id}` vanished from graph"))?;
            if target.deferred.is_some() {
                self.deferred_ids.insert(target_id.clone());
            } else {
                self.deferred_ids.remove(target_id);
            }
            let label = u32::try_from(self.labels.len())?;
            self.labels.push(Arc::from(target_id.as_str()));
            self.dependents.entry(target_id.clone()).or_default();
            self.remaining_readers.entry(target_id.clone()).or_default();
            let mut dep_count = 0;
            for dep_id in self
                .waits
                .dependency_ids(target)
                .filter(|dep_id| reachable.contains(*dep_id))
            {
                dep_count += usize::from(!self.outcomes.contains_key(dep_id));
                self.dependents
                    .entry(dep_id.clone())
                    .or_default()
                    .push(label);
                *self.remaining_readers.entry(dep_id.clone()).or_default() += 1;
            }
            self.remaining_deps.insert(target_id.clone(), dep_count);
            if newly_reachable.contains(target_id) {
                *self.remaining_readers.entry(target_id.clone()).or_default() += 1;
            }
        }

        self.propagate_critical_depths(targets, reachable, changed);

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
        Ok(())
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
        for target_id in changed {
            let from_dependents = self
                .dependents
                .get(target_id)
                .into_iter()
                .flatten()
                .filter_map(|&id| self.critical_depths.get(&*self.labels[id as usize]))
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
            for dep in self
                .waits
                .dependency_ids(&targets[target_id])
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

    /// Only an expanding graph can add new readers or need a completed
    /// producer's full result. Settled dependencies use `completed_dep_meta`.
    pub(super) fn record_settled(
        &mut self,
        target_id: &str,
        outcome: BuildOutcome,
        retain: bool,
    ) -> Result<()> {
        self.record_completion(target_id, outcome)?;
        self.dependents.remove(target_id);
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
    #[allow(clippy::too_many_lines)]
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
            let mut final_providers = Vec::with_capacity(item.providers.len());
            let mut final_providers_by_role = BTreeMap::new();
            let mut final_action_digests = Vec::new();
            let mut final_layers = Vec::new();
            let mut complete = true;
            for dep_id in item
                .target
                .deps
                .iter()
                .filter(|dep_id| reachable.contains(*dep_id))
            {
                let Some((provider, digest, layer)) = self.completed_dep_meta.get(dep_id) else {
                    complete = false;
                    break;
                };
                final_providers.push(provider.clone());
                final_action_digests.push((dep_id.clone(), *digest));
                final_layers.push(Arc::clone(layer));
            }
            if !complete {
                continue;
            }
            for (role, dep_ids) in &item.target.dependency_edges {
                if !self.waits.on_role(&item.target, role) {
                    continue;
                }
                let mut role_providers = Vec::new();
                for dep_id in dep_ids.iter().filter(|dep_id| reachable.contains(*dep_id)) {
                    let Some((provider, digest, layer)) = self.completed_dep_meta.get(dep_id)
                    else {
                        complete = false;
                        break;
                    };
                    role_providers.push(provider.clone());
                    final_action_digests.push((dep_id.clone(), *digest));
                    final_layers.push(Arc::clone(layer));
                }
                if !complete {
                    break;
                }
                final_providers_by_role.insert(role.clone(), role_providers);
            }
            if !complete {
                continue;
            }
            let mut definitions = Vec::new();
            for dep_id in item
                .target
                .definition_ids()
                .filter(|dep_id| reachable.contains(*dep_id))
            {
                let Some((_, digest, layer)) = self.completed_dep_meta.get(dep_id) else {
                    complete = false;
                    break;
                };
                final_action_digests.push((dep_id.clone(), *digest));
                definitions.push(Arc::clone(layer));
                self.definition_inputs
                    .push_chunk(&mut definitions, *digest, &mut final_layers);
            }
            self.definition_inputs
                .finish(definitions, &mut final_layers);
            if !complete
                || final_providers != item.providers
                || final_providers_by_role != item.providers_by_role
            {
                continue;
            }
            let final_input_layers = InputLayers::new(final_layers);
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
        self.release_dependents(&event.target_id, Some(eligible))
    }

    fn release_dependents(
        &mut self,
        target_id: &str,
        eligible: Option<&HashSet<String>>,
    ) -> Result<()> {
        let mut released = Vec::new();
        if let Some(next_targets) = self.dependents.get(target_id) {
            for &index in next_targets {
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
            }
        }
        if eligible.is_none() {
            self.released.remove(target_id);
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
