//! Host observations recorded during analysis, and the replay check that
//! decides whether a recorded analysis still holds.

use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, Result};

use super::expansion::{
    expand_globs_rejecting_symlinks, observe_glob_symlink_selection, pattern_matches,
    walk_package_entries,
};
use super::ignore_files::{retain_unignored, split_ignore_files};
use super::{
    cached_host_tree_digest, expand_globs_with_excludes, file_sha256_hex, host_arch_str,
    host_os_str, inherited_environment_sha256, read_bounded_host_file, sha256_hex,
};
use crate::analysis::store::{
    observe, with_store, AnalysisObservations, CommandPolicy, HostCache, Observation,
    HOST_COMMAND_OUTPUT_LIMIT,
};

/// Record where an unresolvable symlink pointed, so that a target appearing
/// later counts as a change.
///
/// Only meaningful for a link, and harmless for anything else: a path that
/// simply vanished mid-walk is observed as absent, which is what it is.
pub(super) fn observe_absent_link_target(path: &Path) {
    let target = match std::fs::read_link(path) {
        Ok(target) if target.is_absolute() => target,
        Ok(target) => match path.parent() {
            Some(parent) => parent.join(target),
            None => return,
        },
        Err(_) => path.to_path_buf(),
    };
    let _ = observe_host_path(&target);
}

pub(super) fn observe_host_path(path: &Path) -> Result<()> {
    super::toolchain_path::reject_toolchain_text("a host read", [path.to_string_lossy().as_ref()])?;
    with_store(|store| {
        let store = store.ok_or_else(|| anyhow!("host path observed outside analysis"))?;
        store.host_cache.observe_path(path);
        Ok(())
    })
}

pub(super) fn observe_platform() {
    observe(Observation::Platform {
        arch: host_arch_str().to_string(),
        os: host_os_str().to_string(),
    });
}

/// Resolve `name` on `PATH` and record the answer, including a miss.
///
/// A miss matters as much as a hit: a rule that took the optional branch
/// because a tool was absent has to be re-run once the tool appears, and
/// nothing else in the record would say so.
pub(super) fn observed_which(name: &str, caller: &str) -> Result<Option<String>> {
    let resolved = with_store(|store| -> Result<Option<String>> {
        let store = store.ok_or_else(|| anyhow!("{caller} called outside analysis"))?;
        store.host_cache.which(name)
    })?;
    observe(Observation::Which {
        name: name.to_string(),
        resolved: resolved.clone(),
    });
    Ok(resolved)
}

pub(super) fn read_host_dir_names(path: &str, max_entries: Option<usize>) -> (Vec<String>, bool) {
    use std::io::ErrorKind;
    let mut names = Vec::new();
    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) => {
            return (
                names,
                matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
            )
        }
    };
    let mut complete = true;
    for (index, entry) in entries.enumerate() {
        if max_entries.is_some_and(|limit| index >= limit) {
            complete = false;
            break;
        }
        match entry {
            Ok(entry) => names.push(entry.file_name().to_string_lossy().into_owned()),
            Err(_) => complete = false,
        }
    }
    names.sort();
    (names, complete)
}

/// Expand a set of patterns through the shared memo and record the answer.
///
/// `kind` selects the expansion rule and keeps two kinds of answer from being
/// mistaken for one another, both in the memo and in the record.
#[cfg(test)]
pub(super) fn observed_paths(
    kind: &'static str,
    patterns: &[String],
    excludes: &[String],
) -> Result<PathSet> {
    observed_paths_anchored(kind, None, patterns, excludes)
}

/// Expand and record paths, optionally anchored outside the caller's package.
///
/// A walk over the whole workspace gives the same answer to every target, so it
/// is keyed and recorded at the root. Anchoring it under the calling package
/// instead would make one walk per package out of what is one question.
pub(super) fn observed_paths_anchored(
    kind: &'static str,
    anchor: Option<&str>,
    patterns: &[String],
    excludes: &[String],
) -> Result<PathSet> {
    let (package, resolved) = with_store(|store| -> Result<(String, PathSet)> {
        let store = store.ok_or_else(|| anyhow!("{kind} called outside analysis"))?;
        let package = anchor.unwrap_or(store.package.as_str());
        let resolved = store.host_cache.globs(
            kind,
            &store.workspace_root,
            package,
            patterns,
            excludes,
            || expand_observed_paths(kind, &store.workspace_root, package, patterns, excludes),
        )?;
        Ok((package.to_string(), resolved))
    })?;
    if kind == "glob_reject_symlinks" {
        let workspace = with_store(|store| store.expect("active analysis").workspace_root.clone());
        observe_glob_symlink_selection(
            &workspace,
            &package,
            patterns,
            excludes,
            resolved.as_ref(),
        )?;
    }
    observe(Observation::Paths {
        expansion: kind.to_string(),
        package,
        patterns: patterns.to_vec(),
        excludes: excludes.to_vec(),
        matches: resolved.as_ref().clone(),
    });
    Ok(resolved)
}

type PathSet = Arc<Vec<String>>;

/// The expansion behind each path-returning global, in one place so recording
/// and replay cannot drift apart.
pub(super) fn expand_observed_paths(
    kind: &str,
    workspace_root: &Path,
    package: &str,
    patterns: &[String],
    excludes: &[String],
) -> Result<Vec<String>> {
    let started = std::time::Instant::now();
    let mut paths = match kind {
        "glob_reject_symlinks" => {
            expand_globs_rejecting_symlinks(workspace_root, package, patterns, excludes)
        }
        "glob" | "glob_regular_files" => {
            expand_globs_with_excludes(workspace_root, package, patterns, excludes)
        }
        "glob_ignoring" | "glob_regular_files_ignoring" => {
            let (names, globs) = split_ignore_files(patterns);
            let matches = expand_globs_with_excludes(workspace_root, package, &globs, excludes)?;
            Ok(retain_unignored(workspace_root, matches, &names))
        }
        "walk_files" | "walk_workspace_files" | "walk_symlinks" => {
            let root = patterns
                .first()
                .ok_or_else(|| anyhow!("{kind} requires a root"))?;
            let excluded_paths = excludes
                .iter()
                .filter_map(|entry| entry.strip_prefix("path:"))
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>();
            let excluded_names = excludes
                .iter()
                .filter_map(|entry| entry.strip_prefix("name:"))
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>();
            walk_package_entries(
                workspace_root,
                package,
                root,
                &excluded_paths,
                &excluded_names,
                excludes.iter().any(|entry| entry == "empty-dirs"),
                kind == "walk_symlinks",
            )
        }
        other => Err(anyhow!("unknown path expansion `{other}`")),
    }?;
    if matches!(kind, "glob_regular_files" | "glob_regular_files_ignoring") {
        paths.retain(|path| {
            std::fs::symlink_metadata(workspace_root.join(path))
                .is_ok_and(|metadata| metadata.is_file())
        });
    }
    tracing::trace!(
        kind,
        patterns = patterns.len(),
        matches = paths.len(),
        elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
        "analysis path expansion"
    );
    Ok(paths)
}

/// What a caller already knows about which workspace paths cannot have moved.
///
/// Re-expanding a path pattern is the most expensive kind of check here: it
/// walks a package to find out whether the same files are still there. A caller
/// holding a watcher's account of the window can skip that for any package the
/// watcher did not see a change under, which on a workspace of a few hundred
/// packages is the difference between one walk and hundreds.
pub enum UnchangedWorkspace {
    /// Nothing is known; every answer is checked by asking again.
    Unknown,
    /// Exactly these workspace-relative paths changed, and nothing else did.
    Except(std::collections::BTreeSet<String>),
}

impl UnchangedWorkspace {
    /// Whether re-expanding these patterns could produce a different answer.
    ///
    /// A changed path matters when the expansion would have selected it, which
    /// covers a file edited, created, or deleted: the watcher reports all three,
    /// and a pattern that matches the path is a pattern whose answer moved.
    ///
    /// Matching the patterns rather than the package is what makes this worth
    /// having. A graph derived from a package manifest anchors every target at
    /// the workspace root, so asking "did anything under the package change"
    /// answers yes for every target as soon as one file is edited, and every
    /// one of them re-walks.
    fn expansion_could_differ(&self, expansion: &str, package: &str, patterns: &[String]) -> bool {
        let Self::Except(changed) = self else {
            return true;
        };
        expansion_could_differ(changed, expansion, package, patterns)
    }
}

/// Whether an expansion selects whole subtrees rather than matching patterns.
///
/// A walk is handed a directory and returns what is under it, so anything
/// beneath that directory is part of its answer. Getting this wrong in the
/// quiet direction means a file added under a walked directory looks
/// irrelevant, and whatever read that walk is reused when it should not be.
pub(super) fn expansion_selects_subtrees(expansion: &str) -> bool {
    matches!(
        expansion,
        "walk_files" | "walk_workspace_files" | "walk_symlinks"
    )
}

/// Whether re-running one recorded expansion could produce a different answer,
/// given everything that changed since it ran.
///
/// Shared so the two places that ask it, replaying an analysis and reusing a
/// target's outcome, cannot answer it differently.
pub fn expansion_could_differ(
    changed: &std::collections::BTreeSet<String>,
    expansion: &str,
    package: &str,
    patterns: &[String],
) -> bool {
    if changed.is_empty() {
        return false;
    }
    let (ignore_files, globs) = split_ignore_files(patterns);
    let patterns = globs.as_slice();
    let climbs = patterns.iter().any(|pattern| pattern.contains(".."));
    // An edit to an ignore file changes the answer for paths it never names:
    // one in the package or above it covers every match.
    if changed.iter().any(|path| {
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
        ignore_files.iter().any(|ignore_file| ignore_file == name)
            && (climbs
                || package.is_empty()
                || directory.is_empty()
                || directory == package
                || package.starts_with(&format!("{directory}/"))
                || directory.starts_with(&format!("{package}/")))
    }) {
        return true;
    }
    // A pattern that climbs out of its package is expanded against the whole
    // workspace, so there is no prefix that bounds what it can select.
    if patterns.iter().any(|pattern| pattern.contains("..")) {
        return true;
    }
    let prefix = if package.is_empty() {
        String::new()
    } else {
        format!("{package}/")
    };
    let compiled = (!expansion_selects_subtrees(expansion)).then(|| {
        patterns
            .iter()
            .filter_map(|pattern| {
                glob::Pattern::new(pattern.strip_prefix("./").unwrap_or(pattern)).ok()
            })
            .collect::<Vec<_>>()
    });
    changed.iter().any(|path| {
        let Some(relative) = path.strip_prefix(prefix.as_str()) else {
            return false;
        };
        match &compiled {
            Some(patterns) => patterns.iter().any(|p| pattern_matches(p, relative)),
            None => patterns.iter().any(|root| {
                let root = root.trim_start_matches("./").trim_end_matches('/');
                root.is_empty()
                    || root == "."
                    || relative == root
                    || relative.starts_with(&format!("{root}/"))
            }),
        }
    })
}

/// Why a stored analysis cannot be replayed.
#[derive(Debug)]
pub enum StaleObservation<'a> {
    Incomplete,
    Changed(&'a Observation),
}

impl std::fmt::Display for StaleObservation<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Incomplete => {
                formatter.write_str("analysis read something the ledger cannot describe")
            }
            Self::Changed(observation) => write!(formatter, "{observation:?}"),
        }
    }
}

pub(in crate::analysis) fn validate_observations<'a>(
    workspace_root: &Path,
    host_cache: &HostCache,
    observations: &'a AnalysisObservations,
    policy: CommandPolicy,
    unchanged: &UnchangedWorkspace,
) -> std::result::Result<(), StaleObservation<'a>> {
    validate_observations_with_parallelism(
        workspace_root,
        host_cache,
        observations,
        policy,
        unchanged,
        true,
    )
}

pub(in crate::analysis) fn validate_observations_serial<'a>(
    workspace_root: &Path,
    host_cache: &HostCache,
    observations: &'a AnalysisObservations,
    policy: CommandPolicy,
    unchanged: &UnchangedWorkspace,
) -> std::result::Result<(), StaleObservation<'a>> {
    validate_observations_with_parallelism(
        workspace_root,
        host_cache,
        observations,
        policy,
        unchanged,
        false,
    )
}

fn validate_observations_with_parallelism<'a>(
    workspace_root: &Path,
    host_cache: &HostCache,
    observations: &'a AnalysisObservations,
    policy: CommandPolicy,
    unchanged: &UnchangedWorkspace,
    parallel: bool,
) -> std::result::Result<(), StaleObservation<'a>> {
    if !observations.is_complete() {
        return Err(StaleObservation::Incomplete);
    }
    let entries = observations.entries();
    if parallel && matches!(policy, CommandPolicy::Rerun) {
        ask_commands_at_once(host_cache, entries);
    }
    let stale = if parallel && entries.len() >= 64 {
        let threads = crate::analysis::analysis_resource_pool()
            .limits()
            .cpu_slots
            .clamp(1, 8)
            .min(entries.len() / 16);
        if threads > 1 {
            let chunk_size = entries.len().div_ceil(threads);
            let first_stale = std::sync::atomic::AtomicUsize::new(usize::MAX);
            std::thread::scope(|scope| {
                for (chunk_idx, chunk) in entries.chunks(chunk_size).enumerate() {
                    let base = chunk_idx * chunk_size;
                    let first_stale = &first_stale;
                    scope.spawn(move || {
                        for (offset, observation) in chunk.iter().enumerate() {
                            let idx = base + offset;
                            if idx >= first_stale.load(std::sync::atomic::Ordering::Relaxed) {
                                return;
                            }
                            if !observation_holds(
                                workspace_root,
                                host_cache,
                                observation,
                                policy,
                                unchanged,
                            ) {
                                first_stale.fetch_min(idx, std::sync::atomic::Ordering::Relaxed);
                                return;
                            }
                        }
                    });
                }
            });
            let idx = first_stale.into_inner();
            (idx < entries.len()).then(|| &entries[idx])
        } else {
            entries.iter().find(|observation| {
                !observation_holds(workspace_root, host_cache, observation, policy, unchanged)
            })
        }
    } else {
        entries.iter().find(|observation| {
            !observation_holds(workspace_root, host_cache, observation, policy, unchanged)
        })
    };
    if let Some(observation) = stale {
        return Err(StaleObservation::Changed(observation));
    }
    for observation in entries {
        host_cache.record_receipt_observation(observation, policy);
    }
    Ok(())
}

/// Run the recorded commands this invocation has not asked yet side by side.
///
/// Each answer is remembered for the invocation, so the ordered check that
/// follows compares them without waiting for one process after another.
fn ask_commands_at_once(host_cache: &HostCache, entries: &[Observation]) {
    let unasked = entries
        .iter()
        .filter(|observation| host_cache.is_unasked_command(observation))
        .collect::<Vec<_>>();
    if unasked.len() < 2 {
        return;
    }
    let threads = crate::analysis::analysis_resource_pool()
        .limits()
        .cpu_slots
        .clamp(1, 8);
    for commands in unasked.chunks(threads) {
        std::thread::scope(|scope| {
            for observation in commands {
                scope.spawn(|| {
                    command_observation_holds(host_cache, observation, CommandPolicy::Rerun)
                });
            }
        });
    }
}

pub(super) fn host_is_file(path: &str, no_follow: bool) -> bool {
    if no_follow {
        std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
    } else {
        Path::new(path).is_file()
    }
}

pub(super) fn host_is_directory(path: &str, no_follow: bool) -> bool {
    if no_follow {
        std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
    } else {
        Path::new(path).is_dir()
    }
}

/// Replay a recorded answer about one host path.
pub(super) fn file_attribute_holds(observation: &Observation) -> bool {
    match observation {
        Observation::SymlinkTarget { path, target } => match std::fs::read_link(path) {
            Ok(actual) => actual.to_str().is_some_and(|actual| actual == target),
            Err(_) => target.is_empty(),
        },
        Observation::FileSize { path, bytes } => std::fs::metadata(path)
            .is_ok_and(|metadata| i64::try_from(metadata.len()).ok().as_ref() == Some(bytes)),
        Observation::FileExists {
            path,
            exists,
            no_follow,
        } => host_is_file(path, *no_follow) == *exists,
        Observation::DirectoryExists {
            path,
            exists,
            no_follow,
        } => host_is_directory(path, *no_follow) == *exists,
        Observation::PathExists { path, exists } => Path::new(path).exists() == *exists,
        _ => false,
    }
}

pub(super) fn command_observation_holds(
    host_cache: &HostCache,
    observation: &Observation,
    policy: CommandPolicy,
) -> bool {
    let Observation::Command {
        argv,
        env,
        files,
        cwd,
        merge_stderr,
        check,
        output_sha256,
        program,
        max_output_bytes,
    } = observation
    else {
        return false;
    };
    match policy {
        // Ask the command again rather than reasoning about what it reads.
        // It is memoised for the whole invocation, so this costs one run
        // however many targets recorded it. A version probe answered from
        // the persisted tool cache is gated on the fingerprints of the tool
        // binaries themselves, so that answer is not older than the
        // toolchain it describes.
        CommandPolicy::Rerun => host_cache
            .command_with_files(
                argv,
                env,
                cwd.as_deref().map(Path::new),
                *merge_stderr,
                *check,
                max_output_bytes.unwrap_or(HOST_COMMAND_OUTPUT_LIMIT),
                files,
            )
            .is_ok_and(|output| sha256_hex(output.as_bytes()) == *output_sha256),
        // The caller cannot afford to ask again, so the most it can
        // establish is that the same program would answer. A record written
        // before the program was described cannot establish even that.
        CommandPolicy::TrustDeclaredInputs => program.as_ref().is_some_and(|recorded| {
            argv.first()
                .and_then(|name| host_cache.program_identity(name))
                .is_some_and(|actual| &actual == recorded)
        }),
    }
}

pub(in crate::analysis) fn observe_recorded_paths(
    host_cache: &HostCache,
    observation: &Observation,
) {
    match observation {
        Observation::FileDigest { path, .. }
        | Observation::FileMode { path, .. }
        | Observation::ExecutableAccess { path, .. }
        | Observation::FileSize { path, .. }
        | Observation::SymlinkTarget { path, .. }
        | Observation::TreeDigest { path, .. }
        | Observation::FileExists { path, .. }
        | Observation::DirectoryExists { path, .. }
        | Observation::PathExists { path, .. }
        | Observation::FileText { path, .. }
        | Observation::FileContains { path, .. }
        | Observation::PathMode { path, .. }
        | Observation::Which {
            resolved: Some(path),
            ..
        } => host_cache.observe_path(Path::new(path)),
        Observation::PathWithin { path, root, .. } => {
            host_cache.observe_path(Path::new(path));
            host_cache.observe_path(Path::new(root));
        }
        Observation::CanonicalPath { path, resolved } => {
            host_cache.observe_path(Path::new(path));
            host_cache.observe_path(Path::new(resolved));
        }
        Observation::PathExecutable {
            cwd,
            resolved: Some(path),
            ..
        } => host_cache.observe_path(&Path::new(cwd).join(path)),
        _ => {}
    }
}

pub fn receipt_observation_holds(observation: &Observation) -> bool {
    use crate::analysis::store::which_on_path;
    match observation {
        Observation::ReadDir {
            path,
            names,
            excluded,
            max_entries,
        } => {
            let (mut actual, complete) = read_host_dir_names(path, *max_entries);
            actual.retain(|name| !excluded.contains(name));
            complete && &actual == names
        }
        Observation::Which { name, resolved } => {
            which_on_path(name, None).map(|path| path.display().to_string()) == *resolved
        }
        Observation::PathExecutable {
            name,
            cwd,
            resolved,
        } => {
            let cwd = Path::new(cwd);
            let actual = which_on_path(name, Some(cwd));
            cfg!(unix)
                && cwd.is_dir()
                && match actual {
                    Some(path) => path
                        .to_str()
                        .is_some_and(|actual| Some(actual) == resolved.as_deref()),
                    None => resolved.is_none(),
                }
        }
        Observation::EnvState { name, state } => {
            std::env::var_os(name)
                .as_ref()
                .map_or(struo_foundation::SourceState::Absent, |value| {
                    struo_foundation::SourceState::of_bytes(value.as_encoded_bytes())
                })
                == *state
        }
        _ => false,
    }
}

impl AnalysisObservations {
    /// Recheck the file contents, links and directory listings that analysis
    /// used to decide whether an original-path capture was deterministic.
    #[must_use]
    pub fn capture_inputs_hold(&self) -> bool {
        self.entries().iter().all(|entry| match entry {
            Observation::ReadDir { .. } => receipt_observation_holds(entry),
            Observation::SymlinkTarget { .. } => file_attribute_holds(entry),
            Observation::FileText { path, sha256 } => {
                read_bounded_host_file(path, None).is_ok_and(|bytes| &sha256_hex(&bytes) == sha256)
            }
            _ => true,
        })
    }
}

#[allow(clippy::too_many_lines)]
pub(super) fn observation_holds(
    workspace_root: &Path,
    host_cache: &HostCache,
    observation: &Observation,
    policy: CommandPolicy,
    unchanged: &UnchangedWorkspace,
) -> bool {
    observe_recorded_paths(host_cache, observation);
    match observation {
        Observation::Platform { arch, os } => arch == host_arch_str() && os == host_os_str(),
        Observation::Env { name, value } => {
            host_cache.env(name).is_ok_and(|actual| &actual == value)
        }
        Observation::EnvState { name, state } => host_cache.raw_env(name).is_ok_and(|raw| {
            raw.as_ref()
                .map_or(struo_foundation::SourceState::Absent, |value| {
                    struo_foundation::SourceState::of_bytes(value.as_encoded_bytes())
                })
                == *state
        }),
        Observation::EnvironmentDigest { sha256 } => &inherited_environment_sha256() == sha256,
        Observation::Which { name, resolved } => {
            host_cache.which(name).ok().as_ref() == Some(resolved)
        }
        Observation::PathExecutable {
            name,
            cwd,
            resolved,
        } => path_executable_holds(host_cache, name, cwd, resolved.as_deref()),
        Observation::Command { .. } => command_observation_holds(host_cache, observation, policy),
        Observation::CachedCommand { .. } => {
            super::cached_command::holds(host_cache, workspace_root, observation)
        }
        Observation::SymlinkTarget { .. }
        | Observation::FileSize { .. }
        | Observation::FileExists { .. }
        | Observation::DirectoryExists { .. }
        | Observation::PathExists { .. } => file_attribute_holds(observation),
        Observation::FileDigest { path, sha256 } => host_cache
            .host_file_digest(Path::new(path), || file_sha256_hex(Path::new(path)))
            .is_ok_and(|actual| &actual == sha256),
        Observation::FileMode { path, mode } => std::fs::metadata(path)
            .is_ok_and(|metadata| struo_host_tree::host_file_mode(&metadata) == *mode),
        Observation::ExecutableAccess { path, allowed } => {
            cfg!(unix) && crate::analysis::store::executable_access(Path::new(path)) == *allowed
        }
        Observation::TreeDigest { path, sha256 } => {
            if let Some(runtime) = path.strip_suffix('/') {
                let source = Path::new(runtime);
                source.is_dir()
                    && super::cached_runtime_tree_digest(workspace_root, source)
                        .is_ok_and(|actual| &actual == sha256)
            } else {
                let source = Path::new(path);
                source.is_dir()
                    && cached_host_tree_digest(host_cache, workspace_root, source)
                        .is_ok_and(|actual| &actual == sha256)
            }
        }
        Observation::CanonicalPath { path, resolved } => std::fs::canonicalize(path)
            .is_ok_and(|actual| actual.to_str() == Some(resolved.as_str())),
        Observation::PathWithin { path, root, within } => {
            let resolved = |value: &str| std::fs::canonicalize(Path::new(value)).ok();
            match (resolved(path), resolved(root)) {
                (Some(path), Some(root)) => path.starts_with(root) == *within,
                // One of them no longer resolves, so the question the record
                // answered is not the question being asked now.
                _ => false,
            }
        }
        Observation::FileText { path, sha256 } => {
            read_bounded_host_file(path, None).is_ok_and(|bytes| &sha256_hex(&bytes) == sha256)
        }
        Observation::FileContains {
            path,
            needle,
            found,
        } => file_contains(path, needle) == *found,
        Observation::PathMode {
            path,
            mode,
            directory,
        } => {
            cfg!(unix)
                && std::fs::metadata(path).is_ok_and(|metadata| {
                    (metadata.is_file() || metadata.is_dir())
                        && metadata.is_dir() == *directory
                        && struo_host_tree::host_file_mode(&metadata) == *mode
                })
        }
        Observation::ReadDir { .. } => receipt_observation_holds(observation),
        Observation::Paths {
            expansion,
            package,
            patterns,
            excludes,
            matches,
        } => {
            if !unchanged.expansion_could_differ(expansion, package, patterns) {
                return true;
            }
            host_cache
                .globs(
                    path_expansion_kind(expansion),
                    workspace_root,
                    package,
                    patterns,
                    excludes,
                    || {
                        expand_observed_paths(
                            expansion,
                            workspace_root,
                            package,
                            patterns,
                            excludes,
                        )
                    },
                )
                .is_ok_and(|actual| actual.as_ref() == matches)
        }
    }
}

fn file_contains(path: &str, needle: &str) -> bool {
    needle.is_empty()
        || read_bounded_host_file(path, None).is_ok_and(|content| {
            content
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        })
}

fn path_executable_holds(
    host_cache: &HostCache,
    name: &str,
    cwd: &str,
    resolved: Option<&str>,
) -> bool {
    if !cfg!(unix) {
        return false;
    }
    let actual = crate::analysis::store::which_on_path(name, Some(Path::new(cwd)));
    if actual.as_ref().is_some_and(|path| path.to_str().is_none()) {
        return false;
    }
    if let Some(path) = &actual {
        host_cache.observe_path(&Path::new(cwd).join(path));
    }
    Path::new(cwd).is_dir() && actual.as_deref().and_then(Path::to_str) == resolved
}

/// Map a recorded expansion name back to the `'static` key the memo uses.
///
/// An unrecognised name resolves to a key no expansion answers to, so the
/// replay fails rather than quietly reading another kind's answer.
pub(super) fn path_expansion_kind(kind: &str) -> &'static str {
    match kind {
        "glob" => "glob",
        "glob_reject_symlinks" => "glob_reject_symlinks",
        "glob_ignoring" => "glob_ignoring",
        "glob_regular_files" => "glob_regular_files",
        "glob_regular_files_ignoring" => "glob_regular_files_ignoring",
        "walk_files" => "walk_files",
        "walk_workspace_files" => "walk_workspace_files",
        "walk_symlinks" => "walk_symlinks",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::UnchangedWorkspace;

    fn since(paths: &[&str]) -> UnchangedWorkspace {
        UnchangedWorkspace::Except(
            paths
                .iter()
                .map(|p| (*p).to_string())
                .collect::<BTreeSet<_>>(),
        )
    }

    fn patterns(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[cfg(unix)]
    #[test]
    fn no_follow_file_observation_invalidates_after_replacement_with_link() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("options");
        let actual = root.path().join("actual");
        std::fs::write(&file, "options").unwrap();
        std::fs::write(&actual, "options").unwrap();
        let observe = |no_follow| super::Observation::FileExists {
            path: file.to_str().unwrap().to_owned(),
            exists: true,
            no_follow,
        };
        let no_follow = observe(true);
        assert!(super::file_attribute_holds(&no_follow));

        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&actual, &file).unwrap();
        assert!(!super::file_attribute_holds(&no_follow));
        assert!(super::file_attribute_holds(&observe(false)));
    }

    /// The case this exists for. A graph derived from a package manifest gives
    /// every target the workspace root as its package, so a package-level test
    /// would call every expansion in the workspace suspect for one edit.
    #[test]
    fn an_edit_elsewhere_leaves_a_root_anchored_pattern_alone() {
        let changed = since(&["crates/core/main.rs"]);

        assert!(!changed.expansion_could_differ("glob", "", &patterns(&["crates/ignore/*.rs"])));
        assert!(changed.expansion_could_differ("glob", "", &patterns(&["crates/core/*.rs"])));
    }

    #[test]
    fn an_ignore_file_edit_in_or_above_the_package_is_a_difference() {
        let ignoring = patterns(&["ignore-file:.gitignore", "src/**/*.ts"]);

        assert!(since(&["apps/web/.gitignore"]).expansion_could_differ(
            "glob_ignoring",
            "apps/web",
            &ignoring
        ));
        assert!(since(&[".gitignore"]).expansion_could_differ(
            "glob_ignoring",
            "apps/web",
            &ignoring
        ));
        assert!(
            since(&["apps/web/src/gen/.gitignore"]).expansion_could_differ(
                "glob_ignoring",
                "apps/web",
                &ignoring
            )
        );
        assert!(!since(&["apps/api/.gitignore"]).expansion_could_differ(
            "glob_ignoring",
            "apps/web",
            &ignoring
        ));
        assert!(!since(&["apps/web/.gitignore"]).expansion_could_differ(
            "glob",
            "apps/web",
            &patterns(&["src/**/*.ts"])
        ));
    }

    #[test]
    fn a_file_that_appears_under_a_matching_pattern_is_a_difference() {
        let changed = since(&["src/added.rs"]);

        assert!(changed.expansion_could_differ("glob", "", &patterns(&["src/**/*.rs"])));
    }

    #[test]
    fn a_pattern_is_matched_relative_to_its_package() {
        let changed = since(&["apps/tool/src/lib.rs"]);

        assert!(changed.expansion_could_differ("glob", "apps/tool", &patterns(&["src/*.rs"])));
        assert!(!changed.expansion_could_differ("glob", "apps/other", &patterns(&["src/*.rs"])));
    }

    /// A walk is given a directory, not a pattern, so everything beneath it is
    /// part of the answer.
    #[test]
    fn a_walk_covers_everything_beneath_its_root() {
        let changed = since(&["assets/images/logo.png"]);

        for expansion in ["walk_files", "walk_symlinks"] {
            assert!(changed.expansion_could_differ(expansion, "", &patterns(&["assets"])));
            assert!(!changed.expansion_could_differ(expansion, "", &patterns(&["docs"])));
            assert!(changed.expansion_could_differ(expansion, "", &patterns(&["."])));
            assert!(changed.expansion_could_differ(expansion, "assets", &patterns(&["."])));
            assert!(!changed.expansion_could_differ(expansion, "docs", &patterns(&["."])));
        }
    }

    /// Every kind of walk owns its subtree, not just the package-relative one.
    /// Treating a workspace walk's directory as a glob pattern would match the
    /// directory itself and nothing under it, so a header dropped into a
    /// searched directory would look irrelevant.
    #[test]
    fn a_workspace_walk_covers_everything_beneath_its_root() {
        let changed = since(&["apps/Hello/Sources/Extra.h"]);

        assert!(changed.expansion_could_differ(
            "walk_workspace_files",
            "",
            &patterns(&["apps/Hello/Sources"])
        ));
        assert!(!changed.expansion_could_differ(
            "walk_workspace_files",
            "",
            &patterns(&["apps/Other/Sources"])
        ));
    }

    /// A pattern that climbs out of its package is expanded against the whole
    /// workspace, so nothing bounds what it can select.
    #[test]
    fn a_pattern_leaving_its_package_is_always_suspect() {
        let changed = since(&["somewhere/else.rs"]);

        assert!(changed.expansion_could_differ(
            "glob",
            "apps/tool",
            &patterns(&["../shared/*.rs"])
        ));
    }

    #[test]
    fn nothing_changed_leaves_every_expansion_alone() {
        assert!(!since(&[]).expansion_could_differ("glob", "", &patterns(&["**/*.rs"])));
    }

    /// With no watcher there is nothing to reason from, so every expansion is
    /// re-run.
    #[test]
    fn an_unknown_window_settles_nothing() {
        assert!(UnchangedWorkspace::Unknown.expansion_could_differ("glob", "", &patterns(&["a"])));
    }
}
