use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use struo_frontend::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};
use struo_frontend::{GraphTarget, TargetLabel};

mod json_pool;
use json_pool::{JsonPool, PoolEncoder, PoolVal};

pub(super) const MAX_BYTES: u64 = 16 * 1024 * 1024;
pub(super) const MEMORY_BYTES: u64 = MAX_BYTES * 16;

#[derive(Deserialize, Serialize)]
pub(super) struct CachedGraph {
    targets: Vec<CachedTarget>,
    expansions: Vec<CachedExpansion>,
    definitions: Vec<Vec<usize>>,
    #[serde(default)]
    pool: JsonPool,
}

#[derive(Deserialize, Serialize)]
struct CachedTarget {
    target: GraphTarget,
    expansion: Option<usize>,
    definition: Option<usize>,
}

#[derive(Deserialize, Serialize)]
struct CachedExpansion {
    owner: TargetLabel,
    request: DeferredGraph,
    args: PoolVal,
}

impl CachedGraph {
    pub(super) fn encode<'a>(targets: impl IntoIterator<Item = &'a GraphTarget>) -> Self {
        let mut result_targets = Vec::new();
        let mut raw_expansions: Vec<Arc<DeferredExpansion>> = Vec::new();
        let mut result_expansions = Vec::new();
        let mut result_definitions = Vec::new();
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
                        let request = DeferredGraph {
                            key: value.request.key.clone(),
                            after: value.request.after.clone(),
                            after_any: value.request.after_any,
                            implementation: value.request.implementation.clone(),
                            promises: value.request.promises.clone(),
                            build_deps: value.request.build_deps.clone(),
                            selectors: value.request.selectors.clone(),
                            args: DeferredArgs::default(),
                            read: value.request.read.clone(),
                        };
                        raw_expansions.push(value.clone());
                        result_expansions.push(CachedExpansion {
                            owner: value.owner.clone(),
                            request,
                            args,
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
            result_targets.push(CachedTarget {
                target: GraphTarget {
                    label: target.label.clone(),
                    kind: target.kind.clone(),
                    deps: target.deps.clone(),
                    dependency_edges: target.dependency_edges.clone(),
                    definition_deps: Default::default(),
                    srcs: target.srcs.clone(),
                    visibility: target.visibility.clone(),
                    attrs: target.attrs.clone(),
                    capabilities: target.capabilities.clone(),
                    providers: target.providers.clone(),
                    tools: target.tools.clone(),
                    diagnostics: target.diagnostics.clone(),
                    deferred: None,
                },
                expansion,
                definition,
            });
        }
        Self {
            targets: result_targets,
            expansions: result_expansions,
            definitions: result_definitions,
            pool: pool.finish(),
        }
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
        // Targets share each decoded list, so memory grows with the unique
        // lists, not with how many targets reference them.
        let mut definition_bytes = 0_u64;
        for values in &self.definitions {
            definition_bytes = definition_bytes.checked_add(size_of::<Vec<String>>() as u64)?;
            for &string_index in values {
                let value = self.pool.strings.get(string_index)?;
                definition_bytes = definition_bytes
                    .checked_add(size_of::<String>() as u64)?
                    .checked_add(value.len() as u64)?;
                if definition_bytes > MEMORY_BYTES / 4 {
                    return None;
                }
            }
        }
        let mut scratch = Vec::new();
        let expansions = self
            .expansions
            .into_iter()
            .map(|entry| {
                let mut request = entry.request;
                request.args = validated_pool.decode_deferred_args(&entry.args, &mut scratch)?;
                Some(Arc::new(DeferredExpansion {
                    owner: entry.owner,
                    request,
                }))
            })
            .collect::<Option<Vec<_>>>()?;
        let definitions = self
            .definitions
            .iter()
            .zip(referenced_definitions)
            .map(|(values, referenced)| {
                if !referenced {
                    return Some(Arc::default());
                }
                values
                    .iter()
                    .map(|&index| self.pool.strings.get(index).cloned())
                    .collect::<Option<Vec<_>>>()
                    .map(Arc::new)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(
            self.targets
                .into_iter()
                .map(|entry| {
                    let mut target = entry.target;
                    target.deferred = entry.expansion.map(|index| expansions[index].clone());
                    target.definition_deps = entry
                        .definition
                        .map_or_default(|index| definitions[index].clone());
                    target
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests;
