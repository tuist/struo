use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use struo_cas::Digest;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::WorkspacePath;

/// Ordered lock files and exclusive flags for workspace output publication.
/// Shared ancestors exclude whole-tree replacements without serializing siblings.
pub fn action_output_lock_paths<'a>(
    workspace: &Path,
    outputs: impl IntoIterator<Item = &'a WorkspacePath>,
) -> Vec<(PathBuf, bool)> {
    lock_files(workspace, exact_paths(outputs, true, usize::MAX))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OutputLockAccess {
    Write,
    Validate,
    ValidateInProcess,
}

/// Validation normally shares leaves, but a covering lock must exclude child writers.
pub fn output_lock_paths(
    workspace: &Path,
    outputs: &[WorkspacePath],
    access: OutputLockAccess,
) -> std::io::Result<Vec<(PathBuf, bool)>> {
    // Writers hold locks through execution and staging. Short validations can
    // share descriptors across overlapping dependency sets, and collapsing
    // them too early would serialize unrelated writers under the same root.
    let limit = match access {
        OutputLockAccess::Write => 64,
        OutputLockAccess::Validate => *VALIDATION_LIMIT,
        OutputLockAccess::ValidateInProcess => usize::MAX,
    };
    let mut paths = exact_paths(outputs, access == OutputLockAccess::Write, limit);
    if paths.len() <= limit {
        return Ok(lock_files(workspace, paths));
    }
    // Older clients lock every nonempty ancestor, never the workspace prefix.
    // Only a real path can exclude their writers and readers.
    paths.clear();
    let mut common = Path::new(outputs[0].as_str());
    for output in outputs {
        let path = Path::new(output.as_str());
        while !path.starts_with(common) {
            common = common.parent().unwrap_or(Path::new(""));
        }
        let root = path.iter().next().ok_or_else(|| {
            std::io::Error::other("cannot lock the workspace itself as an output")
        })?;
        paths.insert(Path::new(root), true);
        if paths.len() > limit {
            return Err(std::io::Error::other(format!(
                "too many output roots to lock safely (limit: {limit}); group outputs under fewer top-level directories or split the action"
            )));
        }
    }
    if !common.as_os_str().is_empty() {
        paths.clear();
        let skip = common.components().count().saturating_sub(limit);
        for ancestor in common
            .ancestors()
            .skip(skip)
            .filter(|p| !p.as_os_str().is_empty())
        {
            paths.insert(ancestor, paths.is_empty());
        }
    }
    Ok(lock_files(workspace, paths))
}

fn exact_paths<'a>(
    outputs: impl IntoIterator<Item = &'a WorkspacePath>,
    exclusive: bool,
    limit: usize,
) -> BTreeMap<&'a Path, bool> {
    let mut paths = BTreeMap::new();
    for output in outputs {
        let path = Path::new(output.as_str());
        paths.insert(path, exclusive);
        for ancestor in path
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
        {
            paths.entry(ancestor).or_insert(false);
        }
        if paths.len() > limit {
            break;
        }
    }
    paths
}

fn lock_files(workspace: &Path, paths: BTreeMap<&Path, bool>) -> Vec<(PathBuf, bool)> {
    let directory = workspace.join(".struo/locks/actions");
    paths
        .into_iter()
        .map(|(path, exclusive)| {
            let key = Digest::of_bytes(path.as_os_str().as_encoded_bytes());
            (directory.join(format!("{key}.lock")), exclusive)
        })
        .collect()
}

/// Reserve lock descriptors before taking an execution permit or opening files.
/// A path needs at most one lock per component, capped by the covering plan.
pub async fn reserve_validation_locks<'a>(
    outputs: impl Iterator<Item = &'a str>,
) -> SemaphorePermit<'static> {
    static SLOTS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(2 * *VALIDATION_LIMIT));
    let limit = *VALIDATION_LIMIT;
    let mut count = 0;
    for output in outputs {
        count += Path::new(output).components().count();
        if count >= limit {
            break;
        }
    }
    let slots = u32::try_from(count.clamp(1, limit)).expect("bounded validation plan");
    SLOTS
        .acquire_many(slots)
        .await
        .expect("static semaphore stays open")
}

static VALIDATION_LIMIT: LazyLock<usize> = LazyLock::new(|| {
    const MAX: usize = 1024;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(current) = rustix::process::getrlimit(rustix::process::Resource::Nofile).current {
        return usize::try_from(current / 4).unwrap_or(MAX).clamp(1, MAX);
    }
    MAX
});

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_validations_share_the_descriptor_budget() {
        let wide = || reserve_validation_locks(std::iter::repeat_n("out/file", *VALIDATION_LIMIT));
        let first = wide().await;
        let _second = wide().await;
        let third = reserve_validation_locks(std::iter::once("another/file"));
        tokio::pin!(third);
        assert!(futures::poll!(&mut third).is_pending());
        drop(first);
        assert!(futures::poll!(&mut third).is_ready());
    }

    #[test]
    fn wide_plans_exclude_legacy_clients_on_every_root() {
        let workspace = Path::new("workspace");
        let mut outputs: Vec<_> = (0..2048)
            .map(|i| WorkspacePath::try_from(format!("left/out/{i}")).unwrap())
            .collect();
        outputs.push(WorkspacePath::try_from("right/file").unwrap());
        let roots = ["left", "right"].map(|root| WorkspacePath::try_from(root).unwrap());
        let legacy = action_output_lock_paths(workspace, &roots);
        for access in [OutputLockAccess::Write, OutputLockAccess::Validate] {
            assert_eq!(
                output_lock_paths(workspace, &outputs, access).unwrap(),
                legacy
            );
        }
    }

    #[test]
    fn writers_reject_more_roots_than_they_can_lock() {
        let outputs: Vec<_> = (0..65)
            .map(|i| WorkspacePath::try_from(format!("root{i}/file")).unwrap())
            .collect();
        let plan = |paths: &[WorkspacePath]| {
            output_lock_paths(Path::new("workspace"), paths, OutputLockAccess::Write)
        };
        assert_eq!(plan(&outputs[..64]).unwrap().len(), 64);
        assert!(plan(&outputs)
            .unwrap_err()
            .to_string()
            .contains("too many output roots"));
    }
}
