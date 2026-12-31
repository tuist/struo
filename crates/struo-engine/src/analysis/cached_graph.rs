use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use struo_frontend::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};
use struo_frontend::{GraphTarget, TargetLabel};

mod json_pool;
use json_pool::{JsonPool, PoolEncoder, PoolVal};

pub(super) const MAX_BYTES: u64 = 16 * 1024 * 1024;
pub(super) const MEMORY_BYTES: u64 = MAX_BYTES * 16;
pub(super) const DEFINITION_MEMORY_BYTES: u64 = MEMORY_BYTES / 2;

#[derive(Deserialize, Serialize)]
pub(super) struct CachedGraph {
    targets: Vec<CachedTarget>,
    expansions: Vec<CachedExpansion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    common_definitions: Vec<usize>,
    definitions: Vec<Vec<usize>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    string_lists: Vec<Vec<usize>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    read_maps: Vec<Vec<(usize, usize)>>,
    #[serde(default)]
    pool: JsonPool,
}

#[derive(Deserialize, Serialize)]
struct CachedTarget {
    target: GraphTarget,
    expansion: Option<usize>,
    definition: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deps: Option<usize>,
    /// Kept beside the target because `GraphTarget` never serializes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generated_by: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct CachedExpansion {
    owner: TargetLabel,
    request: DeferredGraph,
    args: PoolVal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read: Option<usize>,
}

/// Stores each distinct list once. Resolvers can give every target the same
/// long dependency list and every request the same producers to wait on and read.
#[derive(Default)]
pub(super) struct ListTables {
    pub(super) string_lists: Vec<Vec<usize>>,
    pub(super) read_maps: Vec<Vec<(usize, usize)>>,
    string_list_ids: HashMap<Vec<usize>, usize>,
    read_map_ids: HashMap<Vec<(usize, usize)>, usize>,
}

impl ListTables {
    pub(super) fn list_with(
        &mut self,
        values: &[String],
        mut intern_str: impl FnMut(&str) -> usize,
    ) -> usize {
        let interned = values.iter().map(|value| intern_str(value)).collect();
        intern(&mut self.string_lists, &mut self.string_list_ids, interned)
    }

    pub(super) fn read_map_with(
        &mut self,
        read: &BTreeMap<String, Vec<String>>,
        mut intern_str: impl FnMut(&str) -> usize,
    ) -> usize {
        let entries = read
            .iter()
            .map(|(producer, patterns)| {
                let key = intern_str(producer);
                let list = self.list_with(patterns, &mut intern_str);
                (key, list)
            })
            .collect();
        intern(&mut self.read_maps, &mut self.read_map_ids, entries)
    }

    fn list(&mut self, pool: &mut PoolEncoder, values: &[String]) -> usize {
        self.list_with(values, |value| pool.intern_str(value))
    }

    fn read_map(&mut self, pool: &mut PoolEncoder, read: &BTreeMap<String, Vec<String>>) -> usize {
        self.read_map_with(read, |value| pool.intern_str(value))
    }
}

fn intern<T: Clone + Eq + Hash>(
    table: &mut Vec<T>,
    ids: &mut HashMap<T, usize>,
    value: T,
) -> usize {
    *ids.entry(value).or_insert_with_key(|value| {
        table.push(value.clone());
        table.len() - 1
    })
}

pub(super) fn string_list(lists: &[Vec<usize>], strings: &[String], index: usize) -> Vec<String> {
    lists[index]
        .iter()
        .map(|&value| strings[value].clone())
        .collect()
}

pub(super) fn string_list_bytes(lists: &[Vec<usize>], strings: &[String]) -> Option<Vec<u64>> {
    lists
        .iter()
        .map(|list| {
            list.iter().try_fold(0_u64, |bytes, &index| {
                bytes
                    .checked_add(size_of::<String>() as u64)?
                    .checked_add(strings.get(index)?.len() as u64)
            })
        })
        .collect()
}

impl CachedGraph {
    pub(super) fn encode<'a>(targets: impl IntoIterator<Item = &'a GraphTarget>) -> Self {
        let mut result_targets = Vec::new();
        let mut raw_expansions: Vec<Arc<DeferredExpansion>> = Vec::new();
        let mut result_expansions = Vec::new();
        let mut result_definitions = Vec::new();
        let mut lists = ListTables::default();
        let mut pool = PoolEncoder::default();
        let mut pointers = HashMap::new();
        let mut definitions = HashMap::new();
        for target in targets {
            let expansion = target.deferred.as_ref().map(|value| {
                *pointers.entry(Arc::as_ptr(value)).or_insert_with(|| {
                    if let Some(index) = raw_expansions.iter().position(|entry| entry == value) {
                        index
                    } else {
                        let args = pool
                            .intern_deferred_args(&value.request.args)
                            .expect("canonical deferred arguments");
                        let after = (!value.request.after.is_empty())
                            .then(|| lists.list(&mut pool, &value.request.after));
                        let read = (!value.request.read.is_empty())
                            .then(|| lists.read_map(&mut pool, &value.request.read));
                        let request = DeferredGraph {
                            key: value.request.key.clone(),
                            after: Vec::new(),
                            after_any: value.request.after_any,
                            fallback: value.request.fallback.clone(),
                            implementation: value.request.implementation.clone(),
                            promises: value.request.promises.clone(),
                            build_deps: value.request.build_deps.clone(),
                            selectors: value.request.selectors.clone(),
                            args: DeferredArgs::default(),
                            read: BTreeMap::new(),
                            read_if_contains: value.request.read_if_contains.clone(),
                            follow_directory_links: value.request.follow_directory_links,
                        };
                        raw_expansions.push(value.clone());
                        result_expansions.push(CachedExpansion {
                            owner: value.owner.clone(),
                            request,
                            args,
                            after,
                            read,
                        });
                        result_expansions.len() - 1
                    }
                })
            });
            let definition = (!target.definition_deps.is_empty()).then(|| {
                *definitions
                    .entry(target.definition_deps.as_slice())
                    .or_insert_with(|| {
                        let interned = target
                            .definition_deps
                            .iter()
                            .map(|dep| pool.intern_str(dep))
                            .collect();
                        result_definitions.push(interned);
                        result_definitions.len() - 1
                    })
            });
            let deps = (!target.deps.is_empty()).then(|| lists.list(&mut pool, &target.deps));
            result_targets.push(CachedTarget {
                target: GraphTarget {
                    label: target.label.clone(),
                    kind: target.kind.clone(),
                    deps: Vec::new(),
                    dependency_edges: target.dependency_edges.clone(),
                    definition_deps: Arc::default(),
                    generated_by: None,
                    srcs: target.srcs.clone(),
                    visibility: target.visibility.clone(),
                    unmet_compatibility: target.unmet_compatibility.clone(),
                    exec_properties: target.exec_properties.clone(),
                    attrs: target.attrs.clone(),
                    verbs: target.verbs.clone(),
                    providers: target.providers.clone(),
                    tools: target.tools.clone(),
                    diagnostics: target.diagnostics.clone(),
                    deferred: None,
                },
                expansion,
                definition,
                deps,
                generated_by: target.generated_by.clone(),
            });
        }
        let pool = pool.finish();
        let common_definitions = factor_common_definitions(&mut result_definitions, &pool.strings);
        Self {
            targets: result_targets,
            expansions: result_expansions,
            common_definitions,
            definitions: result_definitions,
            string_lists: lists.string_lists,
            read_maps: lists.read_maps,
            pool,
        }
    }

    /// The encoding a derivation key hashes. It leaves out which seed
    /// generated each target: loading paths that do not record it must find
    /// the same stored graph as those that do.
    pub(super) fn encode_definitions<'a>(
        targets: impl IntoIterator<Item = &'a GraphTarget>,
    ) -> Self {
        let mut encoded = Self::encode(targets);
        for target in &mut encoded.targets {
            target.generated_by = None;
        }
        encoded
    }

    pub(super) fn decode(self) -> Option<Vec<GraphTarget>> {
        let validated_pool = self.pool.validate(MEMORY_BYTES)?;
        let mut expansion_bytes = 0_u64;
        for entry in &self.expansions {
            if !entry.request.args.is_null() {
                return None;
            }
            expansion_bytes =
                expansion_bytes.checked_add(validated_pool.value_bytes(&entry.args)?)?;
            if expansion_bytes > MEMORY_BYTES {
                return None;
            }
        }
        self.validate_lists()?;
        let mut referenced_definitions = vec![false; self.definitions.len()];
        for entry in &self.targets {
            if entry.target.deferred.is_some() || !entry.target.definition_deps.is_empty() {
                return None;
            }
            if let Some(index) = entry.expansion {
                self.expansions.get(index)?;
            }
            if let Some(index) = entry.definition {
                *referenced_definitions.get_mut(index)? = true;
            }
        }
        self.validate_definitions()?;
        let string_list = |index| string_list(&self.string_lists, &self.pool.strings, index);
        let mut scratch = Vec::new();
        let expansions = self
            .expansions
            .iter()
            .map(|entry| {
                let mut request = entry.request.clone();
                request.args = validated_pool.decode_deferred_args(&entry.args, &mut scratch)?;
                if let Some(index) = entry.after {
                    request.after = string_list(index);
                }
                if let Some(index) = entry.read {
                    request.read = self.read_maps[index]
                        .iter()
                        .map(|&(key, list)| (self.pool.strings[key].clone(), string_list(list)))
                        .collect();
                }
                Some(Arc::new(DeferredExpansion {
                    owner: entry.owner.clone(),
                    request,
                }))
            })
            .collect::<Option<Vec<_>>>()?;
        let targets = self
            .targets
            .into_iter()
            .map(|mut entry| {
                if let Some(index) = entry.deps {
                    entry.target.deps = string_list(index);
                }
                entry
            })
            .collect::<Vec<_>>();
        let strings: Vec<_> = self.pool.strings.into_iter().map(Arc::new).collect();
        let definitions = self
            .definitions
            .iter()
            .zip(referenced_definitions)
            .map(|(values, referenced)| {
                if !referenced {
                    return Some(Arc::default());
                }
                if self.common_definitions.is_empty() {
                    values
                        .iter()
                        .map(|&index| strings.get(index).cloned())
                        .collect::<Option<Vec<_>>>()
                        .map(Arc::new)
                } else {
                    merge_sorted_definitions(&self.common_definitions, values, &strings)
                        .map(Arc::new)
                }
            })
            .collect::<Option<Vec<_>>>()?;
        Some(
            targets
                .into_iter()
                .map(|entry| {
                    let mut target = entry.target;
                    target.generated_by = entry.generated_by;
                    target.deferred = entry.expansion.map(|index| expansions[index].clone());
                    target.definition_deps = entry
                        .definition
                        .map_or_default(|index| definitions[index].clone());
                    target
                })
                .collect(),
        )
    }

    // Each reference to a shared list materializes its own copy, so count
    // every reference against the budget.
    fn validate_lists(&self) -> Option<()> {
        let list_bytes = string_list_bytes(&self.string_lists, &self.pool.strings)?;
        let mut materialized = 0_u64;
        let mut charge = |index: usize| -> Option<()> {
            materialized = materialized.checked_add(*list_bytes.get(index)?)?;
            (materialized <= MEMORY_BYTES).then_some(())
        };
        for entry in &self.expansions {
            if entry.after.is_some() && !entry.request.after.is_empty()
                || entry.read.is_some() && !entry.request.read.is_empty()
            {
                return None;
            }
            if let Some(index) = entry.after {
                charge(index)?;
            }
            if let Some(index) = entry.read {
                for &(key, list) in self.read_maps.get(index)? {
                    self.pool.strings.get(key)?;
                    charge(list)?;
                }
            }
        }
        for entry in &self.targets {
            if let Some(index) = entry.deps {
                if !entry.target.deps.is_empty() {
                    return None;
                }
                charge(index)?;
            }
        }
        Some(())
    }

    fn validate_definitions(&self) -> Option<()> {
        let mut common_entry_bytes = 0_u64;
        if !self.common_definitions.is_empty() {
            let mut prev: Option<&str> = None;
            for &string_index in &self.common_definitions {
                let value = self.pool.strings.get(string_index)?;
                if prev.is_some_and(|before| before >= value.as_str()) {
                    return None;
                }
                prev = Some(value.as_str());
                common_entry_bytes = common_entry_bytes
                    .checked_add(size_of::<String>() as u64)?
                    .checked_add(value.len() as u64)?;
                if common_entry_bytes > DEFINITION_MEMORY_BYTES {
                    return None;
                }
            }
        }
        // Targets share each decoded list, so memory grows with the unique
        // lists, not with how many targets reference them.
        let mut definition_bytes = 0_u64;
        for values in &self.definitions {
            definition_bytes = definition_bytes
                .checked_add(size_of::<Vec<String>>() as u64)?
                .checked_add(common_entry_bytes)?;
            if definition_bytes > DEFINITION_MEMORY_BYTES {
                return None;
            }
            let mut prev: Option<&str> = None;
            for &string_index in values {
                let value = self.pool.strings.get(string_index)?;
                if !self.common_definitions.is_empty() {
                    if prev.is_some_and(|before| before >= value.as_str()) {
                        return None;
                    }
                    prev = Some(value.as_str());
                }
                definition_bytes = definition_bytes
                    .checked_add(size_of::<String>() as u64)?
                    .checked_add(value.len() as u64)?;
                if definition_bytes > DEFINITION_MEMORY_BYTES {
                    return None;
                }
            }
        }
        Some(())
    }
}

fn factor_common_definitions(definitions: &mut [Vec<usize>], strings: &[String]) -> Vec<usize> {
    if definitions.len() < 2 {
        return Vec::new();
    }
    let strictly_sorted = definitions.iter().all(|list| {
        list.windows(2)
            .all(|pair| strings[pair[0]] < strings[pair[1]])
    });
    if !strictly_sorted {
        return Vec::new();
    }
    let mut common: Vec<usize> = definitions[0].clone();
    for list in &definitions[1..] {
        if common.is_empty() {
            return Vec::new();
        }
        let mut next = Vec::with_capacity(common.len().min(list.len()));
        let (mut i, mut j) = (0, 0);
        while i < common.len() && j < list.len() {
            match strings[common[i]].cmp(&strings[list[j]]) {
                std::cmp::Ordering::Equal => {
                    next.push(common[i]);
                    i += 1;
                    j += 1;
                }
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
            }
        }
        common = next;
    }
    if common.is_empty() {
        return Vec::new();
    }
    for list in definitions.iter_mut() {
        let mut remainder = Vec::with_capacity(list.len().saturating_sub(common.len()));
        let mut j = 0;
        for &idx in list.iter() {
            while j < common.len() && strings[common[j]] < strings[idx] {
                j += 1;
            }
            if j < common.len() && strings[common[j]] == strings[idx] {
                j += 1;
            } else {
                remainder.push(idx);
            }
        }
        *list = remainder;
    }
    common
}

fn merge_sorted_definitions(
    common: &[usize],
    extra: &[usize],
    strings: &[Arc<String>],
) -> Option<Vec<Arc<String>>> {
    let mut merged = Vec::with_capacity(common.len() + extra.len());
    let (mut i, mut j) = (0, 0);
    while i < common.len() && j < extra.len() {
        let left = strings.get(common[i])?;
        let right = strings.get(extra[j])?;
        match left.cmp(right) {
            std::cmp::Ordering::Less => {
                merged.push(left.clone());
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                merged.push(right.clone());
                j += 1;
            }
            std::cmp::Ordering::Equal => return None,
        }
    }
    for &idx in &common[i..] {
        merged.push(strings.get(idx)?.clone());
    }
    for &idx in &extra[j..] {
        merged.push(strings.get(idx)?.clone());
    }
    Some(merged)
}

#[cfg(test)]
mod tests;
