//! A settled graph that every checkout of one repository can read.
//!
//! The snapshot under `.struo/` answers only the checkout that wrote it, so a
//! second clone or worktree of the same sources derives the same graph again,
//! round by round. What it would derive is what the first checkout stored,
//! with its own path wherever the first one's path appears: in the seed that
//! names the derivation, and in the files and host answers that the
//! derivation read.
//!
//! So a copy of each snapshot goes next to the cache with the workspace path
//! folded into a marker, under a name computed from the seed folded the same
//! way. A reader unfolds the marker into its own path and then checks the
//! snapshot as it would check its own: every recorded file and host answer is
//! asked again at the reader's location. Only whole paths fold, and a snapshot
//! that still names the workspace afterwards is not shared at all, so a
//! snapshot never reaches a checkout it would describe wrongly.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_frontend::analysis::AnalysisEngine;
use struo_frontend::GraphTarget;

use super::super::analysis_memo::current_executable_identity;
use super::super::cached_graph::{CachedGraph, MAX_BYTES, MEMORY_BYTES};
use super::Snapshot;

pub(in crate::analysis) mod spellings;
use spellings::{find, Spellings};

/// Names the folded encoding. A change to how paths fold changes it.
const SCHEMA: &str = "struo.shared-deferred-graph.v4";
const PARTIAL_SCHEMA: &str = "struo.shared-partial-deferred-graph.v4";
/// How many snapshots stay stored per kind. Each manifest or lockfile edit adds one.
const RETAINED: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// Every promise in the graph has settled. Readable by builds and queries.
    Complete,
    /// Only a subset of promises has settled. Readable by builds, never by
    /// read-only queries, and stored separately so it never overwrites a
    /// complete snapshot.
    Partial,
}

impl Kind {
    fn directory(self) -> &'static str {
        match self {
            Self::Complete => "settled-graphs",
            Self::Partial => "partial-graphs",
        }
    }

    fn remote_prefix(self) -> &'static str {
        match self {
            Self::Complete => SCHEMA,
            Self::Partial => PARTIAL_SCHEMA,
        }
    }

    fn local_file(self) -> &'static str {
        match self {
            Self::Complete => super::SETTLED,
            Self::Partial => super::PARTIAL,
        }
    }
}

/// Where one derivation's shared snapshot lives.
#[derive(Clone)]
pub(super) struct Slot {
    cache_root: PathBuf,
    key: String,
    remote_key_hex: String,
    workspace: Spellings,
}

impl Slot {
    /// The slot for the derivation `seed` asks for in `workspace`, or `None`
    /// when it cannot be named apart from the checkout.
    pub(super) fn open(
        engine: &AnalysisEngine,
        workspace: &Path,
        cache_root: &Path,
        seed: &[GraphTarget],
    ) -> Option<Self> {
        let resources = struo_frontend::analysis::analysis_resource_pool();
        let _permit = resources.try_reserve_memory(MEMORY_BYTES)?;
        let workspace = Spellings::of(workspace)?;
        let identity = current_executable_identity()?;
        let blank: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"id": "", "name": "", "package": ""},
            "kind": "",
            "verbs": [],
        }))
        .ok()?;
        // The engine's part of the name: prelude, options, and configuration.
        let engine_key = engine.graph_analysis_key(
            &blank,
            Path::new(spellings::WORKSPACE),
            &[],
            &BTreeMap::new(),
            SCHEMA,
            &identity,
        )?;
        let remote_identity = format!(
            "struo-remote:{}:{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let remote_engine_key = engine.graph_analysis_key(
            &blank,
            Path::new(spellings::WORKSPACE),
            &[],
            &BTreeMap::new(),
            SCHEMA,
            &remote_identity,
        )?;
        let mut graph = seed.iter().collect::<Vec<_>>();
        graph.sort_by(|a, b| a.label.id.cmp(&b.label.id));
        let encoded = serde_json::to_vec(&CachedGraph::encode_definitions(graph)).ok()?;
        let folded = workspace.fold(&encoded)?;
        let mut hasher = blake3::Hasher::new();
        hasher.update(engine_key.as_bytes());
        hasher.update(&folded);
        let key = hasher.finalize().to_hex().to_string();
        let mut remote_hasher = blake3::Hasher::new();
        remote_hasher.update(remote_engine_key.as_bytes());
        remote_hasher.update(&folded);
        let remote_key_hex = remote_hasher.finalize().to_hex().to_string();
        Some(Self {
            cache_root: cache_root.to_path_buf(),
            key,
            remote_key_hex,
            workspace,
        })
    }

    fn path(&self, kind: Kind) -> PathBuf {
        let (shard, rest) = self.key.split_at(2);
        self.cache_root
            .join(kind.directory())
            .join(shard)
            .join(format!("{rest}.json.zst"))
    }

    /// The remote action-cache key under which this slot's folded snapshot is
    /// published for `kind`.
    pub(super) fn remote_key(&self, kind: Kind) -> Digest {
        Digest::of_bytes(format!("{}\0{}", kind.remote_prefix(), self.remote_key_hex).as_bytes())
    }

    /// Store `snapshot`, the serialized record this workspace keeps under
    /// the name `local`, for other checkouts. Returns the remote key and
    /// folded bytes when the snapshot folded cleanly and may be published to a
    /// remote cache.
    pub(super) fn store(
        &self,
        kind: Kind,
        snapshot: &[u8],
        local: &str,
    ) -> Option<(Digest, Vec<u8>)> {
        let Some(folded) = self.workspace.fold(snapshot) else {
            tracing::debug!("settled graph names its checkout; keeping it to this workspace");
            return None;
        };
        let mut local_folded = folded.clone();
        if rename(&mut local_folded, local, &self.key).is_none() {
            tracing::debug!("settled graph does not start with its name");
            return None;
        }
        self.store_folded_local(kind, &local_folded);
        let mut remote_folded = folded;
        if rename(&mut remote_folded, local, &self.remote_key_hex).is_none() {
            tracing::debug!("could not prepare remote settled graph");
            return None;
        }
        Some((self.remote_key(kind), remote_folded))
    }

    /// Write already-folded snapshot bytes into this machine's shared slot.
    pub(super) fn store_folded_local(&self, kind: Kind, folded: &[u8]) {
        let path = self.path(kind);
        let result = (|| -> Result<()> {
            let directory = path.parent().context("slot has no directory")?;
            std::fs::create_dir_all(directory)?;
            let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
            let mut encoder = zstd::Encoder::new(temporary.as_file_mut(), 3)?;
            encoder.write_all(folded)?;
            encoder.finish()?;
            temporary.persist(&path)?;
            prune(directory.parent().context("slot has no store")?, &path);
            Ok(())
        })();
        if let Err(error) = result {
            tracing::debug!(%error, "could not share the settled graph");
        }
    }

    /// Decode an already-folded shared snapshot into this workspace's paths.
    pub(super) fn decode_folded(&self, folded: &[u8]) -> Result<(Snapshot, Vec<u8>), &'static str> {
        self.decode_folded_with_key(folded, &self.key)
    }

    /// Decode a remote folded snapshot keyed by this slot's portable remote key.
    pub(super) fn decode_remote_folded(
        &self,
        folded: &[u8],
    ) -> Result<(Snapshot, Vec<u8>), &'static str> {
        self.decode_folded_with_key(folded, &self.remote_key_hex)
    }

    fn decode_folded_with_key(
        &self,
        folded: &[u8],
        expected_key: &str,
    ) -> Result<(Snapshot, Vec<u8>), &'static str> {
        if folded.len() as u64 > MAX_BYTES {
            return Err("shared graph exceeds its size limit");
        }
        let text = self.workspace.unfold(folded);
        let snapshot: Snapshot =
            serde_json::from_slice(&text).map_err(|_| "shared graph is unreadable")?;
        if snapshot.key != expected_key {
            return Err("shared graph settled another derivation");
        }
        Ok((snapshot, text))
    }

    /// Store a remote-keyed folded snapshot into the local shared cache and
    /// optionally adopt its unfolded record into `workspace`.
    pub(super) fn adopt_remote(
        &self,
        kind: Kind,
        workspace: &Path,
        mut folded: Vec<u8>,
        mut text: Vec<u8>,
        local: Option<&str>,
    ) {
        if rename(&mut folded, &self.remote_key_hex, &self.key).is_some() {
            self.store_folded_local(kind, &folded);
        }
        if let Some(local) = local {
            if rename(&mut text, &self.remote_key_hex, &self.key).is_some() {
                self.adopt(kind, workspace, text, local);
            }
        }
    }

    /// The snapshot another checkout stored for this derivation, with this
    /// workspace's path in place of that checkout's, and the text it was read
    /// from.
    pub(super) fn read(&self, kind: Kind) -> Result<(Snapshot, Vec<u8>), &'static str> {
        let resources = struo_frontend::analysis::analysis_resource_pool();
        let _permit = resources
            .try_reserve_memory(MEMORY_BYTES)
            .ok_or("memory reservation unavailable")?;
        let file = std::fs::File::open(self.path(kind)).map_err(|_| "no checkout shared one")?;
        let mut folded = Vec::new();
        zstd::Decoder::new(file)
            .map_err(|_| "shared graph is unreadable")?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut folded)
            .map_err(|_| "shared graph is unreadable")?;
        self.decode_folded(&folded)
    }

    /// Keep `text`, a record `read` returned that describes `workspace`, as
    /// the workspace's own under the name `local`, so that what reads only a
    /// workspace's own record finds one.
    pub(super) fn adopt(&self, kind: Kind, workspace: &Path, mut text: Vec<u8>, local: &str) {
        let result = (|| -> Result<()> {
            rename(&mut text, &self.key, local)
                .context("settled graph does not start with its name")?;
            let directory = workspace.join(".struo");
            std::fs::create_dir_all(&directory)?;
            let mut temporary = tempfile::NamedTempFile::new_in(&directory)?;
            temporary.write_all(&text)?;
            let local_file = kind.local_file();
            if kind == Kind::Complete {
                super::archive_previous_settled(&directory, local);
                super::remove_keyed_settled(&directory, local);
            }
            super::clear_position(workspace, local_file);
            temporary.persist(directory.join(local_file))?;
            Ok(())
        })();
        if let Err(error) = result {
            tracing::debug!(%error, "could not keep the shared settled graph");
        }
    }
}

/// Rename the record `text` from `from` to `to`. Both names are digests of
/// one length, and a record starts with its own.
fn rename(text: &mut [u8], from: &str, to: &str) -> Option<()> {
    let start = text.len().min(256);
    let named = find(&text[..start], from.as_bytes()).filter(|_| from.len() == to.len())?;
    text[named..named + to.len()].copy_from_slice(to.as_bytes());
    Some(())
}

/// Keep the most recently written snapshots of `store`, and `written` whatever
/// its age.
fn prune(store: &Path, written: &Path) {
    let mut snapshots = std::fs::read_dir(store)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|shard| std::fs::read_dir(shard.path()).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .filter(|(_, path)| path != written)
        .collect::<Vec<_>>();
    snapshots.sort();
    let excess = (snapshots.len() + 1).saturating_sub(RETAINED);
    for (_, path) in snapshots.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_most_recent_snapshots_stay() {
        let store = tempfile::tempdir().unwrap();
        let shard = store.path().join("ab");
        std::fs::create_dir_all(&shard).unwrap();
        let mut paths = Vec::new();
        for index in 0..RETAINED + 3 {
            let path = shard.join(format!("{index:02}.json.zst"));
            std::fs::write(&path, b"x").unwrap();
            let modified = std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_secs(1_000_000 + index as u64);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            paths.push(path);
        }
        // The oldest file is the one just written: it stays whatever its age.
        prune(store.path(), &paths[0]);
        let kept = paths.iter().filter(|path| path.exists()).count();
        assert_eq!(kept, RETAINED);
        assert!(paths[0].exists());
        assert!(!paths[1].exists() && !paths[2].exists() && !paths[3].exists());
        assert!(paths[4].exists());
    }
}
