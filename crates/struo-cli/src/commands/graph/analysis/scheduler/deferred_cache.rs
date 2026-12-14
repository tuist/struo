use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use struo_cas::{CacheProvider, Digest};
use struo_frontend::analysis::{
    AnalysisEngine, AnalysisObservations, CommandPolicy, ExpandedGraph, UnchangedWorkspace,
};
use struo_frontend::deferred_graph::{DeferredExpansion, DeferredGraph};
use struo_frontend::GraphTarget;

use super::super::analysis_memo::AnalysisMemo;
use super::super::cached_graph::MAX_BYTES;
use super::super::deferred_replay::spellings::{Spellings, WORKSPACE};

const REMOTE_SCHEMA: &str = "struo.deferred-step.v1";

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

/// A `Patch` that borrows the value it describes, so writing a record copies
/// nothing out of the arguments. It serializes exactly as the `Patch` it is.
#[derive(Serialize)]
#[serde(rename = "Patch")]
enum PatchRef<'a> {
    Same,
    Replace(&'a JsonValue),
    Object {
        keys: Vec<&'a str>,
        changed: BTreeMap<&'a str, PatchRef<'a>>,
    },
    Array {
        kept: usize,
        rest: &'a [JsonValue],
    },
}

impl<'a> PatchRef<'a> {
    fn of(base: Option<&JsonValue>, value: &'a JsonValue, depth: usize) -> Self {
        match (base, value) {
            (Some(base), value) if base == value => Self::Same,
            (Some(JsonValue::Object(base)), JsonValue::Object(members)) if depth > 0 => {
                Self::Object {
                    keys: members.keys().map(String::as_str).collect(),
                    changed: members
                        .iter()
                        .filter_map(|(key, member)| {
                            match Self::of(base.get(key), member, depth - 1) {
                                Self::Same => None,
                                patch => Some((key.as_str(), patch)),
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
                    Self::Replace(value)
                } else {
                    Self::Array {
                        kept,
                        rest: &items[kept..],
                    }
                }
            }
            _ => Self::Replace(value),
        }
    }
}

impl Patch {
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

/// Writes a `Remembered` record without building it: each request's
/// arguments are read and patched only while that request is written, so a
/// record never holds more than the base arguments and one request's.
struct RememberedWriter<'a> {
    expanded: &'a DeferredExpansion,
    targets: Vec<GraphTarget>,
    requests: Vec<Arc<DeferredExpansion>>,
    waiting: Vec<Option<usize>>,
}

impl<'a> RememberedWriter<'a> {
    /// `expanded` is the request whose expansion produced `targets`.
    fn new(expanded: &'a DeferredExpansion, mut targets: Vec<GraphTarget>) -> Self {
        let mut requests = Vec::<Arc<DeferredExpansion>>::new();
        let mut waiting = Vec::with_capacity(targets.len());
        for target in &mut targets {
            waiting.push(target.deferred.take().map(|request| {
                requests
                    .iter()
                    .position(|known| Arc::ptr_eq(known, &request))
                    .unwrap_or_else(|| {
                        requests.push(request);
                        requests.len() - 1
                    })
            }));
        }
        Self {
            expanded,
            targets,
            requests,
            waiting,
        }
    }
}

impl Serialize for RememberedWriter<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut record = serializer.serialize_struct("Remembered", 3)?;
        record.serialize_field("targets", &self.targets)?;
        record.serialize_field("requests", &RememberedRequests(self))?;
        record.serialize_field("waiting", &self.waiting)?;
        record.end()
    }
}

struct RememberedRequests<'a, 'b>(&'a RememberedWriter<'b>);

impl Serialize for RememberedRequests<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        #[derive(Serialize)]
        struct RequestRef<'a> {
            expansion: DeferredExpansion,
            arguments: PatchRef<'a>,
        }
        let writer = self.0;
        let base_args =
            (!writer.requests.is_empty()).then(|| writer.expanded.request.args.to_value());
        let mut requests = serializer.serialize_seq(Some(writer.requests.len()))?;
        for expansion in &writer.requests {
            let request = &expansion.request;
            let request_args = request.args.to_value();
            requests.serialize_element(&RequestRef {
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
                        args: struo_frontend::deferred_graph::DeferredArgs::default(),
                        read: request.read.clone(),
                    },
                },
                arguments: PatchRef::of(base_args.as_ref(), &request_args, PATCH_DEPTH),
            })?;
        }
        requests.end()
    }
}

impl Remembered {
    /// The record `RememberedWriter` writes for `targets`, read back.
    #[cfg(test)]
    fn of(expanded: &DeferredExpansion, targets: Vec<GraphTarget>) -> Self {
        let written = serde_json::to_vec(&RememberedWriter::new(expanded, targets)).unwrap();
        serde_json::from_slice(&written).unwrap()
    }

    /// The targets as the expansion of `expanded` returned them, sharing each
    /// request again. `None` when the record does not describe itself
    /// consistently.
    fn into_targets(self, expanded: &DeferredExpansion) -> Option<Vec<GraphTarget>> {
        if self.waiting.len() != self.targets.len() {
            return None;
        }
        let base_args = (!self.requests.is_empty()).then(|| expanded.request.args.to_value());
        let requests = self
            .requests
            .into_iter()
            .map(|remembered| {
                let mut expansion = remembered.expansion;
                let restored = remembered.arguments.apply(base_args.as_ref())?;
                expansion.request.args =
                    struo_frontend::deferred_graph::DeferredArgs::try_from_value(&restored).ok()?;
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

/// A finished expansion that has not been written to the analysis memo yet.
/// Writing it is bookkeeping for later builds, so the build that produced it
/// continues with the expansion while this is stored.
pub(super) struct Remember {
    memo: AnalysisMemo,
    key: String,
    expansion: Arc<DeferredExpansion>,
    targets: Vec<GraphTarget>,
    observations: struo_frontend::analysis::AnalysisObservations,
}

impl Remember {
    /// Write the record on a blocking thread of `tasks`, bounded by `slots`
    /// so bursts of completed expansions do not serialize many large records
    /// concurrently without holding expansion memory permits while queued.
    pub(super) fn write_on(
        self: Box<Self>,
        tasks: &mut tokio::task::JoinSet<()>,
        slots: Arc<tokio::sync::Semaphore>,
    ) {
        tasks.spawn(async move {
            let Ok(_slot) = slots.acquire_owned().await else {
                return;
            };
            let _ = tokio::task::spawn_blocking(move || {
                self.write();
            })
            .await;
        });
    }

    fn write(self) {
        if !self.memo.is_enabled() || !self.observations.is_complete() {
            return;
        }
        let remembered = RememberedWriter::new(&self.expansion, self.targets);
        self.memo
            .write_provider(&self.key, &remembered, &self.observations);
    }
}

#[derive(Deserialize, Serialize)]
struct RemoteRecord {
    schema: String,
    remembered: Remembered,
    observations: AnalysisObservations,
}

#[derive(Serialize)]
struct RemoteRecordRef<'a> {
    schema: &'static str,
    remembered: RememberedWriter<'a>,
    observations: &'a AnalysisObservations,
}

struct RemoteStep {
    key: Digest,
    spellings: Spellings,
}

fn remote_step(
    engine: &AnalysisEngine,
    memo: &AnalysisMemo,
    workspace: &Path,
    target: &GraphTarget,
    inputs: &serde_json::Value,
) -> Option<RemoteStep> {
    if !memo.is_enabled() {
        return None;
    }
    let expansion = target.deferred.as_ref()?;
    let spellings = Spellings::of(workspace)?;
    let blank: GraphTarget = serde_json::from_value(serde_json::json!({
        "label": {"id": "", "name": "", "package": ""},
        "kind": "",
        "capabilities": [],
    }))
    .ok()?;
    let remote_identity = format!(
        "struo-remote:{}:{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let engine_key = engine.analysis_key(
        &blank,
        Path::new(WORKSPACE),
        &[],
        &BTreeMap::new(),
        REMOTE_SCHEMA,
        &remote_identity,
    )?;
    // Key on the shared deferred expansion itself, not the arbitrary promised
    // target label that happened to wake it first.
    let expansion_json = serde_json::to_vec(expansion.as_ref()).ok()?;
    let folded_expansion = spellings.fold(&expansion_json)?;
    let inputs_json = serde_json::to_vec(inputs).ok()?;
    let folded_inputs = spellings.fold(&inputs_json)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(REMOTE_SCHEMA.as_bytes());
    hasher.update(b"\0");
    hasher.update(engine_key.as_bytes());
    hasher.update(b"\0");
    hasher.update(&(folded_expansion.len() as u64).to_le_bytes());
    hasher.update(&folded_expansion);
    hasher.update(&(folded_inputs.len() as u64).to_le_bytes());
    hasher.update(&folded_inputs);
    Some(RemoteStep {
        key: Digest::of_bytes(hasher.finalize().as_bytes()),
        spellings,
    })
}

fn local_key(
    engine: &AnalysisEngine,
    memo: &AnalysisMemo,
    workspace: &Path,
    target: &GraphTarget,
    inputs: &serde_json::Value,
) -> Option<String> {
    let expansion = target.deferred.as_ref()?;
    let mut canonical: GraphTarget = serde_json::from_value(serde_json::json!({
        "label": {"id": "", "name": "", "package": ""},
        "kind": "",
        "capabilities": [],
    }))
    .ok()?;
    canonical.deferred = Some(Arc::clone(expansion));
    memo.is_enabled()
        .then_some(())
        .and_then(|()| memo.executable_identity())
        .and_then(|identity| {
            let base = engine.analysis_key(
                &canonical,
                workspace,
                &[],
                &BTreeMap::new(),
                "expand_graph.v3",
                identity,
            )?;
            let mut hasher = blake3::Hasher::new();
            {
                use std::io::Write as _;
                let mut writer = std::io::BufWriter::new(&mut hasher);
                serde_json::to_writer(&mut writer, &(base, inputs)).ok()?;
                writer.flush().ok()?;
            }
            Some(Digest::from_bytes(*hasher.finalize().as_bytes()).to_hex())
        })
}

fn check_local_hit(
    engine: &AnalysisEngine,
    memo: &AnalysisMemo,
    workspace: &Path,
    target: &GraphTarget,
    key: Option<&str>,
) -> Result<Option<ExpandedGraph>> {
    let expansion = target.deferred.as_ref().expect("deferred cache request");
    let Some(cached) = key.and_then(|key| memo.read(key)) else {
        return Ok(None);
    };
    let Some(targets) = serde_json::from_value::<Remembered>(cached.provider)
        .ok()
        .and_then(|remembered| remembered.into_targets(expansion))
    else {
        return Ok(None);
    };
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
        return Ok(None);
    }
    struo_frontend::deferred_graph::validate_promises(expansion, &targets)?;
    tracing::debug!(
        deferred = %target.label.id,
        targets = targets.len(),
        "reused remembered deferred graph"
    );
    Ok(Some(ExpandedGraph {
        targets,
        observations: cached.observations,
    }))
}

fn validate_remote_hit(
    engine: &AnalysisEngine,
    workspace: &Path,
    target: &GraphTarget,
    spellings: &Spellings,
    folded: &[u8],
) -> Option<ExpandedGraph> {
    let expansion = target.deferred.as_ref()?;
    let unfolded = spellings.unfold(folded);
    let record: RemoteRecord = serde_json::from_slice(&unfolded).ok()?;
    if record.schema != REMOTE_SCHEMA {
        return None;
    }
    let targets = record.remembered.into_targets(expansion)?;
    if let Err(stale) = engine.validate_observations(
        workspace,
        &record.observations,
        CommandPolicy::Rerun,
        &UnchangedWorkspace::Unknown,
    ) {
        tracing::debug!(
            deferred = %target.label.id,
            %stale,
            "remote deferred graph step no longer holds"
        );
        return None;
    }
    if let Err(error) = struo_frontend::deferred_graph::validate_promises(expansion, &targets) {
        tracing::debug!(
            deferred = %target.label.id,
            %error,
            "remote deferred graph step failed promise validation"
        );
        return None;
    }
    tracing::debug!(
        deferred = %target.label.id,
        targets = targets.len(),
        "reused remote deferred graph step"
    );
    Some(ExpandedGraph {
        targets,
        observations: record.observations,
    })
}

fn encode_remote_payload(
    expansion: &DeferredExpansion,
    result: &ExpandedGraph,
    spellings: &Spellings,
) -> Option<Vec<u8>> {
    if !result.observations.is_complete() {
        return None;
    }
    let payload = serde_json::to_vec(&RemoteRecordRef {
        schema: REMOTE_SCHEMA,
        remembered: RememberedWriter::new(expansion, result.targets.clone()),
        observations: &result.observations,
    })
    .ok()?;
    if payload.len() as u64 > MAX_BYTES {
        return None;
    }
    let folded = spellings.fold(&payload)?;
    (folded.len() as u64 <= MAX_BYTES).then_some(folded)
}

pub(super) struct EvaluatedStep {
    pub expanded: ExpandedGraph,
    pub remember: Option<Box<Remember>>,
    pub remote: Option<(Digest, Vec<u8>)>,
}

/// Evaluate one deferred expansion, consulting the local analysis memo and
/// (when configured) the remote cache under a checkout-independent fingerprint.
/// Returns the expanded graph, an optional local memo write, and an optional
/// `(remote_key, folded_payload)` to publish to the remote cache.
pub(super) async fn evaluate_with_cache(
    engine: AnalysisEngine,
    memo: AnalysisMemo,
    cache: CacheProvider,
    workspace: PathBuf,
    target: Arc<GraphTarget>,
    inputs: Arc<serde_json::Value>,
) -> Result<EvaluatedStep> {
    let has_remote = cache.has_remote();
    let local_check = {
        let engine = engine.clone();
        let memo = memo.clone();
        let workspace = workspace.clone();
        let target = Arc::clone(&target);
        let inputs = Arc::clone(&inputs);
        tokio::task::spawn_blocking(move || -> Result<_> {
            let key = local_key(&engine, &memo, &workspace, &target, &inputs);
            if let Some(hit) = check_local_hit(&engine, &memo, &workspace, &target, key.as_deref())?
            {
                return Ok((Some(hit), key, None));
            }
            let remote = has_remote
                .then(|| remote_step(&engine, &memo, &workspace, &target, &inputs))
                .flatten();
            Ok((None, key, remote))
        })
        .await??
    };
    let (local_hit, key, remote) = local_check;
    if let Some(expanded) = local_hit {
        return Ok(EvaluatedStep {
            expanded,
            remember: None,
            remote: None,
        });
    }

    if let Some(remote) = remote {
        let fetched = async {
            let action = cache.get_action_result(&remote.key).await.ok()??;
            let digest = action.stdout?;
            let (folded, truncated) = cache
                .read_blob_limited(&digest, MAX_BYTES, false)
                .await
                .ok()?;
            (!truncated).then_some(folded)
        }
        .await;
        return tokio::task::spawn_blocking(move || -> Result<_> {
            let expansion = target.deferred.as_ref().expect("deferred cache request");
            if let Some(folded) = fetched {
                if let Some(hit) =
                    validate_remote_hit(&engine, &workspace, &target, &remote.spellings, &folded)
                {
                    let remember = key.filter(|_| hit.observations.is_complete()).map(|key| {
                        Box::new(Remember {
                            memo,
                            key,
                            expansion: Arc::clone(expansion),
                            targets: hit.targets.clone(),
                            observations: hit.observations.clone(),
                        })
                    });
                    return Ok(EvaluatedStep {
                        expanded: hit,
                        remember,
                        remote: None,
                    });
                }
            }
            run_and_prepare(
                &engine,
                &memo,
                &workspace,
                &target,
                Arc::unwrap_or_clone(inputs),
                key,
                Some(remote),
            )
        })
        .await?;
    }

    tokio::task::spawn_blocking(move || {
        run_and_prepare(
            &engine,
            &memo,
            &workspace,
            &target,
            Arc::unwrap_or_clone(inputs),
            key,
            None,
        )
    })
    .await?
}

fn run_and_prepare(
    engine: &AnalysisEngine,
    memo: &AnalysisMemo,
    workspace: &Path,
    target: &GraphTarget,
    inputs: serde_json::Value,
    key: Option<String>,
    remote: Option<RemoteStep>,
) -> Result<EvaluatedStep> {
    let expansion = target.deferred.as_ref().expect("deferred cache request");
    let result = engine.expand_graph_owned(workspace, target, inputs)?;
    let complete = result.observations.is_complete();
    tracing::debug!(
        deferred = %target.label.id,
        keyed = key.is_some(),
        complete,
        targets = result.targets.len(),
        "expanded deferred graph"
    );
    let publish = remote.and_then(|remote| {
        encode_remote_payload(expansion, &result, &remote.spellings)
            .map(|folded| (remote.key, folded))
    });
    // An expansion that read something the ledger cannot describe could not
    // be checked later, so it is never remembered.
    let remember = key.filter(|_| complete).map(|key| {
        Box::new(Remember {
            memo: memo.clone(),
            key,
            expansion: Arc::clone(expansion),
            targets: result.targets.clone(),
            observations: result.observations.clone(),
        })
    });
    Ok(EvaluatedStep {
        expanded: result,
        remember,
        remote: publish,
    })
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

        let remembered = Remembered::of(&expanded, targets.clone());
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
        let remembered = || Remembered::of(&expanded, targets.clone());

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

    fn patch(base: Option<&JsonValue>, value: &JsonValue, depth: usize) -> Patch {
        serde_json::from_str(&serde_json::to_string(&PatchRef::of(base, value, depth)).unwrap())
            .unwrap()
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
                let patch = patch(Some(&base), value, depth);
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
        let unchanged = patch(Some(&base), &values[1], PATCH_DEPTH);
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
        let patch = patch(Some(&serde_json::json!([1, 2, 3])), &shorter, 0);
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

    #[test]
    fn shared_deferred_expansion_keys_ignore_which_promised_target_woke_it() {
        let workspace = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let engine = AnalysisEngine::new().expect("analysis engine");
        let memo = AnalysisMemo::open(
            workspace.path(),
            struo_frontend::analysis::TransitiveSets::default(),
            cache.path(),
        );
        let shared = request("shared-step", &serde_json::json!({"crate": "serde"}));
        let other = request("other-step", &serde_json::json!({"crate": "syn"}));
        let mut first = target("a");
        first.deferred = Some(Arc::clone(&shared));
        let mut second = target("b");
        second.deferred = Some(Arc::clone(&shared));
        let mut third = target("a");
        third.deferred = Some(Arc::clone(&other));
        let inputs = serde_json::json!({"inputs": {}});

        let r1 = remote_step(&engine, &memo, workspace.path(), &first, &inputs).unwrap();
        let r2 = remote_step(&engine, &memo, workspace.path(), &second, &inputs).unwrap();
        let r3 = remote_step(&engine, &memo, workspace.path(), &third, &inputs).unwrap();
        assert_eq!(r1.key, r2.key);
        assert_ne!(r1.key, r3.key);

        let l1 = local_key(&engine, &memo, workspace.path(), &first, &inputs).unwrap();
        let l2 = local_key(&engine, &memo, workspace.path(), &second, &inputs).unwrap();
        let l3 = local_key(&engine, &memo, workspace.path(), &third, &inputs).unwrap();
        assert_eq!(l1, l2);
        assert_ne!(l1, l3);

        // Streaming BLAKE3 hash must match Digest::of_bytes(&serde_json::to_vec(&(base, inputs))).
        let mut canonical: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"id": "", "name": "", "package": ""},
            "kind": "",
            "capabilities": [],
        }))
        .unwrap();
        canonical.deferred = Some(Arc::clone(&shared));
        let base = engine
            .analysis_key(
                &canonical,
                workspace.path(),
                &[],
                &BTreeMap::new(),
                "expand_graph.v3",
                memo.executable_identity().unwrap(),
            )
            .unwrap();
        let expected = Digest::of_bytes(&serde_json::to_vec(&(base, &inputs)).unwrap()).to_hex();
        assert_eq!(l1, expected);
    }
}
