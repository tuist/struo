use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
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

pub(super) fn capture(
    paths: &BTreeSet<OsString>,
) -> Option<BTreeMap<String, Option<PathFingerprint>>> {
    paths
        .iter()
        .map(|path| {
            let key = path.to_str()?;
            let fingerprint = PathFingerprint::capture(Path::new(path)).ok()?;
            Some((key.to_owned(), fingerprint))
        })
        .collect()
}

pub(super) fn changed(expected: &BTreeMap<String, Option<PathFingerprint>>) -> Vec<String> {
    expected
        .iter()
        .filter(
            |(path, fingerprint)| match PathFingerprint::capture(Path::new(path)) {
                Ok(actual) => actual != **fingerprint,
                Err(_) => true,
            },
        )
        .map(|(path, _)| path.clone())
        .collect()
}

pub(super) fn fingerprint(path: &Path) -> Option<PathFingerprint> {
    PathFingerprint::capture(path).ok().flatten()
}

impl PathFingerprint {
    fn capture(path: &Path) -> std::io::Result<Option<Self>> {
        let metadata = match std::fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let is_symlink = metadata.file_type().is_symlink();
        let link_target = is_symlink
            .then(|| std::fs::read_link(path).ok())
            .flatten()
            .map(|target| target.to_string_lossy().into_owned());
        // When the observed path is a symlink (for example /usr/bin/cc), the
        // link's own metadata and the recorded target path stay constant if the
        // destination binary is replaced in place. Follow the link and bind the
        // resolved target's identity so such an in-place tool change still
        // invalidates the receipt, while the link's own identity is retained.
        let resolved = is_symlink
            .then(|| {
                std::fs::metadata(path)
                    .ok()
                    .and_then(|resolved| Self::from_metadata(&resolved))
            })
            .flatten()
            .map(Box::new);
        let mut fingerprint = Self::from_metadata(&metadata)
            .ok_or_else(|| std::io::Error::other("path modification time unavailable"))?;
        fingerprint.link_target = link_target;
        fingerprint.resolved = resolved;
        if path.is_dir() {
            fingerprint.tree = Some(struo_host_tree::tree_stat_fingerprint(path)?);
        }
        Ok(Some(fingerprint))
    }

    fn from_metadata(metadata: &std::fs::Metadata) -> Option<Self> {
        let modified = metadata
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Some(Self {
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
    use super::*;
    use std::collections::BTreeSet;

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
    fn unresolved_symlink_loop_is_not_an_absent_path() {
        let directory = tempfile::TempDir::new().unwrap();
        let link = directory.path().join("loop");
        let child = link.join("child");
        let paths = BTreeSet::from([child.clone().into_os_string()]);
        let missing = capture(&paths).unwrap();
        std::os::unix::fs::symlink("loop", &link).unwrap();
        assert!(capture(&paths).is_none());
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
