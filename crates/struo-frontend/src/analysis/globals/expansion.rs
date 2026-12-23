use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use walkdir::WalkDir;

use super::walked_paths::WalkedPaths;
use super::{observe_absent_link_target, observe_host_path};
use crate::analysis::store::{observe, Observation};

#[cfg(all(test, unix))]
#[path = "glob_symlink_tests.rs"]
mod glob_symlink_tests;

/// Expand `patterns` against `package` and return workspace-relative
/// file paths.
///
/// Each match is canonicalized for containment validation but returned by its
/// logical workspace path. This keeps an internal symlink visible to actions
/// that need to materialize its value while rejecting links that point outside
/// the tree. The check is best-effort against the on-disk state at evaluation
/// time: a write-capable attacker on the workspace could in principle swap a
/// symlink between the directory walk and `canonicalize`. Struo treats the workspace
/// as trusted, so this TOCTOU window is out of scope for the threat model.
/// Windows junctions are not exercised by tests yet; the `canonicalize` call
/// covers them in production but a dedicated Windows test should land
/// alongside Windows CI.
///
/// Glob match options used across `srcs`, `exclude`, and change-tracking
/// pattern checks. `require_literal_separator` gives `*` and `?` shell-like
/// semantics: a single `*` matches one path segment only, and matching across
/// path separators requires `**`. Without this, `*.swift` at a package root
/// silently absorbs every `.swift` file in every descendant directory,
/// including files that belong to another package.
pub(super) const GLOB_MATCH_OPTIONS: glob::MatchOptions = glob::MatchOptions {
    case_sensitive: true,
    require_literal_separator: true,
    require_literal_leading_dot: false,
};

/// Shorthand for `pattern.matches_with(path, GLOB_MATCH_OPTIONS)` so call
/// sites stay readable when they inline several checks against the same
/// pattern list.
pub(super) fn pattern_matches(pattern: &glob::Pattern, path: &str) -> bool {
    pattern.matches_with(path, GLOB_MATCH_OPTIONS)
}

struct ExcludePattern<'a> {
    pattern: glob::Pattern,
    literal: Option<&'a str>,
}

impl<'a> ExcludePattern<'a> {
    fn new(raw: &'a str) -> Result<Self, glob::PatternError> {
        let pattern = glob::Pattern::new(raw)?;
        // Anchored patterns can already reject on their first component. For
        // leading globstars, look for a required literal before glob retries
        // at each separator. Leave classes and Windows separators to glob.
        let literal = if !raw.starts_with("**") || raw.contains('[') {
            None
        } else {
            raw.rsplit(['/', '\\']).find_map(|segment| {
                segment
                    .split(['*', '?'])
                    .filter(|part| !part.is_empty())
                    .max_by_key(|part| part.len())
            })
        };
        Ok(Self { pattern, literal })
    }

    fn matches(&self, path: &str) -> bool {
        self.literal.is_none_or(|literal| path.contains(literal))
            && pattern_matches(&self.pattern, path)
    }
}

fn is_disposable_scratch(name: &OsStr) -> bool {
    name.as_encoded_bytes().starts_with(b".struo-scratch-")
}

#[cfg(test)]
pub(in crate::analysis) fn expand_globs(
    workspace_root: &Path,
    package: &str,
    patterns: &[String],
) -> Result<Vec<String>> {
    expand_globs_with_excludes(workspace_root, package, patterns, &[])
}

pub fn expand_globs_with_excludes(
    workspace_root: &Path,
    package: &str,
    patterns: &[String],
    excludes: &[String],
) -> Result<Vec<String>> {
    expand_globs_reporting_external_links(workspace_root, package, patterns, excludes)
        .map(|(matches, _)| matches)
}

/// [`expand_globs_with_excludes`], also returning the matched symbolic links
/// it leaves out because they resolve outside the workspace or to nothing, so
/// a caller that hashes inputs outside analysis can still account for them.
pub fn expand_globs_reporting_external_links(
    workspace_root: &Path,
    package: &str,
    patterns: &[String],
    excludes: &[String],
) -> Result<(Vec<String>, Vec<String>)> {
    expand_globs_with_policy(workspace_root, package, patterns, excludes, false)
}

pub(super) fn expand_globs_rejecting_symlinks(
    workspace_root: &Path,
    package: &str,
    patterns: &[String],
    excludes: &[String],
) -> Result<Vec<String>> {
    expand_globs_with_policy(workspace_root, package, patterns, excludes, true)
        .map(|(matches, _)| matches)
}

fn expand_globs_with_policy(
    workspace_root: &Path,
    package: &str,
    patterns: &[String],
    excludes: &[String],
    reject_symlinks: bool,
) -> Result<(Vec<String>, Vec<String>)> {
    if patterns.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let runtime_pattern = |pattern: &str| {
        pattern
            .strip_prefix("./")
            .unwrap_or(pattern)
            .starts_with(".struo/")
    };
    if package.is_empty()
        && patterns.len() > 1
        && patterns.iter().any(|pattern| runtime_pattern(pattern))
    {
        let (runtime, ordinary): (Vec<_>, Vec<_>) = patterns
            .iter()
            .cloned()
            .partition(|pattern| runtime_pattern(pattern));
        let (mut matches, mut links) = expand_globs_with_policy(
            workspace_root,
            package,
            &ordinary,
            excludes,
            reject_symlinks,
        )?;
        for pattern in runtime {
            let (runtime_matches, runtime_links) = expand_globs_with_policy(
                workspace_root,
                package,
                std::slice::from_ref(&pattern),
                excludes,
                reject_symlinks,
            )?;
            matches.extend(runtime_matches);
            links.extend(runtime_links);
        }
        matches.sort();
        matches.dedup();
        suppress_symlink_descendants(workspace_root, &mut matches);
        links.sort();
        links.dedup();
        return Ok((matches, links));
    }
    let package_dir = if package.is_empty() {
        workspace_root.to_path_buf()
    } else {
        workspace_root.join(package)
    };
    let excludes = excludes
        .iter()
        .map(|pattern| {
            ExcludePattern::new(pattern)
                .with_context(|| format!("invalid exclude glob pattern `{pattern}`"))
        })
        .collect::<Result<Vec<_>>>()?;
    let canonical_workspace = std::fs::canonicalize(workspace_root)
        .with_context(|| format!("canonicalizing workspace `{}`", workspace_root.display()))?;
    let patterns = patterns
        .iter()
        .map(|pattern| {
            let normalized = pattern.strip_prefix("./").unwrap_or(pattern);
            glob::Pattern::new(normalized)
                .with_context(|| format!("invalid glob pattern `{pattern}`"))
        })
        .collect::<Result<Vec<_>>>()?;
    if reject_symlinks {
        check_glob_prefixes(workspace_root, package, &patterns, &excludes, false)?;
    }
    let walk_workspace = patterns.iter().any(|pattern| {
        Path::new(pattern.as_str())
            .components()
            .any(|component| component == Component::ParentDir)
    });
    let walk_root = if walk_workspace {
        workspace_root.to_path_buf()
    } else {
        let narrowed = narrow_walk_root(&package_dir, &patterns);
        narrowed.unwrap_or_else(|| package_dir.clone())
    };
    if !walk_root.exists() {
        return Ok((Vec::new(), Vec::new()));
    }
    let (mut out, mut external_links) = collect_glob_matches(
        workspace_root,
        package,
        walk_root.as_path(),
        &patterns,
        &excludes,
        &canonical_workspace,
        reject_symlinks,
    )?;
    external_links.sort();
    external_links.dedup();
    out.sort();
    out.dedup();
    suppress_symlink_descendants(workspace_root, &mut out);
    Ok((out, external_links))
}

fn suppress_symlink_descendants(workspace_root: &Path, out: &mut Vec<String>) {
    let symlink_roots = out
        .windows(2)
        .enumerate()
        .filter_map(|(index, pair)| {
            let root = &pair[0];
            let next = pair[1].strip_prefix(root)?;
            let following = &out[index + 1..];
            // Prefix siblings such as `link-extra` sort before `link/file`.
            let first_descendant = if next.starts_with('/') {
                0
            } else {
                following.partition_point(|path| {
                    path.strip_prefix(root).is_some_and(|suffix| suffix < "/")
                })
            };
            if following.get(first_descendant).is_some_and(|path| {
                path.strip_prefix(root)
                    .is_some_and(|suffix| suffix.starts_with('/'))
            }) && std::fs::symlink_metadata(workspace_root.join(root))
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                Some(root.clone())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    if symlink_roots.is_empty() {
        return;
    }
    out.retain(|candidate| {
        !symlink_roots.iter().any(|root| {
            candidate
                .strip_prefix(root)
                .is_some_and(|suffix| suffix.starts_with('/'))
        })
    });
}

/// Compute the deepest directory under `package_dir` that could contain
/// files matching any of the compiled `patterns`. Returns `None` when a
/// pattern starts with a wildcard or has no literal directory prefix,
/// meaning the walk cannot be narrowed below `package_dir`.
fn narrow_walk_root(package_dir: &Path, patterns: &[glob::Pattern]) -> Option<PathBuf> {
    let mut common: Option<PathBuf> = None;
    for pattern in patterns {
        let raw = pattern.as_str();
        let wildcard_pos = raw.find(['*', '?', '[']);
        let literal = match wildcard_pos {
            Some(pos) => &raw[..pos],
            None => raw,
        };
        let dir_str = if wildcard_pos.is_none() {
            raw
        } else if literal.is_empty() {
            return None;
        } else if let Some(stripped) = literal.strip_suffix('/') {
            stripped
        } else {
            &literal[..literal.rfind('/')?]
        };
        if dir_str.is_empty() {
            return None;
        }
        // An absolute literal prefix would make `join` discard `package_dir`
        // and could collapse the common ancestor to the filesystem root,
        // walking far more than the package. Fall back to the package walk.
        if Path::new(dir_str).is_absolute() {
            return None;
        }
        let candidate = package_dir.join(dir_str);
        common = Some(match common {
            None => candidate,
            Some(existing) => common_ancestor(&existing, &candidate),
        });
        if common.as_ref().is_some_and(|c| c == package_dir) {
            return None;
        }
    }
    common.filter(|path| path != package_dir)
}

fn common_ancestor(a: &Path, b: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for (comp_a, comp_b) in a.components().zip(b.components()) {
        if comp_a == comp_b {
            result.push(comp_a.as_os_str());
        } else {
            break;
        }
    }
    result
}

fn glob_walk_depth(walk_root: &Path, package_dir: &Path, patterns: &[glob::Pattern]) -> usize {
    if patterns.len() == 1
        && glob::Pattern::escape(patterns[0].as_str()) == patterns[0].as_str()
        && !Path::new(patterns[0].as_str())
            .components()
            .any(|component| component == Component::ParentDir)
    {
        0
    } else if patterns.len() > 1
        && walk_root == package_dir
        && patterns.iter().all(|pattern| {
            let name = pattern.as_str();
            !name.is_empty()
                && !name.contains(['/', '\\', ':', '*', '?', '[', ']'])
                && name != "."
                && name != ".."
        })
    {
        // Enumerate actual names to preserve case-sensitive matching and the
        // same symlink and exclusion rules on every filesystem.
        1
    } else {
        usize::MAX
    }
}

fn collect_glob_matches(
    workspace_root: &Path,
    package: &str,
    walk_root: &Path,
    patterns: &[glob::Pattern],
    excludes: &[ExcludePattern<'_>],
    canonical_workspace: &Path,
    reject_symlinks: bool,
) -> Result<(Vec<String>, Vec<String>)> {
    let mut out = Vec::new();
    let mut external_links = Vec::new();
    let include_runtime = package.is_empty()
        && patterns
            .iter()
            .any(|pattern| pattern.as_str().starts_with(".struo/"));
    let walker = WalkDir::new(walk_root)
        .follow_links(false)
        .max_depth(glob_walk_depth(
            walk_root,
            &workspace_root.join(package),
            patterns,
        ))
        .into_iter()
        .filter_entry(|entry| {
            glob_walk_entry(entry, workspace_root, package, excludes, include_runtime)
        });
    let mut entry_paths = WalkedPaths::below(walk_root);
    for entry in walker {
        let entry = entry.with_context(|| {
            format!(
                "walking glob root `{}` without following directory symlinks",
                walk_root.display()
            )
        })?;
        if entry.depth() == 0 && entry.file_type().is_dir() && !entry.path_is_symlink() {
            continue;
        }
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(path)
            .with_context(|| format!("reading metadata for `{}`", path.display()))?;
        if !metadata.is_file() && !metadata.file_type().is_symlink() {
            continue;
        }
        let logical = path.strip_prefix(workspace_root).with_context(|| {
            format!(
                "glob result `{}` is outside workspace `{}`",
                path.display(),
                workspace_root.display()
            )
        })?;
        let ws_rel = normalize_logical_workspace_path(logical)?;
        let package_relative = workspace_path_relative_to_package(package, &ws_rel);
        let descendant = (metadata.file_type().is_symlink() && path.is_dir())
            .then(|| format!("{package_relative}/__struo_glob_descendant__"));
        let matches = patterns.iter().any(|p| {
            pattern_matches(p, &package_relative)
                || descendant
                    .as_deref()
                    .is_some_and(|path| pattern_matches(p, path))
        });
        if !matches {
            continue;
        }
        let is_excluded = excludes.iter().any(|p| p.matches(&package_relative));
        let excluded_symlink_tree = descendant
            .as_deref()
            .is_some_and(|path| excludes.iter().any(|p| p.matches(path)));
        if is_excluded || excluded_symlink_tree {
            continue;
        }
        if reject_symlinks {
            check_glob_symlink_paths(workspace_root, std::slice::from_ref(&ws_rel), false, true)?;
        }
        // Canonicalizing proves the match cannot reach outside the workspace
        // through a symlink. It fails on a path that resolves to nothing:
        // a file that vanished between the walk and this check, or a link with
        // no target. Drop the match rather than failing the whole graph load,
        // because real trees carry stray links left behind by test suites and
        // interrupted tooling, and one of those should not make a workspace
        // unloadable.
        //
        // Dropping alone is not enough when the link names something outside
        // the workspace. Nothing watches outside the workspace, so if that
        // target were created later no change would be seen, a stored receipt
        // would stay valid, and the source would silently never enter the
        // build. Record the absent target as an observed host path so its
        // appearance invalidates what was built without it.
        //
        // A symlink whose canonical target already exists but lives outside
        // the workspace is treated the same way: skip it and record the
        // observation, so a hybrid project (a Cargo workspace that also runs
        // Bazel, for instance, leaving `bazel-*` convenience symlinks that
        // point into the Bazel output tree) loads cleanly instead of failing
        // the whole graph.
        let canonical = match entry_paths.resolve(path, metadata.file_type().is_symlink()) {
            Ok(canonical) => canonical,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                observe_absent_link_target(path);
                if metadata.file_type().is_symlink() {
                    external_links.push(ws_rel);
                }
                continue;
            }
            Err(error) => {
                return Err(anyhow::Error::from(error)
                    .context(format!("canonicalizing `{}`", path.display())))
            }
        };
        if canonical.strip_prefix(canonical_workspace).is_err() {
            if metadata.file_type().is_symlink() {
                observe_absent_link_target(path);
                external_links.push(ws_rel);
                continue;
            }
            // A real file whose canonical location is outside the workspace
            // was reached by descending through a symlinked ancestor. Swift
            // Package Manager's registry integration produces exactly this
            // shape: `.build/registry/downloads/<scope>/<name>/<version>/`
            // holds a `Sources` symlink into `~/.cache/swifterpm/…-registry/`,
            // and the source files inside are then real regulars. The
            // workspace-relative path is what the build tools reference, so
            // keep it in the results, and observe the canonical target so a
            // change to the cache still invalidates the build. The observe
            // is best-effort: outside an active analysis it returns Err, and
            // that is fine because there is no store to record into.
            let _ = observe_host_path(&canonical);
        }
        if !ws_rel.is_empty() {
            out.push(ws_rel);
        }
    }
    Ok((out, external_links))
}

fn glob_walk_entry(
    entry: &walkdir::DirEntry,
    workspace_root: &Path,
    package: &str,
    excludes: &[ExcludePattern<'_>],
    include_runtime: bool,
) -> bool {
    if entry.depth() == 0 {
        return true;
    }
    let Ok(logical) = entry.path().strip_prefix(workspace_root) else {
        return true;
    };
    if logical.components().any(|component| {
        let name = component.as_os_str();
        (!include_runtime && name == ".struo") || is_disposable_scratch(name)
    }) {
        return false;
    }
    if excludes.is_empty() || !entry.file_type().is_dir() {
        return true;
    }
    let Ok(ws_rel) = normalize_logical_workspace_path(logical) else {
        return true;
    };
    let package_relative = workspace_path_relative_to_package(package, &ws_rel);
    let descendant = format!("{package_relative}/__struo_glob_descendant__");
    !excludes.iter().any(|p| p.matches(&descendant))
}

pub(super) fn observe_glob_symlink_paths(workspace_root: &Path, paths: &[String]) -> Result<()> {
    check_glob_symlink_paths(workspace_root, paths, true, true)
}

pub(super) fn observe_glob_symlink_selection(
    workspace_root: &Path,
    package: &str,
    patterns: &[String],
    excludes: &[String],
    paths: &[String],
) -> Result<()> {
    observe_glob_symlink_paths(workspace_root, paths)?;
    let patterns = patterns
        .iter()
        .map(|pattern| glob::Pattern::new(pattern.strip_prefix("./").unwrap_or(pattern)))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let excludes = excludes
        .iter()
        .map(|pattern| ExcludePattern::new(pattern))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    check_glob_prefixes(workspace_root, package, &patterns, &excludes, true)
}

fn check_glob_prefixes(
    workspace_root: &Path,
    package: &str,
    patterns: &[glob::Pattern],
    excludes: &[ExcludePattern<'_>],
    record: bool,
) -> Result<()> {
    let package_dir = workspace_root.join(package);
    for pattern in patterns {
        if Path::new(pattern.as_str()).is_absolute() {
            continue;
        }
        let Some(prefix) = narrow_walk_root(&package_dir, std::slice::from_ref(pattern)) else {
            continue;
        };
        let Ok(relative) = normalize_logical_workspace_path(prefix.strip_prefix(workspace_root)?)
        else {
            continue;
        };
        if Path::new(&relative)
            .components()
            .any(|component| component.as_os_str() == ".struo")
        {
            continue;
        }
        let package_relative = workspace_path_relative_to_package(package, &relative);
        let descendant = format!("{package_relative}/__struo_glob_descendant__");
        let literal = !pattern.as_str().contains(['*', '?', '[']);
        if excludes.iter().any(|exclude| {
            exclude.pattern.as_str() == pattern.as_str()
                || literal && exclude.matches(pattern.as_str())
                || exclude.matches(&descendant)
        }) {
            continue;
        }
        let missing = !prefix.exists();
        let linked =
            check_glob_symlink_paths(workspace_root, std::slice::from_ref(&relative), false, true)
                .is_err();
        if linked {
            if missing {
                check_glob_symlink_paths(
                    workspace_root,
                    std::slice::from_ref(&relative),
                    record,
                    true,
                )?;
            } else {
                let canonical_workspace = std::fs::canonicalize(workspace_root)?;
                collect_glob_matches(
                    workspace_root,
                    package,
                    &prefix,
                    std::slice::from_ref(pattern),
                    excludes,
                    &canonical_workspace,
                    true,
                )?;
            }
        }
        if record {
            check_glob_symlink_paths(workspace_root, &[relative], true, false)?;
        }
    }
    Ok(())
}

fn check_glob_symlink_paths(
    workspace_root: &Path,
    paths: &[String],
    record: bool,
    reject: bool,
) -> Result<()> {
    let mut checked = std::collections::BTreeSet::new();
    for relative in paths {
        let mut path = workspace_root.to_path_buf();
        for component in Path::new(relative).components() {
            path.push(component);
            if !checked.insert(path.clone()) {
                continue;
            }
            let _ = observe_host_path(&path);
            if record {
                let target = std::fs::read_link(&path);
                observe(Observation::SymlinkTarget {
                    path: path.to_string_lossy().into_owned(),
                    target: target
                        .as_ref()
                        .map_or_default(|target| target.to_string_lossy().into_owned()),
                });
            }
            if reject
                && std::fs::symlink_metadata(&path)
                    .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                return Err(anyhow!(
                    "glob(symlinks = \"reject\") selected `{relative}` through symlink `{}`",
                    path.strip_prefix(workspace_root).unwrap_or(&path).display()
                ));
            }
        }
    }
    Ok(())
}

fn workspace_path_relative_to_package<'a>(package: &str, workspace_path: &'a str) -> Cow<'a, str> {
    if package.is_empty() {
        return Cow::Borrowed(workspace_path);
    }
    if let Some(relative) = workspace_path
        .strip_prefix(package)
        .and_then(|suffix| suffix.strip_prefix('/'))
    {
        return Cow::Borrowed(relative);
    }
    let package_parts = package
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let path_parts = workspace_path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let common = package_parts
        .iter()
        .zip(path_parts.iter())
        .take_while(|(left, right)| left == right)
        .count();
    std::iter::repeat_n("..", package_parts.len() - common)
        .chain(path_parts[common..].iter().copied())
        .collect::<Vec<_>>()
        .join("/")
        .into()
}

fn normalize_logical_workspace_path(path: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(value) => parts.push(
                value
                    .to_str()
                    .ok_or_else(|| anyhow!("glob result contains non-UTF-8 text"))?,
            ),
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.pop().is_none() {
                    return Err(anyhow!(
                        "glob result `{}` escapes the workspace",
                        path.display()
                    ));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(anyhow!(
                    "glob result `{}` is not workspace-relative",
                    path.display()
                ));
            }
        }
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
pub(in crate::analysis) fn walk_package_files(
    workspace_root: &Path,
    package: &str,
    root: &str,
    excluded_paths: &[String],
    excluded_names: &[String],
) -> Result<Vec<String>> {
    walk_package_entries(
        workspace_root,
        package,
        root,
        excluded_paths,
        excluded_names,
        false,
        false,
    )
}

/// Walk a package directory and return its files and symbolic links, plus,
/// when asked, every directory that has no remaining entries. An archive or
/// build context that copies a tree needs those directories to exist, and a
/// list of files alone cannot say so.
pub(super) fn walk_package_entries(
    workspace_root: &Path,
    package: &str,
    root: &str,
    excluded_paths: &[String],
    excluded_names: &[String],
    include_empty_directories: bool,
    symlink_targets: bool,
) -> Result<Vec<String>> {
    let package_dir = if package.is_empty() {
        workspace_root.to_path_buf()
    } else {
        workspace_root.join(package)
    };
    let root = normalize_walk_path(root, "root", true)?;
    let exclusions = excluded_paths
        .iter()
        .map(|path| normalize_walk_path(path, "excluded path", false))
        .collect::<Result<Vec<_>>>()?;
    let excluded_names = excluded_names
        .iter()
        .map(|name| normalize_walk_name(name))
        .collect::<Result<Vec<_>>>()?;
    let canonical_workspace = std::fs::canonicalize(workspace_root)
        .with_context(|| format!("canonicalizing workspace `{}`", workspace_root.display()))?;
    if Path::new(package)
        .join(&root)
        .components()
        .any(|component| is_disposable_scratch(component.as_os_str()))
    {
        return Ok(Vec::new());
    }
    let requested_root = package_dir.join(root);
    let canonical_root = std::fs::canonicalize(&requested_root)
        .with_context(|| format!("canonicalizing walk root `{}`", requested_root.display()))?;
    let relative_root = canonical_root
        .strip_prefix(&canonical_workspace)
        .with_context(|| {
            format!(
                "walk root `{}` is outside the workspace `{}`",
                canonical_root.display(),
                canonical_workspace.display()
            )
        })?;
    if relative_root
        .components()
        .any(|component| is_disposable_scratch(component.as_os_str()))
    {
        return Ok(Vec::new());
    }
    if !canonical_root.is_dir() {
        return Err(anyhow!(
            "walk root `{}` is not a directory",
            requested_root.display()
        ));
    }

    let walker = WalkDir::new(&canonical_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            include_walk_entry(entry, &canonical_root, &exclusions, &excluded_names)
        });
    let mut out = Vec::new();
    let mut empty_directories = EmptyDirectories::default();
    for entry in walker {
        let entry =
            entry.with_context(|| format!("walking directory `{}`", requested_root.display()))?;
        let file_type = entry.file_type();
        if include_empty_directories {
            empty_directories.observe(&entry, &canonical_workspace);
        }
        if !file_type.is_file() && !file_type.is_symlink() {
            continue;
        }
        let workspace_relative = entry
            .path()
            .strip_prefix(&canonical_workspace)
            .with_context(|| {
                format!(
                    "walk result `{}` is outside the workspace `{}`",
                    entry.path().display(),
                    canonical_workspace.display()
                )
            })?
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if symlink_targets {
            if file_type.is_symlink() && !workspace_relative.is_empty() {
                out.push(symlink_record(&workspace_relative, entry.path())?);
            }
            continue;
        }
        if !workspace_relative.is_empty() {
            out.push(workspace_relative);
        }
    }
    out.extend(empty_directories.finish());
    out.sort();
    out.dedup();
    Ok(out)
}

fn include_walk_entry(
    entry: &walkdir::DirEntry,
    root: &Path,
    exclusions: &[PathBuf],
    excluded_names: &[OsString],
) -> bool {
    let relative = entry.path().strip_prefix(root).unwrap_or(entry.path());
    relative.as_os_str().is_empty()
        || (!is_disposable_scratch(entry.file_name())
            && !excluded_names
                .iter()
                .any(|excluded| entry.file_name() == excluded)
            && !exclusions
                .iter()
                .any(|excluded| relative == excluded || relative.starts_with(excluded)))
}

/// Directories seen during a walk, and which of them have an entry inside.
#[derive(Default)]
struct EmptyDirectories {
    directories: std::collections::BTreeSet<String>,
    occupied: std::collections::BTreeSet<String>,
}

impl EmptyDirectories {
    fn observe(&mut self, entry: &walkdir::DirEntry, workspace: &Path) {
        if entry.depth() == 0 {
            return;
        }
        let relative = |path: &Path| {
            path.strip_prefix(workspace)
                .ok()
                .map(|path| path.to_string_lossy().into_owned())
        };
        if let Some(parent) = entry.path().parent().and_then(relative) {
            self.occupied.insert(parent);
        }
        if entry.file_type().is_dir() {
            if let Some(directory) = relative(entry.path()) {
                self.directories.insert(directory);
            }
        }
    }

    fn finish(self) -> Vec<String> {
        self.directories
            .into_iter()
            .filter(|directory| !self.occupied.contains(directory))
            .map(|directory| directory.replace(std::path::MAIN_SEPARATOR, "/"))
            .collect()
    }
}

fn symlink_record(workspace_relative: &str, path: &Path) -> Result<String> {
    let target =
        std::fs::read_link(path).with_context(|| format!("reading link `{}`", path.display()))?;
    Ok(format!(
        "{workspace_relative}\0{}",
        target.to_string_lossy()
    ))
}

fn normalize_walk_path(path: &str, field: &str, allow_empty: bool) -> Result<std::path::PathBuf> {
    let mut normalized = std::path::PathBuf::new();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(value) => normalized.push(value),
            Component::CurDir => {}
            Component::ParentDir | Component::Prefix(_) | Component::RootDir => {
                return Err(anyhow!(
                    "walk_files {field} must stay inside its package, got `{path}`"
                ));
            }
        }
    }
    if !allow_empty && normalized.as_os_str().is_empty() {
        return Err(anyhow!("walk_files {field} must not be empty"));
    }
    Ok(normalized)
}

fn normalize_walk_name(name: &str) -> Result<std::ffi::OsString> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || matches!(name, "." | "..") {
        return Err(anyhow!(
            "walk_files excluded name must be one file name, got `{name}`"
        ));
    }
    Ok(std::ffi::OsString::from(name))
}

#[cfg(test)]
mod narrow_walk_root_tests {
    use super::{expand_globs_with_excludes, narrow_walk_root, pattern_matches};
    use std::path::{Path, PathBuf};

    #[test]
    fn recursive_excludes_agree_with_the_unfiltered_matcher() {
        let workspace = tempfile::tempdir().unwrap();
        let files = [
            "inputs/.cache/cached.txt",
            "inputs/pkg/.cache/cached.txt",
            "inputs/pkg/.cache-extra/keep.txt",
            "inputs/pkg/.state-é.json",
            "inputs/pkg/.state-2.json",
            "inputs/pkg/literal[.txt",
            "inputs/pkg/literalx.txt",
            "inputs/pkg/plain.txt",
            "inputs/Plain.txt",
            "inputs/pkg/{one,two}.txt",
            "inputs/pkg/one.txt",
            "inputs/marked-é-end.txt",
            "inputs/pkg/marked-é.txt",
        ];
        for file in files {
            let path = workspace.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "data").unwrap();
        }
        let includes = ["inputs/**/*".into()];
        let mut sorted = files.to_vec();
        sorted.sort_unstable();
        for raw in [
            "**/.cache/**",
            "inputs/**/Plain.txt",
            "**/plain.txt",
            "**/.state-[é].json",
            "**/.state-?.json",
            "**/literal[[].txt",
            "**/{one,two}.txt",
            "**/marked-é*end.txt",
            "**/marked-é.txt",
            "inputs\\pkg\\plain.txt",
            "**/*.txt",
            "**/*",
        ] {
            let excludes = [raw.to_owned()];
            let compiled = glob::Pattern::new(raw).unwrap();
            let expected: Vec<_> = sorted
                .iter()
                .copied()
                .filter(|path| !pattern_matches(&compiled, path))
                .collect();
            assert_eq!(
                expand_globs_with_excludes(workspace.path(), "", &includes, &excludes).unwrap(),
                expected,
                "{raw}"
            );
        }
    }

    #[test]
    fn recursive_exclude_hint_preserves_synthetic_and_mixed_separator_matches() {
        for (raw, path) in [
            (
                "**/linked/__struo_glob_descendant__",
                "root/linked/__struo_glob_descendant__",
            ),
            ("**\\cache\\file", "root/cache/file"),
            ("**/cache*end", "cache-end"),
            ("**/cache*end", "cache"),
        ] {
            #[cfg(not(windows))]
            if raw.contains('\\') {
                continue;
            }
            let exclude = super::ExcludePattern::new(raw).unwrap();
            assert_eq!(
                exclude.matches(path),
                pattern_matches(&exclude.pattern, path)
            );
        }
    }

    fn compile(patterns: &[&str]) -> Vec<glob::Pattern> {
        patterns
            .iter()
            .map(|pattern| glob::Pattern::new(pattern).expect("valid glob"))
            .collect()
    }

    #[test]
    fn narrows_to_literal_prefix() {
        let package = Path::new("/ws");
        let patterns = compile(&["codex-rs/tui/**/*.rs"]);
        assert_eq!(
            narrow_walk_root(package, &patterns),
            Some(PathBuf::from("/ws/codex-rs/tui"))
        );
    }

    #[test]
    fn common_ancestor_across_patterns() {
        let package = Path::new("/ws");
        let patterns = compile(&["codex-rs/tui/**/*.rs", "codex-rs/core/**/*.rs"]);
        assert_eq!(
            narrow_walk_root(package, &patterns),
            Some(PathBuf::from("/ws/codex-rs"))
        );
    }

    #[test]
    fn leading_wildcard_cannot_narrow() {
        let package = Path::new("/ws");
        assert_eq!(narrow_walk_root(package, &compile(&["**/*.rs"])), None);
        assert_eq!(narrow_walk_root(package, &compile(&["*.rs"])), None);
    }

    #[test]
    fn absolute_pattern_does_not_escape_package() {
        // An absolute literal prefix must not make the walk root jump outside
        // the package (previously `join` discarded the package and the common
        // ancestor collapsed toward the filesystem root).
        let package = Path::new("/ws/pkg");
        let patterns = compile(&["/abs/src/*.rs", "src/**/*.rs"]);
        assert_eq!(narrow_walk_root(package, &patterns), None);
        assert_eq!(
            narrow_walk_root(package, &compile(&["/abs/src/*.rs"])),
            None
        );
    }
}
