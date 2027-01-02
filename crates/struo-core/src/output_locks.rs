use std::collections::{BTreeMap, BTreeSet};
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

/// Splits outputs into validations that each lock their own paths. A covering
/// lock would wait for every command still writing below the common directory,
/// such as a compiler whose early output the validation is for.
pub fn validation_batches(outputs: &BTreeMap<String, Digest>) -> Vec<BTreeMap<String, Digest>> {
    batches(outputs, *VALIDATION_LIMIT)
}

fn batches(outputs: &BTreeMap<String, Digest>, limit: usize) -> Vec<BTreeMap<String, Digest>> {
    let mut batches = Vec::new();
    let mut batch = BTreeMap::new();
    let mut locked = BTreeSet::new();
    for (path, digest) in outputs {
        let paths = || {
            Path::new(path)
                .ancestors()
                .filter(|path| !path.as_os_str().is_empty())
        };
        let added = paths().filter(|path| !locked.contains(path)).count();
        if !batch.is_empty() && locked.len() + added > limit {
            batches.push(std::mem::take(&mut batch));
            locked.clear();
        }
        locked.extend(paths());
        batch.insert(path.clone(), *digest);
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    batches
}

/// A covering plan can exceed the consolidation threshold when each output
/// has a different root. Count those too, without rebuilding a cached plan.
pub async fn reserve_validation_locks<'a>(
    outputs: impl Iterator<Item = &'a str>,
) -> SemaphorePermit<'static> {
    let limit = *VALIDATION_LIMIT;
    let mut count = 0;
    for (index, output) in outputs.take(2 * limit).enumerate() {
        if count < limit {
            count = limit.min(count + Path::new(output).components().count());
        }
        count = count.max(index + 1);
    }
    reserve_output_locks(count).await
}

/// Reserve before execution admission. A single oversized plan runs alone
/// and must still open every lock successfully before it can publish.
pub async fn reserve_output_locks(count: usize) -> SemaphorePermit<'static> {
    static SLOTS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(2 * *VALIDATION_LIMIT));
    let slots = u32::try_from(count.clamp(1, 2 * *VALIDATION_LIMIT)).expect("bounded lock budget");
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
    async fn writers_and_validations_share_the_descriptor_budget() {
        let validation =
            reserve_validation_locks(std::iter::repeat_n("out/file", *VALIDATION_LIMIT + 1)).await;
        let writer = reserve_output_locks(*VALIDATION_LIMIT);
        tokio::pin!(writer);
        assert!(futures::poll!(&mut writer).is_pending());
        drop(validation);
        drop(writer.await);
    }

    #[test]
    fn validation_batches_lock_their_own_paths_and_keep_every_output() {
        let workspace = Path::new("workspace");
        let outputs: BTreeMap<_, _> = (0..3 * *VALIDATION_LIMIT)
            .map(|i| {
                let path = format!("out/crate{i}/lib");
                let digest = Digest::of_bytes(path.as_bytes());
                (path, digest)
            })
            .collect();
        let batches = validation_batches(&outputs);
        for batch in &batches {
            let paths: Vec<_> = batch
                .keys()
                .map(|path| WorkspacePath::try_from(path.clone()).unwrap())
                .collect();
            let locks = output_lock_paths(workspace, &paths, OutputLockAccess::Validate).unwrap();
            assert!(locks.iter().all(|(_, exclusive)| !exclusive));
        }
        assert_eq!(
            batches.into_iter().flatten().collect::<BTreeMap<_, _>>(),
            outputs
        );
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
    fn covering_plans_keep_every_root_beyond_the_consolidation_threshold() {
        let workspace = Path::new("workspace");
        let roots: Vec<_> = (0..=(*VALIDATION_LIMIT).max(64))
            .map(|i| WorkspacePath::try_from(format!("root{i}")).unwrap())
            .collect();
        let outputs: Vec<_> = (0..roots.len())
            .map(|i| WorkspacePath::try_from(format!("root{i}/file")).unwrap())
            .collect();
        let legacy = action_output_lock_paths(workspace, &roots);
        for access in [OutputLockAccess::Write, OutputLockAccess::Validate] {
            assert_eq!(
                output_lock_paths(workspace, &outputs, access).unwrap(),
                legacy
            );
        }
    }
}
