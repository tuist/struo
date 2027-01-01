use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

use struo_cas::{CacheProvider, Digest};
use struo_frontend::analysis::{AnalysisEngine, CommandPolicy, Observation, UnchangedWorkspace};
use struo_frontend::GraphTarget;

use super::{
    key, shared, Evidence, LocalSnapshot, ReplayParts, Snapshot, MAX_BYTES, MEMORY_BYTES, SCHEMA,
};
use struo_session::commands::change_tracker::ChangePosition;

/// Result of attempting to load a settled graph alongside eager remote action
/// bundle prefetching.
pub(in crate::analysis) struct SettledGraphLoad {
    pub(in crate::analysis) graph: Option<Vec<GraphTarget>>,
    pub(in crate::analysis) complete: bool,
    pub(in crate::analysis) partial_evidence: Option<Evidence>,
    pub(in crate::analysis) validated_snapshot: Option<LocalSnapshot>,
    pub(in crate::analysis) slot_remote_key: Option<struo_cas::Digest>,
    pub(in crate::analysis) prefetched_bundle: usize,
    /// The seed's key and slot, already computed, for the replay state.
    pub(in crate::analysis) replay_parts: Option<ReplayParts>,
}

impl SettledGraphLoad {
    fn none(slot_remote_key: Option<struo_cas::Digest>, prefetched_bundle: usize) -> Self {
        Self {
            graph: None,
            complete: false,
            partial_evidence: None,
            validated_snapshot: None,
            slot_remote_key,
            prefetched_bundle,
            replay_parts: None,
        }
    }
}

pub fn replay(
    engine: &AnalysisEngine,
    workspace: &Path,
    seed: Vec<GraphTarget>,
) -> Vec<GraphTarget> {
    if !seed.iter().any(|target| target.deferred.is_some()) {
        return seed;
    }
    match read_settled(engine, workspace, &seed, &UnchangedWorkspace::Unknown, None) {
        Ok((graph, _)) => graph,
        Err(reason) => {
            tracing::debug!(reason, "could not replay stored settled graph");
            seed
        }
    }
}

/// Deterministic remote action-bundle key derived from the settled-graph slot
/// key and the requested root target ID so a fresh checkout can prefetch the
/// bundle and its output blobs in parallel with loading the settled graph.
pub(in crate::analysis) fn action_bundle_key_for_slot(
    slot_remote_key: &struo_cas::Digest,
    root_id: &str,
) -> struo_cas::Digest {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"struo.action-bundle.v2\0");
    hasher.update(slot_remote_key.as_bytes());
    hasher.update(b"\0");
    hasher.update(root_id.as_bytes());
    struo_cas::Digest::from_bytes(*hasher.finalize().as_bytes())
}

/// The graph `seed` settled into, when everything that resolution observed
/// still holds. Complete snapshots are tried first (workspace, local shared
/// cache, remote cache overlapped with remote action-bundle prefetching for
/// `prefetch_roots`); if none holds, partially settled snapshots are tried in
/// the same order so a build can reuse already-settled targets and only expand
/// the remaining deferred targets on demand. Read-only queries never call this;
/// they call [`replay`], which requires a complete local snapshot.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub(in crate::analysis) async fn settled_with_cache(
    engine: &AnalysisEngine,
    workspace: &Path,
    cache: &CacheProvider,
    seed: &[GraphTarget],
    prefetch_roots: &[String],
    unchanged: &UnchangedWorkspace,
    expected_position: Option<&ChangePosition>,
    skip_local_key: Option<&str>,
) -> SettledGraphLoad {
    if !seed.iter().any(|target| target.deferred.is_some()) {
        return SettledGraphLoad::none(None, 0);
    }
    let local_key = key(engine, workspace, seed);
    let skip_local = local_key
        .as_deref()
        .is_some_and(|key| skip_local_key == Some(key));
    let complete_reason = if skip_local {
        "local settled graph already failed validation"
    } else if let Some(local_key) = local_key.as_deref() {
        match read(
            engine,
            workspace,
            super::SETTLED,
            local_key,
            false,
            unchanged,
            expected_position,
        ) {
            Ok((targets, _, validated)) => {
                return SettledGraphLoad {
                    graph: Some(targets),
                    complete: true,
                    partial_evidence: None,
                    validated_snapshot: Some(validated),
                    slot_remote_key: None,
                    prefetched_bundle: 0,
                    replay_parts: None,
                };
            }
            Err(reason) => reason,
        }
    } else {
        "stored graph settled another derivation"
    };
    let mut slot = shared::Slot::open(engine, workspace, cache.root(), seed);
    let slot_remote_key = slot
        .as_ref()
        .map(|slot| slot.remote_key(shared::Kind::Complete));
    let mut prefetched_bundle = 0usize;

    if let Some(slot) = &slot {
        if let Ok((targets, _)) = try_shared_local(
            engine,
            workspace,
            slot,
            shared::Kind::Complete,
            local_key.as_deref(),
        ) {
            tracing::debug!(
                reason = complete_reason,
                complete = true,
                targets = targets.len(),
                "reused the settled graph another checkout shared"
            );
            return SettledGraphLoad {
                graph: Some(targets),
                complete: true,
                partial_evidence: None,
                validated_snapshot: None,
                slot_remote_key,
                prefetched_bundle: 0,
                replay_parts: None,
            };
        }
        if cache.has_remote() {
            let remote_key = slot.remote_key(shared::Kind::Complete);
            let staging_dir = workspace.join(".struo/out");
            let strip_header = Some(struo_core::file_blob_prefetch_header());
            let bundle_prefetch = async {
                let mut total = 0usize;
                for root_id in prefetch_roots.iter().take(4) {
                    let bundle_key = action_bundle_key_for_slot(&remote_key, root_id);
                    total += cache
                        .prefetch_action_bundle_with_outputs(
                            &bundle_key,
                            Some(staging_dir.clone()),
                            strip_header,
                        )
                        .await
                        .unwrap_or(0);
                }
                total
            };
            let (remote_complete, fetched_bundle) = tokio::join!(
                try_shared_remote(
                    engine,
                    workspace,
                    cache,
                    slot,
                    shared::Kind::Complete,
                    local_key.as_deref(),
                ),
                bundle_prefetch,
            );
            prefetched_bundle = fetched_bundle;
            if let Ok((targets, _)) = remote_complete {
                tracing::debug!(
                    reason = complete_reason,
                    complete = true,
                    targets = targets.len(),
                    "reused the settled graph from the remote cache"
                );
                return SettledGraphLoad {
                    graph: Some(targets),
                    complete: true,
                    partial_evidence: None,
                    validated_snapshot: None,
                    slot_remote_key,
                    prefetched_bundle,
                    replay_parts: None,
                };
            }
        }
    }

    if !skip_local {
        if let Some(local_key) = local_key.as_deref() {
            if let Ok((targets, evidence, validated)) = read(
                engine,
                workspace,
                super::PARTIAL,
                local_key,
                true,
                unchanged,
                expected_position,
            ) {
                tracing::debug!(
                    reason = complete_reason,
                    targets = targets.len(),
                    "reused the workspace's partially settled graph"
                );
                return SettledGraphLoad {
                    graph: Some(targets),
                    complete: false,
                    partial_evidence: Some(evidence),
                    validated_snapshot: Some(validated),
                    slot_remote_key,
                    prefetched_bundle,
                    replay_parts: Some(ReplayParts {
                        key: local_key.to_owned(),
                        slot: slot.take(),
                    }),
                };
            }
        }
    }

    if let Some(slot) = &slot {
        if let Ok((targets, evidence)) = try_shared_local(
            engine,
            workspace,
            slot,
            shared::Kind::Partial,
            local_key.as_deref(),
        ) {
            tracing::debug!(
                reason = complete_reason,
                complete = false,
                targets = targets.len(),
                "reused the settled graph another checkout shared"
            );
            return SettledGraphLoad {
                graph: Some(targets),
                complete: false,
                partial_evidence: Some(evidence),
                validated_snapshot: None,
                slot_remote_key,
                prefetched_bundle,
                replay_parts: None,
            };
        }
        if cache.has_remote() {
            if let Ok((targets, evidence)) = try_shared_remote(
                engine,
                workspace,
                cache,
                slot,
                shared::Kind::Partial,
                local_key.as_deref(),
            )
            .await
            {
                tracing::debug!(
                    reason = complete_reason,
                    complete = false,
                    targets = targets.len(),
                    "reused the settled graph from the remote cache"
                );
                return SettledGraphLoad {
                    graph: Some(targets),
                    complete: false,
                    partial_evidence: Some(evidence),
                    validated_snapshot: None,
                    slot_remote_key,
                    prefetched_bundle,
                    replay_parts: None,
                };
            }
        }
    }

    tracing::debug!(
        reason = complete_reason,
        "settled graph is not reusable; resolving the graph again"
    );
    SettledGraphLoad::none(slot_remote_key, prefetched_bundle)
}

fn try_shared_local(
    engine: &AnalysisEngine,
    workspace: &Path,
    slot: &shared::Slot,
    kind: shared::Kind,
    local_key: Option<&str>,
) -> Result<(Vec<GraphTarget>, Evidence), &'static str> {
    let partial = kind == shared::Kind::Partial;
    let (snapshot, text) = slot.read(kind)?;
    let (targets, evidence) = validate(
        engine,
        workspace,
        snapshot,
        partial,
        &UnchangedWorkspace::Unknown,
        false,
    )?;
    if let Some(local) = local_key {
        slot.adopt(kind, workspace, text, local);
    }
    Ok((targets, evidence))
}

async fn try_shared_remote(
    engine: &AnalysisEngine,
    workspace: &Path,
    cache: &CacheProvider,
    slot: &shared::Slot,
    kind: shared::Kind,
    local_key: Option<&str>,
) -> Result<(Vec<GraphTarget>, Evidence), &'static str> {
    let partial = kind == shared::Kind::Partial;
    let remote_key = slot.remote_key(kind);
    let hit = cache
        .lookup_action_result_lazy(&remote_key)
        .await
        .map_err(|_| "remote cache lookup failed")?
        .ok_or("no remote settled graph")?;
    let digest = hit
        .result
        .stdout
        .ok_or("remote settled graph has no payload")?;
    let (folded, truncated) = cache
        .read_blob_limited(&digest, MAX_BYTES, false)
        .await
        .map_err(|_| "remote settled graph blob unavailable")?;
    if truncated {
        return Err("remote settled graph exceeds its size limit");
    }
    let resources = struo_frontend::analysis::analysis_resource_pool();
    let _permit = resources
        .try_reserve_memory(MEMORY_BYTES)
        .ok_or("memory reservation unavailable")?;
    let (snapshot, text) = slot.decode_remote_folded(&folded)?;
    let (targets, evidence) = validate(
        engine,
        workspace,
        snapshot,
        partial,
        &UnchangedWorkspace::Unknown,
        false,
    )?;
    let slot_bg = slot.clone();
    let workspace_bg = workspace.to_path_buf();
    let local_key_bg = local_key.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        slot_bg.adopt_remote(kind, &workspace_bg, folded, text, local_key_bg.as_deref());
    });
    Ok((targets, evidence))
}

pub(in crate::analysis) struct DirectReplay {
    pub(in crate::analysis) graph: Vec<GraphTarget>,
    pub(in crate::analysis) complete: bool,
    pub(in crate::analysis) partial_evidence: Option<Evidence>,
    pub(in crate::analysis) validated: LocalSnapshot,
    pub(in crate::analysis) replay_parts: Option<ReplayParts>,
}

/// Read the workspace's own settled or partially settled graph directly from a
/// precomputed seed key, avoiding deriving or decoding the seed graph when it
/// will not be needed.
pub(in crate::analysis) fn settled_or_partial_by_key(
    engine: &AnalysisEngine,
    workspace: &Path,
    key: &str,
    unchanged: &UnchangedWorkspace,
    expected_position: Option<&ChangePosition>,
) -> Option<DirectReplay> {
    if let Ok((graph, _, validated)) = read(
        engine,
        workspace,
        super::SETTLED,
        key,
        false,
        unchanged,
        expected_position,
    ) {
        return Some(DirectReplay {
            graph,
            complete: true,
            partial_evidence: None,
            validated,
            replay_parts: None,
        });
    }
    let (graph, evidence, validated) = read(
        engine,
        workspace,
        super::PARTIAL,
        key,
        true,
        unchanged,
        expected_position,
    )
    .ok()?;
    Some(DirectReplay {
        graph,
        complete: false,
        partial_evidence: Some(evidence),
        validated,
        replay_parts: Some(ReplayParts::local_only(key.to_owned())),
    })
}

/// The stored settled graph, or the first reason it no longer answers `seed`.
fn read_settled(
    engine: &AnalysisEngine,
    workspace: &Path,
    seed: &[GraphTarget],
    unchanged: &UnchangedWorkspace,
    expected_position: Option<&ChangePosition>,
) -> Result<(Vec<GraphTarget>, LocalSnapshot), &'static str> {
    let key = key(engine, workspace, seed).ok_or("stored graph settled another derivation")?;
    read(
        engine,
        workspace,
        super::SETTLED,
        &key,
        false,
        unchanged,
        expected_position,
    )
    .map(|(graph, _, validated)| (graph, validated))
}

/// The graph and evidence an earlier build of the derivation `key` stored with
/// some of its targets still deferred, when everything it observed still
/// holds. Only a later build that adds what it settled itself reads it;
/// read-only queries never start from a graph that is still deferred.
pub(super) fn prior(
    engine: &AnalysisEngine,
    workspace: &Path,
    key: &str,
) -> Option<(Vec<GraphTarget>, Evidence)> {
    read(
        engine,
        workspace,
        super::PARTIAL,
        key,
        true,
        &UnchangedWorkspace::Unknown,
        None,
    )
    .map(|(graph, evidence, _)| (graph, evidence))
    .ok()
}

/// Whether the workspace stores partial progress of a derivation other than
/// `key`, which this derivation's progress must not replace. What another
/// version of Struo stored is of no use to this one, and would otherwise keep
/// every build after an upgrade from storing its own.
pub(super) fn stores_other(workspace: &Path, key: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Key {
        key: String,
        #[serde(default)]
        executable: Option<String>,
    }
    let resources = struo_frontend::analysis::analysis_resource_pool();
    let Some(_permit) = resources.try_reserve_memory(MEMORY_BYTES) else {
        return true;
    };
    let Ok(file) = std::fs::File::open(workspace.join(".struo").join(super::PARTIAL)) else {
        return false;
    };
    let mut text = Vec::new();
    if file.take(MAX_BYTES + 1).read_to_end(&mut text).is_err() {
        return true;
    }
    serde_json::from_slice::<Key>(&text).map_or(true, |stored| {
        stored.key != key && stored.executable == super::current_executable_identity()
    })
}

#[allow(clippy::too_many_arguments)]
fn read(
    engine: &AnalysisEngine,
    workspace: &Path,
    name: &'static str,
    key: &str,
    partial: bool,
    unchanged: &UnchangedWorkspace,
    expected_position: Option<&ChangePosition>,
) -> Result<(Vec<GraphTarget>, Evidence, LocalSnapshot), &'static str> {
    match read_file(
        engine,
        workspace,
        name,
        key,
        partial,
        unchanged,
        expected_position,
    ) {
        Ok(result) => Ok(result),
        Err(reason)
            if name == super::SETTLED
                && matches!(
                    reason,
                    "no settled graph is stored" | "stored graph settled another derivation"
                ) =>
        {
            let Some(keyed) = super::keyed_settled_name(key) else {
                return Err(reason);
            };
            read_file(
                engine,
                workspace,
                &keyed,
                key,
                partial,
                unchanged,
                expected_position,
            )
            .map_err(|_| reason)
        }
        Err(reason) => Err(reason),
    }
}

#[allow(clippy::too_many_arguments)]
fn read_file(
    engine: &AnalysisEngine,
    workspace: &Path,
    name: &str,
    key: &str,
    partial: bool,
    unchanged: &UnchangedWorkspace,
    expected_position: Option<&ChangePosition>,
) -> Result<(Vec<GraphTarget>, Evidence, LocalSnapshot), &'static str> {
    let started = std::time::Instant::now();
    let resources = struo_frontend::analysis::analysis_resource_pool();
    let _permit = resources
        .try_reserve_memory(MEMORY_BYTES)
        .ok_or("memory reservation unavailable")?;
    let file = std::fs::File::open(workspace.join(".struo").join(name))
        .map_err(|_| "no settled graph is stored")?;
    if file
        .metadata()
        .map_err(|_| "stored graph is unreadable")?
        .len()
        > MAX_BYTES
    {
        return Err("stored graph exceeds its size limit");
    }
    // The reservation covers the text: parsing it from memory takes a
    // fraction of the time parsing it through a reader does.
    let mut text = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut text)
        .map_err(|_| "stored graph is unreadable")?;
    let read_ms = started.elapsed().as_millis();
    let digest = Digest::of_bytes(&text);
    let snapshot: Snapshot =
        serde_json::from_slice(&text).map_err(|_| "stored graph is unreadable")?;
    let parse_ms = started.elapsed().as_millis() - read_ms;
    drop(text);
    if snapshot.schema != SCHEMA {
        return Err("stored graph has another schema");
    }
    if snapshot.key != key {
        return Err("stored graph settled another derivation");
    }
    let (effective_unchanged, graph_previously_validated) = match (unchanged, expected_position) {
        (UnchangedWorkspace::Except(_), Some(expected)) => {
            match super::position_match(workspace, name, key, digest, expected) {
                super::PositionMatch::Matched { graph_validated } => (unchanged, graph_validated),
                super::PositionMatch::None => (&UnchangedWorkspace::Unknown, false),
            }
        }
        _ => (&UnchangedWorkspace::Unknown, false),
    };
    let result = validate(
        engine,
        workspace,
        snapshot,
        partial,
        effective_unchanged,
        graph_previously_validated,
    );
    tracing::debug!(
        name,
        read_ms,
        parse_ms,
        validate_ms = started.elapsed().as_millis() - read_ms - parse_ms,
        ok = result.is_ok(),
        reason = result.as_ref().err().copied().unwrap_or(""),
        "read stored deferred graph"
    );
    let (graph, evidence) = result?;
    let validated = LocalSnapshot {
        name: name.to_owned(),
        key: key.to_owned(),
        digest,
        observed_outputs: Some(evidence.outputs.clone()),
        graph_validated: true,
    };
    Ok((graph, evidence, validated))
}

/// The graph `snapshot` holds, or the first reason it does not describe
/// `workspace` as it is now.
#[allow(clippy::too_many_lines)]
fn validate(
    engine: &AnalysisEngine,
    workspace: &Path,
    snapshot: Snapshot,
    partial: bool,
    unchanged: &UnchangedWorkspace,
    graph_previously_validated: bool,
) -> Result<(Vec<GraphTarget>, Evidence), &'static str> {
    if snapshot.schema != SCHEMA {
        return Err("stored graph has another schema");
    }
    let graph = snapshot
        .graph
        .decode()
        .ok_or("stored graph is unreadable")?;
    if !partial && graph.iter().any(|target| target.deferred.is_some()) {
        return Err("stored graph still has deferred targets");
    }
    let awaited = Awaited::of(workspace, &snapshot.evidence.outputs);
    let loading = snapshot
        .loading
        .as_ref()
        .ok_or("stored graph has no loading evidence")?;
    let loading_result = match unchanged {
        UnchangedWorkspace::Except(changed) => {
            loading.validate_current_with_changes(workspace, changed)
        }
        UnchangedWorkspace::Unknown => loading.validate_current(),
    };
    loading_result.map_err(|_| "loading inputs changed")?;
    for operation in &snapshot.evidence.extractions {
        let struo_frontend::analysis::DeclaredActionOperation::ExtractArchive {
            source,
            destination,
            format,
            strip_components,
        } = operation
        else {
            return Err("stored extraction is not an archive extraction");
        };
        let invalid = "stored extraction no longer fits the workspace";
        struo_core::Action::ExtractArchive {
            source: struo_core::WorkspacePath::try_from(source.as_str()).map_err(|_| invalid)?,
            destination: struo_core::WorkspacePath::try_from(destination.as_str())
                .map_err(|_| invalid)?,
            format: *format,
            strip_components: *strip_components,
            input_digest: None,
        }
        .validate_workspace_paths(workspace)
        .map_err(|_| invalid)?;
    }
    for (path, expected) in &snapshot.evidence.sources {
        if struo_core::digest_source_path(workspace, path).ok() != Some(*expected) {
            return Err("producer sources changed");
        }
    }
    let resolution_obs = snapshot
        .evidence
        .resolution
        .as_ref()
        .ok_or("stored graph has no resolution evidence")?;
    let all_observations: Vec<&_> = std::iter::once(resolution_obs)
        .chain(&snapshot.evidence.observations)
        .collect();
    for observations in &all_observations {
        if observations
            .entries()
            .iter()
            .any(|entry| matches!(entry, Observation::Command { .. }))
        {
            return Err("resolution observed a command");
        }
    }
    let changed_paths = match unchanged {
        UnchangedWorkspace::Except(changed) => Some(changed),
        UnchangedWorkspace::Unknown => None,
    };
    let (obs_err, graph_invalid) = std::thread::scope(|scope| {
        let validate_handle = scope.spawn(|| {
            let diagnostics = match (graph_previously_validated, changed_paths) {
                (true, Some(changed)) => engine.validate_graph_sources_awaiting_changes(
                    workspace,
                    &graph,
                    &|source| awaited.produces(source),
                    changed,
                ),
                _ => engine.validate_graph_awaiting_changes(
                    workspace,
                    &graph,
                    &|source| awaited.produces(source),
                    changed_paths,
                ),
            };
            if let Some(first) = diagnostics.first() {
                tracing::debug!(code = %first.code, target = first.target.as_deref(), count = diagnostics.len(), "stored graph validation failed");
            }
            !diagnostics.is_empty()
        });
        let worker_count = struo_frontend::analysis::analysis_resource_pool()
            .limits()
            .cpu_slots
            .clamp(1, 8)
            .min(all_observations.len().max(1));
        let next = std::sync::atomic::AtomicUsize::new(0);
        let stale_found = std::sync::Mutex::new(None::<String>);
        let obs_ref = &all_observations;
        let next_ref = &next;
        let stale_ref = &stale_found;
        let awaited_ref = &awaited;
        if worker_count > 1 && all_observations.len() > 4 {
            std::thread::scope(|obs_scope| {
                for _ in 0..worker_count {
                    obs_scope.spawn(move || loop {
                        if stale_ref.lock().expect("stale lock poisoned").is_some() {
                            return;
                        }
                        let idx = next_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(observations) = obs_ref.get(idx) else {
                            return;
                        };
                        let asked;
                        let observations = if awaited_ref.is_empty() {
                            *observations
                        } else {
                            asked = observations.retaining(|entry| {
                                !entry.path().is_some_and(|path| awaited_ref.holds(path))
                            });
                            &asked
                        };
                        if let Some(stale) = engine.first_stale_observation_serial(
                            workspace,
                            observations,
                            CommandPolicy::TrustDeclaredInputs,
                            unchanged,
                        ) {
                            let mut slot = stale_ref.lock().expect("stale lock poisoned");
                            if slot.is_none() {
                                *slot = Some(stale);
                            }
                            return;
                        }
                    });
                }
            });
        } else {
            for observations in &all_observations {
                let asked;
                let observations = if awaited.is_empty() {
                    *observations
                } else {
                    asked = observations
                        .retaining(|entry| !entry.path().is_some_and(|path| awaited.holds(path)));
                    &asked
                };
                if let Some(stale) = engine.first_stale_observation(
                    workspace,
                    observations,
                    CommandPolicy::TrustDeclaredInputs,
                    unchanged,
                ) {
                    *stale_found.lock().expect("stale lock poisoned") = Some(stale);
                    break;
                }
            }
        }
        let stale = stale_found.into_inner().expect("stale lock poisoned");
        let graph_invalid = validate_handle
            .join()
            .expect("graph validation thread panicked");
        (stale, graph_invalid)
    });
    if let Some(stale) = obs_err {
        tracing::debug!(%stale, "stored graph observation no longer holds");
        return Err("host observations changed");
    }
    if graph_invalid {
        return Err("stored graph no longer validates");
    }
    Ok((graph, snapshot.evidence))
}

pub(super) fn awaited_outputs(workspace: &Path, written: &BTreeSet<String>) -> Awaited {
    Awaited::of(workspace, written)
}

/// The producer outputs a record names that this workspace does not have yet,
/// either because the record came from another checkout or because a build
/// restored its dependents from the cache without them. Each producer is a
/// cacheable target of the graph whose sources the record pins, so what it
/// writes here is what the resolution read, and an output it has not written
/// is not evidence that anything changed.
pub(super) struct Awaited {
    /// Workspace-relative paths.
    outputs: Vec<String>,
    /// The workspace path as observations spell it.
    roots: Vec<String>,
}

impl Awaited {
    fn of(workspace: &Path, written: &BTreeSet<String>) -> Self {
        let mut roots = vec![struo_core::command_path(workspace)];
        if let Ok(resolved) = std::fs::canonicalize(workspace) {
            roots.push(struo_core::command_path(&resolved));
        }
        roots.dedup();
        let outputs = written
            .iter()
            .filter(|output| {
                std::fs::symlink_metadata(workspace.join(output.as_str()))
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            })
            .cloned()
            .collect();
        Self { outputs, roots }
    }

    fn is_empty(&self) -> bool {
        self.outputs.is_empty()
    }

    /// Whether a producer writes the workspace-relative `path`, or the files a
    /// source pattern that starts with it matches.
    pub(super) fn produces(&self, path: &str) -> bool {
        self.outputs.iter().any(|output| {
            path.strip_prefix(output.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }

    /// Whether the host path `path` is one a producer writes.
    fn holds(&self, path: &str) -> bool {
        self.roots.iter().any(|root| {
            path.strip_prefix(root.as_str())
                .and_then(|rest| rest.strip_prefix(['/', '\\']))
                .is_some_and(|relative| self.produces(&relative.replace('\\', "/")))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_below_an_awaited_output_are_awaited() {
        let awaited = Awaited {
            outputs: vec![".struo/out/dep/source".to_string()],
            roots: vec!["/w/app".to_string(), "/private/w/app".to_string()],
        };
        assert!(awaited.produces(".struo/out/dep/source"));
        assert!(awaited.produces(".struo/out/dep/source/**/*"));
        assert!(!awaited.produces(".struo/out/dep/source-old/lib.rs"));
        assert!(!awaited.produces(".struo/out/dep"));
        assert!(!awaited.produces("src/lib.rs"));
        assert!(awaited.holds("/w/app/.struo/out/dep/source/README.md"));
        assert!(awaited.holds("/private/w/app/.struo/out/dep/source"));
        assert!(!awaited.holds("/w/app/build.rs"));
        assert!(!awaited.holds("/w/apps/.struo/out/dep/source/README.md"));
        assert!(!awaited.holds("/elsewhere/.struo/out/dep/source/README.md"));
    }
}
