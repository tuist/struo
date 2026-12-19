//! Directory listings with each entry's own metadata, as `lstat` reports it.
//!
//! macOS returns a whole directory's entries and their attributes in a few
//! `getattrlistbulk` calls, where a `readdir` walk pays an `lstat` per entry.

use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "macos")]
mod macos;

const FILE_TYPE_MASK: u32 = 0o170_000;
const DIRECTORY: u32 = 0o040_000;
const SYMLINK: u32 = 0o120_000;

/// The `lstat` fields a stat walk describes an entry by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EntryStat {
    /// File type and permission bits, as `st_mode`.
    pub mode: u32,
    pub len: u64,
    pub mtime: i64,
    pub mtime_nsec: i64,
    pub ctime: i64,
    pub ctime_nsec: i64,
    pub ino: u64,
    pub dev: u64,
}

impl From<&std::fs::Metadata> for EntryStat {
    fn from(metadata: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt as _;

        Self {
            mode: crate::host_file_mode(metadata),
            len: metadata.len(),
            mtime: metadata.mtime(),
            mtime_nsec: metadata.mtime_nsec(),
            ctime: metadata.ctime(),
            ctime_nsec: metadata.ctime_nsec(),
            ino: metadata.ino(),
            dev: metadata.dev(),
        }
    }
}

impl EntryStat {
    pub(crate) fn is_dir(&self) -> bool {
        self.mode & FILE_TYPE_MASK == DIRECTORY
    }

    pub(crate) fn is_symlink(&self) -> bool {
        self.mode & FILE_TYPE_MASK == SYMLINK
    }

    /// The later of the modification and inode change times, matching
    /// what the settle check reads from [`std::fs::Metadata`].
    pub(crate) fn newest_change(&self) -> Option<SystemTime> {
        let changed = UNIX_EPOCH.checked_add(Duration::new(
            u64::try_from(self.ctime).ok()?,
            u32::try_from(self.ctime_nsec).ok()?,
        ))?;
        let modified = u64::try_from(self.mtime)
            .ok()
            .zip(u32::try_from(self.mtime_nsec).ok())
            .and_then(|(secs, nanos)| UNIX_EPOCH.checked_add(Duration::new(secs, nanos)));
        Some(modified.map_or(changed, |modified| modified.max(changed)))
    }
}

/// Every entry of `directory` but `.` and `..`, sorted by name, each with
/// its own metadata rather than a symlink target's.
pub(crate) fn sorted_entries(directory: &Path) -> std::io::Result<Vec<(OsString, EntryStat)>> {
    #[cfg(target_os = "macos")]
    let mut entries = macos::entries(directory)?;
    #[cfg(not(target_os = "macos"))]
    let mut entries = std::fs::read_dir(directory)?
        .map(|entry| {
            let name = entry?.file_name();
            let metadata = std::fs::symlink_metadata(directory.join(&name))?;
            Ok((name, EntryStat::from(&metadata)))
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_match_lstat_for_every_kind_of_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("file"), b"contents").unwrap();
        std::fs::write(root.join("empty"), b"").unwrap();
        std::fs::create_dir(root.join("directory")).unwrap();
        std::fs::write(root.join("directory/child"), b"x").unwrap();
        std::os::unix::fs::symlink("file", root.join("link")).unwrap();
        std::os::unix::fs::symlink("missing", root.join("dangling")).unwrap();
        std::fs::hard_link(root.join("file"), root.join("hard")).unwrap();
        std::fs::write(root.join("script"), b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(
            root.join("script"),
            std::os::unix::fs::PermissionsExt::from_mode(0o4755),
        )
        .unwrap();
        std::fs::write(root.join("naïve name"), b"unicode").unwrap();
        assert!(std::process::Command::new("mkfifo")
            .arg(root.join("fifo"))
            .status()
            .unwrap()
            .success());
        // More entries than one bulk read returns.
        for index in 0..2000 {
            std::fs::write(root.join(format!("many-{index:04}")), index.to_string()).unwrap();
        }

        let entries = sorted_entries(root).unwrap();

        let mut expected = std::fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        expected.sort_unstable();
        assert_eq!(
            entries
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>(),
            expected
        );
        for (name, stat) in entries {
            let metadata = std::fs::symlink_metadata(root.join(&name)).unwrap();
            assert_eq!(stat, EntryStat::from(&metadata), "{name:?}");
        }
    }
}
