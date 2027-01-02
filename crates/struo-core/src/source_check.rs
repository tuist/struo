//! Tell whether the sources a cache key names stayed the same while a command
//! ran.
//!
//! A key holds the digests its sources had when it was computed. A file saved
//! between that moment and the end of the command can reach the command, whose
//! result then belongs to other sources than the key says. Such a result must
//! not be stored, because every checkout that shares the cache would get it.
//!
//! Comparing contents at the end is not enough, because the edit may have been
//! undone by then. So the check compares each source's metadata, which every
//! write moves, with what it was while the contents matched the key.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use struo_cas::Digest;

use crate::{digest_source_path, follows_link, source_path};

/// The sources a cache key names, each with the digest the key holds for it.
pub type KeyedSources = Vec<(String, Digest)>;

/// A source's metadata at one moment.
#[derive(Clone, Debug)]
pub struct SourceStamp {
    description: Description,
    /// Whether an equal later description proves that nothing changed.
    settled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Description {
    /// The path's own metadata, or `None` for a directory the command writes
    /// into.
    own: Option<FileStat>,
    /// What is below a directory or behind a link.
    tree: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStat {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(unix)]
    unix: [u64; 3],
}

impl FileStat {
    fn of(metadata: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;

        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            changed: (metadata.ctime(), metadata.ctime_nsec()),
            #[cfg(unix)]
            unix: [metadata.ino(), metadata.dev(), metadata.mode().into()],
        }
    }
}

impl Description {
    /// Whether a file's contents, by its modification time, stayed the same.
    /// Linking or unlinking it moves only its change time.
    fn differs_by_links(&self, now: &Self) -> bool {
        #[cfg(unix)]
        if let (Some(then), Some(now), None, None) = (&self.own, &now.own, &self.tree, &now.tree) {
            return FileStat {
                changed: now.changed,
                ..then.clone()
            } == *now;
        }
        #[cfg(not(unix))]
        let _ = now;
        false
    }
}

impl SourceStamp {
    /// Stamp the workspace-relative source `relative`.
    pub fn of(workspace: &Path, relative: &str) -> std::io::Result<Self> {
        Self::without(workspace, relative, &[])
    }

    /// Stamp `relative`, leaving out the paths in `written` below it.
    fn without(workspace: &Path, relative: &str, written: &[&str]) -> std::io::Result<Self> {
        let absolute = source_path(workspace, relative);
        let metadata = std::fs::symlink_metadata(&absolute)?;
        let own = (written.is_empty() || !metadata.is_dir()).then(|| FileStat::of(&metadata));
        let below = metadata.is_dir()
            || (metadata.file_type().is_symlink() && follows_link(workspace, &absolute));
        #[cfg(unix)]
        {
            let mut settled = struo_host_tree::unsettled_stamp(&metadata).is_none();
            let mut tree = None;
            if below {
                match struo_host_tree::tree_stat(&absolute, written) {
                    Ok(stat) => {
                        settled &= stat.settled;
                        tree = Some(stat.description);
                    }
                    // A link that leads nowhere is described by its own text.
                    Err(_) if metadata.file_type().is_symlink() => settled = false,
                    Err(error) => return Err(error),
                }
            }
            Ok(Self {
                description: Description { own, tree },
                settled,
            })
        }
        // Without a change time that programs cannot set, only the contents
        // answer for a source.
        #[cfg(not(unix))]
        {
            let tree = (below && absolute.is_dir())
                .then(|| struo_host_tree::tree_stat(&absolute, written))
                .transpose()?
                .map(|stat| stat.description);
            Ok(Self {
                description: Description { own, tree },
                settled: false,
            })
        }
    }
}

/// Whether every later write to `path` moves its metadata once its contents are
/// on disk, as after `fdatasync`.
///
/// A program that keeps the file mapped can write to a page again without that
/// until the system has written the page out. A file system in memory never
/// does, and macOS did not move the times of such a file in 70 seconds of
/// testing.
#[must_use]
pub fn writes_move_metadata(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        rustix::fs::statfs(path).is_ok_and(|stat| {
            let found = i128::from(stat.f_type) & i128::from(u32::MAX);
            [
                libc::EXT4_SUPER_MAGIC,
                libc::XFS_SUPER_MAGIC,
                libc::BTRFS_SUPER_MAGIC,
                libc::F2FS_SUPER_MAGIC,
            ]
            .iter()
            .any(|magic| i128::from(*magic) & i128::from(u32::MAX) == found)
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

impl SourceStamp {
    /// Whether `relative` is a file whose metadata moved since this stamp.
    /// Says no for a directory or a link, which take too long to look through
    /// for every command that reads them.
    #[must_use]
    pub fn is_outdated_file(&self, workspace: &Path, relative: &str) -> bool {
        self.description.tree.is_none()
            && Self::of(workspace, relative).map_or(true, |now| now.description != self.description)
    }
}

#[derive(Clone, Copy)]
enum Origin {
    Source,
    Projection,
    Fingerprint(fn(&Path) -> Option<Digest>),
    File,
    Raw,
}

struct Source {
    path: String,
    digest: Digest,
    origin: Origin,
    stamp: Arc<SourceStamp>,
    /// The paths below this source that the command writes, relative to it.
    written: Vec<String>,
    /// Whether the command that made this file may still run.
    early: bool,
}

/// The sources of a command that is about to run.
pub struct SourceCheck {
    workspace: PathBuf,
    sources: Vec<Source>,
    changed: Option<String>,
}

impl SourceCheck {
    /// Start checking `sources`, each with the digest the key holds for it.
    /// Changes at or below the paths in `written` are the command's own.
    ///
    /// Call it before anything the command's setup changes.
    pub fn begin(
        workspace: &Path,
        sources: impl IntoIterator<Item = (String, Digest)>,
        written: &[String],
    ) -> Self {
        Self::empty(workspace).verify(sources, written, Origin::Source)
    }

    /// [`Self::begin`] with `stamp` answering for each source: a stamp taken
    /// while the source had the given digest, or `None` when it has another.
    pub fn begin_with(
        workspace: &Path,
        sources: impl IntoIterator<Item = (String, Digest)>,
        written: &[String],
        stamp: impl FnMut(&str, &Digest) -> Option<Arc<SourceStamp>>,
    ) -> Self {
        Self::empty(workspace).extend(sources, written, Origin::Source, stamp)
    }

    fn empty(workspace: &Path) -> Self {
        Self {
            workspace: workspace.to_path_buf(),
            sources: Vec::new(),
            changed: None,
        }
    }

    /// Check generated inputs against their captured blobs, not a source digest
    /// or an output stamp that may have been recorded after the capture.
    /// `stamp` answers for each of `files` like [`Self::stamp_file`].
    #[must_use]
    pub fn with_outputs(
        self,
        files: KeyedSources,
        raw: KeyedSources,
        projected: KeyedSources,
        written: &[String],
        stamp: impl FnMut(&str, &Digest) -> Option<Arc<SourceStamp>>,
    ) -> Self {
        let checked = if self.changed.is_some() {
            self
        } else {
            self.extend(files, written, Origin::File, stamp)
        };
        checked
            .verify(raw, written, Origin::Raw)
            .verify(projected, written, Origin::Projection)
    }

    /// Uncached trees have only a producer fingerprint, not restorable bytes.
    #[must_use]
    pub fn with_fingerprints(
        self,
        outputs: KeyedSources,
        children: Vec<String>,
        written: &[String],
        rewritten: &[String],
        fingerprint: fn(&Path) -> Option<Digest>,
    ) -> Self {
        // The producer fingerprint covers missing children too. Only a
        // rewrite exemption for an ancestor requires an independent stamp.
        let workspace = self.workspace.clone();
        let children = children
            .into_iter()
            .filter(|path| rewritten.iter().any(|root| holds(root, path)))
            .map(|path| {
                let digest =
                    digest_source_path(&workspace, &path).unwrap_or_else(|_| unrepeatable_digest());
                (path, digest)
            });
        self.verify(children, written, Origin::Projection).verify(
            outputs,
            written,
            Origin::Fingerprint(fingerprint),
        )
    }

    /// Read the generated file `relative` and stamp it, or `None` when it is not
    /// the output that `expected` names.
    #[must_use]
    pub fn stamp_file(
        workspace: &Path,
        relative: &str,
        expected: Digest,
    ) -> Option<Arc<SourceStamp>> {
        let stamp = SourceStamp::of(workspace, relative).ok()?;
        Origin::File
            .matches(workspace, relative, expected)
            .then(|| Arc::new(stamp))
    }

    fn verify(
        self,
        outputs: impl IntoIterator<Item = (String, Digest)>,
        written: &[String],
        origin: Origin,
    ) -> Self {
        if self.changed.is_some() {
            return self;
        }
        let workspace = self.workspace.clone();
        self.extend(outputs, written, origin, |path, digest| {
            let stamp = SourceStamp::of(&workspace, path).ok()?;
            origin
                .matches(&workspace, path, *digest)
                .then(|| Arc::new(stamp))
        })
    }

    fn extend(
        mut self,
        sources: impl IntoIterator<Item = (String, Digest)>,
        written: &[String],
        origin: Origin,
        mut stamp: impl FnMut(&str, &Digest) -> Option<Arc<SourceStamp>>,
    ) -> Self {
        let workspace = &self.workspace;
        for (path, digest) in sources {
            let Some(stamp) = stamp(&path, &digest) else {
                self.changed = Some(path);
                break;
            };
            // The command replaces this source, so only what it read counts.
            if written.iter().any(|written| holds(written, &path)) {
                continue;
            }
            let mut source = Source {
                path,
                digest,
                origin,
                stamp,
                written: Vec::new(),
                early: false,
            };
            if !source.exclude(workspace, written) {
                self.changed = Some(source.path);
                break;
            }
            self.sources.push(source);
        }
        self
    }

    /// Accept that a generated file is linked elsewhere while the command that
    /// made it still runs. rustc links a crate's metadata into its own state
    /// after the commands that read it may have started.
    #[must_use]
    pub fn with_early(mut self, is_early: impl Fn(&str) -> bool) -> Self {
        for source in &mut self.sources {
            source.early =
                matches!(source.origin, Origin::File | Origin::Raw) && is_early(&source.path);
        }
        self
    }

    /// Stop checking the sources in `paths`, which the command itself changes.
    /// They still had to match the key when the check began. A directory in
    /// `paths` does not cover the sources below it that the key names too.
    #[must_use]
    pub fn allow_changes(mut self, paths: &[String]) -> Self {
        if paths.is_empty() || self.changed.is_some() {
            return self;
        }
        self.sources.retain(|source| !paths.contains(&source.path));
        for source in &mut self.sources {
            if !source.exclude(&self.workspace, paths) {
                self.changed = Some(source.path.clone());
                break;
            }
        }
        self
    }

    /// The first source that did not have the key's contents all the time
    /// since [`Self::begin`].
    #[must_use]
    pub fn changed(&self) -> Option<&str> {
        self.changed.as_deref().or_else(|| {
            self.sources
                .iter()
                .find(|source| !source.is_unchanged(&self.workspace))
                .map(|source| source.path.as_str())
        })
    }

    /// What stands for the command in the keys of later steps, which may read
    /// what it left without declaring it. That is `key` itself while the
    /// sources stayed the same.
    ///
    /// Sources that were written to but hold the key's contents give another
    /// key, the same each time. A command that rewrites its own source then
    /// keeps the steps after it cached, while an edit that was undone can't
    /// reach a build where nothing touched the sources.
    #[must_use]
    pub fn key_for_later_steps(&self, key: Digest) -> Digest {
        if self.changed().is_none() {
            return key;
        }
        let same_contents = self.changed.is_none()
            && self.sources.iter().all(|source| match source.origin {
                Origin::Source => source.matches(&self.workspace),
                // Different transient edits can produce different outputs
                // even when both restore the generated input before exit.
                _ => source.is_unchanged(&self.workspace),
            });
        if same_contents {
            Digest::of_bytes(&[b"struo.touched-sources.v1\0".as_slice(), key.as_bytes()].concat())
        } else {
            unrepeatable_digest()
        }
    }
}

impl Origin {
    fn matches(self, workspace: &Path, relative: &str, expected: Digest) -> bool {
        if matches!(self, Self::Source | Self::Projection) {
            return digest_source_path(workspace, relative).is_ok_and(|digest| digest == expected);
        }
        let path = &workspace.join(relative);
        if let Self::Fingerprint(fingerprint) = self {
            return fingerprint(path) == Some(expected);
        }
        let Ok(metadata) = path.symlink_metadata() else {
            return false;
        };
        if !metadata.is_file() {
            return false;
        }
        if matches!(self, Self::Raw) {
            return crate::file_blob::digest_raw_file(path, &metadata)
                .is_ok_and(|digest| digest == expected);
        }
        if crate::file_blob::digest_file_blob(path, &metadata)
            .is_ok_and(|digest| digest == expected)
        {
            return true;
        }
        let mut remote = crate::digest_writer::DigestWriter::default();
        if remote
            .write_all(crate::outputs::REMOTE_OUTPUT_MAGIC)
            .is_ok()
            && crate::file_blob::write_file_blob(path, &metadata, &mut remote).is_ok()
            && remote.finish() == expected
        {
            return true;
        }
        // Older caches stored plain bytes. Never accept a framed blob copied
        // verbatim over the file it describes as the decoded contents.
        let Ok(mut file) = std::fs::File::open(path) else {
            return false;
        };
        let mut prefix = Vec::new();
        if (&mut file).take(32).read_to_end(&mut prefix).is_err()
            || prefix.starts_with(crate::file_blob::FILE_BLOB_MAGIC)
            || prefix.starts_with(crate::outputs::REMOTE_OUTPUT_MAGIC)
            || prefix.starts_with(crate::execute::git::snapshot::MAGIC)
            || crate::directory_blob::is_directory_blob(&prefix)
        {
            return false;
        }
        let mut raw = crate::digest_writer::DigestWriter::default();
        raw.write_all(&prefix).is_ok()
            && std::io::copy(&mut file, &mut raw).is_ok()
            && raw.finish() == expected
    }
}

impl Source {
    fn exclude(&mut self, workspace: &Path, paths: &[String]) -> bool {
        let mut excluded = self.written.clone();
        excluded.extend(
            paths.iter().filter_map(|path| {
                Some(path.strip_prefix(&self.path)?.strip_prefix('/')?.to_owned())
            }),
        );
        if excluded.len() == self.written.len() {
            return true;
        }
        let relative = excluded.iter().map(String::as_str).collect::<Vec<_>>();
        let partial = SourceStamp::without(workspace, &self.path, &relative);
        // Both stamps must describe the contents that the key names.
        let Some(partial) = partial.ok().filter(|_| self.is_unchanged(workspace)) else {
            return false;
        };
        self.stamp = Arc::new(partial);
        self.written = excluded;
        true
    }

    fn matches(&self, workspace: &Path) -> bool {
        self.origin.matches(workspace, &self.path, self.digest)
    }

    fn is_unchanged(&self, workspace: &Path) -> bool {
        let written = self.written.iter().map(String::as_str).collect::<Vec<_>>();
        SourceStamp::without(workspace, &self.path, &written).is_ok_and(|now| {
            if self.early
                && now.description != self.stamp.description
                && self.stamp.description.differs_by_links(&now.description)
            {
                return self.matches(workspace);
            }
            now.description == self.stamp.description
                // The digest covers what the command wrote, so it cannot
                // settle a directory the command writes into.
                && (self.stamp.settled
                    || !written.is_empty()
                    || self.matches(workspace))
        })
    }
}

/// A digest that no other key contains. Whatever builds on a result that
/// belongs to no known sources uses it in place of that result's key.
#[must_use]
pub fn unrepeatable_digest() -> Digest {
    Digest::of_bytes(uuid::Uuid::new_v4().as_bytes())
}

/// Whether `outer` is `path` or a directory above it.
fn holds(outer: &str, path: &str) -> bool {
    path.strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Workspace(tempfile::TempDir);

    impl Workspace {
        fn new() -> Self {
            let workspace = Self(tempfile::tempdir().unwrap());
            for (path, text) in [("src/a.txt", "a0"), ("src/b/c.txt", "c0")] {
                workspace.write(path, text);
            }
            workspace
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn check(&self, path: &str, written: &[&str]) -> SourceCheck {
            let digest = digest_source_path(self.0.path(), path).unwrap();
            let written = written.iter().map(ToString::to_string).collect::<Vec<_>>();
            SourceCheck::begin(self.0.path(), [(path.to_owned(), digest)], &written)
        }
    }

    fn settle() {
        std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
    }

    #[test]
    fn an_edit_is_a_change_even_after_it_is_undone() {
        for settled in [false, true] {
            for source in ["src/a.txt", "src"] {
                let workspace = Workspace::new();
                if settled {
                    settle();
                }
                let check = workspace.check(source, &[]);
                assert_eq!(check.changed(), None, "{source} settled={settled}");
                settle();
                workspace.write("src/a.txt", "a1");
                assert_eq!(check.changed(), Some(source));
                workspace.write("src/a.txt", "a0");
                assert_eq!(check.changed(), Some(source));
                assert_eq!(workspace.check(source, &[]).changed(), None);
            }
        }
    }

    #[test]
    fn later_steps_get_another_key_when_a_source_was_touched() {
        let workspace = Workspace::new();
        settle();
        let key = Digest::of_bytes(b"key");
        let later = |text: Option<&str>| {
            let check = workspace.check("src/a.txt", &[]);
            if let Some(text) = text {
                workspace.write("src/a.txt", text);
            }
            let later = check.key_for_later_steps(key);
            workspace.write("src/a.txt", "a0");
            settle();
            later
        };
        assert_eq!(later(None), key);
        assert_ne!(later(Some("a0")), key);
        assert_eq!(later(Some("a0")), later(Some("a0")));
        assert_ne!(later(Some("a1")), later(Some("a1")));
    }

    #[test]
    fn a_source_saved_right_before_and_after_the_check_begins_is_a_change() {
        let workspace = Workspace::new();
        let check = workspace.check("src/a.txt", &[]);
        workspace.write("src/a.txt", "a1");
        assert_eq!(check.changed(), Some("src/a.txt"));
    }

    #[test]
    fn a_source_with_other_contents_than_the_key_is_a_change() {
        let workspace = Workspace::new();
        let digest = digest_source_path(workspace.0.path(), "src/a.txt").unwrap();
        workspace.write("src/a.txt", "a1");
        let begin = || {
            SourceCheck::begin(
                workspace.0.path(),
                [("src/a.txt".to_owned(), digest)],
                &["src/a.txt".to_owned()],
            )
        };
        assert_eq!(begin().changed(), Some("src/a.txt"));
        workspace.write("src/a.txt", "a0");
        assert_eq!(begin().changed(), None);
    }

    #[test]
    fn files_that_come_and_go_below_a_directory_are_changes() {
        let workspace = Workspace::new();
        settle();
        let check = workspace.check("src", &[]);
        workspace.write("src/b/new.txt", "new");
        assert_eq!(check.changed(), Some("src"));
        std::fs::remove_file(workspace.0.path().join("src/b/new.txt")).unwrap();
        assert_eq!(check.changed(), Some("src"));
    }

    #[test]
    fn what_the_command_writes_is_not_a_change() {
        for (source, written, path) in [
            ("src", "src/b/out", "src/b/out/result.txt"),
            ("src", "src/made/out.txt", "src/made/out.txt"),
            ("src/a.txt", "src/a.txt", "src/a.txt"),
            ("src/a.txt", "src", "src/a.txt"),
        ] {
            let workspace = Workspace::new();
            settle();
            let check = workspace.check(source, &[written]);
            workspace.write(path, "result");
            assert_eq!(check.changed(), None, "{written} in {source}");
        }
        let workspace = Workspace::new();
        settle();
        let check = workspace.check("src", &["src/b/out"]);
        workspace.write("src/b/out/result.txt", "result");
        workspace.write("src/b/c.txt", "c1");
        workspace.write("src/b/c.txt", "c0");
        assert_eq!(check.changed(), Some("src"));
    }

    #[test]
    #[cfg(unix)]
    fn links_to_outputs_and_their_parents_do_not_hide_edits_to_siblings() {
        let workspace = Workspace::new();
        for (link, target) in [("tool", "b/tool"), ("package", "b")] {
            std::os::unix::fs::symlink(target, workspace.0.path().join("src").join(link)).unwrap();
        }
        settle();
        let check = workspace.check("src", &["src/b/tool"]);
        workspace.write("src/b/tool", "generated");
        assert_eq!(check.changed(), None);
        workspace.write("src/b/c.txt", "edited");
        assert_eq!(check.changed(), Some("src"));
    }

    #[test]
    fn rewriting_a_child_still_checks_the_rest_of_the_tree() {
        let workspace = Workspace::new();
        settle();
        let check = workspace
            .check("src", &[])
            .allow_changes(&["src/a.txt".into()]);
        workspace.write("src/a.txt", "a1");
        assert_eq!(check.changed(), None);
        workspace.write("src/b/c.txt", "c1");
        assert_eq!(check.changed(), Some("src"));
    }

    #[test]
    fn remote_generated_files_match_until_edited() {
        let workspace = Workspace::new();
        let path = workspace.0.path().join("src/a.txt");
        let mut blob = crate::outputs::REMOTE_OUTPUT_MAGIC.to_vec();
        crate::file_blob::write_file_blob(&path, &path.metadata().unwrap(), &mut blob).unwrap();
        let check = SourceCheck::begin(workspace.0.path(), [], &[]).with_outputs(
            vec![("src/a.txt".into(), Digest::of_bytes(&blob))],
            vec![],
            vec![],
            &[],
            |path, digest| SourceCheck::stamp_file(workspace.0.path(), path, *digest),
        );
        assert_eq!(check.changed(), None);
        workspace.write("src/a.txt", "a1");
        assert_eq!(check.changed(), Some("src/a.txt"));
        std::fs::write(&path, &blob).unwrap();
        assert!(!Origin::File.matches(workspace.0.path(), "src/a.txt", Digest::of_bytes(&blob)));
    }

    #[cfg(unix)]
    #[test]
    fn linking_a_file_is_no_change_only_while_its_producer_runs() {
        let workspace = Workspace::new();
        let path = workspace.0.path().join("src/a.txt");
        let linked = workspace.0.path().join("linked");
        let digest = crate::file_blob::digest_file_blob(&path, &path.metadata().unwrap()).unwrap();
        let begin = |early: bool| {
            settle();
            SourceCheck::begin(workspace.0.path(), [], &[])
                .with_outputs(
                    vec![("src/a.txt".into(), digest)],
                    vec![],
                    vec![],
                    &[],
                    |path, digest| SourceCheck::stamp_file(workspace.0.path(), path, *digest),
                )
                .with_early(|_| early)
        };
        let (early, complete) = (begin(true), begin(false));
        std::fs::hard_link(&path, &linked).unwrap();
        assert_eq!(early.changed(), None);
        assert_eq!(complete.changed(), Some("src/a.txt"));
        std::fs::remove_file(&linked).unwrap();
        assert_eq!(early.changed(), None, "as many links as before");

        let early = begin(true);
        workspace.write("src/a.txt", "a1");
        workspace.write("src/a.txt", "a0");
        assert_eq!(early.changed(), Some("src/a.txt"), "the edit was undone");

        let early = begin(true);
        let modified = path.metadata().unwrap().modified().unwrap();
        workspace.write("src/a.txt", "a1");
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(modified).unwrap();
        assert_eq!(early.changed(), Some("src/a.txt"), "other contents");
    }

    #[test]
    fn a_change_is_allowed_only_in_the_named_source_after_the_check_begins() {
        let begin = |workspace: &Workspace| {
            let digest = |path: &str| digest_source_path(workspace.0.path(), path).unwrap();
            let sources = ["src", "src/a.txt"].map(|path| (path.to_owned(), digest(path)));
            settle();
            move |workspace: &Workspace| {
                SourceCheck::begin(workspace.0.path(), sources, &[])
                    .allow_changes(&["src".to_owned()])
            }
        };
        let workspace = Workspace::new();
        let check = begin(&workspace)(&workspace);
        workspace.write("src/new.txt", "new");
        assert_eq!(check.changed(), None);
        workspace.write("src/a.txt", "a1");
        assert_eq!(check.changed(), Some("src/a.txt"));

        let workspace = Workspace::new();
        let begin = begin(&workspace);
        workspace.write("src/new.txt", "new");
        assert_eq!(begin(&workspace).changed(), Some("src"));
    }

    #[cfg(unix)]
    #[test]
    fn a_source_behind_a_link_is_checked_where_it_is() {
        let workspace = Workspace::new();
        std::os::unix::fs::symlink("src/a.txt", workspace.0.path().join("link")).unwrap();
        settle();
        let check = workspace.check("link", &[]);
        assert_eq!(check.changed(), None);
        workspace.write("src/a.txt", "a1");
        workspace.write("src/a.txt", "a0");
        assert_eq!(check.changed(), Some("link"));
    }
}
