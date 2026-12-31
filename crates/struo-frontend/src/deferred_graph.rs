use std::collections::{btree_map::Entry, BTreeMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{GraphTarget, TargetLabel};

mod args;
mod build_deps;
mod canonical_json;
mod payload;
mod selectors;
pub use args::DeferredArgs;
pub use canonical_json::{parse_canonical_json, CanonicalJsonVisitor};
pub use selectors::selector_anchor;

pub const MAX_CONTINUATION_BYTES: usize = 64 * 1024 * 1024;
/// Maximum container nesting depth for deferred continuation arguments,
/// kept safely below `serde_json`'s default recursion limit of 128 so every
/// accepted payload can be round-tripped and parsed without hitting depth limits.
pub const MAX_ARGS_DEPTH: usize = 120;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DeferredGraph {
    pub key: String,
    pub after: Vec<String>,
    #[serde(default)]
    pub after_any: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    pub implementation: String,
    pub promises: BTreeMap<String, String>,
    #[serde(default)]
    pub build_deps: BTreeMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "selectors::deserialize")]
    pub selectors: BTreeMap<String, String>,
    /// Shared, because one round's state is carried by every request it
    /// declares and by each copy of those requests a build keeps.
    #[serde(default)]
    pub args: DeferredArgs,
    #[serde(default)]
    pub read: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub read_if_contains: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow_directory_links: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct DeferredExpansion {
    pub owner: TargetLabel,
    pub request: DeferredGraph,
}

impl DeferredGraph {
    pub fn argument_bytes(&self) -> anyhow::Result<usize> {
        self.args.argument_bytes()
    }
}

pub(crate) type DeferredExpansions = BTreeMap<String, Arc<DeferredExpansion>>;

impl DeferredExpansion {
    pub fn id(&self) -> String {
        crate::target_ref::target_id(&self.owner.package, &self.request.key)
    }
}

pub(crate) fn lower(
    owner: &crate::Target,
    requests: Vec<DeferredGraph>,
    schemas: &[crate::TargetKindSchema],
) -> crate::Result<(Vec<crate::Target>, DeferredExpansions)> {
    let mut targets = Vec::new();
    let mut expansions = BTreeMap::new();
    let mut keys = BTreeMap::new();
    for mut request in requests {
        let invalid = |message: String| crate::Error::Eval {
            path: crate::modules::COMBINED_MODULE_PATH.to_string(),
            message: format!("deferred graph for `{}`: {message}", owner.id()),
        };
        crate::target_ref::validate_target_name(&request.key)
            .map_err(|error| invalid(error.to_string()))?;
        if request.implementation.is_empty() || request.promises.is_empty() {
            return Err(invalid(
                "implementation and promises must not be empty".into(),
            ));
        }
        if request.after_any && request.after.is_empty() {
            return Err(invalid("after_any requires at least one producer".into()));
        }
        if let Some(name) = &request.fallback {
            if name.is_empty() || request.after_any || request.after.is_empty() {
                return Err(invalid(
                    "fallback requires a callback name and a nonempty all-producer batch".into(),
                ));
            }
        }
        request
            .argument_bytes()
            .map_err(|error| invalid(error.to_string()))?;
        request
            .normalize_selectors()
            .map_err(|error| invalid(error.to_string()))?;
        request
            .normalize_build_deps(&owner.package)
            .map_err(|error| invalid(error.to_string()))?;
        for reference in &mut request.after {
            *reference = crate::normalize_manifest_target(&owner.package, reference)
                .map_err(|error| invalid(error.to_string()))?;
        }
        request.after.sort();
        request.after.dedup();
        let mut read = BTreeMap::new();
        for (reference, patterns) in std::mem::take(&mut request.read) {
            let reference = crate::normalize_manifest_target(&owner.package, &reference)
                .map_err(|error| invalid(error.to_string()))?;
            if request.after.binary_search(&reference).is_err() {
                return Err(invalid(format!(
                    "read producer `{reference}` is not in after"
                )));
            }
            read.insert(reference, patterns);
        }
        request.read = read;
        let entry = match keys.entry(request.key.clone()) {
            Entry::Occupied(previous) => {
                let previous: &Arc<DeferredExpansion> = previous.get();
                if previous.request != request {
                    return Err(invalid(format!(
                        "conflicting expansion key `{}`; converge requests before publishing targets",
                        request.key
                    )));
                }
                continue;
            }
            Entry::Vacant(entry) => entry,
        };
        let expansion = Arc::new(DeferredExpansion {
            owner: crate::TargetLabel {
                package: owner.package.clone(),
                name: owner.name.clone(),
                id: owner.id(),
            },
            request,
        });
        entry.insert(expansion.clone());
        for (name, kind) in &expansion.request.promises {
            if !schemas.iter().any(|schema| &schema.kind == kind) {
                return Err(invalid(format!(
                    "promised target `{name}` has unknown kind `{kind}`"
                )));
            }
            let spec = crate::resolution::ResolvedTargetSpec {
                name: name.clone(),
                kind: kind.clone(),
                deps: expansion.request.after.clone(),
                dependencies: BTreeMap::new(),
                srcs: Vec::new(),
                visibility: Vec::new(),
                unmet_compatibility: Vec::new(),
                diagnostics: Vec::new(),
                attrs: BTreeMap::new(),
            };
            let target = crate::resolution::resolved_target(owner, spec)?;
            if expansions.insert(target.id(), expansion.clone()).is_some() {
                return Err(invalid(format!("duplicate promise `{}`", target.id())));
            }
            targets.push(target);
        }
    }
    Ok((targets, expansions))
}

pub fn validate_promises(
    expansion: &DeferredExpansion,
    targets: &[GraphTarget],
) -> anyhow::Result<()> {
    for (name, kind) in &expansion.request.promises {
        let id = crate::target_ref::target_id(&expansion.owner.package, name);
        let fulfilled = targets.iter().find(|target| target.label.id == id);
        anyhow::ensure!(
            fulfilled.is_some_and(|target| &target.kind == kind),
            "deferred graph `{}` did not fulfill promised target `{id}` with kind `{kind}`",
            expansion.id(),
        );
        build_deps::validate_retained(expansion, name, fulfilled.unwrap())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promises_share_one_expansion_payload() {
        let owner = crate::Target {
            package: String::new(),
            kind: "script".into(),
            name: "owner".into(),
            deps: vec![],
            dependency_edges: BTreeMap::new(),
            srcs: vec![],
            visibility: vec![],
            unmet_compatibility: Vec::new(),
            exec_properties: BTreeMap::new(),
            attrs: BTreeMap::new(),
            typed_attrs: BTreeMap::new(),
            resolver_input_exclude: vec![],
            generated_by: None,
        };
        let request = serde_json::from_value(serde_json::json!({
            "key": "discover",
            "after": [],
            "implementation": "discover",
            "promises": {"first": "script", "second": "script"},
            "args": {"payload": "package metadata"}
        }))
        .unwrap();
        let (_, expansions) = lower(
            &owner,
            vec![request],
            &crate::graph::built_in_target_kind_schemas(),
        )
        .unwrap();
        assert!(Arc::ptr_eq(&expansions["first"], &expansions["second"]));
        let mut oversized = expansions["first"].request.clone();
        oversized.args = DeferredArgs::from(serde_json::Value::String(
            "x".repeat(MAX_CONTINUATION_BYTES),
        ));
        let error = lower(
            &owner,
            vec![oversized],
            &crate::graph::built_in_target_kind_schemas(),
        )
        .unwrap_err();
        assert!(error
            .to_string()
            .contains("continuation argument budget exceeded"));
    }
}
