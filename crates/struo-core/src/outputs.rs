use std::collections::{BTreeMap, VecDeque};
use std::fs::OpenOptions;
use std::io::{BufWriter, Cursor, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fd_lock::RwLock;
use struo_cas::{ActionResult, CacheProvider, Digest};
use tokio::task::JoinSet;

use crate::directory_blob::{
    digest_atomic_directory_blob, digest_directory_blob, is_directory_blob,
    restore_directory_blob_from_reader, write_directory_blob_with_publication,
};
use crate::file_blob::{
    digest_file_blob, digest_large_file_blob, digest_raw_file, file_blob_header, file_blob_len,
    restore_file_blob_from_reader, write_file_blob, FILE_BLOB_MAGIC,
};
use crate::{Error, OutputSymlinkMode, Result, WorkspacePath};

const RESTORE_PREFETCH_CONCURRENCY: usize = 16;
// Remote snapshots must be restored privately and checked before publication.
// Their action-digest domain is separate from clients without this envelope.
pub(crate) const REMOTE_OUTPUT_MAGIC: &[u8] = b"struo.remote-output.v1\0";

mod commit;
mod confinement;
pub(crate) use confinement::validate_directory_ancestors;
mod legacy_hash;
mod prefetch;
mod streams;
pub(crate) use streams::restore as restore_streams;
mod reuse;
#[cfg(unix)]
mod shared;
#[cfg(unix)]
pub use shared::share_read_only_outputs;
mod small;
mod worker_slots;
use worker_slots::{WorkerSlot, WorkerSlots};

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
mod single;

#[cfg(all(test, any(target_os = "linux", target_vendor = "apple")))]
mod atomic_tests;

/// Materialize every cached output blob to its declared workspace path.
/// On cache hit this is what makes a downstream action see a file the
/// upstream action did not actually run on this machine.
pub(crate) fn restore<'a>(
    result: &'a ActionResult,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
) -> futures::future::BoxFuture<'a, Result<()>> {
    Box::pin(async move { restore_admitted(result, workspace_root, cache, None).await })
}

pub(crate) fn restore_admitted<'a>(
    result: &'a ActionResult,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    lease: Option<crate::ExecutionPermit>,
) -> futures::future::BoxFuture<'a, Result<()>> {
    Box::pin(async move {
        let work = Box::pin(restore_scoped(result, workspace_root, cache, lease.clone()));
        match lease {
            Some(lease) => crate::with_execution_permit(lease, work).await,
            None => work.await,
        }
    })
}

#[allow(clippy::too_many_lines)]
async fn restore_scoped(
    result: &ActionResult,
    workspace_root: &Path,
    cache: &CacheProvider,
    lease: Option<crate::ExecutionPermit>,
) -> Result<()> {
    if result.outputs.is_empty() {
        return Ok(());
    }
    for relative in result.outputs.keys() {
        confinement::validate_parent(workspace_root, relative)?;
    }
    let staging = std::sync::Arc::new(StagingDir::create(workspace_root)?);
    let mut prefetched = prefetch::restore(result, cache, &staging).await?;
    let limits = lease.as_ref().map_or_else(
        crate::RemoteIoLimits::default,
        crate::ExecutionPermit::io_limits,
    );
    let limits = crate::resource_scope::current().map_or(limits, |permit| {
        limits.for_memory(permit.request().memory_bytes)
    });
    let destinations: Vec<_> = result
        .outputs
        .keys()
        .map(|path| workspace_root.join(path))
        .collect();
    let mut git_snapshots = Vec::new();
    for output in &mut prefetched {
        if output
            .blob
            .starts_with(crate::execute::git::snapshot::MAGIC)
            .map_err(|source| Error::RestoreOutput {
                path: output.rel.clone(),
                source,
            })?
        {
            let origins = output
                .blob
                .inspect(|reader| {
                    crate::execute::git::snapshot::validate(&destinations, reader, limits)
                })
                .map_err(|source| Error::RestoreOutput {
                    path: output.rel.clone(),
                    source,
                })??;
            git_snapshots.push((
                workspace_root.join(&output.rel),
                output.digest,
                crate::execute::git::snapshot::header(&origins)?,
            ));
        }
    }
    // Only the blob holds the origins that its digest covers, so callers that
    // look at the tree alone cannot tell that it is already the right one.
    if git_snapshots.len() == prefetched.len() {
        let unchanged =
            tokio::task::spawn_blocking(crate::resource_scope::owned_blocking(move || {
                git_snapshots.iter().all(|(path, digest, header)| {
                    digest_atomic_directory_blob(header, path).is_ok_and(|found| found == *digest)
                })
            }))
            .await
            .map_err(|source| Error::RestoreOutput {
                path: "source snapshot validation".to_string(),
                source: std::io::Error::other(source.to_string()),
            })?;
        if unchanged {
            return Ok(());
        }
    }
    // Classify before inspecting existing outputs: hashing a remote link on
    // the coordinator could read data that the action never declared.
    if prefetch::has_remote_outputs(&mut prefetched)? {
        return crate::remote::restore_output_snapshots(prefetched, workspace_root, lease).await;
    }
    let mut atomic_snapshots = false;
    for output in &mut prefetched {
        if output
            .blob
            .starts_with(crate::directory_blob::ATOMIC_DIRECTORY_BLOB_MAGIC)
            .map_err(|source| Error::RestoreOutput {
                path: output.rel.clone(),
                source,
            })?
            || output
                .blob
                .starts_with(crate::execute::git::snapshot::MAGIC)
                .map_err(|source| Error::RestoreOutput {
                    path: output.rel.clone(),
                    source,
                })?
        {
            atomic_snapshots = true;
            break;
        }
    }
    // A legacy ancestor snapshot could otherwise hash through an atomic subtree.
    let outputs = if atomic_snapshots {
        result.clone()
    } else {
        outputs_needing_restore(result, workspace_root).await?
    };
    if outputs.outputs.is_empty() {
        return Ok(());
    }
    prefetched.retain(|output| outputs.outputs.contains_key(&output.rel));
    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    if let Some(permit) = crate::resource_scope::current().filter(|_| prefetched.len() == 1) {
        return single::restore(
            prefetched.pop().expect("single prefetched output"),
            workspace_root,
            std::sync::Arc::clone(&staging),
            permit,
        )
        .await;
    }
    commit::run(|| {
        with_output_lock(workspace_root, || {
            for output in prefetched {
                let PrefetchedOutput { rel, digest, blob } = output;
                confinement::validate_parent(workspace_root, &rel)?;
                let abs = workspace_root.join(&rel);
                if !atomic_snapshots && existing_output_matches_digest(&abs, digest) {
                    continue;
                }
                match blob {
                    RestoredBlob::ReadyFile { file, mode } => {
                        crate::restore_file::publish_prepared(&abs, file, mode).map_err(
                            |source| Error::RestoreOutput {
                                path: rel.clone(),
                                source,
                            },
                        )?;
                    }
                    RestoredBlob::Staged(blob) => {
                        restore_prefetched_output(&rel, &abs, blob.into_reader()?, false, limits)?;
                    }
                }
            }
            Ok(())
        })
    })
}

/// Serializes this process's holders of the output restore lock.
///
/// The file lock only excludes other processes well: a holder in this
/// process can only be waited for by polling it. Queueing here first hands
/// the lock over as soon as it is released, so only contention with other
/// processes polls.
pub(crate) fn output_restore_gate() -> std::sync::MutexGuard<'static, ()> {
    static GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GATE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn with_output_lock<T>(
    workspace_root: &Path,
    operation: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let mut lock = output_restore_lock(workspace_root)?;
    let _gate = output_restore_gate();
    let started = std::time::Instant::now();
    loop {
        match lock.try_write() {
            Ok(_guard) => return operation(),
            Err(source)
                if source.kind() == std::io::ErrorKind::WouldBlock
                    && started.elapsed() < std::time::Duration::from_secs(30) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(source) => {
                return Err(Error::RestoreOutput {
                    path: output_restore_lock_path(workspace_root)
                        .display()
                        .to_string(),
                    source,
                })
            }
        }
    }
}

fn output_restore_lock(workspace_root: &Path) -> Result<RwLock<std::fs::File>> {
    confinement::validate_parent(workspace_root, ".struo/locks/output-restore.lock")?;
    let path = output_restore_lock_path(workspace_root);
    if std::fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(Error::RestoreOutput {
            path: ".struo/locks/output-restore.lock".to_string(),
            source: std::io::Error::other("output restore lock is a symbolic link"),
        });
    }
    let parent = path.parent().expect("output restore lock has a parent");
    std::fs::create_dir_all(parent).map_err(|source| Error::RestoreOutput {
        path: parent.display().to_string(),
        source,
    })?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|source| Error::RestoreOutput {
            path: path.display().to_string(),
            source,
        })?;
    Ok(RwLock::new(file))
}

fn output_restore_lock_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".struo/locks/output-restore.lock")
}

pub(crate) fn restore_prefetched_output(
    rel: &str,
    abs: &Path,
    mut blob: impl Read + Seek,
    private: bool,
    limits: crate::RemoteIoLimits,
) -> Result<()> {
    let offset = if private {
        let mut magic = Vec::new();
        (&mut blob)
            .take(REMOTE_OUTPUT_MAGIC.len() as u64)
            .read_to_end(&mut magic)
            .map_err(|source| Error::RestoreOutput {
                path: rel.into(),
                source,
            })?;
        // A target outcome can combine local copy actions and remote commands.
        if magic == REMOTE_OUTPUT_MAGIC {
            REMOTE_OUTPUT_MAGIC.len() as u64
        } else {
            0
        }
    } else {
        0
    };
    blob.seek(std::io::SeekFrom::Start(offset))
        .map_err(|source| Error::RestoreOutput {
            path: rel.into(),
            source,
        })?;
    let mut prefix = [0_u8; 32];
    let mut read = 0;
    while read < prefix.len() {
        match blob.read(&mut prefix[read..]) {
            Ok(0) => break,
            Ok(count) => read += count,
            Err(source) => {
                return Err(Error::RestoreOutput {
                    path: rel.to_string(),
                    source,
                });
            }
        }
    }
    blob.seek(std::io::SeekFrom::Start(offset))
        .map_err(|source| Error::RestoreOutput {
            path: rel.to_string(),
            source,
        })?;
    if prefix[..read].starts_with(crate::execute::git::snapshot::MAGIC) {
        return crate::execute::git::snapshot::restore(rel, abs, blob, limits);
    }
    if is_directory_blob(&prefix[..read]) {
        if private {
            return crate::directory_blob::restore_remote_directory_blob_from_reader(
                rel, abs, blob,
            );
        }
        return restore_directory_blob_from_reader(rel, abs, blob);
    }
    if prefix[..read].starts_with(FILE_BLOB_MAGIC) {
        return restore_file_blob_from_reader(rel, abs, blob);
    }
    restore_legacy_file(rel, abs, blob)
}

async fn outputs_needing_restore(
    result: &ActionResult,
    workspace_root: &Path,
) -> Result<ActionResult> {
    let mut pending = result
        .outputs
        .iter()
        .map(|(path, digest)| (path.clone(), *digest))
        .collect::<VecDeque<_>>();
    let limit = crate::resource_scope::current().map_or(RESTORE_PREFETCH_CONCURRENCY, |owner| {
        usize::try_from(owner.request().memory_bytes / (1024 * 1024))
            .unwrap_or(usize::MAX)
            .clamp(1, RESTORE_PREFETCH_CONCURRENCY)
    });
    let mut slots = WorkerSlots::new(pending.len().min(limit));
    let mut tasks = JoinSet::new();
    while let Some(slot) = slots.take() {
        let (path, digest) = pending.pop_front().expect("available validation slot");
        spawn_output_validation(&mut tasks, workspace_root, path, digest, slot);
    }
    let mut outputs = BTreeMap::new();
    while let Some(joined) = tasks.join_next().await {
        let (slot, path, digest, matches) = joined.map_err(|source| Error::RestoreOutput {
            path: "cached output validation".to_string(),
            source: std::io::Error::other(source.to_string()),
        })?;
        if !matches {
            outputs.insert(path, digest);
        }
        if let Some((path, digest)) = pending.pop_front() {
            slots.release(slot);
            spawn_output_validation(
                &mut tasks,
                workspace_root,
                path,
                digest,
                slots.take().expect("completed validation slot"),
            );
        } else {
            slots.retire(slot);
        }
    }
    for (path, digest) in &result.outputs {
        let mut candidate = path.as_str();
        while let Some((parent, _)) = candidate.rsplit_once('/') {
            if outputs.contains_key(parent) {
                outputs.insert(path.clone(), *digest);
                break;
            }
            candidate = parent;
        }
    }
    Ok(ActionResult {
        exit_code: result.exit_code,
        stdout: result.stdout,
        stderr: result.stderr,
        outputs,
    })
}

fn spawn_output_validation(
    tasks: &mut JoinSet<(usize, String, Digest, bool)>,
    workspace_root: &Path,
    path: String,
    digest: Digest,
    slot: WorkerSlot,
) {
    let absolute = workspace_root.join(&path);
    tasks.spawn_blocking(crate::resource_scope::owned_blocking(move || {
        let matches =
            existing_output_matches_digest_owned(&absolute, digest, slot.owner.as_deref());
        (slot.index, path, digest, matches)
    }));
}

/// Whether the output already on disk at `path` is the one `expected` names.
pub fn existing_output_matches_digest(path: &Path, expected: Digest) -> bool {
    let owner = crate::resource_scope::current();
    existing_output_matches_digest_owned(path, expected, owner.as_deref())
}

/// Verify a captured directory without reading content through its symlinks.
pub fn existing_directory_output_matches_digest(path: &Path, expected: Digest) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
        && (digest_directory_blob(path, OutputSymlinkMode::Preserve)
            .is_ok_and(|digest| digest == expected)
            || digest_atomic_directory_blob(&[], path).is_ok_and(|digest| digest == expected))
}

fn existing_output_matches_digest_owned(
    path: &Path,
    expected: Digest,
    owner: Option<&crate::ResourcePermit>,
) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if metadata.is_dir() {
        // The capture symlink mode is not carried in the cached
        // `ActionResult`, so we cannot know which mode produced `expected`.
        // The two modes only differ for directories containing symlinks that
        // point outside the tree; for everything else they hash identically.
        // Accept a match under either mode so the "already on disk, skip
        // restore" optimization is not silently defeated for such outputs.
        // The default mode is tried first, so unchanged directories captured
        // the usual way match on the first hash.
        return [OutputSymlinkMode::default(), OutputSymlinkMode::Preserve]
            .into_iter()
            .any(|mode| digest_directory_blob(path, mode).is_ok_and(|digest| digest == expected))
            || digest_atomic_directory_blob(&[], path).is_ok_and(|digest| digest == expected);
    }
    if !metadata.is_file() {
        return false;
    }
    if metadata.len() >= 1024 * 1024 {
        if let Some(extra) = owner.and_then(crate::ResourcePermit::try_additional_default) {
            let metadata = &metadata;
            let stop = std::sync::atomic::AtomicBool::new(false);
            let cancel = &stop;
            return std::thread::scope(|scope| {
                let raw = std::thread::Builder::new()
                    .name("struo-output-hash".to_string())
                    .spawn_scoped(scope, move || {
                        let _extra = extra;
                        legacy_hash::digest_file(path, metadata, cancel)
                            .is_ok_and(|digest| digest == expected)
                    });
                let modern =
                    digest_file_blob(path, metadata).is_ok_and(|digest| digest == expected);
                if modern {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                match raw {
                    Ok(raw) => {
                        let legacy = raw
                            .join()
                            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                        modern || legacy
                    }
                    Err(error) => {
                        tracing::debug!(%error, "output hash worker unavailable; validating serially");
                        modern
                            || digest_raw_file(path, metadata)
                                .is_ok_and(|digest| digest == expected)
                    }
                }
            });
        }
    }
    digest_file_blob(path, &metadata).is_ok_and(|digest| digest == expected)
        || digest_raw_file(path, &metadata).is_ok_and(|digest| digest == expected)
}

/// Store a regular-file output in the local tier using the fast local capture
/// path (raw for small files, multi-threaded fast zstd for large files >= 2 MiB),
/// returning `None` for anything else. The digest matches
/// [`digest_output_file`] and ordinary capture.
pub fn capture_output_file_uncompressed<'a>(
    output: &'a WorkspacePath,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    lease: &'a crate::ExecutionPermit,
) -> futures::future::BoxFuture<'a, Result<Option<Digest>>> {
    Box::pin(async move {
        capture_output_file_uncompressed_with_workers(output, workspace_root, cache, lease, 8).await
    })
}

/// Like [`capture_output_file_uncompressed`], capping compression threads to
/// `max_workers` so background captures overlapped with active downstream
/// compilation do not starve compiler threads. Extra workers borrow available
/// CPU and memory reservations without waiting or evicting cache entries.
pub fn capture_output_file_uncompressed_with_workers<'a>(
    output: &'a WorkspacePath,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    lease: &'a crate::ExecutionPermit,
    max_workers: usize,
) -> futures::future::BoxFuture<'a, Result<Option<Digest>>> {
    Box::pin(async move {
        let abs = output.resolve(workspace_root);
        let cap = max_workers.max(1);
        let work = async move {
            let metadata = tokio::fs::symlink_metadata(&abs)
                .await
                .map_err(|source| output_metadata_error(output, source))?;
            if !metadata.is_file() {
                return Ok(None);
            }
            let guard = crate::resource_scope::current();
            // Keep one slot for the reader/hash pipeline alongside the codec.
            let wanted = if cap > 1 && metadata.len() >= 2 * 1024 * 1024 {
                cap.saturating_add(1)
            } else {
                0
            };
            let (slots, extra_workers) = borrow_slots(guard.as_deref(), lease, wanted);
            let workers = u32::try_from(slots.saturating_sub(1).clamp(1, cap)).unwrap_or(1);
            tracing::debug!(
                output_bytes = metadata.len(),
                workers,
                additional_reservations = extra_workers.len(),
                "capturing local output with budgeted compression"
            );
            let digest = cache
                .local_tier()
                .put_prefixed_file_fast_sized(
                    (guard, extra_workers),
                    abs,
                    file_blob_header(&metadata).to_vec(),
                    metadata.len(),
                    workers,
                )
                .await?;
            Ok(Some(digest))
        };
        crate::with_execution_permit(lease.clone(), work).await
    })
}

/// The processor slots `lease` holds, topped up to `wanted` with reservations
/// that are free right now. The caller's own thread counts as one even when the
/// command gave its slots back.
fn borrow_slots(
    base: Option<&crate::ResourcePermit>,
    lease: &crate::ExecutionPermit,
    wanted: usize,
) -> (usize, Vec<crate::ResourcePermit>) {
    let mut slots = lease.held_cpu_slots().max(1);
    let mut extra = Vec::new();
    while slots < wanted {
        let Some(more) = base
            .and_then(crate::ResourcePermit::try_additional_default_without_eviction)
            .filter(|more| more.request().memory_bytes >= 32 * 1024 * 1024)
        else {
            break;
        };
        slots += more.request().cpu_slots;
        extra.push(more);
    }
    (slots, extra)
}

/// Digest a large regular-file output and leave storing it to the warm-up that
/// follows this build. Until then only the workspace holds the file, so losing
/// it there means producing it again.
///
/// Returns `None` when the caller has to store the output itself.
pub fn store_output_later<'a>(
    output: &'a WorkspacePath,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    lease: &'a crate::ExecutionPermit,
) -> futures::future::BoxFuture<'a, Result<Option<Digest>>> {
    // Storing a smaller file takes too little time to notice.
    const LARGE: u64 = 64 * 1024 * 1024;
    const MAX_WORKERS: usize = 8;

    Box::pin(async move {
        if !crate::local_state::warm_up_follows() {
            return Ok(None);
        }
        let path = output.resolve(workspace_root);
        let metadata = tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|source| output_metadata_error(output, source))?;
        if !metadata.is_file() || metadata.len() < LARGE {
            return Ok(None);
        }
        let started = std::time::Instant::now();
        let hashed = metadata.clone();
        let hash = async {
            let guard = crate::resource_scope::current();
            let (slots, extra) = borrow_slots(guard.as_deref(), lease, MAX_WORKERS);
            lease
                .run_blocking(move || {
                    let _extra = extra;
                    digest_large_file_blob(&path, &hashed, slots.min(MAX_WORKERS))
                })
                .await
        };
        let digest = crate::with_execution_permit(lease.clone(), hash)
            .await
            .map_err(std::io::Error::other)
            .and_then(|digest| digest)
            .map_err(|source| output_metadata_error(output, source))?;
        if !matches!(cache.has_local_blob(&digest).await, Ok(true)) {
            if let Err(error) =
                crate::local_state::request_store(workspace_root, output.as_str(), &metadata)
            {
                tracing::debug!(error = %format!("{error:#}"), "could not leave an output to store");
                return Ok(None);
            }
        }
        tracing::debug!(
            path = output.as_str(),
            output_bytes = metadata.len(),
            duration_ms = started.elapsed().as_millis(),
            "left a local output to store later"
        );
        Ok(Some(digest))
    })
}

/// Digest a regular file using the local output encoding, without storing it.
/// Symlinks and directory trees have no file digest.
pub fn digest_output_file(path: &Path) -> Result<Option<Digest>> {
    let read = || -> std::io::Result<Option<Digest>> {
        let metadata = std::fs::symlink_metadata(path)?;
        metadata
            .is_file()
            .then(|| digest_file_blob(path, &metadata))
            .transpose()
    };
    read().map_err(|source| Error::ReadOutput {
        path: path.display().to_string(),
        source,
    })
}

pub(crate) enum RestoredBlob {
    Staged(struo_cas::StagedBlob),
    ReadyFile {
        file: tempfile::NamedTempFile,
        mode: u32,
    },
}

impl RestoredBlob {
    pub(crate) fn starts_with(&mut self, prefix: &[u8]) -> std::io::Result<bool> {
        match self {
            Self::Staged(blob) => blob.starts_with(prefix),
            Self::ReadyFile { .. } => {
                Ok(FILE_BLOB_MAGIC.starts_with(prefix) && prefix.len() <= FILE_BLOB_MAGIC.len())
            }
        }
    }

    pub(crate) fn inspect<T>(
        &mut self,
        inspect: impl FnOnce(&mut dyn Read) -> T,
    ) -> std::io::Result<T> {
        match self {
            Self::Staged(blob) => blob.inspect(inspect),
            Self::ReadyFile { file, mode } => {
                let mut header = Vec::with_capacity(FILE_BLOB_MAGIC.len() + 4);
                header.extend_from_slice(FILE_BLOB_MAGIC);
                header.extend_from_slice(&mode.to_le_bytes());
                file.as_file_mut().rewind()?;
                let mut chained = Cursor::new(header).chain(file.as_file_mut());
                let result = inspect(&mut chained);
                file.as_file_mut().rewind()?;
                Ok(result)
            }
        }
    }

    pub(crate) fn into_reader(self) -> Result<struo_cas::StagedBlobReader> {
        match self {
            Self::Staged(blob) => Ok(blob.into_reader()?),
            Self::ReadyFile { mut file, mode } => {
                let parent = file
                    .path()
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();
                let mut rebuilt = tempfile::Builder::new()
                    .prefix(".struo-rebuilt-")
                    .tempfile_in(&parent)
                    .map_err(|source| Error::RestoreOutput {
                        path: parent.display().to_string(),
                        source,
                    })?;
                let mut header = Vec::with_capacity(FILE_BLOB_MAGIC.len() + 4);
                header.extend_from_slice(FILE_BLOB_MAGIC);
                header.extend_from_slice(&mode.to_le_bytes());
                rebuilt
                    .write_all(&header)
                    .and_then(|()| {
                        file.as_file_mut().rewind()?;
                        std::io::copy(file.as_file_mut(), &mut rebuilt)?;
                        rebuilt.flush()
                    })
                    .map_err(|source| Error::RestoreOutput {
                        path: parent.display().to_string(),
                        source,
                    })?;
                Ok(
                    struo_cas::StagedBlob::from_verified_temp(rebuilt.into_temp_path())
                        .into_reader()?,
                )
            }
        }
    }
}

pub(crate) struct PrefetchedOutput {
    pub(crate) rel: String,
    pub(crate) digest: Digest,
    pub(crate) blob: RestoredBlob,
}

struct StagingDir {
    path: PathBuf,
}

impl StagingDir {
    fn create(workspace_root: &Path) -> Result<Self> {
        confinement::validate_parent(workspace_root, ".struo/tmp/restore")?;
        let parent = workspace_root.join(".struo/tmp");
        std::fs::create_dir_all(&parent).map_err(|source| Error::RestoreOutput {
            path: parent.display().to_string(),
            source,
        })?;
        for attempt in 0..100 {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = parent.join(format!("restore-{}-{nanos}-{attempt}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(source) => {
                    return Err(Error::RestoreOutput {
                        path: path.display().to_string(),
                        source,
                    });
                }
            }
        }
        Err(Error::RestoreOutput {
            path: parent.display().to_string(),
            source: std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "could not allocate unique restore staging directory",
            ),
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn restore_legacy_file(rel: &str, abs: &Path, blob: impl Read) -> Result<()> {
    crate::restore_file::restore(abs, blob, 0o755, None).map_err(|source| Error::RestoreOutput {
        path: rel.to_string(),
        source,
    })
}

/// Hash and store every declared output in the CAS, returning the
/// (path -> digest) map that goes into the cached `ActionResult`.
#[cfg(test)]
pub(crate) fn capture<'a>(
    outputs: &'a [WorkspacePath],
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    symlink_mode: OutputSymlinkMode,
) -> futures::future::BoxFuture<'a, Result<BTreeMap<String, Digest>>> {
    Box::pin(
        async move { capture_admitted(outputs, workspace_root, cache, symlink_mode, None).await },
    )
}

pub fn capture_admitted<'a>(
    outputs: &'a [WorkspacePath],
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    symlink_mode: OutputSymlinkMode,
    lease: Option<&'a crate::ExecutionPermit>,
) -> futures::future::BoxFuture<'a, Result<BTreeMap<String, Digest>>> {
    Box::pin(async move {
        let work = Box::pin(capture_scoped(
            outputs,
            workspace_root,
            cache,
            symlink_mode,
            false,
            false,
            &[],
            None,
        ));
        match lease {
            Some(lease) => crate::with_execution_permit(lease.clone(), work).await,
            None => work.await,
        }
    })
}

pub(crate) fn capture_atomic_directories_admitted<'a>(
    outputs: &'a [WorkspacePath],
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    lease: Option<&'a crate::ExecutionPermit>,
) -> futures::future::BoxFuture<'a, Result<BTreeMap<String, Digest>>> {
    Box::pin(async move {
        capture_prefixed_directories_admitted(outputs, workspace_root, cache, lease, &[]).await
    })
}

pub(crate) fn capture_prefixed_directories_admitted<'a>(
    outputs: &'a [WorkspacePath],
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    lease: Option<&'a crate::ExecutionPermit>,
    prefix: &'a [u8],
) -> futures::future::BoxFuture<'a, Result<BTreeMap<String, Digest>>> {
    Box::pin(async move {
        let work = capture_scoped(
            outputs,
            workspace_root,
            cache,
            OutputSymlinkMode::Preserve,
            false,
            true,
            prefix,
            None,
        );
        match lease {
            Some(lease) => crate::with_execution_permit(lease.clone(), work).await,
            None => work.await,
        }
    })
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
async fn capture_scoped(
    outputs: &[WorkspacePath],
    workspace_root: &Path,
    cache: &CacheProvider,
    symlink_mode: OutputSymlinkMode,
    remote: bool,
    atomic: bool,
    prefix: &[u8],
    owner: Option<std::sync::Arc<dyn Send + Sync>>,
) -> Result<BTreeMap<String, Digest>> {
    // Store locally first and mirror every output together: one remote
    // round trip per output dominated actions with hundreds of files.
    let remote_cache = cache;
    let local = cache.local_tier();
    let cache = &local;
    let header_len = if remote { REMOTE_OUTPUT_MAGIC.len() } else { 0 };
    let mut captured = BTreeMap::new();
    let mut remaining = outputs;
    while let Some(rel) = remaining.first() {
        let started = std::time::Instant::now();
        let abs = rel.resolve(workspace_root);
        let metadata = tokio::fs::metadata(&abs)
            .await
            .map_err(|source| output_metadata_error(rel, source))?;
        if !atomic && prefix.is_empty() && small::eligible(&metadata) {
            let digests = small::capture(
                cache,
                workspace_root,
                remaining,
                (abs, metadata),
                remote,
                owner.clone(),
            )
            .await?;
            let (batch, rest) = remaining.split_at(digests.len());
            tracing::debug!(
                outputs = batch.len(),
                duration_ms = started.elapsed().as_millis(),
                "captured action output locally"
            );
            captured.extend(
                batch
                    .iter()
                    .zip(digests)
                    .map(|(path, digest)| (path.as_str().to_string(), digest)),
            );
            remaining = rest;
            continue;
        }
        remaining = &remaining[1..];
        if atomic && !metadata.is_dir() {
            return Err(Error::InvalidDirectoryOutput {
                path: rel.as_str().to_string(),
                message: "atomic directory capture requires a directory".to_string(),
            });
        }
        let expected =
            file_blob_len(&metadata).and_then(|size| size.checked_add(header_len as u64));
        let guard = crate::resource_scope::current();
        let reused = if prefix.is_empty() {
            reuse::file(&abs, &metadata, cache, remote, owner.clone()).await?
        } else {
            None
        };
        let digest = if let Some(digest) = reused {
            digest
        } else if guard.is_some() || owner.is_some() || metadata.is_dir() {
            let prefix = prefix.to_owned();
            // Directory outputs are stored as content-defined chunks, so one
            // that repeats most of an earlier output adds only what changed.
            // Large files keep parallel compression instead.
            let chunked = metadata.is_dir();
            let large_file = metadata.is_file() && metadata.len() >= 32 * 1024 * 1024;
            let produce = move |mut writer: &mut dyn Write| {
                #[cfg(test)]
                producer_tests::before_capture(&abs);
                writer.write_all(&prefix)?;
                if remote {
                    writer.write_all(REMOTE_OUTPUT_MAGIC)?;
                }
                if metadata.is_dir() {
                    write_directory_blob_with_publication(&abs, symlink_mode, &mut writer, atomic)
                } else {
                    write_file_blob(&abs, &metadata, &mut writer)
                }
            };
            if chunked {
                cache
                    .put_produced_chunked((guard, owner.clone()), expected, produce)
                    .await?
            } else if let Some(extra) = guard
                .as_ref()
                .and_then(|guard| guard.try_additional_default())
            {
                if let Some((size, second)) = expected
                    .filter(|size| *size >= 8 * 1024 * 1024)
                    .filter(|_| {
                        guard
                            .as_ref()
                            .is_some_and(|base| base.request().cpu_slots >= 1)
                    })
                    .filter(|_| extra.request().memory_bytes >= 32 * 1024 * 1024)
                    .and_then(|size| extra.try_additional_default().map(|second| (size, second)))
                {
                    let third = large_file
                        .then(|| second.try_additional_default_without_eviction())
                        .flatten();
                    let third_worker = third.is_some();
                    tracing::trace!(
                        output_bytes = size,
                        workers = 2 + u32::from(third_worker),
                        "using parallel CAS compression"
                    );
                    cache
                        .put_produced_parallel_sized_with_extra(
                            (guard, extra, second, third, owner.clone()),
                            size,
                            third_worker,
                            produce,
                        )
                        .await?
                } else {
                    cache
                        .put_produced_pipelined_sized(
                            (guard, extra, owner.clone()),
                            expected,
                            produce,
                        )
                        .await?
                }
            } else {
                cache
                    .put_produced_sized((guard, owner.clone()), expected, produce)
                    .await?
            }
        } else if metadata.is_dir() {
            let staging = StagingDir::create(workspace_root)?;
            let blob_path = staging.path().join("directory.blob");
            let output_path = blob_path.clone();
            let logical_path = rel.as_str().to_string();
            tokio::task::spawn_blocking({
                let abs = abs.clone();
                let prefix = prefix.to_owned();
                move || {
                    let file = std::fs::File::create(&output_path)?;
                    let mut writer = BufWriter::new(file);
                    writer.write_all(&prefix)?;
                    if remote {
                        writer.write_all(REMOTE_OUTPUT_MAGIC)?;
                    }
                    write_directory_blob_with_publication(&abs, symlink_mode, &mut writer, atomic)?;
                    writer.flush()
                }
            })
            .await
            .map_err(|source| Error::ReadOutput {
                path: logical_path.clone(),
                source: std::io::Error::other(source.to_string()),
            })?
            .map_err(|source| Error::ReadOutput {
                path: logical_path,
                source,
            })?;
            let file =
                tokio::fs::File::open(&blob_path)
                    .await
                    .map_err(|source| Error::ReadOutput {
                        path: rel.as_str().to_string(),
                        source,
                    })?;
            cache.put_stream(file).await?
        } else {
            let mut header = if remote {
                REMOTE_OUTPUT_MAGIC.to_vec()
            } else {
                Vec::new()
            };
            header.extend(file_blob_header(&metadata));
            let header = Cursor::new(header);
            let file = tokio::fs::File::open(&abs)
                .await
                .map_err(|source| Error::ReadOutput {
                    path: rel.as_str().to_string(),
                    source,
                })?;
            cache
                .put_stream_sized(tokio::io::AsyncReadExt::chain(header, file), expected)
                .await?
        };
        tracing::debug!(
            path = rel.as_str(),
            %digest,
            duration_ms = started.elapsed().as_millis(),
            "captured action output locally"
        );
        captured.insert(rel.as_str().to_string(), digest);
    }
    let digests = captured.values().copied().collect::<Vec<_>>();
    let started = std::time::Instant::now();
    remote_cache.publish_blobs(&digests).await?;
    tracing::debug!(
        outputs = digests.len(),
        duration_ms = started.elapsed().as_millis(),
        "published action output blobs"
    );
    Ok(captured)
}

fn output_metadata_error(path: &WorkspacePath, source: std::io::Error) -> Error {
    let path = path.as_str().to_string();
    if source.kind() == std::io::ErrorKind::NotFound {
        Error::MissingOutput { path, stderr: None }
    } else {
        Error::ReadOutput { path, source }
    }
}

pub(crate) fn capture_remote<'a>(
    outputs: &'a [WorkspacePath],
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
) -> futures::future::BoxFuture<'a, Result<BTreeMap<String, Digest>>> {
    Box::pin(async move {
        capture_scoped(
            outputs,
            workspace_root,
            cache,
            OutputSymlinkMode::Preserve,
            true,
            false,
            &[],
            None,
        )
        .await
    })
}

pub(crate) fn capture_remote_owned<'a>(
    outputs: &'a [WorkspacePath],
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    owner: std::sync::Arc<dyn Send + Sync>,
) -> futures::future::BoxFuture<'a, Result<BTreeMap<String, Digest>>> {
    Box::pin(async move {
        capture_scoped(
            outputs,
            workspace_root,
            cache,
            OutputSymlinkMode::Preserve,
            true,
            false,
            &[],
            Some(owner),
        )
        .await
    })
}

#[cfg(test)]
#[path = "capture_producer_tests.rs"]
pub(crate) mod producer_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use struo_cas::Cas;
    use tempfile::TempDir;

    fn workspace_and_cache() -> (TempDir, std::path::PathBuf, CacheProvider) {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let cas_root = tmp.path().join("cas");
        std::fs::create_dir(&workspace).unwrap();
        (tmp, workspace, CacheProvider::Local(Cas::open(cas_root)))
    }

    /// A restore waiting on another restore in the same process takes the
    /// output lock as soon as it is released. Polling for it took up to
    /// 20 ms per handover.
    #[test]
    fn output_restores_in_one_process_hand_over_without_polling() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        let workspace = TempDir::new().unwrap();
        let workspace = workspace.path();
        let rounds = 10;
        let (holding, wait) = mpsc::channel();
        let (taken, next) = mpsc::channel();
        let started = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for _ in 0..rounds {
                    with_output_lock(workspace, || {
                        holding.send(()).unwrap();
                        std::thread::sleep(Duration::from_millis(2));
                        Ok(())
                    })
                    .unwrap();
                    next.recv().unwrap();
                }
            });
            scope.spawn(move || {
                for _ in 0..rounds {
                    wait.recv().unwrap();
                    with_output_lock(workspace, || Ok(())).unwrap();
                    taken.send(()).unwrap();
                }
            });
        });
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "{rounds} handovers took {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn owned_large_file_validation_preserves_modern_legacy_and_full_pool_fallback() {
        use crate::{with_resource_permit, ResourceLimits, ResourcePool, ResourceRequest};
        use futures::FutureExt;
        use std::sync::Arc;
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("file");
        let bytes = vec![7; 2 * 1024 * 1024];
        std::fs::write(&path, &bytes).unwrap();
        let modern = digest_file_blob(&path, &std::fs::metadata(&path).unwrap()).unwrap();
        let legacy = Digest::of_bytes(&bytes);
        for cpu in [1, 2] {
            let pool = Arc::new(ResourcePool::new(ResourceLimits::new(
                cpu,
                1024 * 1024 * 1024,
            )));
            let permit = pool.acquire(ResourceRequest::default()).await;
            with_resource_permit(permit, async {
                assert!(existing_output_matches_digest(&path, modern));
                assert!(existing_output_matches_digest(&path, legacy));
                assert!(!existing_output_matches_digest(
                    &path,
                    Digest::of_bytes(b"wrong")
                ));
            })
            .await;
            assert!(pool
                .acquire(ResourceRequest::new(cpu, 1024 * 1024 * 1024))
                .now_or_never()
                .is_some());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn file_outputs_restore_original_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let (_tmp, workspace, cache) = workspace_and_cache();
        std::fs::create_dir(workspace.join("out")).unwrap();
        let output_path = workspace.join("out/data.txt");
        std::fs::write(&output_path, b"payload").unwrap();
        std::fs::set_permissions(&output_path, std::fs::Permissions::from_mode(0o640)).unwrap();

        let before_capture = digest_output_file(&output_path).unwrap().unwrap();
        assert_eq!(digest_output_file(&workspace.join("out")).unwrap(), None);
        std::os::unix::fs::symlink(&output_path, workspace.join("alias")).unwrap();
        assert_eq!(digest_output_file(&workspace.join("alias")).unwrap(), None);
        let output = WorkspacePath::try_from("out/data.txt").unwrap();
        let outputs = capture(
            std::slice::from_ref(&output),
            &workspace,
            &cache,
            OutputSymlinkMode::default(),
        )
        .await
        .unwrap();
        assert_eq!(outputs["out/data.txt"], before_capture);
        std::fs::remove_file(&output_path).unwrap();

        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs,
        };
        restore(&result, &workspace, &cache).await.unwrap();

        assert_eq!(std::fs::read(&output_path).unwrap(), b"payload");
        let mode = std::fs::metadata(&output_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o640);
    }

    #[tokio::test]
    async fn restore_does_not_rewrite_an_unchanged_file_output() {
        let (_tmp, workspace, cache) = workspace_and_cache();
        std::fs::create_dir(workspace.join("out")).unwrap();
        let output_path = workspace.join("out/data.txt");
        std::fs::write(&output_path, b"payload").unwrap();
        let output = WorkspacePath::try_from("out/data.txt").unwrap();
        let outputs = capture(
            std::slice::from_ref(&output),
            &workspace,
            &cache,
            OutputSymlinkMode::default(),
        )
        .await
        .unwrap();
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs,
        };
        let modified = std::fs::metadata(&output_path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        restore(&result, &workspace, &cache).await.unwrap();

        assert_eq!(
            std::fs::metadata(&output_path).unwrap().modified().unwrap(),
            modified
        );
    }

    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    #[tokio::test]
    async fn cached_file_output_replaces_a_retained_directory_on_exact_revert() {
        let (_tmp, workspace, cache) = workspace_and_cache();
        let parent = workspace.join("out");
        std::fs::create_dir(&parent).unwrap();
        let output_path = parent.join("resource");
        std::fs::write(&output_path, b"original flat resource\n").unwrap();
        std::fs::write(parent.join("sibling"), b"keep sibling\n").unwrap();
        let outputs = capture(
            &[WorkspacePath::try_from("out/resource").unwrap()],
            &workspace,
            &cache,
            OutputSymlinkMode::default(),
        )
        .await
        .unwrap();
        let mut original = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs,
        };
        let external = TempDir::new().unwrap();
        std::fs::write(external.path().join("sentinel"), b"external bytes\n").unwrap();
        let legacy = cache.put_blob(b"original flat resource\n").await.unwrap();
        for digest in [original.outputs["out/resource"], legacy] {
            std::fs::remove_file(&output_path).unwrap();
            std::fs::create_dir(&output_path).unwrap();
            std::fs::write(output_path.join("nested"), b"directory resource\n").unwrap();
            std::os::unix::fs::symlink(external.path(), output_path.join("external")).unwrap();
            original.outputs.insert("out/resource".to_string(), digest);

            crate::materialize_outputs(&original, &workspace, &cache)
                .await
                .unwrap();

            assert_eq!(
                std::fs::read(&output_path).unwrap(),
                b"original flat resource\n"
            );
            assert_eq!(
                std::fs::read(parent.join("sibling")).unwrap(),
                b"keep sibling\n"
            );
            assert_eq!(
                std::fs::read(external.path().join("sentinel")).unwrap(),
                b"external bytes\n"
            );
            assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 2);
            assert!(existing_output_matches_digest(&output_path, digest));
        }
        std::fs::remove_file(&output_path).unwrap();
        std::os::unix::fs::symlink(external.path(), &output_path).unwrap();
        crate::materialize_outputs(&original, &workspace, &cache)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(&output_path).unwrap(),
            b"original flat resource\n"
        );
        assert_eq!(
            std::fs::read(external.path().join("sentinel")).unwrap(),
            b"external bytes\n"
        );
    }

    #[tokio::test]
    async fn restore_does_not_rewrite_an_unchanged_directory_output() {
        let (_tmp, workspace, cache) = workspace_and_cache();
        let output_path = workspace.join("out/tree/data.txt");
        std::fs::create_dir_all(output_path.parent().unwrap()).unwrap();
        std::fs::write(&output_path, b"payload").unwrap();
        let output = WorkspacePath::try_from("out/tree").unwrap();
        let outputs = capture(
            std::slice::from_ref(&output),
            &workspace,
            &cache,
            OutputSymlinkMode::default(),
        )
        .await
        .unwrap();
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs,
        };
        let modified = std::fs::metadata(&output_path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        restore(&result, &workspace, &cache).await.unwrap();

        assert_eq!(
            std::fs::metadata(&output_path).unwrap().modified().unwrap(),
            modified
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn restore_does_not_rewrite_an_unchanged_directory_output_with_external_symlink() {
        let (tmp, workspace, cache) = workspace_and_cache();
        let external = tmp.path().join("external.txt");
        std::fs::write(&external, b"external payload").unwrap();
        let tree = workspace.join("out/tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("data.txt"), b"payload").unwrap();
        std::os::unix::fs::symlink(&external, tree.join("link")).unwrap();

        let output = WorkspacePath::try_from("out/tree").unwrap();
        // Captured with the default mode, which materializes the external
        // symlink's contents into the directory blob.
        let outputs = capture(
            std::slice::from_ref(&output),
            &workspace,
            &cache,
            OutputSymlinkMode::default(),
        )
        .await
        .unwrap();
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs,
        };
        let modified = std::fs::metadata(&tree).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        restore(&result, &workspace, &cache).await.unwrap();

        // The on-disk tree already matches the cached digest, so restore must
        // recognize it as unchanged rather than re-materializing it.
        assert_eq!(
            std::fs::metadata(&tree).unwrap().modified().unwrap(),
            modified
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn legacy_file_outputs_restore_with_executable_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let (_tmp, workspace, cache) = workspace_and_cache();
        let digest = cache.put_blob(b"payload").await.unwrap();
        let output_path = workspace.join("out/tool");
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([("out/tool".to_string(), digest)]),
        };

        restore(&result, &workspace, &cache).await.unwrap();

        assert_eq!(std::fs::read(&output_path).unwrap(), b"payload");
        let mode = std::fs::metadata(&output_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[tokio::test]
    async fn restore_materializes_multiple_cached_outputs() {
        let (_tmp, workspace, cache) = workspace_and_cache();
        let first = cache.put_blob(b"first").await.unwrap();
        let second = cache.put_blob(b"second").await.unwrap();
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([
                ("out/first.txt".to_string(), first),
                ("out/nested/second.txt".to_string(), second),
            ]),
        };

        restore(&result, &workspace, &cache).await.unwrap();

        assert_eq!(
            std::fs::read(workspace.join("out/first.txt")).unwrap(),
            b"first"
        );
        assert_eq!(
            std::fs::read(workspace.join("out/nested/second.txt")).unwrap(),
            b"second"
        );
    }

    #[tokio::test]
    async fn restored_parent_does_not_overwrite_an_already_matching_child() {
        let (_tmp, workspace, cache) = workspace_and_cache();
        std::fs::create_dir_all(workspace.join("out/tree")).unwrap();
        std::fs::write(workspace.join("out/tree/file"), "old").unwrap();
        let mut outputs = capture(
            &[WorkspacePath::try_from("out/tree").unwrap()],
            &workspace,
            &cache,
            OutputSymlinkMode::default(),
        )
        .await
        .unwrap();
        std::fs::write(workspace.join("out/tree/file"), "new").unwrap();
        outputs.extend(
            capture(
                &[WorkspacePath::try_from("out/tree/file").unwrap()],
                &workspace,
                &cache,
                OutputSymlinkMode::default(),
            )
            .await
            .unwrap(),
        );
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs,
        };
        restore(&result, &workspace, &cache).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(workspace.join("out/tree/file")).unwrap(),
            "new"
        );
    }

    #[tokio::test]
    async fn restore_materializes_outputs_beyond_prefetch_window() {
        let (_tmp, workspace, cache) = workspace_and_cache();
        let mut outputs = BTreeMap::new();
        for index in 0..RESTORE_PREFETCH_CONCURRENCY + 3 {
            let content = format!("output-{index}");
            let digest = cache.put_blob(content.as_bytes()).await.unwrap();
            outputs.insert(format!("out/output-{index:02}.txt"), digest);
        }
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs,
        };

        restore(&result, &workspace, &cache).await.unwrap();

        for index in 0..RESTORE_PREFETCH_CONCURRENCY + 3 {
            assert_eq!(
                std::fs::read_to_string(workspace.join(format!("out/output-{index:02}.txt")))
                    .unwrap(),
                format!("output-{index}")
            );
        }
    }

    #[tokio::test]
    async fn restore_prefetches_before_materializing_outputs() {
        let (_tmp, workspace, cache) = workspace_and_cache();
        let first = cache.put_blob(b"first").await.unwrap();
        let missing = Digest::of_bytes(b"missing");
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([
                ("out/first.txt".to_string(), first),
                ("out/missing.txt".to_string(), missing),
            ]),
        };

        let err = restore(&result, &workspace, &cache).await.unwrap_err();

        assert!(matches!(err, Error::Cas(struo_cas::Error::BlobNotFound(_))));
        assert!(!workspace.join("out/first.txt").exists());
    }

    #[tokio::test]
    async fn large_file_and_directory_outputs_roundtrip_through_streaming_paths() {
        let (_tmp, workspace, cache) = workspace_and_cache();
        let file_path = workspace.join("out/large.bin");
        let directory_file = workspace.join("out/tree/nested.bin");
        std::fs::create_dir_all(directory_file.parent().unwrap()).unwrap();
        std::fs::File::create(&file_path)
            .unwrap()
            .set_len(32 * 1024 * 1024)
            .unwrap();
        std::fs::File::create(&directory_file)
            .unwrap()
            .set_len(16 * 1024 * 1024)
            .unwrap();
        let outputs = [
            WorkspacePath::try_from("out/large.bin").unwrap(),
            WorkspacePath::try_from("out/tree").unwrap(),
        ];

        let captured = capture(&outputs, &workspace, &cache, OutputSymlinkMode::default())
            .await
            .unwrap();
        std::fs::remove_dir_all(workspace.join("out")).unwrap();
        restore(
            &ActionResult {
                exit_code: 0,
                stdout: None,
                stderr: None,
                outputs: captured,
            },
            &workspace,
            &cache,
        )
        .await
        .unwrap();

        assert_eq!(
            std::fs::metadata(file_path).unwrap().len(),
            32 * 1024 * 1024
        );
        assert_eq!(
            std::fs::metadata(directory_file).unwrap().len(),
            16 * 1024 * 1024
        );
    }

    #[tokio::test]
    async fn recapturing_a_directory_with_one_changed_file_stores_only_nearby_chunks() {
        fn noise(seed: u64, len: usize) -> Vec<u8> {
            let mut state = seed | 1;
            (0..len)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    state.to_le_bytes()[0]
                })
                .collect()
        }
        fn stored_bytes(path: &Path) -> u64 {
            let metadata = std::fs::symlink_metadata(path).unwrap();
            if !metadata.is_dir() {
                return metadata.len();
            }
            std::fs::read_dir(path)
                .unwrap()
                .map(|entry| stored_bytes(&entry.unwrap().path()))
                .sum()
        }
        let (tmp, workspace, cache) = workspace_and_cache();
        let tree = workspace.join("out/tree");
        std::fs::create_dir_all(&tree).unwrap();
        let file_bytes = 4 * 1024 * 1024;
        for index in 0..8 {
            std::fs::write(tree.join(format!("{index}.bin")), noise(index, file_bytes)).unwrap();
        }
        let output = WorkspacePath::try_from("out/tree").unwrap();
        let capture_tree = || {
            capture(
                std::slice::from_ref(&output),
                &workspace,
                &cache,
                OutputSymlinkMode::default(),
            )
        };
        capture_tree().await.unwrap();
        let before = stored_bytes(&tmp.path().join("cas"));
        std::fs::write(tree.join("3.bin"), noise(99, file_bytes)).unwrap();
        let outputs = capture_tree().await.unwrap();
        let growth = stored_bytes(&tmp.path().join("cas")) - before;

        assert!(
            growth < 3 * file_bytes as u64,
            "one changed file of 8 grew the cache by {growth} bytes"
        );
        std::fs::remove_dir_all(workspace.join("out")).unwrap();
        restore(
            &ActionResult {
                exit_code: 0,
                stdout: None,
                stderr: None,
                outputs,
            },
            &workspace,
            &cache,
        )
        .await
        .unwrap();
        for index in 0..8 {
            let seed = if index == 3 { 99 } else { index };
            assert!(
                std::fs::read(tree.join(format!("{index}.bin"))).unwrap()
                    == noise(seed, file_bytes)
            );
        }
    }
}
