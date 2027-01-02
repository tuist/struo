//! Inputs a command reports reading, checked against its cached result.
//!
//! An action that declares `input_discovery` names a broad set of candidate
//! inputs, such as a package's whole directory, and has its command write a
//! depfile naming the files it actually read. When the action runs locally
//! without a sandbox, the candidates leave its cache key. After a run, Struo
//! stores the digest of every workspace file the depfile names, or of every
//! candidate when the command wrote none, as an extra output of the action. A
//! cached result is reused only while each of those files still has its
//! recorded digest, so an edit to a candidate the command never read keeps the
//! hit, and an edit to one it did read, inside the candidates or not, misses.
//! Files outside the workspace are recorded too, by names that mean the same
//! on another computer: Git state as `.git/HEAD` wherever a linked worktree
//! keeps it, and the home directory as a marker.
//!
//! The record lives in the cache entry it describes and is checked on every
//! reuse, so what an action depends on never comes from another run's history.
//!
//! A depfile's `# env-dep:NAME=VALUE` comments name environment values the
//! command read, which it may have written into its output. When they tie
//! the result to the checkout, as [`checkout`] decides, the record also holds
//! the workspace path, and the result is reused only in that checkout: another
//! clone at another path that shares the cache runs the command again instead
//! of restoring an output that names files there.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{SandboxMode, WorkspacePath};
use struo_frontend::analysis::{DeclaredAction, DeclaredInputDiscovery};

mod checkout;
pub(crate) use checkout::held as outputs_hold_checkout;

use super::lowering::effective_sandbox;
use super::recovery::Producers;
use super::DeclaredActionContext;
use crate::analysis::source_digest_cache::SourceDigestCache;

const ABSENT: &[u8] = b"struo.discovered_input.absent.v1\0";
/// The record entry for a checkout an output names. Recorded files can be
/// anywhere on the host, so the key is not a path one of them can have.
const CHECKOUT: &str = "{{struo.checkout}}";

/// The discovery the action declares, when this run can honor it: a command
/// that runs locally with the whole workspace visible, so it can read files
/// outside the inputs left in its key.
pub(super) fn active<'a>(
    declared: &'a DeclaredAction,
    sandbox_override: SandboxMode,
    producers: &Producers,
) -> Result<Option<&'a DeclaredInputDiscovery>> {
    let Some(discovery) = &declared.input_discovery else {
        return Ok(None);
    };
    let local = match producers.execution() {
        Some(execution) => {
            struo_core::Executor::from_binding(execution)? == struo_core::Executor::Local
        }
        None => true,
    };
    let unsandboxed =
        effective_sandbox(declared.sandbox.as_deref(), sandbox_override)? == SandboxMode::Off;
    Ok(
        (declared.cacheable && declared.operation.is_none() && local && unsandboxed)
            .then_some(discovery),
    )
}

/// The declaration the cache key is built from: the candidates removed, and
/// the discovery itself named so that a keyed result and a discovered one
/// never share an entry.
pub(super) fn keyed(
    declared: &DeclaredAction,
    discovery: &DeclaredInputDiscovery,
) -> DeclaredAction {
    let candidates = discovery
        .candidates
        .iter()
        .collect::<std::collections::HashSet<_>>();
    let mut keyed = declared.clone();
    keyed.inputs = declared
        .inputs
        .iter()
        .filter(|input| !candidates.contains(input))
        .cloned()
        .collect();
    let mut identity = declared.toolchain_identity.clone().unwrap_or_default();
    // Earlier results could be recorded under sources saved while they ran.
    identity.push_str("\0struo.input_discovery.v2\0");
    identity.push_str(&discovery.depfile);
    identity.push('\0');
    identity.push_str(&discovery.record);
    keyed.toolchain_identity = Some(identity);
    keyed
}

/// What a command could read when it started, to tell whether an edit made
/// while it ran reached the files it names afterwards.
pub(super) struct Reading {
    started: SystemTime,
    /// The content of each candidate and when it last changed.
    candidates: BTreeMap<String, (Digest, Option<SystemTime>)>,
}

/// Get ready to run the command: note the candidates it is about to read, and
/// remove a depfile a previous run left, so a command that writes none this
/// time is not credited with the last one's reads.
pub(super) fn begin(
    workspace: &Path,
    source_digest_cache: Option<&SourceDigestCache>,
    discovery: &DeclaredInputDiscovery,
) -> Result<Reading> {
    let path = workspace_path(&discovery.depfile)?.resolve(workspace);
    match std::fs::remove_file(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(error).with_context(|| format!("removing depfile `{}`", path.display()));
        }
        _ => {}
    }
    Ok(Reading {
        started: SystemTime::now(),
        candidates: discovery
            .candidates
            .iter()
            .map(|path| {
                let changed = changed_at(workspace, path);
                let digest = current_digest(workspace, source_digest_cache, path);
                (path.clone(), (digest, changed))
            })
            .collect(),
    })
}

impl Reading {
    /// Whether the file or directory `path` changed after the command started,
    /// so the command may have read another version than the one on disk. A
    /// command that `reported` reading the path also gives away an edit that
    /// was undone before it ended. One that reported nothing may have written
    /// the file itself. Digests come from the disk, because
    /// `source_digest_cache` may answer with what the watcher knew when the
    /// build started.
    fn missed_edit(
        &self,
        workspace: &Path,
        source_digest_cache: Option<&SourceDigestCache>,
        path: &str,
        reported: bool,
    ) -> bool {
        let below = format!("{path}/");
        let known = self
            .candidates
            .get_key_value(path)
            .into_iter()
            .chain(
                self.candidates
                    .range(below.clone()..)
                    .take_while(|(candidate, _)| candidate.starts_with(&below)),
            )
            .collect::<Vec<_>>();
        if known.iter().any(|(path, (digest, changed))| {
            (reported && changed_at(workspace, path) != *changed)
                || current_digest(workspace, None, path) != *digest
        }) {
            return true;
        }
        if self.candidates.contains_key(path) {
            return false;
        }
        // Nothing noted this path before the command started, so only the
        // clock can tell. File times trail it by up to one kernel tick.
        (reported
            && changed_at(workspace, path).is_some_and(|changed| {
                changed + Duration::from_millis(20) >= self.started && changed <= SystemTime::now()
            }))
            || (known.is_empty()
                && struo_core::source_path(workspace, path).is_file()
                && current_digest(workspace, None, path)
                    != current_digest(workspace, source_digest_cache, path))
    }
}

/// When the file system last changed the file `path` names, or put another one
/// in its place.
fn changed_at(workspace: &Path, path: &str) -> Option<SystemTime> {
    let metadata = std::fs::metadata(struo_core::source_path(workspace, path)).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let seconds = u64::try_from(metadata.ctime()).ok()?;
        let nanos = u32::try_from(metadata.ctime_nsec()).ok()?;
        Some(SystemTime::UNIX_EPOCH + Duration::new(seconds, nanos))
    }
    #[cfg(not(unix))]
    metadata.modified().ok()
}

/// Whether every file a cached result recorded still has its recorded digest.
pub(super) async fn still_valid(
    workspace: &Path,
    cache: &CacheProvider,
    source_digest_cache: Option<&SourceDigestCache>,
    discovery: &DeclaredInputDiscovery,
    result: &ActionResult,
) -> struo_cas::Result<bool> {
    let Some(record) = result.outputs.get(&discovery.record) else {
        return Ok(false);
    };
    let Some(recorded) = read_record(cache, record).await? else {
        return Ok(false);
    };
    for (path, digest) in recorded {
        if path == CHECKOUT {
            if checkout_digest(workspace) != digest {
                tracing::debug!("output names another checkout");
                return Ok(false);
            }
            continue;
        }
        if current_digest(workspace, source_digest_cache, &path) != digest {
            tracing::debug!(path = %path, "discovered input changed");
            return Ok(false);
        }
    }
    Ok(true)
}

/// The key another process running `action` must share for this run to wait
/// for its result. The candidates are not in the action's key, so checkouts
/// that edited them differently would otherwise wait for a result they
/// cannot reuse.
pub(super) fn in_flight_key(context: &DeclaredActionContext<'_>, action: Digest) -> Digest {
    let Some(discovery) = context.input_discovery else {
        return action;
    };
    let mut key = action.to_hex();
    for candidate in &discovery.candidates {
        key.push('\0');
        key.push_str(candidate);
        key.push('\0');
        let digest = current_digest(context.workspace, context.source_digest_cache, candidate);
        key.push_str(&digest.to_hex());
    }
    Digest::of_bytes(key.as_bytes())
}

/// The keys of earlier results stored for `action`, newest first. The
/// candidates are not in an action's key, so runs that read different file
/// contents share one key; each result is also stored under a key of its own,
/// and this index lets reverting an edit reuse the result from before it.
pub(super) async fn variants(cache: &CacheProvider, action: &Digest) -> Vec<Digest> {
    let index = match cache
        .lookup_action_result_lazy(&variant_index_key(action))
        .await
    {
        Ok(Some(hit)) => hit.result,
        _ => return Vec::new(),
    };
    let Some(blob) = index.stdout else {
        return Vec::new();
    };
    match cache.get_blob(&blob).await {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// Store `result` under its own variant key and put that key first in the
/// index of `action`, keeping the most recent few.
pub(super) async fn remember(
    cache: &CacheProvider,
    action: &Digest,
    discovery: &DeclaredInputDiscovery,
    result: &ActionResult,
) -> Result<()> {
    let Some(record) = result.outputs.get(&discovery.record) else {
        return Ok(());
    };
    let variant = Digest::of_bytes(
        format!("struo.input_discovery.variant.v1\0{action}\0{record}").as_bytes(),
    );
    let store_keys = async {
        let mut keys = vec![variant];
        keys.extend(
            variants(cache, action)
                .await
                .into_iter()
                .filter(|key| *key != variant),
        );
        keys.truncate(VARIANTS);
        let bytes = serde_json::to_vec(&keys).context("encoding discovered-input variants")?;
        cache
            .put_blob(&bytes)
            .await
            .context("storing variant index")
    };
    let (stdout, ()) = tokio::try_join!(store_keys, async {
        cache
            .put_action_result(&variant, result)
            .await
            .context("storing a discovered-input variant")
    })?;
    let index = ActionResult {
        exit_code: 0,
        stdout: Some(stdout),
        stderr: None,
        outputs: BTreeMap::new(),
    };
    cache
        .put_action_result(&variant_index_key(action), &index)
        .await
        .context("storing variant index")
}

const VARIANTS: usize = 8;

fn variant_index_key(action: &Digest) -> Digest {
    Digest::of_bytes(format!("struo.input_discovery.variants.v1\0{action}").as_bytes())
}

/// Record what the command read into `result`, as the output `record`. A
/// result without that output describes no known version of its sources, so the
/// caller must not store it.
pub(super) async fn record(
    workspace: &Path,
    cache: &CacheProvider,
    source_digest_cache: Option<&SourceDigestCache>,
    cwd: Option<&str>,
    discovery: &DeclaredInputDiscovery,
    reading: &Reading,
    result: &mut ActionResult,
) -> Result<()> {
    let depfile = workspace_path(&discovery.depfile)?.resolve(workspace);
    let mut names_checkout = false;
    let mut reported = true;
    let paths = match std::fs::read_to_string(&depfile) {
        Ok(text) => {
            names_checkout = checkout::named(
                workspace,
                &depfile_environment(&text),
                result.outputs.keys().map(String::as_str),
            )?;
            let cwd = match cwd {
                Some(cwd) => workspace_path(cwd)?.resolve(workspace),
                None => workspace.to_path_buf(),
            };
            let canonical = std::fs::canonicalize(workspace).unwrap_or(workspace.to_path_buf());
            depfile_dependencies(&text)
                .into_iter()
                .filter_map(|path| workspace_relative(&cwd, workspace, &canonical, &path))
                .collect::<Vec<_>>()
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            reported = false;
            discovery.candidates.clone()
        }
        Err(error) => {
            return Err(error).with_context(|| format!("reading depfile `{}`", depfile.display()))
        }
    };
    let paths = paths
        .into_iter()
        .filter(|path| !path.starts_with(".struo/") && path != ".struo")
        .collect::<Vec<_>>();
    if let Some(path) = paths
        .iter()
        .find(|path| reading.missed_edit(workspace, source_digest_cache, path, reported))
    {
        tracing::info!(path = %path, "source changed while the command ran; not caching its result");
        return Ok(());
    }
    let mut recorded = paths
        .into_iter()
        .map(|path| {
            let digest = current_digest(workspace, source_digest_cache, &path);
            (path, digest)
        })
        .collect::<BTreeMap<_, _>>();
    if names_checkout {
        recorded.insert(CHECKOUT.to_string(), checkout_digest(workspace));
    }
    let bytes = serde_json::to_vec(&recorded).context("encoding discovered inputs")?;
    let path = workspace_path(&discovery.record)?.resolve(workspace);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating `{}`", parent.display()))?;
    }
    std::fs::write(&path, &bytes).with_context(|| format!("writing `{}`", path.display()))?;
    let digest = cache
        .put_blob(&bytes)
        .await
        .context("storing discovered inputs")?;
    result.outputs.insert(discovery.record.clone(), digest);
    Ok(())
}

/// Whether `result` may be stored: [`record`] leaves its output out when a
/// source changed while the command ran.
pub(super) fn cacheable(discovery: Option<&DeclaredInputDiscovery>, result: &ActionResult) -> bool {
    discovery.is_none_or(|discovery| result.outputs.contains_key(&discovery.record))
}

/// The files a cached record names, or `None` when its blob is gone.
pub(in crate::analysis) async fn recorded_paths(
    cache: &CacheProvider,
    record: &Digest,
) -> Result<Option<Vec<String>>> {
    let recorded = match read_record(cache, record).await {
        Err(error) if error.is_unavailable() => return Ok(None),
        recorded => recorded.context("reading discovered inputs")?,
    };
    Ok(recorded.map(|recorded| {
        recorded
            .into_keys()
            .filter(|path| path != CHECKOUT)
            .collect()
    }))
}

fn checkout_digest(workspace: &Path) -> Digest {
    Digest::of_bytes(struo_core::command_path(workspace).as_bytes())
}

/// The values of a depfile's `# env-dep:NAME=VALUE` comments, as rustc
/// writes them for each environment variable a crate read, with its escapes
/// of `\\`, `\n`, and `\r` undone.
fn depfile_environment(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim_start().strip_prefix("# env-dep:"))
        .filter_map(|dependency| dependency.split_once('=').map(|(_, value)| value))
        .map(|value| {
            let mut unescaped = String::with_capacity(value.len());
            let mut characters = value.chars();
            while let Some(character) = characters.next() {
                if character != '\\' {
                    unescaped.push(character);
                    continue;
                }
                match characters.next() {
                    Some('n') => unescaped.push('\n'),
                    Some('r') => unescaped.push('\r'),
                    Some(other) => unescaped.push(other),
                    None => unescaped.push('\\'),
                }
            }
            unescaped
        })
        .collect()
}

async fn read_record(
    cache: &CacheProvider,
    record: &Digest,
) -> struo_cas::Result<Option<BTreeMap<String, Digest>>> {
    let bytes = match cache.get_blob(record).await {
        Ok(bytes) => bytes,
        Err(error) if error.is_not_found() || error.is_corrupt() => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(serde_json::from_slice(&bytes).ok())
}

fn current_digest(
    workspace: &Path,
    source_digest_cache: Option<&SourceDigestCache>,
    path: &str,
) -> Digest {
    let digest = match source_digest_cache {
        Some(cache) => cache.digest(workspace, path),
        None => struo_core::digest_source_path(workspace, path),
    };
    digest.unwrap_or_else(|_| Digest::of_bytes(ABSENT))
}

fn workspace_path(path: &str) -> Result<WorkspacePath> {
    WorkspacePath::try_from(path).with_context(|| format!("invalid workspace path `{path}`"))
}

/// The prerequisites of every rule in a Make-syntax depfile, as compilers
/// write them: continuation lines joined, `\ ` and `$$` unescaped, and
/// comments such as rustc's `# env-dep:` lines skipped.
pub(super) fn depfile_dependencies(text: &str) -> Vec<String> {
    let joined = text.replace("\\\r\n", " ").replace("\\\n", " ");
    let mut dependencies = Vec::new();
    for line in joined.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let Some(separator) = rule_separator(line) else {
            continue;
        };
        let mut current = String::new();
        let mut characters = line[separator + 1..].chars().peekable();
        while let Some(character) = characters.next() {
            match character {
                '\\' if characters.peek() == Some(&' ') => {
                    current.push(' ');
                    characters.next();
                }
                '$' if characters.peek() == Some(&'$') => {
                    current.push('$');
                    characters.next();
                }
                ' ' | '\t' => {
                    if !current.is_empty() {
                        dependencies.push(std::mem::take(&mut current));
                    }
                }
                _ => current.push(character),
            }
        }
        if !current.is_empty() {
            dependencies.push(current);
        }
    }
    dependencies.sort();
    dependencies.dedup();
    dependencies
}

/// The `:` that ends a rule's targets: the first one followed by whitespace
/// or the end of the line, which skips a Windows drive letter.
fn rule_separator(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    (0..bytes.len()).find(|&index| {
        bytes[index] == b':'
            && (index > 0 && bytes[index - 1] != b'\\')
            && bytes.get(index + 1).is_none_or(u8::is_ascii_whitespace)
    })
}

fn workspace_relative(
    cwd: &Path,
    workspace: &Path,
    canonical: &Path,
    path: &str,
) -> Option<String> {
    let path = normalize(&cwd.join(path));
    let Ok(relative) = path
        .strip_prefix(workspace)
        .or_else(|_| path.strip_prefix(canonical))
    else {
        // A directory that holds the workspace holds this build's outputs, so
        // its content never settles.
        if workspace.starts_with(&path) || canonical.starts_with(&path) {
            return None;
        }
        return struo_core::repository_state_name(workspace, &path)
            .or_else(|| struo_core::outside_name(&path));
    };
    let text = relative.to_str()?.replace('\\', "/");
    (!text.is_empty()).then_some(text)
}

fn normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depfile_environment_undoes_rustc_escapes() {
        let depfile = "app.d: src/lib.rs\n\n# env-dep:CARGO_MANIFEST_DIR=C:\\\\ws\\\\pkg\n# env-dep:LINES=a\\nb\n# env-dep:UNSET\n";
        assert_eq!(depfile_environment(depfile), ["C:\\ws\\pkg", "a\nb"]);
    }

    #[test]
    fn depfiles_name_every_prerequisite_once() {
        let rustc = "target/libapp.rlib: src/lib.rs src/config/../../dev/example\\ file.toml \\\n  src/a.rs\n\nsrc/lib.rs:\n\n# env-dep:CARGO_PKG_NAME=app\n";
        assert_eq!(
            depfile_dependencies(rustc),
            [
                "src/a.rs",
                "src/config/../../dev/example file.toml",
                "src/lib.rs"
            ]
        );
        assert_eq!(
            depfile_dependencies("C:\\out\\app.d: C:\\src\\lib.rs\n"),
            ["C:\\src\\lib.rs"]
        );
        assert!(depfile_dependencies("build-script:\n").is_empty());
    }

    #[test]
    fn dependencies_resolve_to_workspace_paths() {
        let workspace = Path::new("/w");
        let resolve =
            |cwd: &str, path: &str| workspace_relative(Path::new(cwd), workspace, workspace, path);
        assert_eq!(
            resolve("/w", "src/config/../../dev/x.toml").as_deref(),
            Some("dev/x.toml")
        );
        assert_eq!(
            resolve("/w/crates/a", "../../proto").as_deref(),
            Some("proto")
        );
        assert_eq!(
            resolve("/w", "/usr/include/stdio.h").as_deref(),
            Some("/usr/include/stdio.h")
        );
        assert_ne!(resolve("/w", "/checkout").as_deref(), Some(CHECKOUT));
        assert_eq!(resolve("/w", "/w"), None);
        assert_eq!(resolve("/w", "/"), None);
    }
}
