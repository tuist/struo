use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use struo_cas::Digest;

use crate::WorkspacePath;

/// Ordered lock files and exclusive flags for workspace output publication.
/// Shared ancestors exclude whole-tree replacements without serializing siblings.
pub fn action_output_lock_paths<'a>(
    workspace: &Path,
    outputs: impl IntoIterator<Item = &'a WorkspacePath>,
) -> Vec<(PathBuf, bool)> {
    output_lock_paths(workspace, outputs, OutputLockAccess::Write)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OutputLockAccess {
    Write,
    Validate,
    ValidateInProcess,
}

/// Validation normally shares leaves, but a covering lock must exclude child writers.
pub fn output_lock_paths<'a>(
    workspace: &Path,
    outputs: impl IntoIterator<Item = &'a WorkspacePath>,
    access: OutputLockAccess,
) -> Vec<(PathBuf, bool)> {
    // Writers hold locks through execution and staging. Short validations can
    // share descriptors across overlapping dependency sets, and collapsing
    // them too early would serialize unrelated writers under the same root.
    let limit = match access {
        OutputLockAccess::Write => 64,
        OutputLockAccess::Validate => validation_limit(),
        OutputLockAccess::ValidateInProcess => usize::MAX,
    };
    let directory = workspace.join(".struo/locks/actions");
    let mut paths = BTreeMap::<&Path, bool>::new();
    let mut common: Option<&Path> = None;
    for output in outputs {
        let path = Path::new(output.as_str());
        if limit != usize::MAX {
            common = common
                .unwrap_or(path)
                .ancestors()
                .find(|ancestor| path.starts_with(ancestor));
            if paths.len() > limit {
                continue;
            }
        }
        paths.insert(path, access == OutputLockAccess::Write);
        // Include the empty workspace prefix so even unrelated roots can be covered.
        for ancestor in path.ancestors().skip(1) {
            paths.entry(ancestor).or_insert(false);
        }
    }
    if paths.len() > limit {
        let root = common
            .unwrap_or(Path::new(""))
            .ancestors()
            .find(|p| p.components().count() < limit)
            .unwrap_or(Path::new(""));
        paths.clear();
        paths.insert(root, true);
        for ancestor in root.ancestors().skip(1) {
            paths.insert(ancestor, false);
        }
    }
    paths
        .into_iter()
        .map(|(path, exclusive)| {
            let key = Digest::of_bytes(path.as_os_str().as_encoded_bytes());
            (directory.join(format!("{key}.lock")), exclusive)
        })
        .collect()
}

fn validation_limit() -> usize {
    const MAX: usize = 1024;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(current) = rustix::process::getrlimit(rustix::process::Resource::Nofile).current {
        return usize::try_from(current / 4).unwrap_or(MAX).clamp(1, MAX);
    }
    MAX
}
