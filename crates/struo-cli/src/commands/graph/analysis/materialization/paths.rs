use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Included, Unbounded};
use std::path::{Path, PathBuf};

use rustc_hash::FxHashMap;
use struo_cas::ActionResult;
use struo_core::WorkspacePath;

pub(super) fn batch_len(results: &[ActionResult], workspace: &Path, limit: usize) -> usize {
    // Missing Windows paths can acquire short-name aliases only after creation.
    if cfg!(windows) || results.len() == 1 || limit <= 1 {
        return 1;
    }
    let mut paths = BTreeSet::new();
    let mut count = 0;
    let mut dir_cache = FxHashMap::default();
    for result in results.iter().take(limit.max(1)) {
        let Some(footprint) = footprint(result, workspace, &mut dir_cache) else {
            break;
        };
        if footprint.iter().any(|path| overlaps(&paths, path)) {
            break;
        }
        paths.extend(footprint);
        count += 1;
    }
    count.max(1)
}

fn overlaps(paths: &BTreeSet<PathBuf>, candidate: &Path) -> bool {
    has_ancestor(paths, candidate)
        || paths
            .range::<Path, _>((Included(candidate), Unbounded))
            .next()
            .is_some_and(|path| path.starts_with(candidate))
}

fn has_ancestor(paths: &BTreeSet<PathBuf>, candidate: &Path) -> bool {
    candidate.ancestors().any(|parent| paths.contains(parent))
}

pub(in crate::commands::graph::analysis) struct PendingFootprint(Option<BTreeSet<PathBuf>>);

impl PendingFootprint {
    pub(in crate::commands::graph::analysis) fn new<'a>(
        workspace: &Path,
        paths: impl Iterator<Item = &'a str>,
    ) -> Self {
        Self(if cfg!(windows) {
            None
        } else {
            footprint_paths(paths, workspace)
        })
    }

    pub(in crate::commands::graph::analysis) fn is_disjoint(
        &self,
        workspace: &Path,
        path: &str,
    ) -> bool {
        self.is_clear(workspace, path, overlaps)
    }

    pub(in crate::commands::graph::analysis) fn allows_creation(
        &self,
        workspace: &Path,
        path: &str,
    ) -> bool {
        self.is_clear(workspace, path, has_ancestor)
    }

    fn is_clear(
        &self,
        workspace: &Path,
        path: &str,
        conflicts: impl Fn(&BTreeSet<PathBuf>, &Path) -> bool,
    ) -> bool {
        self.0.as_ref().is_some_and(|pending| {
            path_footprint(path, workspace)
                .is_some_and(|candidate| candidate.iter().all(|path| !conflicts(pending, path)))
        })
    }
}

pub(super) fn disjoint(
    workspace: &Path,
    left: &BTreeSet<String>,
    right: &BTreeSet<String>,
) -> bool {
    if left.is_empty() || right.is_empty() {
        return true;
    }
    if cfg!(windows) {
        return false;
    }
    let Some(left) = footprint_paths(left.iter().map(String::as_str), workspace) else {
        return false;
    };
    let Some(right) = footprint_paths(right.iter().map(String::as_str), workspace) else {
        return false;
    };
    right.iter().all(|path| !overlaps(&left, path))
}

/// The paths one result writes, or `None` when they cannot be proven apart
/// from anything else.
pub(super) type ResultFootprint = Option<BTreeSet<PathBuf>>;

pub(super) fn result_footprint(workspace: &Path, result: &ActionResult) -> ResultFootprint {
    if cfg!(windows) {
        return None;
    }
    footprint(result, workspace, &mut FxHashMap::default())
}

/// Whether `candidate`, resolved just now, writes nothing an active restore
/// writes. Active footprints are resolved once, when their restore starts:
/// their logical paths cannot change, and a restore that later turns one of
/// them into a link still shares that logical path with anything beneath it.
pub(super) fn disjoint_from_active<'a>(
    candidate: &ResultFootprint,
    active: impl Iterator<Item = &'a ResultFootprint>,
) -> bool {
    let Some(candidate) = candidate else {
        return false;
    };
    active.into_iter().all(|other| {
        other
            .as_ref()
            .is_some_and(|other| candidate.iter().all(|path| !overlaps(other, path)))
    })
}

pub(super) fn independent_members<'a>(
    workspace: &Path,
    paths: &BTreeSet<String>,
    candidates: impl Iterator<Item = &'a str>,
) -> BTreeSet<&'a str> {
    let mut candidates = candidates.peekable();
    if candidates.peek().is_none() {
        return BTreeSet::new();
    }
    if paths.len() == 1 {
        return candidates.filter(|path| paths.contains(*path)).collect();
    }
    if cfg!(windows) {
        return BTreeSet::new();
    }
    let mut dir_cache = FxHashMap::default();
    let mut footprints =
        FxHashMap::with_capacity_and_hasher(paths.len(), rustc_hash::FxBuildHasher);
    let mut owners: BTreeMap<PathBuf, Option<&str>> = BTreeMap::new();
    for path in paths {
        let Some(pair) = path_footprint_cached(path, workspace, &mut dir_cache) else {
            return BTreeSet::new();
        };
        for entry in &pair {
            owners
                .entry(entry.clone())
                .and_modify(|owner| {
                    if *owner != Some(path.as_str()) {
                        *owner = None;
                    }
                })
                .or_insert(Some(path.as_str()));
        }
        footprints.insert(path.as_str(), pair);
    }
    candidates
        .filter(|path| {
            footprints.get(*path).is_some_and(|own| {
                own.iter().all(|entry| {
                    if owners.get(entry.as_path()) != Some(&Some(*path)) {
                        return false;
                    }
                    if entry.ancestors().skip(1).any(|ancestor| {
                        owners
                            .get(ancestor)
                            .is_some_and(|owner| *owner != Some(*path))
                    }) {
                        return false;
                    }
                    !owners
                        .range::<Path, _>((Excluded(entry.as_path()), Unbounded))
                        .take_while(|(descendant, _)| descendant.starts_with(entry))
                        .any(|(_, owner)| *owner != Some(*path))
                })
            })
        })
        .collect()
}

#[cfg(test)]
pub(super) fn creation_conflicts(
    workspace: &Path,
    created: &str,
    pending: &BTreeSet<String>,
) -> bool {
    if pending.is_empty() {
        return false;
    }
    if cfg!(windows) {
        return true;
    }
    let Some(created) = footprint_paths(std::iter::once(created), workspace) else {
        return true;
    };
    let Some(pending) = footprint_paths(pending.iter().map(String::as_str), workspace) else {
        return true;
    };
    created.iter().any(|path| has_ancestor(&pending, path))
}

fn footprint(
    result: &ActionResult,
    workspace: &Path,
    dir_cache: &mut FxHashMap<PathBuf, Option<PathBuf>>,
) -> Option<BTreeSet<PathBuf>> {
    footprint_paths_with(
        result.outputs.keys().map(String::as_str),
        workspace,
        dir_cache,
    )
}

fn footprint_paths<'a>(
    outputs: impl Iterator<Item = &'a str>,
    workspace: &Path,
) -> Option<BTreeSet<PathBuf>> {
    footprint_paths_with(outputs, workspace, &mut FxHashMap::default())
}

fn footprint_paths_with<'a>(
    outputs: impl Iterator<Item = &'a str>,
    workspace: &Path,
    dir_cache: &mut FxHashMap<PathBuf, Option<PathBuf>>,
) -> Option<BTreeSet<PathBuf>> {
    let mut paths = BTreeSet::new();
    for output in outputs {
        paths.extend(path_footprint_cached(output, workspace, dir_cache)?);
    }
    Some(paths)
}

fn path_footprint(output: &str, workspace: &Path) -> Option<[PathBuf; 2]> {
    let logical = WorkspacePath::try_from(output).ok()?.resolve(workspace);
    let canonical = resolve_existing_ancestors(&logical)?;
    let logical = logical.to_str()?;
    let canonical = canonical.to_str()?;
    if !logical.is_ascii() || !canonical.is_ascii() {
        return None;
    }
    Some([
        PathBuf::from(logical.to_ascii_lowercase()),
        PathBuf::from(canonical.to_ascii_lowercase()),
    ])
}

fn path_footprint_cached(
    output: &str,
    workspace: &Path,
    dir_cache: &mut FxHashMap<PathBuf, Option<PathBuf>>,
) -> Option<[PathBuf; 2]> {
    let logical = WorkspacePath::try_from(output).ok()?.resolve(workspace);
    let canonical = resolve_existing_ancestors_cached(&logical, dir_cache)?;
    let logical = logical.to_str()?;
    let canonical = canonical.to_str()?;
    if !logical.is_ascii() || !canonical.is_ascii() {
        return None;
    }
    Some([
        PathBuf::from(logical.to_ascii_lowercase()),
        PathBuf::from(canonical.to_ascii_lowercase()),
    ])
}

fn resolve_existing_ancestors_cached(
    path: &Path,
    dir_cache: &mut FxHashMap<PathBuf, Option<PathBuf>>,
) -> Option<PathBuf> {
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        // Fast path for non-symlink leaf files/dirs whose parent is already canonicalized.
        let parent_canonical = if let Some(cached) = dir_cache.get(parent) {
            cached.clone()
        } else {
            let resolved = resolve_parent_canonical(parent);
            dir_cache.insert(parent.to_path_buf(), resolved.clone());
            resolved
        };
        if let Some(mut canonical_parent) = parent_canonical {
            match path.symlink_metadata() {
                Ok(meta) if !meta.file_type().is_symlink() => {
                    #[cfg(test)]
                    RESOLUTIONS.set(RESOLUTIONS.get() + 1);
                    canonical_parent.push(name);
                    return Some(canonical_parent);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    #[cfg(test)]
                    RESOLUTIONS.set(RESOLUTIONS.get() + 1);
                    canonical_parent.push(name);
                    return Some(canonical_parent);
                }
                _ => {}
            }
        }
    }
    resolve_existing_ancestors(path)
}

fn resolve_parent_canonical(path: &Path) -> Option<PathBuf> {
    let mut ancestor = path;
    let mut suffix = Vec::new();
    loop {
        match ancestor.canonicalize() {
            Ok(mut canonical) => {
                for component in suffix.iter().rev() {
                    canonical.push(component);
                }
                return Some(canonical);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match ancestor.symlink_metadata() {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    _ => return None,
                }
                suffix.push(ancestor.file_name()?.to_os_string());
                ancestor = ancestor.parent()?;
            }
            Err(_) => return None,
        }
    }
}

fn resolve_existing_ancestors(path: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    RESOLUTIONS.set(RESOLUTIONS.get() + 1);
    let mut ancestor = path;
    let mut suffix = Vec::new();
    loop {
        match ancestor.canonicalize() {
            Ok(mut canonical) => {
                for component in suffix.iter().rev() {
                    canonical.push(component);
                }
                return Some(canonical);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match ancestor.symlink_metadata() {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    _ => return None,
                }
                suffix.push(ancestor.file_name()?.to_os_string());
                ancestor = ancestor.parent()?;
            }
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(in crate::commands::graph::analysis) static RESOLUTIONS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "paths_tests.rs"]
mod tests;
