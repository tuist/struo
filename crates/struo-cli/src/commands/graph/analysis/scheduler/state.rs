use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result};
use rustc_hash::{FxHashMap, FxHashSet};
use struo_cas::Digest;
use struo_frontend::analysis::SharedProvider;
use struo_frontend::GraphTarget;

use super::super::input_layers::{InputLayer, InputLayers};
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
pub(in super::super) struct Waits(Arc<HashSet<(String, String)>>);

impl Waits {
    pub(in super::super) fn new(roles: HashSet<(String, String)>) -> Self {
        Self(Arc::new(roles))
    }

    fn on_role(&self, target: &GraphTarget, role: &str) -> bool {
        self.0.is_empty() || !self.0.contains(&(target.kind.clone(), role.to_owned()))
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
            .chain(&target.definition_deps)
    }
}

pub(super) struct BuildState {
    waits: Waits,
    remaining_deps: FxHashMap<String, usize>,
    dependents: FxHashMap<String, Vec<Arc<str>>>,
    critical_depths: FxHashMap<String, usize>,
    remaining_readers: FxHashMap<String, usize>,
    early: FxHashMap<String, EarlyOutcome>,
    /// The layers each unfinished target was scheduled with, which its early
    /// output is placed on.
    scheduled: FxHashMap<String, InputLayers>,
    incomplete_dependencies: FxHashSet<String>,
    released: FxHashMap<String, FxHashSet<Arc<str>>>,
    pub(super) ready: BinaryHeap<(usize, Reverse<String>)>,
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
        let mut dependents: FxHashMap<String, Vec<Arc<str>>> = reachable
            .iter()
            .map(|id| (id.clone(), Vec::new()))
            .collect();
        let mut remaining_deps = FxHashMap::default();
        for target_id in reachable {
            let target = targets
                .get(target_id)
                .with_context(|| format!("target `{target_id}` vanished from graph"))?;
            let label: Arc<str> = Arc::from(target_id.as_str());
            let mut dep_count = 0;
            for dep_id in waits
                .dependency_ids(target)
                .filter(|dep_id| reachable.contains(*dep_id))
            {
                dep_count += usize::from(!outcomes.contains_key(dep_id));
                dependents
                    .get_mut(dep_id)
                    .expect("dependency is reachable")
                    .push(Arc::clone(&label));
            }
            remaining_deps.insert(target_id.clone(), dep_count);
        }

        let mut remaining_readers = dependents
            .iter()
            .map(|(target_id, deps)| (target_id.clone(), deps.len()))
            .collect::<FxHashMap<_, _>>();
        for target_id in retained {
            *remaining_readers.entry(target_id.clone()).or_default() += 1;
        }

        let critical_depths = critical_depths(reachable, &dependents)?;
        let ready = remaining_deps
            .iter()
            .filter(|(id, count)| **count == 0 && !outcomes.contains_key(*id))
            .map(|(target_id, _)| {
                (
                    critical_depths.get(target_id).copied().unwrap_or(1),
                    Reverse(target_id.clone()),
                )
            })
            .collect();

        Ok(Self {
            waits,
            remaining_deps,
            dependents,
            critical_depths,
            remaining_readers,
            early: FxHashMap::default(),
            scheduled: FxHashMap::default(),
            incomplete_dependencies: FxHashSet::default(),
            released: FxHashMap::default(),
            ready,
            completed: outcomes.len(),
            outcomes,
        })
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
        previously_reachable: &HashSet<String>,
        changed: &[String],
        replaced: &[Arc<GraphTarget>],
    ) -> Result<()> {
        let replaced_ids = replaced
            .iter()
            .map(|target| target.label.id.as_str())
            .collect::<HashSet<_>>();
        let mut stale = HashSet::new();
        for previous in replaced {
            anyhow::ensure!(
                !self.outcomes.contains_key(&previous.label.id),
                "replaced target `{}` already completed",
                previous.label.id
            );
            self.remaining_deps.remove(&previous.label.id);
            stale.extend(self.waits.dependency_ids(previous).map(String::as_str));
        }
        for dep_id in stale {
            let Some(dependents) = self.dependents.get_mut(dep_id) else {
                continue;
            };
            let before = dependents.len();
            dependents.retain(|id| !replaced_ids.contains(&**id));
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
            let label: Arc<str> = Arc::from(target_id.as_str());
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
                    .push(Arc::clone(&label));
                *self.remaining_readers.entry(dep_id.clone()).or_default() += 1;
            }
            self.remaining_deps.insert(target_id.clone(), dep_count);
            if !previously_reachable.contains(target_id) {
                *self.remaining_readers.entry(target_id.clone()).or_default() += 1;
            }
        }

        let mut pending = Vec::with_capacity(changed.len());
        for target_id in changed {
            let from_dependents = self
                .dependents
                .get(target_id)
                .into_iter()
                .flatten()
                .filter_map(|id| self.critical_depths.get(&**id))
                .max()
                .map_or(1, |depth| depth.saturating_add(1));
            let depth = self.critical_depths.entry(target_id.clone()).or_insert(1);
            *depth = (*depth).max(from_dependents);
            pending.push(target_id.as_str());
        }
        while let Some(target_id) = pending.pop() {
            let next = self.critical_depths[target_id].saturating_add(1);
            for dep_id in self
                .waits
                .dependency_ids(&targets[target_id])
                .filter(|dep_id| reachable.contains(*dep_id))
            {
                let depth = self.critical_depths.entry(dep_id.clone()).or_insert(0);
                if *depth < next {
                    *depth = next;
                    pending.push(dep_id);
                }
            }
        }

        self.ready = self
            .remaining_deps
            .iter()
            .filter(|(id, count)| **count == 0 && !self.outcomes.contains_key(*id))
            .map(|(target_id, _)| {
                (
                    self.critical_depths.get(target_id).copied().unwrap_or(1),
                    Reverse(target_id.clone()),
                )
            })
            .collect();
        Ok(())
    }

    pub(super) fn record_completion(
        &mut self,
        target_id: &str,
        outcome: BuildOutcome,
    ) -> Result<()> {
        self.early.remove(target_id);
        self.scheduled.remove(target_id);
        self.outcomes.insert(target_id.to_string(), outcome);
        self.completed += 1;
        self.release_dependents(target_id, None)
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
            for next_id in next_targets {
                if eligible.is_some_and(|eligible| !eligible.contains(next_id.as_ref()))
                    || self
                        .released
                        .get(target_id)
                        .is_some_and(|released| released.contains(next_id))
                {
                    continue;
                }
                released.push(Arc::clone(next_id));
                let remaining = self
                    .remaining_deps
                    .get_mut(next_id.as_ref())
                    .with_context(|| format!("missing dependency count for `{next_id}`"))?;
                *remaining -= 1;
                if *remaining == 0 {
                    self.ready.push((
                        self.critical_depths
                            .get(next_id.as_ref())
                            .copied()
                            .unwrap_or(1),
                        Reverse(next_id.to_string()),
                    ));
                }
            }
        }
        if !released.is_empty() {
            self.released
                .entry(target_id.to_string())
                .or_default()
                .extend(released);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests;
