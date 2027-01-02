use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::Metadata;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct PathFingerprint {
    len: u64,
    modified_seconds: u64,
    modified_nanos: u32,
    file_type: u8,
    link_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resolved: Option<Box<PathFingerprint>>,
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

/// `file_type` of a path that a non-directory ancestor obstructs, which no existing entry has.
const OBSTRUCTED: u8 = 1 << 3;

// Share only the tree walk, never the path's own metadata or a previous pass's result.
type DirectoryTrees = BTreeMap<PathBuf, (PathFingerprint, String)>;

/// Starts the `tree` of a directory that another recorded one contains.
const WITHIN: &str = "within ";

/// Fingerprint `paths`. A directory is described as a whole tree, leaving out
/// `tracked_elsewhere`: the workspace's own state directory, which every build
/// writes to and whose outputs a receipt checks against the change tracker.
pub(super) fn capture(
    paths: &BTreeSet<OsString>,
    allow_not_a_directory: bool,
    tracked_elsewhere: &Path,
) -> Option<BTreeMap<String, Option<PathFingerprint>>> {
    let mut trees = DirectoryTrees::new();
    paths
        .iter()
        .map(|path| {
            let key = path.to_str()?;
            let fingerprint = PathFingerprint::capture(
                Path::new(path),
                allow_not_a_directory,
                Some(tracked_elsewhere),
                &mut trees,
            )
            .ok()?;
            Some((key.to_owned(), fingerprint))
        })
        .collect()
}

pub(super) fn changed(
    expected: &BTreeMap<String, Option<PathFingerprint>>,
    allow_not_a_directory: bool,
    tracked_elsewhere: &Path,
) -> Vec<String> {
    let mut trees = DirectoryTrees::new();
    expected
        .iter()
        .filter(|(path, fingerprint)| {
            match PathFingerprint::capture(
                Path::new(path),
                allow_not_a_directory,
                Some(tracked_elsewhere),
                &mut trees,
            ) {
                Ok(actual) => actual != **fingerprint,
                Err(_) => true,
            }
        })
        .map(|(path, _)| path.clone())
        .collect()
}

pub(super) fn fingerprint(path: &Path) -> Option<PathFingerprint> {
    PathFingerprint::capture(path, false, None, &mut DirectoryTrees::new())
        .ok()
        .flatten()
}

fn metadata_or_absent(
    result: std::io::Result<Metadata>,
    allow_not_a_directory: bool,
) -> std::io::Result<Option<Metadata>> {
    match result {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error)
            if error.kind() == ErrorKind::NotFound
                || (allow_not_a_directory && error.kind() == ErrorKind::NotADirectory) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

impl PathFingerprint {
    fn capture(
        path: &Path,
        allow_not_a_directory: bool,
        tracked_elsewhere: Option<&Path>,
        trees: &mut DirectoryTrees,
    ) -> std::io::Result<Option<Self>> {
        let metadata = match std::fs::symlink_metadata(path) {
            // The answer a process gets for this path stays "not a directory" for as
            // long as a non-directory ancestor obstructs it, whatever that ancestor holds.
            Err(error) if !allow_not_a_directory && error.kind() == ErrorKind::NotADirectory => {
                return Ok(Some(Self::obstructed()));
            }
            result => metadata_or_absent(result, allow_not_a_directory)?,
        };
        let Some(metadata) = metadata else {
            return Ok(None);
        };
        let mut fingerprint = Self::from_metadata(&metadata)?;
        let is_dir = if metadata.file_type().is_symlink() {
            fingerprint.link_target =
                Some(std::fs::read_link(path)?.to_string_lossy().into_owned());
            // Bind the destination's identity as well as the link's, so an
            // in-place change to a tool reached through a symlink is visible.
            if let Some(resolved) =
                metadata_or_absent(std::fs::metadata(path), allow_not_a_directory)?
            {
                let is_dir = resolved.is_dir();
                fingerprint.resolved = Some(Box::new(Self::from_metadata(&resolved)?));
                is_dir
            } else {
                false
            }
        } else {
            metadata.is_dir()
        };
        if is_dir {
            let directory = fingerprint.resolved.as_deref().unwrap_or(&fingerprint);
            let canonical = path.canonicalize()?;
            let containing = canonical
                .ancestors()
                .skip(1)
                .find(|ancestor| trees.contains_key(*ancestor))
                // The containing walk left this directory out, so it needs its own.
                .filter(|_| {
                    !tracked_elsewhere
                        .and_then(|state| state.canonicalize().ok())
                        .is_some_and(|state| canonical.starts_with(state))
                });
            fingerprint.tree = Some(match (trees.get(&canonical), containing) {
                (Some((prior, tree)), _) if prior == directory => tree.clone(),
                // The containing directory's own fingerprint already describes
                // everything here, so a second walk would add nothing.
                (None, Some(containing)) => format!("{WITHIN}{}", containing.display()),
                _ => {
                    let tree =
                        struo_host_tree::tree_stat_fingerprint_without(path, tracked_elsewhere)?;
                    trees.insert(canonical, (directory.clone(), tree.clone()));
                    tree
                }
            });
        }
        Ok(Some(fingerprint))
    }

    /// The real path of the recorded directory whose tree describes this one.
    pub(super) fn containing(&self) -> Option<&Path> {
        self.tree.as_deref()?.strip_prefix(WITHIN).map(Path::new)
    }

    fn obstructed() -> Self {
        Self {
            len: 0,
            modified_seconds: 0,
            modified_nanos: 0,
            file_type: OBSTRUCTED,
            link_target: None,
            tree: None,
            resolved: None,
            #[cfg(unix)]
            changed_seconds: 0,
            #[cfg(unix)]
            changed_nanos: 0,
            #[cfg(unix)]
            device: 0,
            #[cfg(unix)]
            inode: 0,
            #[cfg(unix)]
            mode: 0,
            unsettled: None,
        }
    }

    fn from_metadata(metadata: &Metadata) -> std::io::Result<Self> {
        let modified = metadata
            .modified()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Ok(Self {
            len: metadata.len(),
            modified_seconds: modified.as_secs(),
            modified_nanos: modified.subsec_nanos(),
            file_type: u8::from(metadata.is_file())
                | (u8::from(metadata.is_dir()) << 1)
                | (u8::from(metadata.file_type().is_symlink()) << 2),
            link_target: None,
            tree: None,
            resolved: None,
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
}

#[cfg(all(test, unix))]
mod tests {
    use super::{BTreeMap, BTreeSet, OsString, Path, PathFingerprint};

    fn capture(paths: &BTreeSet<OsString>) -> Option<BTreeMap<String, Option<PathFingerprint>>> {
        super::capture(paths, true, Path::new("/nonexistent/state"))
    }

    fn changed(expected: &BTreeMap<String, Option<PathFingerprint>>) -> Vec<String> {
        super::changed(expected, true, Path::new("/nonexistent/state"))
    }

    #[test]
    fn absent_path_fingerprints_track_new_entries_below_a_non_directory() {
        let directory = tempfile::TempDir::new().unwrap();
        let entry = directory.path().join("entry");
        let child = entry.join("child");
        let directory_probe = entry.join(".");
        let paths = BTreeSet::from([
            child.clone().into_os_string(),
            directory_probe.clone().into_os_string(),
        ]);
        let missing = capture(&paths).unwrap();
        assert!(missing.values().all(Option::is_none));
        std::fs::write(&entry, b"initial file").unwrap();
        assert!(changed(&missing).is_empty());
        let obstructed = capture(&paths).unwrap();
        assert_eq!(obstructed, missing);
        assert!(changed(&obstructed).is_empty());

        std::fs::remove_file(&entry).unwrap();
        std::fs::create_dir(&entry).unwrap();
        std::fs::write(&child, b"new file").unwrap();
        assert_eq!(
            changed(&obstructed),
            [
                directory_probe.to_str().unwrap().to_owned(),
                child.to_str().unwrap().to_owned(),
            ]
        );
    }

    #[test]
    fn obstructed_path_is_distinct_from_an_absent_one_when_the_difference_is_observable() {
        let directory = tempfile::TempDir::new().unwrap();
        let entry = directory.path().join("entry");
        let child = entry.join("child");
        let paths = BTreeSet::from([child.clone().into_os_string()]);
        let key = child.to_str().unwrap().to_owned();
        let state = Path::new("/nonexistent/state");
        let capture_strict = |paths: &BTreeSet<OsString>| super::capture(paths, false, state);
        let changed_strict = |expected: &BTreeMap<String, Option<PathFingerprint>>| {
            super::changed(expected, false, state)
        };
        let missing = capture_strict(&paths).unwrap();
        assert_eq!(missing[&key], None);

        std::fs::write(&entry, b"initial file").unwrap();
        assert_eq!(changed_strict(&missing), [key.as_str()]);
        let obstructed = capture_strict(&paths).unwrap();
        assert!(obstructed[&key].is_some());
        std::fs::write(&entry, b"another obstruction").unwrap();
        assert!(changed_strict(&obstructed).is_empty());

        std::fs::remove_file(&entry).unwrap();
        assert_eq!(changed_strict(&obstructed), [key.as_str()]);
        std::fs::create_dir(&entry).unwrap();
        assert_eq!(changed_strict(&obstructed), [key.as_str()]);
        std::fs::write(&child, b"").unwrap();
        assert_eq!(changed_strict(&obstructed), [key.as_str()]);
    }

    #[test]
    fn unresolved_symlink_loop_is_not_an_absent_path() {
        let directory = tempfile::TempDir::new().unwrap();
        let target = directory.path().join("target");
        let link = directory.path().join("link");
        let child = link.join("child");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let link_paths = BTreeSet::from([link.clone().into_os_string()]);
        let child_paths = BTreeSet::from([child.clone().into_os_string()]);
        let dangling = capture(&link_paths).unwrap();
        let missing = capture(&child_paths).unwrap();

        std::os::unix::fs::symlink(&target, &target).unwrap();
        assert!(capture(&link_paths).is_none());
        assert!(capture(&child_paths).is_none());
        assert_eq!(changed(&dangling), [link.to_str().unwrap().to_owned()]);
        assert_eq!(changed(&missing), [child.to_str().unwrap().to_owned()]);
    }

    #[test]
    fn failed_tree_traversal_is_not_a_missing_path_or_a_reusable_fingerprint() {
        let directory = tempfile::TempDir::new().unwrap();
        let root = directory.path().join("observed");
        let paths = BTreeSet::from([root.clone().into_os_string()]);
        let missing = capture(&paths).unwrap();
        assert!(changed(&missing).is_empty());
        std::fs::create_dir(&root).unwrap();
        let baseline = capture(&paths).unwrap();
        let mut nested = root.clone();
        for _ in 0..66 {
            nested = nested.join("d");
        }
        std::fs::create_dir_all(nested).unwrap();
        assert!(capture(&paths).is_none());
        assert_eq!(changed(&baseline).len(), 1);
        assert_eq!(changed(&missing).len(), 1);
        std::fs::write(root.join("new-entry"), b"changed").unwrap();
        assert!(capture(&paths).is_none());
        assert_eq!(changed(&missing).len(), 1);
    }

    #[test]
    fn directory_aliases_track_nested_edits_and_link_replacement_independently() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let alias = root.join("sub/..");
        let link = tmp.path().join("link");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/file"), b"before").unwrap();
        std::os::unix::fs::symlink(&root, &link).unwrap();
        let paths = [&root, &alias, &link]
            .map(|p| p.as_os_str().to_owned())
            .into();
        std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
        let baseline = capture(&paths).unwrap();
        assert!(changed(&baseline).is_empty());
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&alias, &link).unwrap();
        assert_eq!(changed(&baseline), [link.to_str().unwrap()]);
        std::fs::write(root.join("sub/file"), b"after").unwrap();
        assert_eq!(changed(&baseline).len(), 3);
    }

    #[test]
    fn a_directory_inside_another_recorded_one_still_reports_its_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        // Reached through a link, so the state directory's own path is not the
        // real one.
        let link = tmp.path().join("link");
        std::fs::create_dir_all(root.join("crate/src")).unwrap();
        std::fs::create_dir_all(root.join(".struo/out")).unwrap();
        std::os::unix::fs::symlink(&root, &link).unwrap();
        let source = root.join("crate/src/lib.rs");
        let output = root.join(".struo/out/generated.rs");
        std::fs::write(&source, b"before").unwrap();
        std::fs::write(&output, b"before").unwrap();
        let state = link.join(".struo");
        let paths: BTreeSet<OsString> = [link.clone(), link.join("crate"), link.join(".struo/out")]
            .map(Into::into)
            .into();
        std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
        let baseline = super::capture(&paths, true, &state).unwrap();
        assert!(super::changed(&baseline, true, &state).is_empty());

        std::fs::write(&source, b"after!").unwrap();
        assert!(!super::changed(&baseline, true, &state).is_empty());

        std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
        let baseline = super::capture(&paths, true, &state).unwrap();
        assert!(super::changed(&baseline, true, &state).is_empty());
        std::fs::write(&output, b"after!").unwrap();
        assert_eq!(
            super::changed(&baseline, true, &state),
            [link.join(".struo/out").to_str().unwrap()]
        );
    }

    #[test]
    fn directory_fingerprint_tracks_nested_edits_additions_and_deletions() {
        let directory = tempfile::TempDir::new().unwrap();
        let nested = directory.path().join("src/nested");
        std::fs::create_dir_all(&nested).unwrap();
        let file = nested.join("source.rs");
        std::fs::write(&file, b"before").unwrap();
        std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
        let paths = BTreeSet::from([directory.path().as_os_str().to_owned()]);
        let baseline = capture(&paths).unwrap();
        assert!(changed(&baseline).is_empty());
        std::fs::write(&file, b"after!").unwrap();
        assert_eq!(changed(&baseline).len(), 1);
        let baseline = capture(&paths).unwrap();
        std::fs::write(nested.join("new.rs"), b"new").unwrap();
        assert_eq!(changed(&baseline).len(), 1);
        let baseline = capture(&paths).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(changed(&baseline).len(), 1);
    }

    #[test]
    fn symlink_fingerprint_tracks_in_place_target_changes() {
        let directory = tempfile::TempDir::new().unwrap();
        let target = directory.path().join("gcc-real");
        let link = directory.path().join("cc");
        std::fs::write(&target, b"compiler one").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let observed = BTreeSet::from([link.clone().into_os_string()]);
        let baseline = capture(&observed).unwrap();
        // The link itself is untouched; only the resolved binary is replaced in
        // place. Without binding the resolved target this would look unchanged.
        std::fs::write(&target, b"compiler two has more bytes").unwrap();

        assert_eq!(
            changed(&baseline),
            vec![link.to_string_lossy().into_owned()]
        );
    }
}
