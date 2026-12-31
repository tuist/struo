//! Observations for the paths a tracked command touched.
//!
//! A tracked command's record names every path it read, probed, listed, or
//! executed, including the ones it did not find. Describing each path as the
//! host has it now, in the same observations analysis globals record, lets a
//! replay check the command's answer the way it checks any analysis: ask each
//! question again and compare.

use std::io::ErrorKind;
use std::path::Path;
use std::time::SystemTime;

use struo_foundation::{AccessKind, TrackedAccess};

use super::file_sha256_hex;
use super::observation::read_host_dir_names;
use crate::analysis::store::{AnalysisObservations, Observation};

/// What the host says now about every path in `accesses` that `skip` does not
/// exclude: whether anything is there, where a link points, a file or
/// directory's kind and permission bits, a probed file's size, a read or
/// executed file's content, and a listed directory's entries other than the
/// names in `untracked`.
///
/// `None` when a path cannot be described this way, such as a device, a
/// directory that cannot be fully listed, or a path that is not UTF-8, because
/// a command's answer that depends on it could not be checked later. Also
/// `None` when a file changed after the command `started`, because the command
/// may have seen other content than the file has now.
pub fn tracked_read_observations(
    accesses: &[TrackedAccess],
    untracked: &[String],
    started: SystemTime,
    skip: impl Fn(&Path) -> bool,
) -> Option<AnalysisObservations> {
    let mut observations = AnalysisObservations::default();
    for access in accesses {
        if skip(&access.path) {
            continue;
        }
        for observation in describe(access, untracked, started)? {
            observations.record(observation);
        }
    }
    Some(observations)
}

/// Whether a file with `metadata` changed after `started`. File times come
/// from a clock that can run a few milliseconds behind.
#[cfg(unix)]
fn changed_after(metadata: &std::fs::Metadata, started: SystemTime) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    use std::time::Duration;

    const CLOCK_LAG: Duration = Duration::from_millis(20);
    let (Ok(seconds), Ok(nanos)) = (
        u64::try_from(metadata.ctime()),
        u32::try_from(metadata.ctime_nsec()),
    ) else {
        return false;
    };
    SystemTime::UNIX_EPOCH + Duration::new(seconds, nanos) + CLOCK_LAG > started
}

/// Reads are tracked only on Linux.
#[cfg(not(unix))]
fn changed_after(_: &std::fs::Metadata, _: SystemTime) -> bool {
    true
}

fn describe(
    access: &TrackedAccess,
    untracked: &[String],
    started: SystemTime,
) -> Option<Vec<Observation>> {
    let path = access.path.as_path();
    let text = path.to_str()?.to_owned();
    let mut observations = Vec::new();
    let absent = |error: &std::io::Error| {
        matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
    };
    match std::fs::symlink_metadata(path) {
        Err(error) if absent(&error) => {
            observations.push(Observation::PathExists {
                path: text,
                exists: false,
            });
            return Some(observations);
        }
        Err(_) => return None,
        Ok(metadata) if metadata.file_type().is_symlink() => {
            observations.push(Observation::SymlinkTarget {
                path: text.clone(),
                target: std::fs::read_link(path).ok()?.to_str()?.to_owned(),
            });
        }
        Ok(_) => {}
    }
    let metadata = match std::fs::metadata(path) {
        Err(error) if absent(&error) => {
            observations.push(Observation::PathExists {
                path: text,
                exists: false,
            });
            return Some(observations);
        }
        Ok(metadata) if metadata.is_file() || metadata.is_dir() => metadata,
        Err(_) | Ok(_) => return None,
    };
    if metadata.is_file() && changed_after(&metadata, started) {
        return None;
    }
    observations.push(Observation::PathMode {
        path: text.clone(),
        mode: struo_host_tree::host_file_mode(&metadata),
        directory: metadata.is_dir(),
    });
    match access.kind {
        AccessKind::Read | AccessKind::Exec if metadata.is_file() => {
            observations.push(Observation::FileDigest {
                sha256: file_sha256_hex(path).ok()?,
                path: text,
            });
        }
        AccessKind::Probe if metadata.is_file() => {
            observations.push(Observation::FileSize {
                path: text,
                bytes: i64::try_from(metadata.len()).ok()?,
            });
        }
        AccessKind::List if metadata.is_dir() => {
            let (mut names, complete) = read_host_dir_names(&text, None);
            if !complete {
                return None;
            }
            names.retain(|name| !untracked.contains(name));
            observations.push(Observation::ReadDir {
                path: text,
                names,
                excluded: untracked.to_vec(),
                max_entries: None,
            });
        }
        _ => {}
    }
    Some(observations)
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Duration;

    use super::*;

    fn access(kind: AccessKind, path: &Path) -> TrackedAccess {
        TrackedAccess {
            kind,
            path: path.to_path_buf(),
            ok: true,
        }
    }

    fn holds(observations: &AnalysisObservations, root: &Path) -> bool {
        crate::analysis::AnalysisEngine::from_source("")
            .unwrap()
            .observations_hold(
                root,
                observations,
                crate::analysis::CommandPolicy::TrustDeclaredInputs,
                &crate::analysis::UnchangedWorkspace::Unknown,
            )
    }

    /// A start after everything the test wrote.
    fn later() -> SystemTime {
        SystemTime::now() + Duration::from_mins(1)
    }

    #[test]
    fn a_file_that_changed_since_the_command_started_leaves_no_record() {
        let root = tempfile::tempdir().unwrap();
        let read = root.path().join("VERSION");
        std::fs::write(&read, "1.0.0").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let started = SystemTime::now();
        let accesses = [access(AccessKind::Read, &read)];
        let record = || tracked_read_observations(&accesses, &[], started, |_| false);
        assert!(record().is_some());
        std::fs::write(&read, "2.0.0").unwrap();
        std::fs::write(&read, "1.0.0").unwrap();
        assert_eq!(record(), None);
    }

    #[test]
    fn a_change_to_anything_the_command_saw_breaks_the_record() {
        let root = tempfile::tempdir().unwrap();
        let read = root.path().join("VERSION");
        let probed = root.path().join("flag");
        let listed = root.path().join("lib");
        std::fs::write(&read, "1.0.0").unwrap();
        std::fs::create_dir(&listed).unwrap();
        std::fs::write(listed.join("a.ex"), "").unwrap();
        let accesses = [
            access(AccessKind::Read, &read),
            access(AccessKind::Probe, &probed),
            access(AccessKind::List, &listed),
        ];
        let record = || tracked_read_observations(&accesses, &[], later(), |_| false).unwrap();
        let recorded = record();
        assert!(holds(&recorded, root.path()));

        std::fs::write(&read, "2.0.0").unwrap();
        assert!(!holds(&recorded, root.path()), "an edited file still held");
        let recorded = record();
        std::fs::write(&probed, "").unwrap();
        assert!(!holds(&recorded, root.path()), "a created file still held");
        std::fs::remove_file(&probed).unwrap();
        let recorded = record();
        std::fs::write(listed.join("b.ex"), "").unwrap();
        assert!(!holds(&recorded, root.path()), "a new entry still held");
    }

    #[test]
    fn only_declared_untracked_entries_leave_a_listing() {
        let root = tempfile::tempdir().unwrap();
        let listed = root.path().join("dep");
        std::fs::create_dir(&listed).unwrap();
        std::fs::write(listed.join("mix.exs"), "").unwrap();
        let accesses = [access(AccessKind::List, &listed)];
        let recorded =
            tracked_read_observations(&accesses, &["_build".to_owned()], later(), |_| false)
                .unwrap();
        std::fs::create_dir(listed.join("_build")).unwrap();
        assert!(
            holds(&recorded, root.path()),
            "an untracked entry broke the record"
        );
        std::fs::create_dir(listed.join("_build2")).unwrap();
        assert!(!holds(&recorded, root.path()), "a tracked entry still held");
    }

    #[test]
    fn skipped_and_undescribable_paths() {
        let root = tempfile::tempdir().unwrap();
        let skipped = root.path().join("skipped");
        std::fs::write(&skipped, "x").unwrap();
        let recorded = tracked_read_observations(
            &[access(AccessKind::Read, &skipped)],
            &[],
            later(),
            |path| path == skipped,
        )
        .unwrap();
        assert!(recorded.entries().is_empty());
        let device = access(AccessKind::Read, Path::new("/dev/null"));
        assert_eq!(
            tracked_read_observations(&[device], &[], later(), |_| false),
            None
        );
    }
}
