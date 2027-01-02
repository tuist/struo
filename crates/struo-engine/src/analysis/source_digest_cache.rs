use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Bound::{Included, Unbounded};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock, RwLockReadGuard};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use struo_cas::Digest;

use struo_session::commands::change_tracker::ChangePosition;

mod persistence;
pub use persistence::stored_position;
use persistence::CacheFileRef;

const SCHEMA: &str = "struo.source-digests.v7";
/// Beyond this many, only what the last build used is kept.
const MAX_PROJECTED_PATHS: usize = 65_536;

/// What a filesystem watcher can say about the window since this cache was
/// written.
///
/// Every recorded digest here answers the question "what was in this path when
/// I last looked". Deciding whether the answer still holds normally means
/// looking again: a `stat` for a file, a walk for a directory. A watcher that
/// has been running across the whole window can answer instead, and it answers
/// for every path at once.
#[derive(Debug, Default, Clone)]
pub enum KnownChanges {
    /// There is no watcher covering either journal.
    #[default]
    Unknown,
    /// Workspace-relative changes since the cache was written, for each
    /// journal that still covers that window.
    Since {
        position: Option<ChangePosition>,
        sources: Option<BTreeSet<String>>,
        outputs: Option<BTreeSet<String>>,
    },
}

impl KnownChanges {
    pub(super) fn position(&self) -> Option<&ChangePosition> {
        match self {
            Self::Unknown => None,
            Self::Since { position, .. } => position.as_ref(),
        }
    }

    pub(super) fn sources(&self) -> Option<&BTreeSet<String>> {
        match self {
            Self::Unknown => None,
            Self::Since { sources, .. } => sources.as_ref(),
        }
    }

    pub(super) fn outputs(&self) -> Option<&BTreeSet<String>> {
        match self {
            Self::Unknown => None,
            Self::Since { outputs, .. } => outputs.as_ref(),
        }
    }

    /// The same statement, in the form the analysis layer takes.
    pub(super) fn unchanged_workspace(&self) -> struo_frontend::analysis::UnchangedWorkspace {
        self.sources().map_or(
            struo_frontend::analysis::UnchangedWorkspace::Unknown,
            |sources| struo_frontend::analysis::UnchangedWorkspace::Except(sources.clone()),
        )
    }

    pub(super) fn touches(changed: &BTreeSet<String>, relative: &str) -> bool {
        if changed.is_empty() {
            return false;
        }
        if changed.contains(relative) {
            return true;
        }
        let prefix = format!("{relative}/");
        changed
            .range::<str, _>((Included(prefix.as_str()), Unbounded))
            .next()
            .is_some_and(|path| path.starts_with(&prefix))
    }

    fn output_is_untouched(&self, relative: &str) -> bool {
        self.outputs()
            .is_some_and(|outputs| !Self::touches(outputs, relative))
    }

    fn source_is_untouched(&self, relative: &str) -> bool {
        self.sources()
            .is_some_and(|sources| !Self::touches(sources, relative))
    }
}

/// What the sources inside some cached outputs hold, which their digests decide.
#[derive(Debug, Default)]
pub(super) struct ProjectedSources {
    pub(super) sources: struo_core::KeyedSources,
    /// The digests cover files elsewhere, which can change on their own.
    pub(super) follows_links: bool,
}

type Projection = Arc<tokio::sync::OnceCell<ProjectedSources>>;

#[derive(Default)]
struct StoredProjection {
    sources: Projection,
    used: bool,
}

#[derive(Clone)]
pub struct SourceDigestCache {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    entries: RwLock<BTreeMap<String, Entry>>,
    output_entries: RwLock<BTreeMap<String, Entry>>,
    /// Generated files whose whole content was compared with the digest after
    /// they were described. `output_entries` can hold a description taken later,
    /// which an edit made in between would already be part of.
    checked_outputs: RwLock<BTreeMap<String, Entry>>,
    projections: RwLock<HashMap<Digest, StoredProjection>>,
    /// In-memory-only regular-file stamps produced by this process, never
    /// persisted across invocations. Lets post-action validation under an
    /// exclusive workspace lease avoid re-hashing gigabytes of freshly built
    /// outputs whose metadata has not yet left the cross-process settle window.
    session_outputs: RwLock<std::collections::HashMap<String, (SessionStamp, Digest)>>,
    /// Outputs this process compared with their recorded digests or wrote.
    /// Together with a running watcher, one look at the disk answers for the
    /// rest of the build.
    seen_outputs: RwLock<BTreeSet<String>>,
    observed_digests: RwLock<BTreeMap<String, Digest>>,
    /// Sources this process compared with a digest on disk, with what their
    /// metadata was at that moment.
    source_stamps: RwLock<HashMap<String, (Digest, Arc<struo_core::SourceStamp>)>>,
    /// What the watcher says moved since these entries were written.
    known_changes: RwLock<Arc<KnownChanges>>,
    /// Watcher position to stamp on the way out, so the next invocation knows
    /// which window to ask about.
    position: RwLock<Option<ChangePosition>>,
    dirty: AtomicBool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct SessionStamp {
    len: u64,
    modified_seconds: u64,
    modified_nanos: u32,
    #[cfg(unix)]
    changed_seconds: i64,
    #[cfg(unix)]
    changed_nanos: i64,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    mode: u32,
}

impl SessionStamp {
    fn from_metadata(metadata: &std::fs::Metadata) -> Option<Self> {
        if !cfg!(unix) || !metadata.is_file() || metadata.file_type().is_symlink() {
            return None;
        }
        let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self {
            len: metadata.len(),
            modified_seconds: modified.as_secs(),
            modified_nanos: modified.subsec_nanos(),
            #[cfg(unix)]
            changed_seconds: std::os::unix::fs::MetadataExt::ctime(metadata),
            #[cfg(unix)]
            changed_nanos: std::os::unix::fs::MetadataExt::ctime_nsec(metadata),
            #[cfg(unix)]
            device: std::os::unix::fs::MetadataExt::dev(metadata),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(metadata),
            #[cfg(unix)]
            mode: std::os::unix::fs::MetadataExt::mode(metadata),
        })
    }

    pub(crate) fn of_path(path: &Path) -> Option<Self> {
        let metadata = std::fs::symlink_metadata(path).ok()?;
        Self::from_metadata(&metadata)
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    fingerprint: Fingerprint,
    digest: Digest,
    /// Stat description of the whole tree, for directory paths only.
    ///
    /// A directory's own metadata says nothing about the files beneath it: a
    /// file can be rewritten without the directory being touched at all. So a
    /// directory needs the description of everything under it, which is a walk
    /// of `lstat` calls rather than a read of every byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tree: Option<String>,
    /// The digest covers something behind a symbolic link: the path is a link,
    /// holds one, or is reached through a linked directory. The watcher does
    /// not follow links, so it cannot vouch for this path.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    linked: bool,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
struct Fingerprint {
    len: u64,
    modified_seconds: u64,
    modified_nanos: u32,
    file_type: u8,
    #[cfg(unix)]
    changed_seconds: i64,
    #[cfg(unix)]
    changed_nanos: i64,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    mode: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unsettled: Option<u128>,
}

/// Git's own files, which the watcher ignores, and files outside the
/// workspace, which it does not see.
fn never_watched(relative: &str) -> bool {
    relative.starts_with(".git/") || struo_core::is_outside_name(relative)
}

/// Whether the watcher reports changes to what `relative` holds. It does not
/// follow links.
fn watched(relative: &str, entry: &Entry) -> bool {
    !entry.linked && !never_watched(relative)
}

/// Whether a parent directory of `relative` is, or sits under, a symbolic link.
fn reached_through_link(workspace: &Path, relative: &str) -> bool {
    let Some((parent, _)) = relative.rsplit_once('/') else {
        return false;
    };
    match (
        workspace.canonicalize(),
        workspace.join(parent).canonicalize(),
    ) {
        (Ok(root), Ok(resolved)) => resolved != root.join(parent),
        _ => true,
    }
}

impl SourceDigestCache {
    pub(crate) fn open(workspace: &Path) -> Self {
        let (cache, position) = Self::open_with_position(workspace);
        // Output reconciliation refreshes stamps, not the source history window.
        // Analysis uses open_with_position and publishes its own validated position.
        *cache
            .inner
            .position
            .write()
            .expect("position lock poisoned") = position;
        cache
    }

    pub(super) fn open_with_position(workspace: &Path) -> (Self, Option<ChangePosition>) {
        let path = workspace.join(".struo").join("source-digests.json");
        let (entries, output_entries, checked_outputs, projections, position) =
            persistence::load(&path).map_or_else(Default::default, |cache| {
                (
                    cache.entries,
                    cache.output_entries,
                    cache.checked_outputs,
                    cache.projections,
                    cache.position,
                )
            });
        let cache = Self {
            inner: Arc::new(Inner {
                path,
                entries: RwLock::new(entries),
                output_entries: RwLock::new(output_entries),
                checked_outputs: RwLock::new(checked_outputs),
                projections: RwLock::new(
                    projections
                        .into_iter()
                        .map(|(key, sources)| {
                            let sources = ProjectedSources {
                                sources,
                                follows_links: false,
                            };
                            let sources = Arc::new(tokio::sync::OnceCell::new_with(Some(sources)));
                            (
                                key,
                                StoredProjection {
                                    sources,
                                    used: false,
                                },
                            )
                        })
                        .collect(),
                ),
                session_outputs: RwLock::new(std::collections::HashMap::new()),
                seen_outputs: RwLock::new(BTreeSet::new()),
                observed_digests: RwLock::new(BTreeMap::new()),
                source_stamps: RwLock::new(HashMap::new()),
                known_changes: RwLock::new(Arc::new(KnownChanges::Unknown)),
                position: RwLock::new(None),
                dirty: AtomicBool::new(false),
            }),
        };
        (cache, position)
    }

    /// Tell the cache what a watcher observed since its entries were written.
    pub(super) fn with_known_changes(&self, changes: impl Into<Arc<KnownChanges>>) {
        *self
            .inner
            .known_changes
            .write()
            .expect("known change lock poisoned") = changes.into();
    }

    /// Stamp the watcher position these entries now describe.
    pub(super) fn set_position(&self, position: Option<ChangePosition>) {
        let mut stored = self.inner.position.write().expect("position lock poisoned");
        if *stored == position {
            return;
        }
        *stored = position;
        self.inner.dirty.store(true, Ordering::Relaxed);
    }

    fn known_changes(&self) -> RwLockReadGuard<'_, Arc<KnownChanges>> {
        self.inner
            .known_changes
            .read()
            .expect("known change lock poisoned")
    }

    /// Whether the watcher cannot speak for this path: it was last seen to be
    /// a link or behind one, it is Git's own or outside the workspace, or this
    /// cache has no record of it at all.
    pub(super) fn watcher_cannot_vouch(&self, relative: &str) -> bool {
        self.inner
            .entries
            .read()
            .expect("source digest cache lock poisoned")
            .get(relative)
            .is_none_or(|entry| !watched(relative, entry))
    }

    /// Give the watcher something to vouch for in declared files no action
    /// hashed, such as a license that a compiler reports it never read. That is
    /// no observation: another action may have read the file before an edit.
    pub(super) fn cover_files<'a>(
        &self,
        workspace: &Path,
        sources: impl IntoIterator<Item = &'a String>,
    ) {
        for relative in sources {
            let known = self
                .inner
                .entries
                .read()
                .expect("source digest cache lock poisoned")
                .contains_key(relative);
            if !known
                && !relative.starts_with(".struo/out/")
                && struo_core::source_path(workspace, relative)
                    .symlink_metadata()
                    .is_ok_and(|metadata| metadata.is_file())
            {
                let _ = self.entry_digest(workspace, relative);
            }
        }
    }

    /// Paths this invocation hashed whose changes the watcher does not report.
    pub(super) fn observed_unwatched_paths(&self) -> Vec<String> {
        let entries = self
            .inner
            .entries
            .read()
            .expect("source digest cache lock poisoned");
        self.inner
            .observed_digests
            .read()
            .expect("source digest observation lock poisoned")
            .keys()
            .filter(|path| {
                entries
                    .get(*path)
                    .map_or(never_watched(path), |entry| !watched(path, entry))
            })
            .cloned()
            .collect()
    }

    pub(super) fn digest(&self, workspace: &Path, relative: &str) -> std::io::Result<Digest> {
        let digest = self.entry_digest(workspace, relative)?;
        self.record_observation(relative, digest);
        Ok(digest)
    }

    fn entry_digest(&self, workspace: &Path, relative: &str) -> std::io::Result<Digest> {
        // Nothing wrote here since the entry was recorded, so the entry is the
        // answer and the filesystem has nothing to add. This is where a watcher
        // earns its keep: for a directory it replaces a walk of every entry
        // beneath it with a lookup.
        if self.known_changes().source_is_untouched(relative) {
            if let Some(digest) = self
                .inner
                .entries
                .read()
                .expect("source digest cache lock poisoned")
                .get(relative)
                .filter(|entry| watched(relative, entry))
                .map(|entry| entry.digest)
            {
                return Ok(digest);
            }
        }
        let absolute = struo_core::source_path(workspace, relative);
        let metadata = std::fs::symlink_metadata(&absolute).inspect_err(|_| {
            // The file can appear later: Git creates the file of a packed
            // branch on its next commit.
            if never_watched(relative) {
                self.record_observation(relative, Digest::of_bytes(b""));
            }
        })?;
        let fingerprint = Fingerprint::from_metadata(&metadata)?;
        // A directory input is the expensive case by a wide margin: hashing one
        // reads every byte under it, and a graph derived from a package manifest
        // declares whole unpacked dependency trees as inputs. Describe the tree
        // by metadata instead, and read it only when that description moves.
        // A followed link contributes what it resolves to, which its own
        // metadata does not describe and the watcher reports under another
        // path or not at all, so it is described by its resolution too.
        let followed_link =
            metadata.file_type().is_symlink() && struo_core::follows_link(workspace, &absolute);
        let tree = if (metadata.is_dir() || followed_link) && Fingerprint::can_reuse() {
            match struo_core::tree_stat_fingerprint(&absolute) {
                Ok(tree) => Some(tree),
                Err(_) if followed_link => None,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        if let Some(digest) = self
            .inner
            .entries
            .read()
            .expect("source digest cache lock poisoned")
            .get(relative)
            .filter(|entry| {
                Fingerprint::can_reuse() && entry.fingerprint == fingerprint && entry.tree == tree
            })
            .map(|entry| entry.digest)
        {
            return Ok(digest);
        }
        let struo_core::SourceDigest {
            digest,
            follows_links,
        } = struo_core::digest_source(workspace, relative)?;
        let linked = follows_links || reached_through_link(workspace, relative);
        let unsettled = fingerprint.unsettled.is_some();
        let previous = self
            .inner
            .entries
            .write()
            .expect("source digest cache lock poisoned")
            .insert(
                relative.to_string(),
                Entry {
                    fingerprint,
                    digest,
                    tree,
                    linked,
                },
            );
        // Persisting a description that cannot match yet only rewrites the
        // file; the recorded digest already says the same thing.
        if !(unsettled && previous.is_some_and(|entry| entry.digest == digest)) {
            self.inner.dirty.store(true, Ordering::Relaxed);
        }
        Ok(digest)
    }

    /// The metadata `relative` had on disk while its content was `expected`,
    /// or `None` when the disk holds other content now. The watcher cannot
    /// answer this: it only knows what changed before the build started.
    ///
    /// One answer serves every action that reads the source. An older stamp
    /// covers a longer time, so it can only find more changes.
    pub(super) fn stamp_source(
        &self,
        workspace: &Path,
        relative: &str,
        expected: Digest,
    ) -> Option<Arc<struo_core::SourceStamp>> {
        if let Some((digest, stamp)) = self
            .inner
            .source_stamps
            .read()
            .expect("source stamp lock poisoned")
            .get(relative)
        {
            if *digest == expected && !stamp.is_outdated_file(workspace, relative) {
                return Some(Arc::clone(stamp));
            }
        }
        // Stamped before the content is compared, so an edit in between
        // leaves a stamp that no longer matches.
        let stamp = Arc::new(struo_core::SourceStamp::of(workspace, relative).ok()?);
        let same = self.recorded_source_matches(workspace, relative, expected)
            || struo_core::digest_source_path(workspace, relative)
                .is_ok_and(|digest| digest == expected);
        same.then(|| {
            self.inner
                .source_stamps
                .write()
                .expect("source stamp lock poisoned")
                .insert(relative.to_owned(), (expected, Arc::clone(&stamp)));
            stamp
        })
    }

    /// The metadata the generated file `relative` had while it was the output
    /// `expected` names, or `None` when it is not. Reads the file only when its
    /// metadata moved since an earlier check.
    pub(super) fn stamp_generated(
        &self,
        workspace: &Path,
        relative: &str,
        expected: Digest,
    ) -> Option<Arc<struo_core::SourceStamp>> {
        let stamp = struo_core::SourceStamp::of(workspace, relative).ok()?;
        let fingerprint = std::fs::symlink_metadata(workspace.join(relative))
            .and_then(|metadata| Fingerprint::from_metadata(&metadata))
            .ok()
            .filter(|now| Fingerprint::can_reuse() && now.has_rested());
        let checked = fingerprint.as_ref().is_some_and(|now| {
            self.inner
                .checked_outputs
                .read()
                .expect("checked output lock poisoned")
                .get(relative)
                .is_some_and(|entry| entry.digest == expected && entry.fingerprint == *now)
        });
        if checked {
            return Some(Arc::new(stamp));
        }
        let fingerprint = fingerprint.filter(|now| {
            let path = workspace.join(relative);
            (cfg!(test) || struo_core::writes_move_metadata(&path))
                && std::fs::File::open(&path).is_ok_and(|file| file.sync_data().is_ok())
                && path
                    .symlink_metadata()
                    .and_then(|metadata| Fingerprint::from_metadata(&metadata))
                    .is_ok_and(|synced| synced == *now)
        });
        let stamp = struo_core::SourceCheck::stamp_file(workspace, relative, expected)?;
        if let Some(fingerprint) = fingerprint {
            let entry = Entry {
                fingerprint,
                digest: expected,
                tree: None,
                linked: false,
            };
            self.inner
                .checked_outputs
                .write()
                .expect("checked output lock poisoned")
                .insert(relative.to_owned(), entry);
            self.inner.dirty.store(true, Ordering::Relaxed);
        }
        Some(stamp)
    }

    /// Where the sources that `key` names are kept, across builds.
    pub(super) fn projection(&self, key: Digest) -> Projection {
        let mut projections = self
            .inner
            .projections
            .write()
            .expect("projection lock poisoned");
        let stored = projections.entry(key).or_default();
        stored.used = true;
        if !stored.sources.initialized() {
            self.inner.dirty.store(true, Ordering::Relaxed);
        }
        Arc::clone(&stored.sources)
    }

    /// Look at `relative` again the next time an action reads it.
    pub(super) fn forget_source_stamp(&self, relative: &str) {
        self.inner
            .source_stamps
            .write()
            .expect("source stamp lock poisoned")
            .remove(relative);
    }

    /// Look at every source again, for a build that starts over.
    pub(super) fn forget_source_stamps(&self) {
        self.inner
            .source_stamps
            .write()
            .expect("source stamp lock poisoned")
            .clear();
    }

    /// Whether the recorded description of `relative` still fits the disk and
    /// stands for `expected`, which saves reading the source.
    fn recorded_source_matches(&self, workspace: &Path, relative: &str, expected: Digest) -> bool {
        let recorded = self
            .inner
            .entries
            .read()
            .expect("source digest cache lock poisoned")
            .get(relative)
            .filter(|entry| Fingerprint::can_reuse() && entry.digest == expected)
            .cloned();
        let Some(recorded) = recorded else {
            return false;
        };
        let absolute = struo_core::source_path(workspace, relative);
        let Ok(metadata) = std::fs::symlink_metadata(&absolute) else {
            return false;
        };
        !metadata.file_type().is_symlink()
            && Fingerprint::from_metadata(&metadata).is_ok_and(|now| now == recorded.fingerprint)
            && (!metadata.is_dir()
                || struo_core::tree_stat_fingerprint(&absolute)
                    .is_ok_and(|tree| recorded.tree == Some(tree)))
    }

    pub(super) fn observed_digests_for(
        &self,
        changes: Option<&[String]>,
    ) -> BTreeMap<String, Digest> {
        let Some(changes) = changes else {
            return BTreeMap::new();
        };
        let observed = self
            .inner
            .observed_digests
            .read()
            .expect("source digest observation lock poisoned");
        changes
            .iter()
            .filter_map(|path| {
                observed
                    .get(path)
                    .copied()
                    .map(|digest| (path.clone(), digest))
            })
            .collect()
    }

    pub(super) fn changes_match(&self, workspace: &Path, changes: Option<&[String]>) -> bool {
        let Some(changes) = changes else {
            return false;
        };
        let observed = self
            .inner
            .observed_digests
            .read()
            .expect("source digest observation lock poisoned");
        changes.iter().all(|relative| {
            let path = workspace.join(relative);
            observed.get(relative).map_or_else(
                || !path.exists(),
                |expected| {
                    struo_core::digest_source_path(workspace, relative)
                        .is_ok_and(|actual| actual == *expected)
                },
            )
        })
    }

    pub(crate) async fn materialize_outputs(
        &self,
        result: &struo_cas::ActionResult,
        workspace: &Path,
        cache: &struo_cas::CacheProvider,
        lease: Option<struo_core::ExecutionPermit>,
    ) -> struo_core::Result<()> {
        let mut required = struo_cas::ActionResult {
            exit_code: result.exit_code,
            stdout: result.stdout,
            stderr: result.stderr,
            outputs: BTreeMap::new(),
        };
        for (relative, expected) in &result.outputs {
            let mut candidate = relative.as_str();
            let mut parent_selected = false;
            while let Some((parent, _)) = candidate.rsplit_once('/') {
                if required.outputs.contains_key(parent) {
                    parent_selected = true;
                    break;
                }
                candidate = parent;
            }
            let restore = parent_selected || !self.output_matches(workspace, relative, *expected);
            if restore {
                required.outputs.insert(relative.clone(), *expected);
            }
        }
        if required.outputs.is_empty() {
            // Every output was already the one this action produced, which is
            // what the recorded description said. Describing them again to
            // record what is already recorded would double the cost of the
            // cheapest possible outcome.
            return Ok(());
        }
        match lease {
            Some(lease) => {
                struo_core::materialize_outputs_admitted(&required, workspace, cache, lease)
                    .await?;
            }
            None => struo_core::materialize_outputs(&required, workspace, cache).await?,
        }
        self.record_outputs(&required, workspace);
        Ok(())
    }

    pub(super) fn record_outputs(&self, result: &struo_cas::ActionResult, workspace: &Path) {
        let mut ancestors = BTreeSet::new();
        for relative in result.outputs.keys() {
            let mut candidate = relative.as_str();
            while let Some((parent, _)) = candidate.rsplit_once('/') {
                ancestors.insert(parent);
                candidate = parent;
            }
        }
        {
            let mut entries = self
                .inner
                .output_entries
                .write()
                .expect("output digest cache lock poisoned");
            let previous_len = entries.len();
            for &ancestor in &ancestors {
                entries.remove(ancestor);
            }
            super::output_state::prune_replaced_descendants(&mut entries, &result.outputs);
            if entries.len() != previous_len {
                self.inner.dirty.store(true, Ordering::Relaxed);
            }
        }
        for (relative, digest) in &result.outputs {
            if !ancestors.contains(relative.as_str()) {
                self.record_output(workspace, relative, *digest);
            }
        }
    }

    /// The digest recorded for an output, if this cache has one.
    pub(crate) fn recorded_output_digest(&self, relative: &str) -> Option<Digest> {
        self.inner
            .output_entries
            .read()
            .expect("output digest cache lock poisoned")
            .get(relative)
            .map(|entry| entry.digest)
    }

    /// Whether the output on disk is still the one `expected` names.
    ///
    /// The watcher's silence alone proves nothing: it only watches the outputs
    /// of requested targets. An output has to be looked at once before later
    /// questions in the same build are answered from memory.
    pub(crate) fn output_matches(
        &self,
        workspace: &Path,
        relative: &str,
        expected: Digest,
    ) -> bool {
        if self.known_changes().output_is_untouched(relative)
            && self
                .inner
                .seen_outputs
                .read()
                .expect("seen output lock poisoned")
                .contains(relative)
            && self.recorded_output_digest(relative) == Some(expected)
        {
            return workspace.join(relative).symlink_metadata().is_ok();
        }
        self.check_output(workspace, relative, expected, false)
    }

    /// Check the current disk, not the watcher snapshot from before execution.
    pub(crate) fn verify_output(&self, workspace: &Path, relative: &str, expected: Digest) -> bool {
        self.check_output(workspace, relative, expected, true)
    }

    /// Like [`Self::verify_output`], first checking in-memory stamps for files
    /// written by this process under an exclusive workspace lease.
    pub(crate) fn verify_output_in_session(
        &self,
        workspace: &Path,
        relative: &str,
        expected: Digest,
    ) -> bool {
        if let Some(current) = SessionStamp::of_path(&workspace.join(relative)) {
            let matched = self
                .inner
                .session_outputs
                .read()
                .expect("session output cache lock poisoned")
                .get(relative)
                .is_some_and(|&(stamp, digest)| digest == expected && stamp == current);
            if matched {
                return true;
            }
        }
        self.check_output(workspace, relative, expected, true)
    }

    /// Take `stamp` before reading the output for `digest`, so that a change in
    /// between is noticed.
    pub(crate) fn record_session_output(
        &self,
        relative: &str,
        stamp: Option<SessionStamp>,
        digest: Digest,
    ) {
        if let Some(stamp) = stamp {
            self.inner
                .session_outputs
                .write()
                .expect("session output cache lock poisoned")
                .insert(relative.to_owned(), (stamp, digest));
        }
    }

    /// Forget what this process knows about paths an action is about to write,
    /// and about the directories that hold them and the files beneath them.
    pub(crate) fn forget_outputs<'a>(&self, paths: impl IntoIterator<Item = &'a str> + Clone) {
        {
            let mut seen = self
                .inner
                .seen_outputs
                .write()
                .expect("seen output lock poisoned");
            for path in paths.clone() {
                let path = path.trim_end_matches('/');
                for (end, _) in path.match_indices('/') {
                    seen.remove(&path[..end]);
                }
                seen.remove(path);
                let prefix = format!("{path}/");
                let beneath = seen
                    .range(prefix.clone()..)
                    .take_while(|seen| seen.starts_with(&prefix))
                    .cloned()
                    .collect::<Vec<_>>();
                for path in beneath {
                    seen.remove(&path);
                }
            }
        }
        let mut session = self
            .inner
            .session_outputs
            .write()
            .expect("session output cache lock poisoned");
        if session.is_empty() {
            return;
        }
        for path in paths {
            session.remove(path);
        }
    }

    fn check_output(
        &self,
        workspace: &Path,
        relative: &str,
        expected: Digest,
        verify_changed: bool,
    ) -> bool {
        // Windows metadata cannot vouch for an output: a write through a
        // memory mapping leaves every timestamp alone, and `CopyFile` keeps
        // the file ID and copies the source's change time.
        if !Fingerprint::can_reuse() {
            return content_matches(&workspace.join(relative), expected);
        }
        let Some(described) = describe_output(workspace, relative) else {
            return false;
        };
        let (matches, unsettled) = self
            .inner
            .output_entries
            .read()
            .expect("output digest cache lock poisoned")
            .get(relative)
            .filter(|entry| entry.digest == expected)
            .map_or((false, false), |entry| {
                (
                    entry.fingerprint == described.fingerprint && entry.tree == described.tree,
                    entry.fingerprint.unsettled.is_some()
                        || described.fingerprint.unsettled.is_some(),
                )
            });
        if matches {
            self.mark_seen(relative);
        }
        if matches || (!verify_changed && !unsettled) {
            return matches;
        }
        // A separately declared child invalidates the parent's description
        // even when the directory's captured contents are unchanged.
        let verified = content_matches(&workspace.join(relative), expected);
        if verified {
            // Another build can replace the output during the read, so what was
            // read is the file described before it.
            self.record_described(relative, Some(described), expected);
        }
        verified
    }

    /// A description taken right after an output was written can't tell a later
    /// write apart, so the next build reads the whole output again. Do that now,
    /// and save the descriptions unless `stopped` says not to.
    pub(crate) fn settle_outputs(&self, workspace: &Path, stopped: impl Fn() -> bool) {
        let unsettled = self
            .inner
            .output_entries
            .read()
            .expect("output digest cache lock poisoned")
            .iter()
            .filter(|(_, entry)| entry.fingerprint.unsettled.is_some())
            .map(|(path, entry)| (path.clone(), entry.digest))
            .collect::<Vec<_>>();
        for (relative, digest) in unsettled {
            if stopped() {
                break;
            }
            let Some(described) = describe_output(workspace, &relative)
                .filter(|described| described.fingerprint.unsettled.is_none())
            else {
                continue;
            };
            // Keep the description from before the read. This process can be held
            // up for any time, and a build may replace the output meanwhile.
            let same = (described.tree.is_none()
                && self.stamp_generated(workspace, &relative, digest).is_some())
                || content_matches(&workspace.join(&relative), digest);
            if same && !stopped() {
                let entry = Entry {
                    fingerprint: described.fingerprint,
                    digest,
                    tree: described.tree,
                    linked: false,
                };
                self.inner
                    .output_entries
                    .write()
                    .expect("output digest cache lock poisoned")
                    .insert(relative, entry);
                self.inner.dirty.store(true, Ordering::Relaxed);
            }
        }
        {
            let mut checked = self
                .inner
                .checked_outputs
                .write()
                .expect("checked output lock poisoned");
            let before = checked.len();
            checked.retain(|relative, _| workspace.join(relative).symlink_metadata().is_ok());
            if checked.len() != before {
                self.inner.dirty.store(true, Ordering::Relaxed);
            }
        }
        if stopped() {
            self.inner.dirty.store(false, Ordering::Release);
        }
        self.flush();
    }

    fn mark_seen(&self, relative: &str) {
        self.inner
            .seen_outputs
            .write()
            .expect("seen output lock poisoned")
            .insert(relative.to_owned());
    }

    fn record_output(&self, workspace: &Path, relative: &str, digest: Digest) {
        self.record_described(relative, describe_output(workspace, relative), digest);
    }

    fn record_described(&self, relative: &str, described: Option<DescribedOutput>, digest: Digest) {
        let entry = described.map(|described| Entry {
            fingerprint: described.fingerprint,
            digest,
            tree: described.tree,
            linked: false,
        });
        if let Some(ref e) = entry {
            self.mark_seen(relative);
            if e.tree.is_none() && cfg!(unix) {
                let fp = &e.fingerprint;
                let stamp = SessionStamp {
                    len: fp.len,
                    modified_seconds: fp.modified_seconds,
                    modified_nanos: fp.modified_nanos,
                    #[cfg(unix)]
                    changed_seconds: fp.changed_seconds,
                    #[cfg(unix)]
                    changed_nanos: fp.changed_nanos,
                    #[cfg(unix)]
                    device: fp.device,
                    #[cfg(unix)]
                    inode: fp.inode,
                    #[cfg(unix)]
                    mode: fp.mode,
                };
                self.inner
                    .session_outputs
                    .write()
                    .expect("session output cache lock poisoned")
                    .insert(relative.to_owned(), (stamp, digest));
            }
        } else {
            self.inner
                .session_outputs
                .write()
                .expect("session output cache lock poisoned")
                .remove(relative);
        }
        let mut entries = self
            .inner
            .output_entries
            .write()
            .expect("output digest cache lock poisoned");
        match entry {
            Some(entry)
                if entries.get(relative).is_some_and(|current| {
                    current.digest == entry.digest
                        && current.fingerprint == entry.fingerprint
                        && current.tree == entry.tree
                }) => {}
            Some(entry) => {
                entries.insert(relative.to_string(), entry);
                self.inner.dirty.store(true, Ordering::Relaxed);
            }
            None if entries.remove(relative).is_some() => {
                self.inner.dirty.store(true, Ordering::Relaxed);
            }
            None => {}
        }
    }

    fn record_observation(&self, relative: &str, digest: Digest) {
        self.inner
            .observed_digests
            .write()
            .expect("source digest observation lock poisoned")
            .insert(relative.to_string(), digest);
    }
}

/// Whether the bytes on disk are the output `expected` names. A symlink never
/// matches, and links inside a directory are not followed.
fn content_matches(path: &Path, expected: Digest) -> bool {
    if path
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_dir())
    {
        struo_core::existing_directory_output_matches_digest(path, expected)
    } else {
        struo_core::existing_output_matches_digest(path, expected)
    }
}

struct DescribedOutput {
    fingerprint: Fingerprint,
    tree: Option<String>,
}

/// Describe an output on disk cheaply enough to be worth doing on every
/// invocation, or `None` when it is a shape this cache does not speak for.
///
/// Symlinks are excluded rather than described: what matters about one is what
/// it resolves to, which is a different question from whether the link itself
/// moved, and reading the link is cheap anyway.
fn describe_output(workspace: &Path, relative: &str) -> Option<DescribedOutput> {
    if !Fingerprint::can_reuse() {
        return None;
    }
    let absolute = workspace.join(relative);
    let metadata = std::fs::symlink_metadata(&absolute).ok()?;
    if metadata.file_type().is_symlink() {
        return None;
    }
    // Directory outputs are why this exists. A compiler's output directory,
    // or a build script's, is a directory holding anything from one file to
    // thousands, and hashing it is the largest single cost of an invocation
    // that has nothing to do. The description below walks it with `lstat`.
    let tree = if metadata.is_dir() && Fingerprint::can_reuse() {
        Some(struo_core::tree_stat_fingerprint(&absolute).ok()?)
    } else if metadata.is_file() {
        None
    } else {
        return None;
    };
    Some(DescribedOutput {
        fingerprint: Fingerprint::from_metadata(&metadata).ok()?,
        tree,
    })
}

impl SourceDigestCache {
    pub fn flush(&self) {
        self.inner.flush();
    }
}

impl Inner {
    fn flush(&self) {
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let Ok(entries) = self.entries.read() else {
            self.dirty.store(true, Ordering::Release);
            return;
        };
        let Ok(output_entries) = self.output_entries.read() else {
            self.dirty.store(true, Ordering::Release);
            return;
        };
        let Ok(checked_outputs) = self.checked_outputs.read() else {
            self.dirty.store(true, Ordering::Release);
            return;
        };
        let Some(parent) = self.path.parent() else {
            return;
        };
        let Ok(position) = self.position.read() else {
            self.dirty.store(true, Ordering::Release);
            return;
        };
        let Ok(projections) = self.projections.read() else {
            self.dirty.store(true, Ordering::Release);
            return;
        };
        let mut kept = projections
            .iter()
            .filter_map(|(key, stored)| {
                let projected = stored.sources.get()?;
                (!projected.follows_links).then_some((stored.used, *key, &projected.sources))
            })
            .collect::<Vec<_>>();
        kept.sort_by_key(|(used, ..)| !used);
        let mut room = MAX_PROJECTED_PATHS;
        let projections = kept
            .into_iter()
            .filter_map(|(_, key, sources)| {
                room = room.checked_sub(sources.len().max(1))?;
                Some((key, sources))
            })
            .collect();
        let cache = CacheFileRef {
            schema: SCHEMA,
            entries: &entries,
            output_entries: &output_entries,
            checked_outputs: &checked_outputs,
            projections,
            position: &position,
        };
        let Ok(temporary) = super::cache_record::stage_json(parent, &cache) else {
            return;
        };
        let _ = temporary.persist(&self.path);
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.flush();
    }
}

/// By then Linux has normally written the file to disk, so asking for that
/// before trusting its metadata costs nothing.
const MAPPED_WRITE_WINDOW: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 1 } else { 60 });

impl Fingerprint {
    /// Whether the file last changed long enough ago that any write since then
    /// shows in its metadata.
    fn has_rested(&self) -> bool {
        #[cfg(unix)]
        let changed = self.changed_seconds;
        #[cfg(not(unix))]
        let changed = self.modified_seconds.cast_signed();
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |now| now.as_secs());
        self.unsettled.is_none()
            && u64::try_from(changed)
                .is_ok_and(|changed| now.saturating_sub(changed) > MAPPED_WRITE_WINDOW.as_secs())
    }

    fn from_metadata(metadata: &std::fs::Metadata) -> std::io::Result<Self> {
        let modified = metadata
            .modified()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Ok(Self {
            len: metadata.len(),
            modified_seconds: modified.as_secs(),
            modified_nanos: modified.subsec_nanos(),
            file_type: u8::from(metadata.is_file())
                | (u8::from(metadata.file_type().is_symlink()) << 1),
            #[cfg(unix)]
            changed_seconds: std::os::unix::fs::MetadataExt::ctime(metadata),
            #[cfg(unix)]
            changed_nanos: std::os::unix::fs::MetadataExt::ctime_nsec(metadata),
            #[cfg(unix)]
            device: std::os::unix::fs::MetadataExt::dev(metadata),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(metadata),
            #[cfg(unix)]
            mode: std::os::unix::fs::MetadataExt::mode(metadata),
            unsettled: struo_host_tree::unsettled_stamp(metadata),
        })
    }

    fn can_reuse() -> bool {
        cfg!(unix)
    }
}

#[cfg(test)]
mod tests;
