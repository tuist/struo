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

use std::collections::HashSet;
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
    unix: [i128; 5],
}

impl FileStat {
    fn of(metadata: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;

        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            unix: [
                metadata.ctime().into(),
                metadata.ctime_nsec().into(),
                metadata.ino().into(),
                metadata.dev().into(),
                metadata.mode().into(),
            ],
        }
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

struct Source {
    path: String,
    digest: Digest,
    stamp: Arc<SourceStamp>,
    /// The paths below this source that the command writes, relative to it.
    written: Vec<String>,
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
        Self::begin_with(workspace, sources, written, |path, digest| {
            let stamp = SourceStamp::of(workspace, path).ok()?;
            digest_source_path(workspace, path)
                .is_ok_and(|actual| actual == *digest)
                .then(|| Arc::new(stamp))
        })
    }

    /// [`Self::begin`] with `stamp` answering for each source: a stamp taken
    /// while the source had the given digest, or `None` when it has another.
    pub fn begin_with(
        workspace: &Path,
        sources: impl IntoIterator<Item = (String, Digest)>,
        written: &[String],
        mut stamp: impl FnMut(&str, &Digest) -> Option<Arc<SourceStamp>>,
    ) -> Self {
        let mut check = Self {
            workspace: workspace.to_path_buf(),
            sources: Vec::new(),
            changed: None,
        };
        for (path, digest) in sources {
            let Some(stamp) = stamp(&path, &digest) else {
                check.changed = Some(path);
                break;
            };
            // The command replaces this source, so only what it read counts.
            if written.iter().any(|written| holds(written, &path)) {
                continue;
            }
            let mut source = Source {
                path,
                digest,
                stamp,
                written: Vec::new(),
            };
            let below = written
                .iter()
                .filter_map(|written| {
                    written
                        .strip_prefix(source.path.as_str())?
                        .strip_prefix('/')
                })
                .map(str::to_owned)
                .collect::<Vec<_>>();
            if !below.is_empty() {
                let relative = below.iter().map(String::as_str).collect::<Vec<_>>();
                let partial = SourceStamp::without(workspace, &source.path, &relative);
                // The full stamp still fits after the partial one was taken,
                // so both describe the contents that the key names.
                let Some(partial) = partial.ok().filter(|_| source.is_unchanged(workspace)) else {
                    check.changed = Some(source.path);
                    break;
                };
                source.stamp = Arc::new(partial);
                source.written = below;
            }
            check.sources.push(source);
        }
        check
    }

    /// Stop checking the sources in `paths`, which the command itself changes.
    /// They still had to match the key when the check began. A directory in
    /// `paths` does not cover the sources below it that the key names too.
    #[must_use]
    pub fn allow_changes(mut self, paths: &[String]) -> Self {
        let paths = paths.iter().collect::<HashSet<_>>();
        self.sources.retain(|source| !paths.contains(&source.path));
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
            && self.sources.iter().all(|source| {
                digest_source_path(&self.workspace, &source.path)
                    .is_ok_and(|digest| digest == source.digest)
            });
        if same_contents {
            Digest::of_bytes(&[b"struo.touched-sources.v1\0".as_slice(), key.as_bytes()].concat())
        } else {
            unrepeatable_digest()
        }
    }
}

impl Source {
    fn is_unchanged(&self, workspace: &Path) -> bool {
        let written = self.written.iter().map(String::as_str).collect::<Vec<_>>();
        SourceStamp::without(workspace, &self.path, &written).is_ok_and(|now| {
            now.description == self.stamp.description
                // The digest covers what the command wrote, so it cannot
                // settle a directory the command writes into.
                && (self.stamp.settled
                    || !written.is_empty()
                    || digest_source_path(workspace, &self.path)
                        .is_ok_and(|digest| digest == self.digest))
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
