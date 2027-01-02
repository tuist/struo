use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_frontend::analysis::{
    AnalysisEngine, AnalysisObservations, DeclaredAction, DeclaredActionOperation, Observation,
};
use struo_frontend::GraphTarget;

use super::cached_graph::{CachedGraph, MAX_BYTES, MEMORY_BYTES};
use super::{analysis_memo::current_executable_identity, BuildOutcome};
use struo_session::commands::change_tracker::ChangePosition;

mod reader;
mod shared;
pub use reader::replay;
pub(super) use reader::{
    action_bundle_key_for_slot, settled_or_partial_by_key, settled_with_cache,
};
pub(super) use shared::spellings;

pub(super) fn seed_key(
    engine: &AnalysisEngine,
    workspace: &Path,
    graph: &[GraphTarget],
) -> Option<String> {
    key(engine, workspace, graph)
}

const SCHEMA: &str = "struo.deferred-graph.v7";
const POSITION_SCHEMA: &str = "struo.deferred-graph.position.v1";
const POSITION_MAX_BYTES: u64 = 16 * 1024;
/// The settled graph read-only commands replay.
const SETTLED: &str = "deferred-graph.json";
const SETTLED_POSITION: &str = "deferred-graph.position.json";
const KEYED_DIR: &str = "deferred-graphs";
const RETAINED_KEYED: usize = 8;
/// Progress toward it from builds that each settled only part of the graph.
/// Builds may start from it and settle remaining targets; read-only queries
/// never accept it.
const PARTIAL: &str = "deferred-graph.partial.json";
const PARTIAL_POSITION: &str = "deferred-graph.partial.position.json";

#[derive(Clone, Debug)]
pub(super) struct LocalSnapshot {
    name: String,
    key: String,
    digest: Digest,
    /// Producer outputs whose changes after validation would invalidate this
    /// snapshot. `None` when freshly written by this build after producers ran.
    observed_outputs: Option<BTreeSet<String>>,
    /// Whether this exact snapshot already passed full graph validation under
    /// `key` at the position being stamped.
    graph_validated: bool,
}

impl LocalSnapshot {
    pub(super) fn validated_digest(&self) -> Option<Digest> {
        self.graph_validated.then_some(self.digest)
    }

    pub(super) fn outputs_untouched(&self, output_changes: Option<&[String]>) -> bool {
        let Some(observed) = &self.observed_outputs else {
            return true;
        };
        if observed.is_empty() {
            return true;
        }
        let Some(changes) = output_changes else {
            return false;
        };
        !changes
            .iter()
            .any(|changed| observed.iter().any(|path| paths_overlap(changed, path)))
    }
}

#[derive(Deserialize)]
struct PositionStamp {
    schema: String,
    key: String,
    digest: Digest,
    position: ChangePosition,
    #[serde(default)]
    graph_validated: bool,
}

#[derive(Serialize)]
struct PositionStampRef<'a> {
    schema: &'static str,
    key: &'a str,
    digest: Digest,
    position: &'a ChangePosition,
    graph_validated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PositionMatch {
    None,
    Matched { graph_validated: bool },
}

/// Where the graph stored as `name` goes once another derivation takes that
/// name. Each scope a build selects, such as one app of a workspace, derives
/// its own graph, and edits to one must not expand the other's again.
pub(super) fn keyed_name(name: &str, key: &str) -> Option<String> {
    if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let suffix = if name == PARTIAL { ".partial" } else { "" };
    Some(format!("{KEYED_DIR}/{key}{suffix}.json"))
}

fn position_file(name: &str) -> Option<String> {
    match name {
        SETTLED => Some(SETTLED_POSITION.to_owned()),
        PARTIAL => Some(PARTIAL_POSITION.to_owned()),
        _ => name
            .strip_prefix("deferred-graphs/")
            .and_then(|rest| rest.strip_suffix(".json"))
            .map(|key| format!("{KEYED_DIR}/{key}.position.json")),
    }
}

fn read_stored_key(path: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct StoredKey {
        key: String,
    }
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_BYTES {
        return None;
    }
    let mut text = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut text).ok()?;
    serde_json::from_slice::<StoredKey>(&text)
        .ok()
        .map(|stored| stored.key)
}

/// Move what another derivation stored as `name` out of the way of
/// `incoming_key`, and drop what `incoming_key` stored before.
pub(super) fn archive_previous(directory: &Path, name: &str, incoming_key: &str) {
    if let Some(keyed) = keyed_name(name, incoming_key) {
        remove_stored(directory, &keyed);
    }
    let primary = directory.join(name);
    let Some(previous_key) = read_stored_key(&primary) else {
        return;
    };
    if previous_key == incoming_key {
        return;
    }
    let Some(archived_name) = keyed_name(name, &previous_key) else {
        return;
    };
    let archive_dir = directory.join(KEYED_DIR);
    if std::fs::create_dir_all(&archive_dir).is_err() {
        return;
    }
    if std::fs::rename(&primary, directory.join(&archived_name)).is_ok() {
        if let (Some(previous_pos), Some(archived_pos)) =
            (position_file(name), position_file(&archived_name))
        {
            let _ = std::fs::rename(directory.join(previous_pos), directory.join(archived_pos));
        }
        prune_keyed(&archive_dir, name);
    }
}

fn remove_stored(directory: &Path, name: &str) {
    let _ = std::fs::remove_file(directory.join(name));
    if let Some(position) = position_file(name) {
        let _ = std::fs::remove_file(directory.join(position));
    }
}

/// Keep the newest graphs of the kind stored as `name`.
fn prune_keyed(archive_dir: &Path, name: &str) {
    let Ok(entries) = std::fs::read_dir(archive_dir) else {
        return;
    };
    let mut snapshots = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let stored = path.file_name()?.to_str()?;
            let is_json = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
            if !is_json
                || stored.ends_with(".position.json")
                || stored.ends_with(".partial.json") != (name == PARTIAL)
            {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect::<Vec<_>>();
    if snapshots.len() <= RETAINED_KEYED {
        return;
    }
    snapshots.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    for (_, path) in snapshots.into_iter().skip(RETAINED_KEYED) {
        let _ = std::fs::remove_file(&path);
        if let Some(stem) = path.file_stem().and_then(|value| value.to_str()) {
            let _ = std::fs::remove_file(archive_dir.join(format!("{stem}.position.json")));
        }
    }
}

pub(super) fn clear_position(workspace: &Path, name: &str) {
    if let Some(file) = position_file(name) {
        let _ = std::fs::remove_file(workspace.join(".struo").join(file));
    }
}

#[cfg(test)]
pub(super) fn position_matches(
    workspace: &Path,
    name: &str,
    key: &str,
    digest: Digest,
    expected: &ChangePosition,
) -> bool {
    !matches!(
        position_match(workspace, name, key, digest, expected),
        PositionMatch::None
    )
}

pub(super) fn position_match(
    workspace: &Path,
    name: &str,
    key: &str,
    digest: Digest,
    expected: &ChangePosition,
) -> PositionMatch {
    let Some(file_name) = position_file(name) else {
        return PositionMatch::None;
    };
    let Ok(file) = std::fs::File::open(workspace.join(".struo").join(file_name)) else {
        return PositionMatch::None;
    };
    let Ok(metadata) = file.metadata() else {
        return PositionMatch::None;
    };
    if metadata.len() > POSITION_MAX_BYTES {
        return PositionMatch::None;
    }
    let mut text = Vec::new();
    if file
        .take(POSITION_MAX_BYTES + 1)
        .read_to_end(&mut text)
        .is_err()
    {
        return PositionMatch::None;
    }
    let Ok(stamp) = serde_json::from_slice::<PositionStamp>(&text) else {
        return PositionMatch::None;
    };
    if stamp.schema == POSITION_SCHEMA
        && stamp.key == key
        && stamp.digest == digest
        && &stamp.position == expected
    {
        PositionMatch::Matched {
            graph_validated: stamp.graph_validated,
        }
    } else {
        PositionMatch::None
    }
}

pub(super) fn record_position(
    workspace: &Path,
    snapshot: &LocalSnapshot,
    position: &ChangePosition,
) {
    let Some(file_name) = position_file(&snapshot.name) else {
        return;
    };
    let target = workspace.join(".struo").join(&file_name);
    let Some(directory) = target.parent() else {
        return;
    };
    let stamp = PositionStampRef {
        schema: POSITION_SCHEMA,
        key: &snapshot.key,
        digest: snapshot.digest,
        position,
        graph_validated: snapshot.graph_validated,
    };
    if let Ok(temporary) = super::cache_record::stage_json(directory, &stamp) {
        if temporary
            .as_file()
            .metadata()
            .is_ok_and(|metadata| metadata.len() <= POSITION_MAX_BYTES)
        {
            let _ = temporary.persist(target);
        }
    }
}

fn paths_overlap(left: &str, right: &str) -> bool {
    let left = left.trim_end_matches('/');
    let right = right.trim_end_matches('/');
    left == right
        || left
            .strip_prefix(right)
            .is_some_and(|rest| rest.starts_with('/'))
        || right
            .strip_prefix(left)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[derive(Default)]
pub(super) struct ReplayState {
    key: String,
    shared: Option<shared::Slot>,
    loading: Mutex<Option<struo_frontend::LoadingInputs>>,
    observations: Mutex<HashMap<String, AnalysisObservations>>,
    extractions: Mutex<HashMap<String, Vec<DeclaredActionOperation>>>,
    evidence: Mutex<Option<Evidence>>,
    written: Mutex<Option<LocalSnapshot>>,
    /// Whether this build settled anything the stored graph lacks.
    settled: std::sync::atomic::AtomicBool,
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Evidence {
    #[serde(default)]
    resolution: Option<AnalysisObservations>,
    sources: BTreeMap<String, Digest>,
    observations: Vec<AnalysisObservations>,
    producers: HashSet<String>,
    /// The workspace paths the producers wrote. A checkout that reads this
    /// record before its own producers ran has none of them yet.
    #[serde(default)]
    outputs: BTreeSet<String>,
    extractions: Vec<DeclaredActionOperation>,
    /// Incremental dedupe index so repeated observations across dozens of
    /// expansions never accumulate tens of thousands of duplicate entries in RAM.
    #[serde(skip)]
    seen_observations: FxHashSet<Observation>,
}

#[derive(Deserialize, Serialize)]
struct Snapshot {
    schema: String,
    key: String,
    #[serde(default)]
    loading: Option<struo_frontend::LoadingInputs>,
    graph: CachedGraph,
    evidence: Evidence,
}

fn key(engine: &AnalysisEngine, workspace: &Path, graph: &[GraphTarget]) -> Option<String> {
    let resources = struo_frontend::analysis::analysis_resource_pool();
    let _permit = resources.try_reserve_memory(MEMORY_BYTES)?;
    let identity = current_executable_identity()?;
    let mut graph = graph.iter().collect::<Vec<_>>();
    graph.sort_by(|a, b| a.label.id.cmp(&b.label.id));
    let first = engine.graph_analysis_key(
        graph.first()?,
        workspace,
        &[],
        &BTreeMap::new(),
        "deferred-replay.v2",
        &identity,
    )?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(first.as_bytes());
    let mut writer = BufWriter::new(&mut hasher);
    serde_json::to_writer(&mut writer, &CachedGraph::encode_definitions(graph)).ok()?;
    writer.flush().ok()?;
    drop(writer);
    Some(hasher.finalize().to_hex().to_string())
}

/// A seed's replay key and shared slot, which reading a stored graph already
/// computed and the build's replay state reuses.
pub(super) struct ReplayParts {
    key: String,
    slot: Option<shared::Slot>,
}

impl ReplayParts {
    pub(super) fn local_only(key: String) -> Self {
        Self { key, slot: None }
    }
}

impl ReplayState {
    pub(super) fn new(
        engine: &AnalysisEngine,
        workspace: &Path,
        cache_root: &Path,
        graph: &[GraphTarget],
    ) -> Option<Arc<Self>> {
        graph
            .iter()
            .any(|target| target.deferred.is_some())
            .then_some(())?;
        Some(Self::from_parts(ReplayParts {
            key: key(engine, workspace, graph)?,
            slot: shared::Slot::open(engine, workspace, cache_root, graph),
        }))
    }

    pub(super) fn from_parts(parts: ReplayParts) -> Arc<Self> {
        Arc::new(Self {
            key: parts.key,
            shared: parts.slot,
            loading: Mutex::default(),
            observations: Mutex::default(),
            extractions: Mutex::default(),
            evidence: Mutex::new(Some(Evidence::default())),
            written: Mutex::default(),
            settled: std::sync::atomic::AtomicBool::new(false),
        })
    }

    pub(super) fn key(&self) -> &str {
        &self.key
    }

    pub(super) fn written_snapshot(&self) -> Option<LocalSnapshot> {
        self.written.lock().expect("written snapshot lock").clone()
    }

    pub(super) fn record_loading(&self, loading: &struo_frontend::LoadingInputs) {
        *self.loading.lock().expect("definition loading lock") = Some(loading.clone());
    }

    /// Seed this session's evidence from a validated partial snapshot loaded
    /// before scheduling, so settling the remaining targets preserves all
    /// evidence from the already-settled portion.
    pub(super) fn seed_evidence(&self, prior: Evidence) {
        let mut slot = self.evidence.lock().expect("definition evidence lock");
        let mut seeded = match slot.take() {
            Some(current) => current.joined(&prior).unwrap_or(prior),
            None => prior,
        };
        seeded.rebuild_seen();
        *slot = Some(seeded);
    }

    pub(super) fn record_resolution(&self, observations: &AnalysisObservations) {
        if let Some(evidence) = self
            .evidence
            .lock()
            .expect("definition evidence lock")
            .as_mut()
        {
            evidence.set_resolution(observations.clone());
        }
    }

    pub(super) fn invalidate(&self) {
        *self.evidence.lock().expect("definition evidence lock") = None;
    }

    pub(super) fn observe(
        &self,
        id: &str,
        observations: &AnalysisObservations,
        actions: &[DeclaredAction],
    ) {
        if actions.iter().any(|action| {
            action.inherit_parent_env
                || action.is_workspace_capture()
                || matches!(
                    action.operation,
                    Some(DeclaredActionOperation::ExpandActions { .. })
                )
        }) {
            self.invalidate();
            return;
        }
        if self
            .evidence
            .lock()
            .expect("definition evidence lock")
            .is_none()
        {
            return;
        }
        let extracted: Vec<_> = actions
            .iter()
            .filter_map(|action| match &action.operation {
                Some(operation @ DeclaredActionOperation::ExtractArchive { .. }) => {
                    Some(operation.clone())
                }
                _ => None,
            })
            .collect();
        if !extracted.is_empty() {
            self.extractions
                .lock()
                .expect("definition extractions lock")
                .insert(id.to_owned(), extracted);
        }
        self.observations
            .lock()
            .expect("definition observations lock")
            .insert(id.to_owned(), observations.clone());
    }

    pub(super) fn expanded(
        &self,
        producers: &[String],
        observations: &AnalysisObservations,
        targets: &HashMap<String, Arc<GraphTarget>>,
        outcomes: &HashMap<String, BuildOutcome>,
    ) {
        self.settled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let mut evidence = self.evidence.lock().expect("definition evidence lock");
        let Some(record) = evidence.as_mut() else {
            return;
        };
        let mut observed = self
            .observations
            .lock()
            .expect("definition observations lock");
        let mut extractions = self
            .extractions
            .lock()
            .expect("definition extractions lock");
        let mut pending = producers.to_vec();
        let mut seen_def_groups = rustc_hash::FxHashSet::default();
        record.push_observations(observations);
        while let Some(id) = pending.pop() {
            if !record.producers.insert(id.clone()) {
                continue;
            }
            let Some((producer, outcome, observations)) = targets
                .get(&id)
                .zip(outcomes.get(&id))
                .and_then(|(producer, outcome)| {
                    observed.remove(&id).map(|obs| (producer, outcome, obs))
                })
            else {
                *evidence = None;
                return;
            };
            // An uncached action's answer is evidence only when every path
            // it read was tracked; the replay asks the host about each again.
            let tracked =
                if super::has_uncached_actions(outcome.cache_state, &outcome.per_action_outcomes) {
                    let Some(reads) = outcome
                        .tracked_reads
                        .as_ref()
                        .filter(|reads| reads.is_complete())
                    else {
                        *evidence = None;
                        return;
                    };
                    Some(reads)
                } else {
                    None
                };
            let Some(sources) = outcome.source_digests.as_ref() else {
                *evidence = None;
                return;
            };
            for (path, digest) in sources {
                if record
                    .sources
                    .insert(path.clone(), *digest)
                    .is_some_and(|old| old != *digest)
                {
                    *evidence = None;
                    return;
                }
            }
            record.push_observations(&observations);
            if let Some(tracked) = tracked {
                record.push_observations(tracked);
            }
            record.outputs.extend(outcome.outputs.iter().cloned());
            if let Some(ops) = extractions.remove(&id) {
                record.push_extractions(ops.iter());
            }
            for dep in producer
                .deps
                .iter()
                .chain(producer.dependency_edges.values().flatten())
            {
                if !record.producers.contains(dep) {
                    pending.push(dep.clone());
                }
            }
            if !producer.definition_deps.is_empty()
                && seen_def_groups.insert(Arc::as_ptr(&producer.definition_deps) as usize)
            {
                for dep in producer.definition_ids() {
                    if !record.producers.contains(dep) {
                        pending.push(dep.clone());
                    }
                }
            }
        }
    }

    pub(super) fn store(
        &self,
        workspace: &Path,
        targets: &HashMap<String, Arc<GraphTarget>>,
    ) -> Option<(Digest, Vec<u8>)> {
        if targets.values().any(|target| target.deferred.is_some()) {
            return None;
        }
        let evidence = self.evidence.lock().expect("definition evidence lock");
        let evidence = evidence.as_ref()?;
        self.write(None, workspace, targets.values().map(Arc::as_ref), evidence)
    }

    /// Store what this build settled when some targets are still deferred, by
    /// adding it to what an earlier build of the same derivation settled and
    /// stored. Builds that each settle a part, such as one per configuration,
    /// together leave the whole graph and the evidence of every producer
    /// behind it, which a read-only command then checks as one record.
    pub(super) fn finish(
        &self,
        engine: &AnalysisEngine,
        workspace: &Path,
        targets: &HashMap<String, Arc<GraphTarget>>,
    ) -> Option<(Digest, Vec<u8>)> {
        if !targets.values().any(|target| target.deferred.is_some())
            || !self.settled.load(std::sync::atomic::Ordering::Relaxed)
        {
            return None;
        }
        let evidence = self.evidence.lock().expect("definition evidence lock");
        let current = evidence.as_ref()?;
        let mut graph = targets
            .values()
            .map(|target| (target.label.id.as_str(), target.as_ref()))
            .collect::<BTreeMap<_, _>>();
        let prior = reader::prior(engine, workspace, &self.key);
        let mut merged = None;
        if let Some((settled, earlier)) = &prior {
            for target in settled {
                match graph.get(target.label.id.as_str()) {
                    Some(own) if own.deferred.is_none() => {
                        if target.deferred.is_none() && *own != target {
                            return None;
                        }
                    }
                    Some(_) if target.deferred.is_some() => {}
                    _ => {
                        graph.insert(target.label.id.as_str(), target);
                    }
                }
            }
            let evidence = current.joined(earlier)?;
            merged = Some(evidence);
        }
        self.write(
            Some(engine),
            workspace,
            graph.into_values(),
            merged.as_ref().unwrap_or(current),
        )
    }

    fn write<'a>(
        &self,
        engine: Option<&AnalysisEngine>,
        workspace: &Path,
        targets: impl Iterator<Item = &'a GraphTarget>,
        evidence: &Evidence,
    ) -> Option<(Digest, Vec<u8>)> {
        #[derive(Serialize)]
        struct SnapshotRef<'a> {
            schema: &'static str,
            key: &'a str,
            loading: &'a struo_frontend::LoadingInputs,
            graph: CachedGraph,
            evidence: &'a Evidence,
        }

        let resources = struo_frontend::analysis::analysis_resource_pool();
        let _permit = resources.try_reserve_memory(MEMORY_BYTES)?;
        let loading = self.loading.lock().expect("definition loading lock");
        let loading = loading.as_ref()?;
        if loading.validate_current().is_err() {
            return None;
        }
        evidence.resolution.as_ref()?;
        let mut graph = targets.collect::<Vec<_>>();
        graph.sort_by(|a, b| a.label.id.cmp(&b.label.id));
        let complete = graph.iter().all(|target| target.deferred.is_none());
        let compact_evidence = evidence.deduplicated();
        let graph_validated = engine.is_some_and(|engine| {
            let awaited = reader::awaited_outputs(workspace, &compact_evidence.outputs);
            engine
                .validate_graph_refs_awaiting(workspace, &graph, &|source| awaited.produces(source))
                .is_empty()
        });
        let record = SnapshotRef {
            schema: SCHEMA,
            key: &self.key,
            loading,
            graph: CachedGraph::encode(graph),
            evidence: &compact_evidence,
        };
        let result = (|| -> anyhow::Result<Option<(Digest, Vec<u8>)>> {
            let directory = workspace.join(".struo");
            let temporary = super::cache_record::stage_json(&directory, &record)?;
            anyhow::ensure!(
                temporary.as_file().metadata()?.len() <= MAX_BYTES,
                "deferred graph replay exceeds size limit"
            );
            let name = if complete { SETTLED } else { PARTIAL };
            let path = directory.join(name);
            archive_previous(&directory, name, &self.key);
            clear_position(workspace, name);
            temporary.persist(&path)?;
            if complete {
                // Leaves another derivation's progress under its own name.
                archive_previous(&directory, PARTIAL, &self.key);
                remove_stored(&directory, PARTIAL);
            }
            let bytes = std::fs::read(&path)?;
            *self.written.lock().expect("written snapshot lock") = Some(LocalSnapshot {
                name: name.to_owned(),
                key: self.key.clone(),
                digest: Digest::of_bytes(&bytes),
                observed_outputs: None,
                graph_validated,
            });
            let kind = if complete {
                shared::Kind::Complete
            } else {
                shared::Kind::Partial
            };
            let remote = self
                .shared
                .as_ref()
                .and_then(|shared| shared.store(kind, &bytes, &self.key));
            Ok(remote)
        })();
        match result {
            Ok(remote) => remote,
            Err(error) => {
                tracing::debug!(%error, "could not persist deferred graph replay");
                None
            }
        }
    }
}

/// Publish a folded snapshot (or per-step expansion payload) to the remote
/// cache under `key`. Best-effort: a remote cache error never fails the build.
pub(super) async fn publish_remote(cache: CacheProvider, key: Digest, folded: Vec<u8>) {
    if !cache.has_remote() || folded.len() as u64 > MAX_BYTES {
        return;
    }
    let result = async {
        let blob = cache.put_blob(&folded).await?;
        let record = ActionResult {
            exit_code: 0,
            stdout: Some(blob),
            stderr: None,
            outputs: BTreeMap::new(),
        };
        cache.put_action_result(&key, &record).await
    }
    .await;
    if let Err(error) = result {
        tracing::debug!(%key, %error, "could not publish resolution record to remote cache");
    }
}

impl Evidence {
    fn set_resolution(&mut self, resolution: AnalysisObservations) {
        self.seen_observations
            .extend(resolution.entries().iter().cloned());
        self.resolution = Some(resolution);
    }

    fn rebuild_seen(&mut self) {
        self.seen_observations.clear();
        for ledger in self.resolution.iter().chain(&self.observations) {
            self.seen_observations
                .extend(ledger.entries().iter().cloned());
        }
    }

    fn push_observations(&mut self, observations: &AnalysisObservations) {
        if let Some(unique) = observations.filter_unique(&mut self.seen_observations) {
            self.observations.push(unique);
        }
    }

    fn push_extractions<'a>(
        &mut self,
        operations: impl IntoIterator<Item = &'a DeclaredActionOperation>,
    ) {
        for operation in operations {
            if !self.extractions.contains(operation) {
                self.extractions.push(operation.clone());
            }
        }
    }

    fn deduplicated(&self) -> Self {
        let mut compacted = Self {
            sources: self.sources.clone(),
            producers: self.producers.clone(),
            outputs: self.outputs.clone(),
            ..Self::default()
        };
        if let Some(resolution) = &self.resolution {
            compacted.set_resolution(resolution.clone());
        }
        for ledger in &self.observations {
            compacted.push_observations(ledger);
        }
        compacted.push_extractions(&self.extractions);
        compacted
    }

    /// This build's evidence with an earlier build's added, or `None` when
    /// the two read one source with different content.
    fn joined(&self, earlier: &Self) -> Option<Self> {
        let mut sources = earlier.sources.clone();
        for (path, digest) in &self.sources {
            if sources
                .insert(path.clone(), *digest)
                .is_some_and(|old| old != *digest)
            {
                return None;
            }
        }
        let mut producers = earlier.producers.clone();
        producers.extend(self.producers.iter().cloned());
        let mut outputs = earlier.outputs.clone();
        outputs.extend(self.outputs.iter().cloned());
        let mut merged = Self {
            sources,
            producers,
            outputs,
            ..Self::default()
        };
        // Repeated builds bring the same answers again; each is kept once so
        // the record does not grow with every build.
        if let Some(resolution) = self
            .resolution
            .clone()
            .or_else(|| earlier.resolution.clone())
        {
            merged.set_resolution(resolution);
        }
        for ledger in earlier
            .observations
            .iter()
            .chain(earlier.resolution.as_ref())
            .chain(&self.observations)
        {
            merged.push_observations(ledger);
        }
        merged.push_extractions(earlier.extractions.iter().chain(&self.extractions));
        Some(merged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_position(instance: &str, source_gen: u64, output_gen: u64) -> ChangePosition {
        ChangePosition {
            instance_id: instance.to_owned(),
            source_generation: source_gen,
            output_generation: output_gen,
        }
    }

    #[test]
    fn position_stamp_binds_key_digest_and_position_and_clears_on_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".struo")).unwrap();
        let digest = Digest::of_bytes(b"snapshot-v1");
        let other_digest = Digest::of_bytes(b"snapshot-v2");
        let p1 = sample_position("watcher-a", 1, 2);
        let p2 = sample_position("watcher-a", 2, 2);
        let snapshot = LocalSnapshot {
            name: SETTLED.to_owned(),
            key: "seed-k".to_owned(),
            digest,
            observed_outputs: None,
            graph_validated: true,
        };

        assert!(!position_matches(
            dir.path(),
            SETTLED,
            "seed-k",
            digest,
            &p1
        ));
        record_position(dir.path(), &snapshot, &p1);
        assert!(position_matches(dir.path(), SETTLED, "seed-k", digest, &p1));
        assert!(!position_matches(dir.path(), SETTLED, "other", digest, &p1));
        assert!(!position_matches(
            dir.path(),
            SETTLED,
            "seed-k",
            other_digest,
            &p1
        ));
        assert!(!position_matches(
            dir.path(),
            SETTLED,
            "seed-k",
            digest,
            &p2
        ));
        assert!(!position_matches(
            dir.path(),
            PARTIAL,
            "seed-k",
            digest,
            &p1
        ));

        clear_position(dir.path(), SETTLED);
        assert!(!position_matches(
            dir.path(),
            SETTLED,
            "seed-k",
            digest,
            &p1
        ));
    }

    #[test]
    fn outputs_untouched_rejects_overlap_and_overflow_while_allowing_disjoint_writes() {
        let validated = LocalSnapshot {
            name: SETTLED.to_owned(),
            key: "seed-k".to_owned(),
            digest: Digest::of_bytes(b"x"),
            observed_outputs: Some(BTreeSet::from([".struo/out/left/record.json".to_owned()])),
            graph_validated: true,
        };
        assert!(validated.outputs_untouched(Some(&[".struo/out/other/a.txt".to_owned()])));
        assert!(!validated.outputs_untouched(None));
        assert!(!validated.outputs_untouched(Some(&[".struo/out/left/record.json".to_owned()])));
        assert!(!validated.outputs_untouched(Some(&[".struo/out/left".to_owned()])));
        assert!(validated.outputs_untouched(Some(&[".struo/out/left2/record.json".to_owned()])));
    }
}
