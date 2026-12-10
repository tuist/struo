//! Metadata fingerprints of evidence.
//!
//! Hashing every byte of an installation on every action costs too much for
//! trees such as SDKs. A fingerprint walks the same evidence entries as
//! [`crate::root_digest`] but only runs `lstat`, recording each node's
//! device, inode, mode, size, modification time and inode change time.
//! Any write to a file moves its inode change time, and no process can set
//! that time, so an unchanged fingerprint means the bytes a digest covered
//! are still there. A changed fingerprint only means the contents must be
//! hashed again.
//!
//! A file written twice within one timestamp tick keeps its times, so a
//! fingerprint counts only when every time it saw is older than
//! [`SETTLE_WINDOW`]. Platforms without an inode change time have no
//! fingerprint, and every check hashes contents.

use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::manifest::Entry;

/// How old every timestamp in a fingerprint must be for it to count.
pub const SETTLE_WINDOW: Duration = Duration::from_secs(2);

/// The metadata fingerprint of `entries` inside `root`, or `None` when the
/// evidence changed too recently, or this platform cannot fingerprint it.
pub fn stat_fingerprint(root: &Path, entries: &[Entry]) -> io::Result<Option<String>> {
    let horizon = SystemTime::now()
        .checked_sub(SETTLE_WINDOW)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    stat_fingerprint_settled_before(root, entries, horizon)
}

/// [`stat_fingerprint`], counting only times before `horizon` as settled.
pub fn stat_fingerprint_settled_before(
    root: &Path,
    entries: &[Entry],
    horizon: SystemTime,
) -> io::Result<Option<String>> {
    imp::fingerprint(root, entries, horizon)
}

/// The content digest of `entries` inside `root` together with a metadata
/// fingerprint taken around it. The fingerprint is `None` unless it is
/// settled and the same before and after hashing, so the digest is known to
/// describe exactly the bytes that fingerprint stands for.
pub fn measure_stable(root: &Path, entries: &[Entry]) -> io::Result<(String, Option<String>)> {
    let before = stat_fingerprint(root, entries)?;
    let digest = crate::root_digest(root, entries)?;
    let after = stat_fingerprint(root, entries)?;
    Ok((
        digest,
        before.filter(|before| after.as_ref() == Some(before)),
    ))
}

#[cfg(unix)]
mod imp {
    use std::fs;
    use std::io;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::Path;
    use std::time::SystemTime;

    use sha2::{Digest as _, Sha256};

    use crate::evidence::{checked_relative, glob_matches};
    use crate::manifest::{Entry, EntryKind};

    struct Walk {
        hasher: Sha256,
        horizon: i128,
        settled: bool,
    }

    impl Walk {
        fn frame(&mut self, bytes: &[u8]) {
            self.hasher.update((bytes.len() as u64).to_le_bytes());
            self.hasher.update(bytes);
        }

        fn node(&mut self, path: &Path) -> io::Result<()> {
            let meta = match fs::symlink_metadata(path) {
                Ok(meta) => meta,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    self.frame(b"missing");
                    return Ok(());
                }
                Err(error) => return Err(error),
            };
            let mtime = i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec());
            let ctime = i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec());
            if mtime >= self.horizon || ctime >= self.horizon {
                self.settled = false;
            }
            for value in [meta.dev(), meta.ino(), u64::from(meta.mode()), meta.size()] {
                self.frame(&value.to_le_bytes());
            }
            self.frame(&mtime.to_le_bytes());
            self.frame(&ctime.to_le_bytes());
            Ok(())
        }

        fn tree(&mut self, path: &Path) -> io::Result<()> {
            self.node(path)?;
            if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
                return Ok(());
            }
            let mut children = fs::read_dir(path)?
                .map(|child| child.map(|child| child.file_name()))
                .collect::<io::Result<Vec<_>>>()?;
            children.sort_by(|a, b| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
            for child in children {
                self.frame(child.as_encoded_bytes());
                self.tree(&path.join(&child))?;
                self.frame(b"end");
            }
            Ok(())
        }
    }

    pub(super) fn fingerprint(
        root: &Path,
        entries: &[Entry],
        horizon: SystemTime,
    ) -> io::Result<Option<String>> {
        let horizon = horizon
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |elapsed| {
                i128::try_from(elapsed.as_nanos()).unwrap_or(i128::MAX)
            });
        let mut entries = entries.to_vec();
        entries.sort();
        entries.dedup();
        let mut walk = Walk {
            hasher: Sha256::new(),
            horizon,
            settled: true,
        };
        walk.frame(b"struo.toolchain.stat.v1");
        for entry in &entries {
            let path = root.join(checked_relative(&entry.path)?);
            walk.frame(entry.kind.tag());
            walk.frame(entry.path.as_bytes());
            match entry.kind {
                EntryKind::File => walk.node(&path)?,
                EntryKind::Tree => walk.tree(&path)?,
                EntryKind::Glob => {
                    for matched in glob_matches(root, &entry.path)? {
                        walk.frame(matched.as_bytes());
                        walk.node(&root.join(&matched))?;
                    }
                }
            }
        }
        let digest = hex::encode(walk.hasher.finalize());
        Ok(walk.settled.then(|| format!("stat:{digest}")))
    }
}

#[cfg(not(unix))]
mod imp {
    use std::io;
    use std::path::Path;
    use std::time::SystemTime;

    use crate::manifest::Entry;

    pub(super) fn fingerprint(
        _root: &Path,
        _entries: &[Entry],
        _horizon: SystemTime,
    ) -> io::Result<Option<String>> {
        Ok(None)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::time::Duration;

    use super::*;
    use crate::manifest::EntryKind;

    fn later() -> SystemTime {
        SystemTime::now() + Duration::from_secs(3600)
    }

    #[test]
    fn a_rewrite_with_the_same_size_and_times_changes_the_fingerprint() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("lib")).unwrap();
        fs::write(root.path().join("lib/a.so"), "aaaa").unwrap();
        let entries = [Entry {
            kind: EntryKind::Tree,
            path: "lib".into(),
        }];
        let fingerprint = |root: &Path| {
            stat_fingerprint_settled_before(root, &entries, later())
                .unwrap()
                .unwrap()
        };
        let before = fingerprint(root.path());
        assert_eq!(before, fingerprint(root.path()));

        let file = root.path().join("lib/a.so");
        let mtime = fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&file, "bbbb").unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), mtime);
        assert_ne!(before, fingerprint(root.path()), "ctime must move");

        let changed = fingerprint(root.path());
        fs::write(root.path().join("lib/b.so"), "").unwrap();
        assert_ne!(
            changed,
            fingerprint(root.path()),
            "an added file must count"
        );
    }

    #[test]
    fn recent_changes_leave_no_fingerprint() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("cc"), "compiler").unwrap();
        let entries = [Entry {
            kind: EntryKind::File,
            path: "cc".into(),
        }];
        let earlier = SystemTime::now() - Duration::from_secs(3600);
        assert_eq!(
            stat_fingerprint_settled_before(root.path(), &entries, earlier).unwrap(),
            None
        );
        assert!(stat_fingerprint(root.path(), &entries).unwrap().is_none());
    }
}
