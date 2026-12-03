use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use struo_cas::Digest;
use struo_frontend::analysis::{
    AnalysisEngine, AnalysisResult, CommandPolicy, ExpandedGraph, UnchangedWorkspace,
};
use struo_frontend::deferred_graph::{DeferredExpansion, DeferredGraph};
use struo_frontend::GraphTarget;

use super::super::analysis_memo::AnalysisMemo;

/// What one expansion produced, in the shape it is remembered.
///
/// A continuation round promises many targets through one shared request,
/// and that request carries the resolver's whole state forward. Storing the
/// targets as they are would copy that state once per promise, and storing
/// it once per round would still copy everything the round left untouched.
/// So every distinct request is stored once, and its arguments are stored as
/// what changed against the arguments of the request that was expanded.
#[derive(Deserialize, Serialize)]
struct Remembered {
    targets: Vec<GraphTarget>,
    requests: Vec<RememberedRequest>,
    /// For each target, the request in `requests` it still waits on.
    waiting: Vec<Option<usize>>,
}

#[derive(Deserialize, Serialize)]
struct RememberedRequest {
    /// The request with its arguments left out.
    expansion: DeferredExpansion,
    arguments: Patch,
}

/// A JSON value described against the value at the same place in a base.
#[derive(Debug, Deserialize, PartialEq, Serialize)]
enum Patch {
    Same,
    Replace(JsonValue),
    /// An object: its keys in order, and the members that differ.
    Object {
        keys: Vec<String>,
        changed: BTreeMap<String, Patch>,
    },
    /// An array that starts with the first `kept` items of the base. Tables
    /// a resolver appends to round after round are stored as what was added.
    Array {
        kept: usize,
        rest: Vec<JsonValue>,
    },
}

/// How deep a patch follows objects. Resolver state is a record of tables,
/// and a round changes a few entries of a few tables.
const PATCH_DEPTH: usize = 2;

impl Patch {
    fn of(base: Option<&JsonValue>, value: &JsonValue, depth: usize) -> Self {
        match (base, value) {
            (Some(base), value) if base == value => Self::Same,
            (Some(JsonValue::Object(base)), JsonValue::Object(members)) if depth > 0 => {
                Self::Object {
                    keys: members.keys().cloned().collect(),
                    changed: members
                        .iter()
                        .filter_map(|(key, member)| {
                            match Self::of(base.get(key), member, depth - 1) {
                                Self::Same => None,
                                patch => Some((key.clone(), patch)),
                            }
                        })
                        .collect(),
                }
            }
            (Some(JsonValue::Array(base)), JsonValue::Array(items)) => {
                let kept = base
                    .iter()
                    .zip(items)
                    .take_while(|(base, item)| base == item)
                    .count();
                if kept == 0 {
                    Self::Replace(value.clone())
                } else {
                    Self::Array {
                        kept,
                        rest: items[kept..].to_vec(),
                    }
                }
            }
            _ => Self::Replace(value.clone()),
        }
    }

    /// The described value, or `None` when the patch does not fit `base`.
    fn apply(self, base: Option<&JsonValue>) -> Option<JsonValue> {
        match self {
            Self::Same => base.cloned(),
            Self::Replace(value) => Some(value),
            Self::Object { keys, mut changed } => {
                let base = base?.as_object()?;
                let mut members = serde_json::Map::with_capacity(keys.len());
                for key in keys {
                    let member = match changed.remove(&key) {
                        Some(patch) => patch.apply(base.get(&key))?,
                        None => base.get(&key)?.clone(),
                    };
                    members.insert(key, member);
                }
                changed.is_empty().then_some(JsonValue::Object(members))
            }
            Self::Array { kept, rest } => {
                let mut items = base?.as_array()?.get(..kept)?.to_vec();
                items.extend(rest);
                Some(JsonValue::Array(items))
            }
        }
    }
}

impl Remembered {
    /// `expanded` is the request whose expansion produced `targets`.
    fn of(expanded: &DeferredExpansion, targets: &[GraphTarget]) -> Self {
        let mut shared = Vec::<&Arc<DeferredExpansion>>::new();
        let mut waiting = Vec::with_capacity(targets.len());
        let mut settled = Vec::with_capacity(targets.len());
        for target in targets {
            waiting.push(target.deferred.as_ref().map(|request| {
                shared
                    .iter()
                    .position(|known| Arc::ptr_eq(known, request))
                    .unwrap_or_else(|| {
                        shared.push(request);
                        shared.len() - 1
                    })
            }));
            let mut target = target.clone();
            target.deferred = None;
            settled.push(target);
        }
        let requests = shared
            .into_iter()
            .map(|expansion| {
                let request = &expansion.request;
                RememberedRequest {
                    arguments: Patch::of(Some(&expanded.request.args), &request.args, PATCH_DEPTH),
                    expansion: DeferredExpansion {
                        owner: expansion.owner.clone(),
                        request: DeferredGraph {
                            key: request.key.clone(),
                            after: request.after.clone(),
                            after_any: request.after_any,
                            implementation: request.implementation.clone(),
                            promises: request.promises.clone(),
                            build_deps: request.build_deps.clone(),
                            selectors: request.selectors.clone(),
                            args: JsonValue::Null,
                            read: request.read.clone(),
                        },
                    },
                }
            })
            .collect();
        Self {
            targets: settled,
            requests,
            waiting,
        }
    }

    /// The targets as the expansion of `expanded` returned them, sharing each
    /// request again. `None` when the record does not describe itself
    /// consistently.
    fn into_targets(self, expanded: &DeferredExpansion) -> Option<Vec<GraphTarget>> {
        if self.waiting.len() != self.targets.len() {
            return None;
        }
        let requests = self
            .requests
            .into_iter()
            .map(|remembered| {
                let mut expansion = remembered.expansion;
                expansion.request.args =
                    remembered.arguments.apply(Some(&expanded.request.args))?;
                Some(Arc::new(expansion))
            })
            .collect::<Option<Vec<_>>>()?;
        self.targets
            .into_iter()
            .zip(self.waiting)
            .map(|(mut target, waiting)| {
                if target.deferred.is_some() {
                    return None;
                }
                if let Some(index) = waiting {
                    target.deferred = Some(Arc::clone(requests.get(index)?));
                }
                Some(target)
            })
            .collect()
    }
}

pub(super) fn evaluate(
    engine: &AnalysisEngine,
    memo: &AnalysisMemo,
    workspace: &Path,
    target: &GraphTarget,
    inputs: &serde_json::Value,
) -> Result<ExpandedGraph> {
    let key = memo
        .is_enabled()
        .then_some(())
        .and_then(|()| memo.executable_identity())
        .and_then(|identity| {
            let base = engine.analysis_key(
                target,
                workspace,
                &[],
                &BTreeMap::new(),
                "expand_graph.v3",
                identity,
            )?;
            Some(Digest::of_bytes(&serde_json::to_vec(&(base, inputs)).ok()?).to_hex())
        });
    let expansion = target.deferred.as_ref().expect("deferred cache request");
    if let Some(cached) = key.as_deref().and_then(|key| memo.read(key)) {
        let remembered = serde_json::from_value::<Remembered>(cached.provider)
            .ok()
            .and_then(|remembered| remembered.into_targets(expansion));
        if let Some(targets) = remembered {
            let stale = engine
                .validate_observations(
                    workspace,
                    &cached.observations,
                    CommandPolicy::Rerun,
                    &UnchangedWorkspace::Unknown,
                )
                .err()
                .map(|stale| stale.to_string());
            if let Some(stale) = stale {
                tracing::debug!(
                    deferred = %target.label.id,
                    %stale,
                    "remembered deferred graph no longer holds"
                );
            } else {
                struo_frontend::deferred_graph::validate_promises(expansion, &targets)?;
                tracing::debug!(
                    deferred = %target.label.id,
                    targets = targets.len(),
                    "reused remembered deferred graph"
                );
                return Ok(ExpandedGraph {
                    targets,
                    observations: cached.observations,
                });
            }
        }
    }
    let result = engine.expand_graph(workspace, target, inputs)?;
    let complete = result.observations.is_complete();
    tracing::debug!(
        deferred = %target.label.id,
        keyed = key.is_some(),
        complete,
        targets = result.targets.len(),
        "expanded deferred graph"
    );
    // An expansion that read something the ledger cannot describe could not
    // be checked later, so it is never remembered.
    if let Some(key) = key.filter(|_| complete) {
        memo.write(
            &key,
            &AnalysisResult {
                actions: Vec::new(),
                provider: serde_json::to_value(Remembered::of(expansion, &result.targets))?,
                declared_outputs: Vec::new(),
                observations: result.observations.clone(),
            },
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &str) -> GraphTarget {
        serde_json::from_value(serde_json::json!({
            "label": {"package": "", "name": id, "id": id},
            "kind": "product",
            "capabilities": [],
        }))
        .expect("graph target")
    }

    fn request(key: &str, args: &serde_json::Value) -> Arc<DeferredExpansion> {
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "owner": {"package": "", "name": "seed", "id": "seed"},
                "request": {
                    "key": key,
                    "after": [],
                    "implementation": "resolve",
                    "promises": {"a": "product", "b": "product"},
                    "args": args,
                },
            }))
            .expect("deferred expansion"),
        )
    }

    #[test]
    fn a_shared_request_is_remembered_once_and_shared_again() {
        let expanded = request("seed", &serde_json::json!({"state": [1, 2, 3], "round": 1}));
        let first = request(
            "first",
            &serde_json::json!({"state": [1, 2, 3], "round": 2}),
        );
        let second = request("second", &serde_json::json!({"state": [4]}));
        let mut targets = vec![target("a"), target("b"), target("c"), target("d")];
        targets[0].deferred = Some(Arc::clone(&first));
        targets[1].deferred = Some(Arc::clone(&second));
        targets[3].deferred = Some(Arc::clone(&first));

        let remembered = Remembered::of(&expanded, &targets);
        assert_eq!(remembered.requests.len(), 2);
        assert_eq!(remembered.waiting, [Some(0), Some(1), None, Some(0)]);
        let stored = serde_json::to_string(&remembered).unwrap();
        assert!(
            !stored.contains("[1,2,3]"),
            "unchanged state is not copied: {stored}"
        );

        let restored = serde_json::from_str::<Remembered>(&stored)
            .unwrap()
            .into_targets(&expanded)
            .unwrap();
        assert_eq!(restored, targets);
        assert!(Arc::ptr_eq(
            restored[0].deferred.as_ref().unwrap(),
            restored[3].deferred.as_ref().unwrap()
        ));
    }

    #[test]
    fn an_inconsistent_record_is_not_reused() {
        let expanded = request("seed", &serde_json::json!({"table": {"a": 1}}));
        let mut targets = vec![target("a"), target("b")];
        targets[0].deferred = Some(request(
            "first",
            &serde_json::json!({"table": {"a": 1, "b": 2}}),
        ));
        let remembered = || Remembered::of(&expanded, &targets);

        let mut dangling = remembered();
        dangling.waiting[1] = Some(7);
        assert!(dangling.into_targets(&expanded).is_none());

        let mut short = remembered();
        short.waiting.pop();
        assert!(short.into_targets(&expanded).is_none());

        let mut carried = remembered();
        carried.targets[1].deferred = Some(request("second", &serde_json::json!({})));
        assert!(carried.into_targets(&expanded).is_none());

        // The same record against a request whose state lacks what the patch
        // leaves unsaid cannot be completed, so it is not reused.
        let other = request("seed", &serde_json::json!({"table": {}}));
        assert!(remembered().into_targets(&other).is_none());
    }

    #[test]
    fn patches_reproduce_the_value_they_describe() {
        let base = serde_json::json!({
            "kept": {"x": [1, 2], "y": {"deep": true}},
            "table": {"a": {"v": 1}, "b": {"v": 2}, "gone": 0},
            "scalar": 1,
            "list": [1, 2],
            "log": [{"n": 1}, {"n": 2}, {"n": 3}],
            "retyped": {"was": "object"},
        });
        let values = [
            base.clone(),
            serde_json::json!({
                "table": {"b": {"v": 3}, "new": {"v": 4}, "a": {"v": 1}},
                "kept": {"x": [1, 2], "y": {"deep": true}},
                "scalar": 2,
                "list": [1, 2, 3],
                "log": [{"n": 1}, {"n": 2}, {"n": 4}, {"n": 5}],
                "retyped": [1],
                "added": null,
            }),
            serde_json::json!({"log": [{"n": 1}], "list": [2, 1], "table": []}),
            serde_json::json!({}),
            serde_json::json!([base.clone()]),
            serde_json::json!(null),
        ];
        for value in &values {
            for depth in 0..=3 {
                let patch = Patch::of(Some(&base), value, depth);
                let stored = serde_json::to_string(&patch).unwrap();
                let restored = serde_json::from_str::<Patch>(&stored)
                    .unwrap()
                    .apply(Some(&base))
                    .unwrap();
                assert_eq!(&restored, value);
                assert_eq!(
                    serde_json::to_string(&restored).unwrap(),
                    serde_json::to_string(value).unwrap(),
                    "key order survives"
                );
            }
        }
        let unchanged = Patch::of(Some(&base), &values[1], PATCH_DEPTH);
        let stored = serde_json::to_string(&unchanged).unwrap();
        assert!(
            !stored.contains("deep"),
            "untouched members are not stored: {stored}"
        );
        assert!(
            !stored.contains("\"v\":1"),
            "untouched entries are not stored: {stored}"
        );
        assert!(
            !stored.contains("\"n\":2"),
            "kept items are not stored: {stored}"
        );

        let shorter = serde_json::json!([1, 2]);
        let patch = Patch::of(Some(&serde_json::json!([1, 2, 3])), &shorter, 0);
        assert_eq!(
            patch,
            Patch::Array {
                kept: 2,
                rest: vec![]
            }
        );
        assert!(Patch::Array {
            kept: 3,
            rest: vec![]
        }
        .apply(Some(&shorter))
        .is_none());
    }
}
