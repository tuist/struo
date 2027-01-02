//! Build receipts shared by the checkouts on one machine.
//!
//! A receipt says a build is current as long as the watcher reports no change
//! in its own checkout. That says nothing about another checkout, which has
//! to load the graph and visit every target to find out that all of it is
//! cached. A shared receipt names the state it holds for by content instead:
//! every file in the workspace, and the commit checked out, because commands
//! can ask version control for it without declaring that they did.
//!
//! What a build learned from the host still has to hold, and is checked the
//! way a local receipt checks it. Commands are always asked again, since the
//! directory they run in is a different one.
//!
//! A build is not shared when the receipt cannot vouch for it elsewhere:
//! - an output holds the path of the checkout that built it;
//! - an output lies inside another, whose recorded content may predate it;
//! - the build read through a link that leaves the workspace.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{ResourcePool, SandboxMode, Xdg};
use struo_session::commands::change_tracker::{self, ChangePosition};

use super::{
    changed_environment, changed_host_paths, confirm_command_answers, executable_fingerprint,
    inherited_environment_changed, read_path, receipt_path, sandbox_key, tracked_change,
    BuildReceipt,
};
use crate::analysis::RecordedDigests;
use crate::verb::VerbRunRecord;

const SCHEMA: &str = "struo.shared-build-receipt.v2";
const MODE_ENV: &str = "STRUO_SHARED_BUILD_RECEIPTS";
/// Stands for the checkout in the directories commands ran in.
const WORKSPACE: &str = "{workspace}";
const MAX_FILES: usize = 100_000;
const MAX_BYTES: u64 = 512 * 1024 * 1024;
const MAX_RECEIPTS_PER_TARGET: usize = 32;

/// What this invocation does with shared receipts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Off,
    /// Restore from a shared receipt, and share what was built.
    On,
    /// A background run that shares the receipt the build before it wrote.
    Publish,
}

pub fn mode() -> Mode {
    if !cfg!(unix) || !change_tracker::tracker_enabled() {
        return Mode::Off;
    }
    match std::env::var(MODE_ENV).ok().as_deref() {
        Some("1") => Mode::On,
        Some("publish") => Mode::Publish,
        _ => Mode::Off,
    }
}

/// What a receipt is looked up by, besides the content of the workspace.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub workspace: &'a Path,
    pub target: &'a str,
    pub sandbox: SandboxMode,
    pub configuration_path_suffix: &'a str,
    pub configuration_digest: Digest,
}

#[derive(Deserialize, Serialize)]
struct SharedReceipt {
    schema: String,
    /// Every output on disk after the build, by content.
    outputs: BTreeMap<String, Digest>,
    receipt: JsonValue,
}

impl Request<'_> {
    fn directory(&self, xdg: &Xdg) -> Option<PathBuf> {
        let invoked_from = std::env::current_dir().ok()?;
        let invoked_from = invoked_from.strip_prefix(self.workspace).ok()?;
        let key = serde_json::to_vec(&(
            SCHEMA,
            self.target,
            sandbox_key(self.sandbox),
            self.configuration_path_suffix,
            self.configuration_digest,
            invoked_from,
        ))
        .ok()?;
        Some(
            xdg.cache_home
                .join("struo/build-receipts")
                .join(Digest::of_bytes(&key).to_hex()),
        )
    }
}

/// Run this invocation again without waiting for it.
///
/// After a build, that shares its receipt. After a restore, it runs the
/// ordinary build, which leaves the checkout as ready for the next edit as
/// if it had been built here.
pub fn continue_in_background(next: Mode) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        let value = if next == Mode::Publish {
            "publish"
        } else {
            "0"
        };
        let spawned = std::env::current_exe().and_then(|executable| {
            std::process::Command::new(executable)
                .args(std::env::args_os().skip(1))
                .env(MODE_ENV, value)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()
        });
        match spawned {
            Ok(child) => tracing::debug!(pid = child.id(), ?next, "continuing in the background"),
            Err(error) => tracing::debug!(%error, ?next, "could not continue in the background"),
        }
    }
    #[cfg(not(unix))]
    let _ = next;
}

/// Restore the build another checkout finished from the same content.
pub fn restore<'a>(
    request: Request<'a>,
    cache: &'a CacheProvider,
    xdg: &'a Xdg,
    resources: &'a std::sync::Arc<ResourcePool>,
) -> futures::future::BoxFuture<'a, Option<VerbRunRecord>> {
    Box::pin(async move {
        let directory = request.directory(xdg)?;
        if !directory.is_dir() {
            return None;
        }
        let source = source_state(request.workspace, resources).await?;
        let path = directory.join(format!("{source}.json"));
        let (shared, permit): (SharedReceipt, _) = read_path(&path, resources).await?;
        if shared.schema != SCHEMA {
            return None;
        }
        let receipt = localize(shared.receipt, request.workspace)?;
        let miss = if receipt.schema != super::SCHEMA {
            Some("schema")
        } else if receipt.executable_fingerprint != executable_fingerprint()? {
            Some("executable")
        } else if !changed_environment(&receipt.environment).is_empty()
            || inherited_environment_changed(&receipt)
        {
            Some("environment")
        } else if !changed_host_paths(request.workspace, &receipt).is_empty() {
            Some("host path")
        } else if confirm_command_answers(request.workspace, &receipt)
            .await
            .is_err()
        {
            Some("command answer")
        } else {
            None
        };
        if let Some(reason) = miss {
            tracing::debug!(
                target = request.target,
                reason,
                "shared build receipt does not hold"
            );
            return None;
        }
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: shared.outputs,
        };
        let digests = RecordedDigests::open(request.workspace);
        if let Err(error) = digests
            .materialize_outputs(&result, request.workspace, cache, None)
            .await
        {
            tracing::debug!(%error, target = request.target, "shared build could not be restored");
            return None;
        }
        digests.flush();
        let mut record = receipt.record;
        record.cache = "hit".to_string();
        if let Some(inventory) = &mut record.dependency_inventory {
            inventory.reservation = Some(permit);
        }
        tracing::debug!(
            target = request.target,
            outputs = result.outputs.len(),
            "restored a build another checkout shared"
        );
        Some(record)
    })
}

/// Share the receipt this checkout holds for the target, when it still
/// describes the files on disk.
pub fn publish<'a>(
    request: Request<'a>,
    cache: &'a CacheProvider,
    xdg: &'a Xdg,
    resources: &'a std::sync::Arc<ResourcePool>,
) -> futures::future::BoxFuture<'a, ()> {
    Box::pin(async move {
        match try_publish(request, cache, xdg, resources).await {
            Ok(()) => tracing::debug!(target = request.target, "shared build receipt"),
            Err(reason) => {
                tracing::debug!(target = request.target, reason, "build receipt not shared");
            }
        }
    })
}

async fn try_publish(
    request: Request<'_>,
    cache: &CacheProvider,
    xdg: &Xdg,
    resources: &std::sync::Arc<ResourcePool>,
) -> Result<(), &'static str> {
    let workspace = request.workspace;
    if workspace.canonicalize().ok().as_deref() != Some(workspace) {
        return Err("workspace is reached through a link");
    }
    let path = receipt_path(
        workspace,
        request.target,
        request.sandbox,
        request.configuration_path_suffix,
    );
    let (receipt, _): (BuildReceipt, _) = read_path(&path, resources)
        .await
        .ok_or("no local receipt")?;
    let mut outputs = receipt.selected.clone();
    for output in &receipt.record.outputs {
        if receipt.deferred.contains(output) {
            continue;
        }
        let digest = receipt
            .produced
            .get(output)
            .ok_or("output without a digest")?;
        outputs.insert(output.clone(), *digest);
    }
    if outputs.is_empty() {
        return Err("no outputs");
    }
    if nested(&outputs) {
        return Err("an output lies inside another");
    }
    for digest in outputs.values() {
        if !cache.has_local_blob(digest).await.unwrap_or(false) {
            return Err("output is not cached");
        }
    }
    let directory = request
        .directory(xdg)
        .ok_or("invoked outside the workspace")?;
    let source = source_state(workspace, resources)
        .await
        .ok_or("workspace cannot be described by content")?;
    let destination = directory.join(format!("{source}.json"));
    if destination.exists() {
        return Ok(());
    }
    if crate::analysis::outputs_hold_checkout(workspace, outputs.keys().map(String::as_str))
        .unwrap_or(true)
    {
        return Err("an output holds the checkout path");
    }
    // Nothing may have moved between the build and the description of the
    // files it read, or the description would name content it never saw.
    let snapshot = change_tracker::snapshot(workspace, xdg, &[], Some(&receipt.position))
        .await
        .ok_or("no filesystem tracker")?;
    if let Some(reason) = tracked_change(
        workspace,
        request.target,
        request.sandbox,
        &snapshot,
        &receipt,
    ) {
        return Err(reason);
    }
    let shared = SharedReceipt {
        schema: SCHEMA.to_string(),
        outputs,
        receipt: generalize(receipt, workspace)?,
    };
    std::fs::create_dir_all(&directory).map_err(|_| "cannot create the receipt directory")?;
    let mut file =
        tempfile::NamedTempFile::new_in(&directory).map_err(|_| "cannot write the receipt")?;
    serde_json::to_writer(&mut file, &shared).map_err(|_| "cannot write the receipt")?;
    file.persist(&destination)
        .map_err(|_| "cannot write the receipt")?;
    prune(&directory);
    Ok(())
}

/// Rewrite a receipt so it names nothing about the checkout that wrote it.
/// Paths inside the workspace are dropped: its content is what the shared
/// receipt is found by.
fn generalize(mut receipt: BuildReceipt, workspace: &Path) -> Result<JsonValue, &'static str> {
    let mut outside = BTreeMap::new();
    for (path, fingerprint) in std::mem::take(&mut receipt.host_paths) {
        match inside(workspace, Path::new(&path)) {
            Some(true) => {}
            Some(false) => {
                outside.insert(path, fingerprint);
            }
            None => return Err("a build input is workspace state"),
        }
    }
    let described = |containing: &Path| {
        outside.keys().any(|path| {
            Path::new(path)
                .canonicalize()
                .is_ok_and(|path| path == containing)
        })
    };
    if !outside
        .values()
        .flatten()
        .filter_map(|fingerprint| fingerprint.containing())
        .all(described)
    {
        return Err("a build input is described by a path in the workspace");
    }
    receipt.host_paths = outside;
    receipt.command_environments.clear();
    receipt.source_digests.clear();
    receipt.invocation_directory = PathBuf::new();
    receipt.position = ChangePosition {
        instance_id: String::new(),
        source_generation: 0,
        output_generation: 0,
    };
    let root = workspace.to_str().ok_or("workspace path is not UTF-8")?;
    let mut receipt = serde_json::to_value(receipt).map_err(|_| "receipt cannot be encoded")?;
    if let Some(entries) = answers(&mut receipt) {
        let mut unsupported = false;
        entries.retain_mut(|entry| {
            if entry.get("kind").and_then(JsonValue::as_str) == Some("read_dir") {
                let path = entry.get("path").and_then(JsonValue::as_str).unwrap_or("");
                match inside(workspace, Path::new(path)) {
                    Some(true) => return false,
                    Some(false) => {}
                    None => unsupported = true,
                }
            }
            if entry.get("cwd").and_then(JsonValue::as_str) == Some(root) {
                entry["cwd"] = WORKSPACE.into();
            }
            true
        });
        if unsupported {
            return Err("a build input is workspace state");
        }
    }
    if receipt.to_string().contains(root) {
        return Err("receipt names the checkout");
    }
    Ok(receipt)
}

fn localize(mut receipt: JsonValue, workspace: &Path) -> Option<BuildReceipt> {
    let root = workspace.to_str()?;
    for entry in answers(&mut receipt).into_iter().flatten() {
        if entry.get("cwd").and_then(JsonValue::as_str) == Some(WORKSPACE) {
            entry["cwd"] = root.into();
        }
    }
    serde_json::from_value(receipt).ok()
}

fn answers(receipt: &mut JsonValue) -> Option<&mut Vec<JsonValue>> {
    receipt
        .get_mut("host_answers")?
        .get_mut("entries")?
        .as_array_mut()
}

/// Whether the workspace's content decides what `path` holds: it is a source,
/// or build output made from the sources. `None` for the other state of the
/// workspace, which no source description covers.
fn inside(workspace: &Path, path: &Path) -> Option<bool> {
    let resolved;
    let path = if path.components().any(|part| part == Component::ParentDir) {
        resolved = path.canonicalize().ok()?;
        &resolved
    } else {
        path
    };
    let Ok(relative) = path.strip_prefix(workspace) else {
        return Some(false);
    };
    match relative.components().next() {
        Some(first) if is_state(first.as_os_str()) => {
            relative.starts_with(".struo/out").then_some(true)
        }
        _ => Some(true),
    }
}

fn is_state(name: &std::ffi::OsStr) -> bool {
    name == ".struo" || name == ".git"
}

fn nested(outputs: &BTreeMap<String, Digest>) -> bool {
    outputs.keys().any(|output| {
        Path::new(output)
            .ancestors()
            .skip(1)
            .filter_map(Path::to_str)
            .any(|parent| outputs.contains_key(parent))
    })
}

fn prune(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut receipts = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            Some((entry.metadata().ok()?.modified().ok()?, entry.path()))
        })
        .collect::<Vec<_>>();
    receipts.sort_by_key(|receipt| std::cmp::Reverse(receipt.0));
    for (_, path) in receipts.into_iter().skip(MAX_RECEIPTS_PER_TARGET) {
        let _ = std::fs::remove_file(path);
    }
}

/// Describe everything a build in `workspace` could have read from it, or
/// `None` when its content does not say.
async fn source_state(
    workspace: &Path,
    resources: &std::sync::Arc<ResourcePool>,
) -> Option<Digest> {
    let threads = resources.limits().max_parallel_actions().clamp(1, 16);
    let workspace = workspace.to_path_buf();
    tokio::task::spawn_blocking(move || {
        std::thread::scope(|scope| {
            let commit = scope.spawn(|| commit(&workspace));
            let tree = source_tree(&workspace, threads);
            let state = (tree?, commit.join().ok()??);
            Some(Digest::of_bytes(&serde_json::to_vec(&state).ok()?))
        })
    })
    .await
    .ok()?
}

/// The commit checked out, empty outside a repository or before the first
/// commit.
fn commit(workspace: &Path) -> Option<String> {
    if !workspace
        .ancestors()
        .any(|directory| directory.join(".git").exists())
    {
        return Some(String::new());
    }
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .current_dir(workspace)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    match output.status.code() {
        Some(0) => String::from_utf8(output.stdout).ok(),
        Some(1) => Some(String::new()),
        _ => None,
    }
}

fn source_tree(workspace: &Path, threads: usize) -> Option<Digest> {
    let mut entries = Vec::new();
    let mut files = Vec::new();
    let mut bytes = 0_u64;
    let walk = walkdir::WalkDir::new(workspace)
        .min_depth(1)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| entry.depth() != 1 || !is_state(entry.file_name()));
    for entry in walk {
        let entry = entry.ok()?;
        if entries.len() == MAX_FILES {
            return None;
        }
        let relative = entry.path().strip_prefix(workspace).ok()?.to_str()?;
        let kind = entry.file_type();
        let detail = if kind.is_dir() {
            "directory".to_string()
        } else if kind.is_symlink() {
            if !struo_core::symlink_resolves_inside(workspace, entry.path()) {
                return None;
            }
            format!("link:{}", std::fs::read_link(entry.path()).ok()?.to_str()?)
        } else if kind.is_file() {
            let metadata = std::fs::symlink_metadata(entry.path()).ok()?;
            bytes = bytes.checked_add(metadata.len())?;
            if bytes > MAX_BYTES {
                return None;
            }
            files.push(entry.path().to_path_buf());
            format!("file:{}", executable(&metadata))
        } else {
            return None;
        };
        entries.push((relative.to_string(), detail));
    }
    let digests = std::thread::scope(|scope| {
        let workers = files
            .chunks(files.len().div_ceil(threads).max(1))
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|path| digest_file(path))
                        .collect::<Option<Vec<_>>>()
                })
            })
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .map(|worker| worker.join().ok()?)
            .collect::<Option<Vec<_>>>()
    })?;
    Some(Digest::of_bytes(
        &serde_json::to_vec(&(entries, digests.concat())).ok()?,
    ))
}

#[cfg(unix)]
fn executable(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;

    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_metadata: &std::fs::Metadata) -> bool {
    false
}

fn digest_file(path: &Path) -> Option<Digest> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        match file.read(&mut buffer).ok()? {
            0 => return Some(Digest::from_bytes(*hasher.finalize().as_bytes())),
            read => hasher.update(&buffer[..read]),
        };
    }
}
