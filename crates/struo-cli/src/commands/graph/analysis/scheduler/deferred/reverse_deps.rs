use std::collections::HashMap;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use struo_frontend::GraphTarget;

/// Compact reverse dependency index (`dep_id -> dependent_ids`) used to find
/// already-validated dependents of a deferred expansion without scanning the
/// whole graph.
///
/// Targets emitted by deferred expansions share identical `definition_deps`
/// `Arc` lists with hundreds of producers. Instead of flattening those lists
/// into `targets × producers` edges, each distinct `definition_deps` `Arc` is
/// indexed once as a bipartite node (`dep -> group -> owners`), while direct
/// `deps` and `dependency_edges` are indexed per target.
#[derive(Default)]
pub(super) struct ReverseDepIndex {
    names: Vec<Arc<str>>,
    ids: FxHashMap<Arc<str>, u32>,
    direct_dependents: Vec<Vec<u32>>,
    dep_def_groups: Vec<Vec<u32>>,
    def_groups: Vec<DefGroup>,
    def_group_ids: FxHashMap<usize, u32>,
}

struct DefGroup {
    /// Holds the shared `Arc` alive so its address stays unique for the
    /// lifetime of the index and cannot be reused after a drop.
    _keep_alive: Arc<Vec<Arc<String>>>,
    owners: Vec<u32>,
}

impl ReverseDepIndex {
    pub(super) fn from_targets(targets: &HashMap<String, Arc<GraphTarget>>) -> Self {
        let mut index = Self::default();
        index.names.reserve(targets.len());
        index.ids.reserve(targets.len());
        index.direct_dependents.reserve(targets.len());
        index.dep_def_groups.reserve(targets.len());
        let mut new_deps = Vec::new();
        let mut old_deps = Vec::new();
        for (id, target) in targets {
            index.record_target_with_scratch(id, target, None, &mut new_deps, &mut old_deps);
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
        self.direct_dependents.push(Vec::new());
        self.dep_def_groups.push(Vec::new());
        self.ids.insert(name, idx);
        idx
    }

    fn intern_def_group(&mut self, def_deps: &Arc<Vec<Arc<String>>>) -> u32 {
        let ptr = Arc::as_ptr(def_deps) as usize;
        if let Some(&group_id) = self.def_group_ids.get(&ptr) {
            return group_id;
        }
        let group_id = u32::try_from(self.def_groups.len()).expect("def group count exceeds u32");
        self.def_groups.push(DefGroup {
            _keep_alive: Arc::clone(def_deps),
            owners: Vec::new(),
        });
        self.def_group_ids.insert(ptr, group_id);
        let mut dep_ids = Vec::with_capacity(def_deps.len());
        for dep in def_deps.iter() {
            dep_ids.push(self.intern(dep.as_str()));
        }
        dep_ids.sort_unstable();
        dep_ids.dedup();
        for dep in dep_ids {
            self.dep_def_groups[dep as usize].push(group_id);
        }
        group_id
    }

    fn collect_direct_dep_ids(&mut self, target: &GraphTarget, out: &mut Vec<u32>) {
        out.clear();
        for dep in target
            .deps
            .iter()
            .chain(target.dependency_edges.values().flatten())
        {
            out.push(self.intern(dep));
        }
        out.sort_unstable();
        out.dedup();
    }

    pub(super) fn record_target_with_scratch(
        &mut self,
        id: &str,
        target: &GraphTarget,
        previous: Option<&GraphTarget>,
        new_deps: &mut Vec<u32>,
        old_deps: &mut Vec<u32>,
    ) {
        let owner = self.intern(id);
        self.collect_direct_dep_ids(target, new_deps);
        if let Some(previous) = previous {
            old_deps.clear();
            for dep in previous
                .deps
                .iter()
                .chain(previous.dependency_edges.values().flatten())
            {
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
                        let list = &mut self.direct_dependents[old_deps[i] as usize];
                        if let Some(pos) = list.iter().position(|&entry| entry == owner) {
                            list.swap_remove(pos);
                        }
                        i += 1;
                    }
                    std::cmp::Ordering::Greater => {
                        self.direct_dependents[new_deps[j] as usize].push(owner);
                        j += 1;
                    }
                }
            }
            for &dep in &old_deps[i..] {
                let list = &mut self.direct_dependents[dep as usize];
                if let Some(pos) = list.iter().position(|&entry| entry == owner) {
                    list.swap_remove(pos);
                }
            }
            for &dep in &new_deps[j..] {
                self.direct_dependents[dep as usize].push(owner);
            }

            let prev_empty = previous.definition_deps.is_empty();
            let next_empty = target.definition_deps.is_empty();
            if prev_empty && next_empty {
                return;
            }
            if !prev_empty
                && !next_empty
                && Arc::ptr_eq(&previous.definition_deps, &target.definition_deps)
            {
                return;
            }
            if !prev_empty {
                let prev_ptr = Arc::as_ptr(&previous.definition_deps) as usize;
                if let Some(&group_id) = self.def_group_ids.get(&prev_ptr) {
                    let owners = &mut self.def_groups[group_id as usize].owners;
                    if let Some(pos) = owners.iter().position(|&entry| entry == owner) {
                        owners.swap_remove(pos);
                    }
                }
            }
            if !next_empty {
                let group_id = self.intern_def_group(&target.definition_deps);
                self.def_groups[group_id as usize].owners.push(owner);
            }
        } else {
            for &dep in new_deps.iter() {
                self.direct_dependents[dep as usize].push(owner);
            }
            if !target.definition_deps.is_empty() {
                let group_id = self.intern_def_group(&target.definition_deps);
                self.def_groups[group_id as usize].owners.push(owner);
            }
        }
    }

    /// Invoke `visit` once for each unique target that depends on any target in
    /// `dep_ids` (via direct `deps`, `dependency_edges`, or `definition_deps`).
    pub(super) fn visit_dependents_of<'a>(
        &self,
        dep_ids: impl IntoIterator<Item = &'a str>,
        mut visit: impl FnMut(&str),
    ) {
        let mut seen_owners = FxHashSet::default();
        let mut seen_groups = FxHashSet::default();
        for dep_id in dep_ids {
            let Some(&node_idx) = self.ids.get(dep_id) else {
                continue;
            };
            for &owner in &self.direct_dependents[node_idx as usize] {
                if seen_owners.insert(owner) {
                    visit(&self.names[owner as usize]);
                }
            }
            for &group_id in &self.dep_def_groups[node_idx as usize] {
                if !seen_groups.insert(group_id) {
                    continue;
                }
                for &owner in &self.def_groups[group_id as usize].owners {
                    if seen_owners.insert(owner) {
                        visit(&self.names[owner as usize]);
                    }
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn dependents_of_names(&self, dep_id: &str) -> Vec<String> {
        let mut names = Vec::new();
        self.visit_dependents_of(std::iter::once(dep_id), |name| names.push(name.to_owned()));
        names.sort();
        names
    }
}
