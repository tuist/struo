//! Remember what building one target produced, so a target nothing touched is
//! not walked again.
//!
//! An invocation that recompiles one file still visits every target the root
//! depends on: reads its stored analysis, checks the answers that analysis got,
//! digests its declared inputs, composes an action digest, and asks the store
//! whether that action already ran. Each step is small and there are hundreds
//! of them, and for all but the handful of targets the edit reached, every one
//! of them arrives at the answer it arrived at last time.
//!
//! What makes skipping the visit sound is that a target's outcome follows from
//! its definition, its dependencies' outcomes, and the files it reads. The
//! first two are folded into the name below, so a dependency that rebuilt
//! changes the name of everything above it. The third is settled by the
//! filesystem watcher: it reports every workspace path that changed since the
//! record was written, and a record names both the files its actions declared
//! and the patterns its analysis expanded, so a file edited, created, or
//! deleted under either is a target that has to be visited.
//!
//! Without a watcher there is nothing to settle the third with, so every target
//! is visited. An outcome that must run on every invocation, because one of its
//! actions declined to be cached, is never recorded at all.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use struo_cas::{ActionResult, Digest};
use struo_core::{EvidenceCacheState, FingerprintStore, SandboxMode};
use struo_frontend::analysis::{
    AnalysisObservations, DeclaredInputs, Observation, SharedProvider, TransitiveSets,
};
use struo_frontend::GraphTarget;

use super::input_layers::{InputLayer, InputLayers};
use super::source_digest_cache::KnownChanges;
use super::{AvailableInput, BuildOutcome};
use crate::commands::change_tracker::ChangePosition;

// Earlier workspace outcomes could be recorded under a stale source key.
const SCHEMA: &str = "struo.target-outcomes.v13";
const INDEX: &str = "index.json";
const RECORDS: &str = "records";
const PACK: &str = "records.pack";
const PACK_MAGIC: &[u8; 8] = b"STRPACK3";

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    ctime_secs: i64,
    ctime_nanos: i64,
    ino: u64,
}

impl FileStamp {
    fn of_path(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let modified = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        #[cfg(unix)]
        let (ctime_secs, ctime_nanos, ino) = {
            use std::os::unix::fs::MetadataExt;
            (meta.ctime(), meta.ctime_nsec(), meta.ino())
        };
        #[cfg(not(unix))]
        let (ctime_secs, ctime_nanos, ino) = (0_i64, 0_i64, 0_u64);
        Some(Self {
            len: meta.len(),
            mtime_secs: modified.as_secs(),
            mtime_nanos: modified.subsec_nanos(),
            ctime_secs,
            ctime_nanos,
            ino,
        })
    }
}

struct PackedEntry {
    stamp: FileStamp,
    start: usize,
    end: usize,
}

struct PackedRecords {
    data: Vec<u8>,
    entries: std::collections::HashMap<String, PackedEntry>,
}

impl PackedRecords {
    fn open(path: &Path) -> Option<Self> {
        let data = std::fs::read(path).ok()?;
        if data.len() < PACK_MAGIC.len() || &data[..PACK_MAGIC.len()] != PACK_MAGIC {
            return None;
        }
        let mut cursor = PACK_MAGIC.len();
        let mut entries = std::collections::HashMap::new();
        while cursor < data.len() {
            let name_len = usize::try_from(u32::from_le_bytes(
                data.get(cursor..cursor + 4)?.try_into().ok()?,
            ))
            .ok()?;
            cursor += 4;
            let name = std::str::from_utf8(data.get(cursor..cursor + name_len)?)
                .ok()?
                .to_owned();
            cursor += name_len;
            let file_len = u64::from_le_bytes(data.get(cursor..cursor + 8)?.try_into().ok()?);
            cursor += 8;
            let mtime_secs = u64::from_le_bytes(data.get(cursor..cursor + 8)?.try_into().ok()?);
            cursor += 8;
            let mtime_nanos = u32::from_le_bytes(data.get(cursor..cursor + 4)?.try_into().ok()?);
            cursor += 4;
            let ctime_secs = i64::from_le_bytes(data.get(cursor..cursor + 8)?.try_into().ok()?);
            cursor += 8;
            let ctime_nanos = i64::from_le_bytes(data.get(cursor..cursor + 8)?.try_into().ok()?);
            cursor += 8;
            let ino = u64::from_le_bytes(data.get(cursor..cursor + 8)?.try_into().ok()?);
            cursor += 8;
            let body_len = usize::try_from(u32::from_le_bytes(
                data.get(cursor..cursor + 4)?.try_into().ok()?,
            ))
            .ok()?;
            cursor += 4;
            let start = cursor;
            let end = start.checked_add(body_len)?;
            if end > data.len() {
                return None;
            }
            entries.insert(
                name,
                PackedEntry {
                    stamp: FileStamp {
                        len: file_len,
                        mtime_secs,
                        mtime_nanos,
                        ctime_secs,
                        ctime_nanos,
                        ino,
                    },
                    start,
                    end,
                },
            );
            cursor = end;
        }
        Some(Self { data, entries })
    }

    fn get(&self, name: &str) -> Option<(FileStamp, &[u8])> {
        let entry = self.entries.get(name)?;
        Some((entry.stamp, self.data.get(entry.start..entry.end)?))
    }
}

/// A pattern set one target's analysis expanded, and where it was anchored.
///
/// The kind is recorded because it decides how a changed path is matched: a
/// walk is handed a directory and owns everything under it, while a glob owns
/// what its patterns select.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Expansion {
    kind: String,
    package: String,
    patterns: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Record {
    workspace_local: bool,
    /// Names the build: same name, same target definition and same dependency
    /// outcomes.
    key: String,
    /// Workspace paths the target's actions declared as inputs, excluding
    /// dependency outputs, which the name already accounts for.
    sources: DeclaredInputs,
    observations: AnalysisObservations,
    /// What its analysis expanded, so a file that appears where one of these
    /// patterns would have selected it counts as a change.
    expansions: Vec<Expansion>,
    outputs: Vec<String>,
    provider: SharedProvider,
    action_digest: Digest,
    input_digest: Option<Digest>,
    input_fingerprint: Option<JsonValue>,
    #[serde(default)]
    source_digests: Option<BTreeMap<String, Digest>>,
    /// How the outputs the target left available differ from what its
    /// dependencies made available. The key covers the dependencies' paths and
    /// digests, so a record whose key matches is rebuilt from the same base,
    /// and the record grows with the target's own outputs rather than with
    /// everything beneath it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    added_inputs: BTreeMap<String, AvailableInput>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    removed_inputs: Vec<String>,
    cache_state: EvidenceCacheState,
    result: ActionResult,
    cached_results: Vec<ActionResult>,
    #[serde(default)]
    intermediate_outputs: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    read_only_outputs: BTreeSet<String>,
    per_action_outcomes: Vec<super::PerActionOutcome>,
    cache_keys: Vec<Digest>,
}

#[derive(Serialize)]
struct RecordRef<'a> {
    workspace_local: bool,
    key: String,
    sources: &'a DeclaredInputs,
    observations: &'a AnalysisObservations,
    expansions: Vec<ExpansionRef<'a>>,
    outputs: &'a [String],
    provider: &'a JsonValue,
    action_digest: Digest,
    input_digest: Option<Digest>,
    input_fingerprint: Option<JsonValue>,
    source_digests: &'a Option<BTreeMap<String, Digest>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    added_inputs: BTreeMap<&'a str, &'a AvailableInput>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    removed_inputs: Vec<&'a str>,
    cache_state: EvidenceCacheState,
    result: &'a ActionResult,
    cached_results: &'a [ActionResult],
    intermediate_outputs: &'a BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    read_only_outputs: &'a BTreeSet<String>,
    per_action_outcomes: &'a [super::PerActionOutcome],
    cache_keys: &'a [Digest],
}

#[derive(Serialize)]
struct ExpansionRef<'a> {
    kind: &'a str,
    package: &'a str,
    patterns: &'a [String],
}

/// How often reused outcomes count as cache uses. Far finer than the grace
/// period of automatic cache collection.
const MARK_USED_INTERVAL: std::time::Duration = std::time::Duration::from_mins(10);
const USED_STAMP: &str = "used.stamp";

/// Whether this invocation should count reused outcomes as cache uses, and
/// if so stamp `directory` so invocations in the next interval do not.
fn claim_use_marking(directory: &Path, now: SystemTime) -> bool {
    let stamp = directory.join(USED_STAMP);
    let due = std::fs::metadata(&stamp)
        .and_then(|metadata| metadata.modified())
        .map_or(true, |marked| {
            now.duration_since(marked)
                .map_or(true, |age| age >= MARK_USED_INTERVAL)
        });
    if due && std::fs::create_dir_all(directory).is_ok() {
        if let Ok(file) = std::fs::File::create(&stamp) {
            let _ = file.set_modified(now);
        }
    }
    due
}

/// Which record each target's outcome is stored under, as of one watcher
/// position. Records live in their own files, named by their contents, so
/// reading the index costs one small file however large the graph's records
/// grow, and a build reads only the records of the targets it visits.
#[derive(Deserialize)]
struct Index {
    schema: String,
    position: ChangePosition,
    targets: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct IndexRef<'a> {
    schema: &'a str,
    position: &'a ChangePosition,
    targets: &'a BTreeMap<String, String>,
}

/// Outcomes remembered for one capability of one workspace.
pub(super) struct TargetOutcomes {
    workspace: PathBuf,
    fingerprints: FingerprintStore,
    sets: TransitiveSets,
    directory: PathBuf,
    /// The record name of each target as of when this invocation started, or
    /// empty when there was nothing usable to read.
    stored: BTreeMap<String, String>,
    /// Packed copy of stored record bodies so warm builds avoid opening one
    /// file per target during scheduling.
    packed: Option<PackedRecords>,
    /// Record bodies written during this invocation, reused when writing the
    /// next packed bundle.
    written_blobs: std::sync::Mutex<std::collections::HashMap<String, (FileStamp, Vec<u8>)>>,
    /// The record names this invocation reused or wrote, written back as the
    /// index on the way out.
    learned: std::sync::Mutex<BTreeMap<String, String>>,
    /// Cache keys of the actions behind every outcome this invocation reused
    /// or recorded, so a later build that skips them all still counts as
    /// using them.
    used: std::sync::Mutex<std::collections::HashSet<Digest>>,
    /// Whether this invocation counts reused outcomes as cache uses. Decided
    /// once when the outcomes open, from the stamp the last invocation that
    /// did so left, so a build that reuses every target does not stat each
    /// of their actions every time.
    marks_use: bool,
    /// Records nobody indexes and older than this are left over from earlier
    /// invocations; newer ones may belong to a build still running.
    opened_at: SystemTime,
    enabled: bool,
    /// Whether a watcher can supply the position a save needs. Without one,
    /// records written during the build would never be indexed or removed.
    persisted: bool,
}

impl TargetOutcomes {
    /// Open the outcomes for one capability, keeping the records only when they
    /// describe the same moment the caller's account of the window does.
    ///
    /// Both are written at the end of the same build, so they normally agree.
    /// When they do not, the window says nothing about the age of these records
    /// and there is no way to tell what has moved since, so they are dropped
    /// rather than trusted.
    #[cfg(test)]
    pub(super) fn open(
        workspace: &Path,
        capability: &str,
        sandbox: SandboxMode,
        configuration_suffix: &str,
        window_from: Option<&ChangePosition>,
        sets: TransitiveSets,
    ) -> Self {
        let (mut outcomes, position) =
            Self::open_unverified(workspace, capability, sandbox, configuration_suffix, sets);
        outcomes.validate_position(position.as_ref(), window_from);
        outcomes
    }

    /// Open outcomes before `window_from` is known so loading can overlap with
    /// opening the source digest cache; call [`Self::validate_position`] once
    /// the digest position is available.
    pub(super) fn open_unverified(
        workspace: &Path,
        capability: &str,
        sandbox: SandboxMode,
        configuration_suffix: &str,
        sets: TransitiveSets,
    ) -> (Self, Option<ChangePosition>) {
        let name = Digest::of_bytes(
            format!("{capability}\u{0}{sandbox:?}\u{0}{configuration_suffix}").as_bytes(),
        );
        let directory = workspace
            .join(".struo")
            .join("target-outcomes")
            .join(name.to_hex());
        let index = std::fs::read(directory.join(INDEX))
            .ok()
            .and_then(|raw| serde_json::from_slice::<Index>(&raw).ok())
            .filter(|index| index.schema == SCHEMA);
        let (position, stored, packed) = match index {
            Some(index) => {
                let packed = PackedRecords::open(&directory.join(PACK));
                (Some(index.position), index.targets, packed)
            }
            None => (None, BTreeMap::new(), None),
        };
        let marks_use = claim_use_marking(&directory, SystemTime::now());
        (
            Self {
                workspace: workspace.to_path_buf(),
                fingerprints: FingerprintStore::new(workspace),
                sets,
                directory,
                stored,
                packed,
                written_blobs: std::sync::Mutex::new(std::collections::HashMap::new()),
                learned: std::sync::Mutex::new(BTreeMap::new()),
                used: std::sync::Mutex::new(std::collections::HashSet::new()),
                marks_use,
                opened_at: SystemTime::now(),
                enabled: enabled(),
                persisted: cfg!(unix) && crate::commands::change_tracker::tracker_enabled(),
            },
            position,
        )
    }

    pub(super) fn validate_position(
        &mut self,
        index_position: Option<&ChangePosition>,
        window_from: Option<&ChangePosition>,
    ) {
        if window_from.is_none() || index_position != window_from {
            self.stored.clear();
            self.packed = None;
        }
    }

    fn record_path(&self, name: &str) -> PathBuf {
        self.directory.join(RECORDS).join(format!("{name}.json"))
    }

    /// The record stored for `target_id`. A missing or unreadable record is a
    /// target to visit again, never a reason to distrust the others.
    fn load(&self, target_id: &str) -> Option<Record> {
        let name = self.stored.get(target_id)?;
        let path = self.record_path(name);
        let mut record: Record = if let Some((packed_stamp, slice)) =
            self.packed.as_ref().and_then(|packed| packed.get(name))
        {
            let current_stamp = FileStamp::of_path(&path)?;
            if current_stamp == packed_stamp {
                serde_json::from_slice(slice).ok()?
            } else {
                let raw = std::fs::read(&path).ok()?;
                serde_json::from_slice(&raw).ok()?
            }
        } else {
            let raw = std::fs::read(&path).ok()?;
            serde_json::from_slice(&raw).ok()?
        };
        self.sets
            .resolve_inputs(&self.workspace, &mut record.sources)
            .ok()?;
        Some(record)
    }

    /// The outcome recorded for `target`, when the build it describes would
    /// arrive at the same place.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn reuse_with_inputs(
        &self,
        target: &GraphTarget,
        key: &str,
        changes: &KnownChanges,
        dependency_inputs: &mut BTreeMap<String, AvailableInput>,
        dependency_layers: &InputLayers,
        producers: &super::actions::Producers,
        cache: &struo_cas::CacheProvider,
        source_digest_cache: Option<&super::SourceDigestCache>,
        observations_hold: impl FnOnce(&AnalysisObservations) -> bool,
    ) -> Option<BuildOutcome> {
        if dependency_inputs
            .iter()
            .any(|(path, input)| producers.has_fingerprint(path, input.blob_digest))
        {
            tracing::debug!(target = %target.label.id, "fingerprint-only dependency prevents target-outcome reuse");
            return None;
        }
        let record = self.reusable(target, key, changes, source_digest_cache)?;
        if !observations_hold(&record.observations) {
            tracing::debug!(target = %target.label.id, "host observations prevent target-outcome reuse");
            return None;
        }
        if !super::intermediate_outputs_cached(
            &record.intermediate_outputs,
            &record.result,
            &self.workspace,
            cache,
        )
        .await
        {
            return None;
        }
        let outcome =
            record.into_outcome(&self.fingerprints, dependency_inputs, dependency_layers)?;
        self.note_used(&outcome);
        Some(outcome)
    }

    /// Borrowed-slice variant of [`Self::reuse_with_inputs`] that avoids
    /// materializing an owned `BTreeMap` of inherited dependency paths on
    /// cached targets whose callers read inputs through `input_layer`.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn reuse_with_borrowed_inputs(
        &self,
        target: &GraphTarget,
        key: &str,
        changes: &KnownChanges,
        dependency_inputs: &[(&str, AvailableInput)],
        dependency_layers: &InputLayers,
        producers: &super::actions::Producers,
        cache: &struo_cas::CacheProvider,
        source_digest_cache: Option<&super::SourceDigestCache>,
        populate_available_inputs: bool,
        observations_hold: impl FnOnce(&AnalysisObservations) -> bool,
    ) -> Option<BuildOutcome> {
        if dependency_inputs
            .iter()
            .any(|(path, input)| producers.has_fingerprint(path, input.blob_digest))
        {
            tracing::debug!(target = %target.label.id, "fingerprint-only dependency prevents target-outcome reuse");
            return None;
        }
        let record = self.reusable(target, key, changes, source_digest_cache)?;
        if !observations_hold(&record.observations) {
            tracing::debug!(target = %target.label.id, "host observations prevent target-outcome reuse");
            return None;
        }
        if !super::intermediate_outputs_cached(
            &record.intermediate_outputs,
            &record.result,
            &self.workspace,
            cache,
        )
        .await
        {
            return None;
        }
        let outcome = record.into_outcome_borrowed(
            &self.fingerprints,
            dependency_inputs,
            dependency_layers,
            populate_available_inputs,
        )?;
        self.note_used(&outcome);
        Some(outcome)
    }

    /// Remember that this invocation relied on the actions behind `outcome`.
    pub(super) fn note_used(&self, outcome: &BuildOutcome) {
        self.used
            .lock()
            .expect("used actions lock poisoned")
            .extend(outcome.cache_keys.iter().copied());
    }

    /// Whether reused outcomes should count as cache uses this invocation.
    pub(super) fn marks_use(&self) -> bool {
        self.marks_use
    }

    /// Cache keys of the actions behind the outcomes this invocation reused
    /// or recorded.
    pub(super) fn used_actions(&self) -> Vec<Digest> {
        self.used
            .lock()
            .expect("used actions lock poisoned")
            .iter()
            .copied()
            .collect()
    }

    #[cfg(test)]
    fn reuse(
        &self,
        target: &GraphTarget,
        key: &str,
        changes: &KnownChanges,
    ) -> Option<BuildOutcome> {
        self.reusable(target, key, changes, None)
            .and_then(|record| {
                record.into_outcome(
                    &self.fingerprints,
                    &mut BTreeMap::new(),
                    &InputLayers::default(),
                )
            })
    }

    fn reusable(
        &self,
        target: &GraphTarget,
        key: &str,
        changes: &KnownChanges,
        source_digest_cache: Option<&super::SourceDigestCache>,
    ) -> Option<Record> {
        if !self.enabled {
            return None;
        }
        let (Some(sources), Some(outputs)) = (changes.sources(), changes.outputs()) else {
            return None;
        };
        let Some(record) = self.load(&target.label.id) else {
            tracing::trace!(target = %target.label.id, "no recorded outcome for this target");
            return None;
        };
        if super::has_uncached_actions(record.cache_state, &record.per_action_outcomes) {
            tracing::trace!(target = %target.label.id, "recorded outcome contains mandatory uncached work");
            return None;
        }
        if record.key != key {
            tracing::trace!(target = %target.label.id, "target or a dependency of it moved");
            return None;
        }
        if !record
            .provider
            .transitive_sets_available(&self.workspace, &self.sets)
        {
            tracing::trace!(target = %target.label.id, "a transitive set the provider names is gone");
            return None;
        }
        if record.reads_any_of(sources) {
            tracing::trace!(target = %target.label.id, "a file this target reads moved");
            return None;
        }
        if touches_any_of(outputs, &record.outputs) {
            let still_matches = source_digest_cache.is_some_and(|cache| {
                record.outputs.iter().all(|known| {
                    if !path_touched_by(outputs, known) {
                        return true;
                    }
                    record.result.outputs.get(known).is_some_and(|expected| {
                        cache.verify_output(&self.workspace, known, *expected)
                    })
                })
            });
            if !still_matches {
                tracing::trace!(target = %target.label.id, "an output of this target moved");
                return None;
            }
        }
        if record
            .result
            .outputs
            .keys()
            .filter(|output| !record.intermediate_outputs.contains(*output))
            .any(|output| self.workspace.join(output).symlink_metadata().is_err())
        {
            tracing::trace!(target = %target.label.id, "a recorded action output is missing");
            return None;
        }
        tracing::trace!(target = %target.label.id, "reused a recorded target outcome");
        Some(record)
    }

    /// Remember what building `target` produced.
    ///
    /// An outcome that has to run again on every invocation is not remembered:
    /// the point of a record is to skip work, and skipping that work is exactly
    /// what its target asked not to happen.
    #[cfg(test)]
    fn record(
        &self,
        target: &GraphTarget,
        key: String,
        observations: &AnalysisObservations,
        declared_inputs: &DeclaredInputs,
        outcome: &BuildOutcome,
    ) {
        self.record_with_inputs(
            target,
            key,
            observations,
            declared_inputs,
            &BTreeMap::new(),
            outcome,
            &struo_frontend::analysis::analysis_resource_pool(),
        );
    }

    /// Remember what building `target` on top of `dependency_inputs` produced.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_with_inputs(
        &self,
        target: &GraphTarget,
        key: String,
        observations: &AnalysisObservations,
        declared_inputs: &DeclaredInputs,
        dependency_inputs: &BTreeMap<String, AvailableInput>,
        outcome: &BuildOutcome,
        resources: &std::sync::Arc<struo_core::ResourcePool>,
    ) {
        if !self.enabled
            || !self.persisted
            || !observations.is_complete()
            || super::has_uncached_actions(outcome.cache_state, &outcome.per_action_outcomes)
        {
            return;
        }
        let same = |left: &AvailableInput, right: &AvailableInput| {
            left.blob_digest == right.blob_digest && left.same_target == right.same_target
        };
        let input_fingerprint = match outcome
            .input_fingerprint
            .as_ref()
            .map(|fingerprint| {
                self.fingerprints
                    .encode_with_resources(fingerprint, resources)
            })
            .transpose()
        {
            Ok(fingerprint) => fingerprint,
            Err(error) => {
                tracing::debug!(error = %error, "could not store target fingerprint");
                return;
            }
        };
        let record = RecordRef {
            workspace_local: outcome.workspace_local,
            key,
            observations,
            sources: declared_inputs,
            expansions: observations
                .entries()
                .iter()
                .filter_map(|observation| match observation {
                    Observation::Paths {
                        expansion,
                        package,
                        patterns,
                        ..
                    } => Some(ExpansionRef {
                        kind: expansion,
                        package,
                        patterns,
                    }),
                    _ => None,
                })
                .collect(),
            outputs: &outcome.outputs,
            provider: &outcome.provider,
            action_digest: outcome.action_digest,
            input_digest: outcome.input_digest,
            input_fingerprint,
            source_digests: &outcome.source_digests,
            added_inputs: outcome
                .available_inputs
                .iter()
                .filter(|(path, input)| {
                    dependency_inputs
                        .get(*path)
                        .is_none_or(|base| !same(base, input))
                })
                .map(|(path, input)| (path.as_str(), input))
                .collect(),
            removed_inputs: dependency_inputs
                .keys()
                .filter(|path| !outcome.available_inputs.contains_key(*path))
                .map(String::as_str)
                .collect(),
            cache_state: outcome.cache_state,
            result: &outcome.result,
            cached_results: &outcome.cached_results,
            intermediate_outputs: &outcome.intermediate_outputs,
            read_only_outputs: &outcome.read_only_outputs,
            per_action_outcomes: &outcome.per_action_outcomes,
            cache_keys: &outcome.cache_keys,
        };
        let Some(name) = self.write_record(&record) else {
            return;
        };
        self.learned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(target.label.id.clone(), name);
    }

    /// Write `record` under the name of its contents and return that name, so
    /// the build holds a name rather than the record until it saves. An
    /// unchanged record is already on disk and is not written again.
    fn write_record(&self, record: &RecordRef<'_>) -> Option<String> {
        let raw = serde_json::to_vec(record).ok()?;
        let name = Digest::of_bytes(&raw).to_hex();
        let path = self.record_path(&name);
        if !path.is_file() {
            let directory = path.parent()?;
            std::fs::create_dir_all(directory).ok()?;
            let mut temporary = tempfile::NamedTempFile::new_in(directory).ok()?;
            temporary.write_all(&raw).ok()?;
            temporary.persist(&path).ok()?;
        }
        if let Some(stamp) = FileStamp::of_path(&path) {
            self.written_blobs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(name.clone(), (stamp, raw));
        }
        Some(name)
    }

    /// Carry a record this invocation reused into what gets written back, so a
    /// target skipped today is still skippable tomorrow.
    pub(super) fn carry_forward(&self, target_id: &str) {
        let Some(name) = self.stored.get(target_id) else {
            return;
        };
        self.learned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(target_id.to_string(), name.clone());
    }

    /// Write back what this invocation knows, against the position it describes.
    ///
    /// Only what this invocation actually visited or reused is kept. A target
    /// that fell out of the graph leaves with it, and so does its record file,
    /// so the directory tracks the graph rather than accumulating every target
    /// the workspace ever had.
    pub(super) fn save(&self, position: Option<&ChangePosition>) {
        let (true, Some(position)) = (self.enabled, position) else {
            return;
        };
        let targets = self
            .learned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if targets.is_empty() {
            return;
        }
        let index = IndexRef {
            schema: SCHEMA,
            position,
            targets: &targets,
        };
        let Ok(raw) = serde_json::to_vec(&index) else {
            return;
        };
        let path = self.directory.join(INDEX);
        let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
        if !std::fs::write(&temporary, raw)
            .is_ok_and(|()| std::fs::rename(&temporary, &path).is_ok())
        {
            let _ = std::fs::remove_file(&temporary);
            return;
        }
        let indexed = targets
            .values()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        self.write_pack(&indexed);
        self.remove_unindexed_records(&indexed);
        // Earlier versions kept every record in one file beside this directory.
        let _ = std::fs::remove_file(self.directory.with_extension("json"));
    }

    fn write_pack(&self, indexed: &BTreeSet<&str>) {
        let written = self
            .written_blobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut buf = Vec::with_capacity(indexed.len().saturating_mul(2048));
        buf.extend_from_slice(PACK_MAGIC);
        for &name in indexed {
            let (stamp, body): (FileStamp, std::borrow::Cow<'_, [u8]>) =
                if let Some((stamp, bytes)) = written.get(name) {
                    (*stamp, std::borrow::Cow::Borrowed(bytes.as_slice()))
                } else if let Some((stamp, bytes)) =
                    self.packed.as_ref().and_then(|packed| packed.get(name))
                {
                    (stamp, std::borrow::Cow::Borrowed(bytes))
                } else {
                    let path = self.record_path(name);
                    let (Some(stamp), Ok(bytes)) =
                        (FileStamp::of_path(&path), std::fs::read(&path))
                    else {
                        continue;
                    };
                    (stamp, std::borrow::Cow::Owned(bytes))
                };
            let (Ok(name_len), Ok(body_len)) =
                (u32::try_from(name.len()), u32::try_from(body.len()))
            else {
                continue;
            };
            buf.extend_from_slice(&name_len.to_le_bytes());
            buf.extend_from_slice(name.as_bytes());
            buf.extend_from_slice(&stamp.len.to_le_bytes());
            buf.extend_from_slice(&stamp.mtime_secs.to_le_bytes());
            buf.extend_from_slice(&stamp.mtime_nanos.to_le_bytes());
            buf.extend_from_slice(&stamp.ctime_secs.to_le_bytes());
            buf.extend_from_slice(&stamp.ctime_nanos.to_le_bytes());
            buf.extend_from_slice(&stamp.ino.to_le_bytes());
            buf.extend_from_slice(&body_len.to_le_bytes());
            buf.extend_from_slice(&body);
        }
        let path = self.directory.join(PACK);
        let temporary = path.with_extension(format!("pack.tmp-{}", std::process::id()));
        if std::fs::write(&temporary, buf).is_err() || std::fs::rename(&temporary, &path).is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
    }

    fn remove_unindexed_records(&self, indexed: &BTreeSet<&str>) {
        let Ok(entries) = std::fs::read_dir(self.directory.join(RECORDS)) else {
            return;
        };
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let file_name = file_name.to_string_lossy();
            if file_name
                .strip_suffix(".json")
                .is_some_and(|name| indexed.contains(name))
            {
                continue;
            }
            let stale = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| modified < self.opened_at);
            if stale {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

impl Record {
    fn into_outcome_borrowed(
        self,
        fingerprints: &FingerprintStore,
        dependency_inputs: &[(&str, AvailableInput)],
        dependency_layers: &InputLayers,
        populate_available_inputs: bool,
    ) -> Option<BuildOutcome> {
        if populate_available_inputs || !self.removed_inputs.is_empty() {
            let mut owned: BTreeMap<String, AvailableInput> = dependency_inputs
                .iter()
                .map(|(path, input)| ((*path).to_owned(), *input))
                .collect();
            return self.into_outcome(fingerprints, &mut owned, dependency_layers);
        }
        let input_fingerprint = self
            .input_fingerprint
            .map(|stored| fingerprints.decode(stored))
            .transpose()
            .ok()?;
        let mut changes = Vec::with_capacity(self.added_inputs.len());
        for (path, input) in dependency_inputs {
            if input.materialized {
                changes.push((
                    (*path).to_owned(),
                    AvailableInput {
                        materialized: false,
                        ..*input
                    },
                ));
            }
        }
        for (path, mut input) in self.added_inputs {
            input.materialized = false;
            changes.push((path, input));
        }
        let input_layer = Some(InputLayer::above(dependency_layers, changes));
        Some(BuildOutcome {
            workspace_local: self.workspace_local,
            provider: self.provider,
            action_digest: self.action_digest,
            input_digest: self.input_digest,
            input_fingerprint,
            source_digests: self.source_digests,
            available_inputs: BTreeMap::new(),
            outputs: self.outputs,
            cache_tag: EvidenceCacheState::Hit.as_str(),
            cache_state: EvidenceCacheState::Hit,
            result: self.result,
            cached_results: self.cached_results,
            intermediate_outputs: self.intermediate_outputs,
            read_only_outputs: self.read_only_outputs,
            per_action_outcomes: self
                .per_action_outcomes
                .into_iter()
                .map(|mut action| {
                    action.cache_state = EvidenceCacheState::Hit;
                    action.duration_ms = 0;
                    action
                })
                .collect(),
            tracked_reads: None,
            cache_keys: self.cache_keys,
            input_layer,
        })
    }

    fn into_outcome(
        self,
        fingerprints: &FingerprintStore,
        dependency_inputs: &mut BTreeMap<String, AvailableInput>,
        dependency_layers: &InputLayers,
    ) -> Option<BuildOutcome> {
        let input_fingerprint = self
            .input_fingerprint
            .map(|stored| fingerprints.decode(stored))
            .transpose()
            .ok()?;
        let mut available_inputs = std::mem::take(dependency_inputs);
        let mut removed = false;
        for path in &self.removed_inputs {
            removed |= available_inputs.remove(path).is_some();
        }
        // Whether an output is on disk described the disk of the build that
        // wrote the record. A reader restores what it needs instead, which
        // costs nothing for an output that is still in place.
        let mut changes = Vec::new();
        for (path, input) in &mut available_inputs {
            if input.materialized {
                input.materialized = false;
                changes.push((path.clone(), *input));
            }
        }
        for (path, mut input) in self.added_inputs {
            input.materialized = false;
            changes.push((path.clone(), input));
            available_inputs.insert(path, input);
        }
        let input_layer = (!removed).then(|| InputLayer::above(dependency_layers, changes));
        Some(BuildOutcome {
            workspace_local: self.workspace_local,
            provider: self.provider,
            action_digest: self.action_digest,
            input_digest: self.input_digest,
            input_fingerprint,
            source_digests: self.source_digests,
            available_inputs,
            outputs: self.outputs,
            // A reused record means nothing ran, which is a hit however the
            // build that produced it went. Replaying the producing run's state
            // would report a miss for work that did not happen, and tell the
            // evidence the same untruth.
            cache_tag: EvidenceCacheState::Hit.as_str(),
            cache_state: EvidenceCacheState::Hit,
            result: self.result,
            cached_results: self.cached_results,
            intermediate_outputs: self.intermediate_outputs,
            read_only_outputs: self.read_only_outputs,
            per_action_outcomes: self
                .per_action_outcomes
                .into_iter()
                .map(|mut action| {
                    action.cache_state = EvidenceCacheState::Hit;
                    action.duration_ms = 0;
                    action
                })
                .collect(),
            tracked_reads: None,
            cache_keys: self.cache_keys,
            input_layer,
        })
    }

    /// Whether any changed path is one this target read, or one an expansion it
    /// ran would have selected.
    fn reads_any_of(&self, changed: &BTreeSet<String>) -> bool {
        if changed.is_empty() {
            return false;
        }
        if self
            .sources
            .iter()
            .filter(|path| !path.starts_with(".struo/out/"))
            .any(|known| {
                changed.contains(known)
                    || changed
                        .range(format!("{known}/")..)
                        .next()
                        .is_some_and(|path| path.starts_with(&format!("{known}/")))
            })
        {
            return true;
        }
        // The same test the analysis replay uses, so the two cannot disagree
        // about whether a change reaches an expansion.
        self.expansions.iter().any(|expansion| {
            struo_frontend::analysis::expansion_could_differ(
                changed,
                &expansion.kind,
                &expansion.package,
                &expansion.patterns,
            )
        })
    }
}

/// Whether any changed path is one of `paths` or sits inside one of them.
fn path_touched_by(changed: &BTreeSet<String>, known: &str) -> bool {
    changed.iter().any(|path| {
        path == known
            || path
                .strip_prefix(known)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn touches_any_of(changed: &BTreeSet<String>, paths: &[String]) -> bool {
    !changed.is_empty() && paths.iter().any(|known| path_touched_by(changed, known))
}

// A producer's action can stay unchanged while its output contents change.
pub(super) fn key(
    analysis_key: &str,
    dependency_action_digests: &[(String, Digest)],
    dependency_inputs: &BTreeMap<String, AvailableInput>,
) -> String {
    key_with_inputs(
        analysis_key,
        dependency_action_digests,
        dependency_inputs
            .iter()
            .map(|(path, input)| (path.as_str(), input.blob_digest)),
    )
}

/// Borrowed-slice equivalent of [`key`]. `dependency_inputs` must be sorted
/// by path without duplicates, as returned by [`InputLayers::flatten_borrowed`].
pub(super) fn key_borrowed(
    analysis_key: &str,
    dependency_action_digests: &[(String, Digest)],
    dependency_inputs: &[(&str, AvailableInput)],
) -> String {
    key_with_inputs(
        analysis_key,
        dependency_action_digests,
        dependency_inputs
            .iter()
            .map(|(path, input)| (*path, input.blob_digest)),
    )
}

fn key_with_inputs<'a>(
    analysis_key: &str,
    dependency_action_digests: &[(String, Digest)],
    dependency_inputs: impl ExactSizeIterator<Item = (&'a str, Digest)>,
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"struo.target.outcomes.key.v2\0");
    hash_field(&mut hasher, analysis_key.as_bytes());
    let mut ordered = dependency_action_digests.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.as_bytes().cmp(right.1.as_bytes()))
    });
    hasher.update(&(ordered.len() as u64).to_le_bytes());
    for (label, digest) in ordered {
        hash_field(&mut hasher, label.as_bytes());
        hasher.update(digest.as_bytes());
    }
    hasher.update(&(dependency_inputs.len() as u64).to_le_bytes());
    for (path, digest) in dependency_inputs {
        hash_field(&mut hasher, path.as_bytes());
        hasher.update(digest.as_bytes());
    }
    Digest::from_bytes(*hasher.finalize().as_bytes()).to_hex()
}

fn hash_field(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

/// Turn off reusing recorded outcomes, to confirm a build visited its targets
/// rather than reading what they produced last time.
fn enabled() -> bool {
    !matches!(
        std::env::var("STRUO_TARGET_OUTCOMES").ok().as_deref(),
        Some("0" | "false")
    )
}

#[cfg(test)]
mod tests;
