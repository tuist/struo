use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

use struo_cas::{CacheProvider, Digest};

use super::{host_error, CleanupFailure, OutputStaging};
use crate::remote::path::Directory;
use crate::{ExecutionPermit, RemoteIoLimits, Result, WorkspacePath};

pub async fn import(
    scratch: Arc<tempfile::TempDir>,
    outputs: &[WorkspacePath],
    workspace: &Path,
    cache: &CacheProvider,
    lease: Option<&ExecutionPermit>,
) -> Result<BTreeMap<String, Digest>> {
    import_inner(scratch, outputs, workspace, cache, lease, None, None)
        .await
        .map(|(outputs, _)| outputs)
}

#[cfg(target_os = "linux")]
pub async fn import_before(
    scratch: Arc<tempfile::TempDir>,
    outputs: &[WorkspacePath],
    workspace: &Path,
    cache: &CacheProvider,
    lease: &ExecutionPermit,
    deadline: tokio::time::Instant,
    on_cleanup_failure: impl FnOnce(&io::Error) + Send + Sync + 'static,
) -> Result<()> {
    import_inner(
        scratch,
        outputs,
        workspace,
        cache,
        Some(lease),
        None,
        Some((deadline, Box::new(on_cleanup_failure))),
    )
    .await
    .map(|_| ())
}

pub async fn import_with_receipts(
    scratch: Arc<tempfile::TempDir>,
    outputs: &[WorkspacePath],
    workspace: &Path,
    cache: &CacheProvider,
    lease: Option<&ExecutionPermit>,
    receipt_limits: Option<&BTreeMap<WorkspacePath, u32>>,
) -> Result<(BTreeMap<String, Digest>, BTreeMap<WorkspacePath, Digest>)> {
    import_inner(
        scratch,
        outputs,
        workspace,
        cache,
        lease,
        receipt_limits,
        None,
    )
    .await
}

#[allow(clippy::too_many_lines)]
async fn import_inner(
    scratch: Arc<tempfile::TempDir>,
    outputs: &[WorkspacePath],
    workspace: &Path,
    cache: &CacheProvider,
    lease: Option<&ExecutionPermit>,
    receipt_limits: Option<&BTreeMap<WorkspacePath, u32>>,
    checked: Option<(tokio::time::Instant, CleanupFailure)>,
) -> Result<(BTreeMap<String, Digest>, BTreeMap<WorkspacePath, Digest>)> {
    if outputs.is_empty() {
        return Ok((BTreeMap::new(), BTreeMap::new()));
    }
    let limits = lease.map_or_else(RemoteIoLimits::default, ExecutionPermit::io_limits);
    let limits = crate::resource_scope::current().map_or(limits, |permit| {
        limits.for_memory(permit.request().memory_bytes)
    });
    let phase = crate::remote::phase_permit(lease, limits.max_staging_bytes).await?;
    let roots = crate::remote::output_roots(outputs);
    let copy_roots = roots.clone();
    let copy_limits = receipt_limits.cloned();
    let workspace_path = workspace.to_path_buf();
    let deadline = checked.as_ref().map(|(deadline, _)| *deadline);
    #[cfg(test)]
    let scratch_path = scratch.path().to_path_buf();
    let (staging, phase) = crate::execute::spawn_admitted(lease, move || {
        let phase = phase;
        let source = Directory::open(scratch.path())
            .map_err(|error| host_error("open_private_outputs", Path::new(""), error))?;
        let staging = OutputStaging::create_with_cleanup(
            &workspace_path,
            limits,
            checked.map(|(_, callback)| (phase.clone(), callback)),
        )?;
        let mut budget = Budget {
            limits,
            bytes: 0,
            entries: 0,
            metadata: 0,
            report_limit: None,
            #[cfg(test)]
            before_open: None,
        };
        for output in &copy_roots {
            budget.report_limit = copy_limits.as_ref().map(|limits| u64::from(limits[output]));
            copy(
                &source,
                &staging.files_dir,
                Path::new(output.as_str()),
                &mut budget,
            )
            .map_err(|error| {
                host_error("copy_private_outputs", Path::new(output.as_str()), error)
            })?;
        }
        #[cfg(test)]
        crate::outputs::producer_tests::before_capture(scratch.path());
        Ok::<_, crate::Error>((staging, phase))
    })
    .await
    .map_err(|error| {
        host_error(
            "copy_private_outputs",
            Path::new(""),
            io::Error::other(error),
        )
    })??;
    let (staging, phase, snapshots) = staging.capture_owned(&roots, outputs, cache, phase).await?;
    let mut receipts = BTreeMap::new();
    if let Some(receipt_limits) = receipt_limits {
        let local = cache.local_tier();
        let staging = Arc::new((staging, phase));
        for (path, &limit) in receipt_limits {
            let owner = Arc::clone(&staging);
            let file_path = path.clone();
            #[cfg(test)]
            let capture_path = path.resolve(&scratch_path);
            let digest = local
                .put_produced_sized(Arc::clone(&staging), None, move |writer| {
                    #[cfg(test)]
                    crate::outputs::producer_tests::before_capture(&capture_path);
                    let file = owner.0.files_dir.open_file(Path::new(file_path.as_str()))?;
                    if file.metadata()?.len() > u64::from(limit) {
                        return Err(io::Error::other(format!(
                            "private artifact `{file_path}` exceeds {limit} bytes"
                        )));
                    }
                    let copied = io::copy(&mut file.take(u64::from(limit) + 1), writer)?;
                    if copied > u64::from(limit) {
                        return Err(io::Error::other(format!(
                            "private artifact `{file_path}` exceeds {limit} bytes"
                        )));
                    }
                    writer.flush()
                })
                .await?;
            receipts.insert(path.clone(), digest);
        }
        let (staging, phase) = Arc::try_unwrap(staging).map_err(|_| {
            host_error(
                "capture_private_artifacts",
                Path::new(""),
                io::Error::other("receipt writer still owns staging"),
            )
        })?;
        staging.install_admitted(&roots, workspace, phase).await?;
        return Ok((snapshots, receipts));
    }
    staging.install_before(&roots, phase, deadline).await?;
    Ok((snapshots, receipts))
}

struct Budget {
    limits: RemoteIoLimits,
    bytes: u64,
    entries: usize,
    metadata: u64,
    report_limit: Option<u64>,
    #[cfg(test)]
    before_open: Option<Box<dyn FnOnce() + Send>>,
}

fn invalid() -> io::Error {
    io::Error::other(
        "private outputs exceed their bounds or contain unsupported paths, modes or file types",
    )
}

fn copy(
    source: &Directory,
    destination: &Directory,
    path: &Path,
    budget: &mut Budget,
) -> io::Result<()> {
    budget.entries = budget.entries.saturating_add(1);
    budget.metadata = budget
        .metadata
        .saturating_add(path.as_os_str().len() as u64 + 256);
    if path.as_os_str().len() > 4096
        || path.components().count() > 128
        || budget.entries > budget.limits.max_archive_entries.min(100_000)
        || budget.metadata > budget.limits.max_metadata_bytes / 2
    {
        return Err(invalid());
    }
    let metadata = source.metadata(path)?;
    if metadata.is_dir() {
        if budget.report_limit.is_some() {
            return Err(io::Error::other("private artifact is not a regular file"));
        }
        let directory = source.descend(path, false)?;
        validate_mode(&directory.filesystem_metadata()?, true, false)?;
        destination.descend(path, true)?;
        destination.set_directory_mode(path, 0o755)?;
        for name in directory.entries()? {
            copy(source, destination, &path.join(name?), budget)?;
        }
    } else if metadata.is_file() {
        #[cfg(test)]
        if let Some(before_open) = budget.before_open.take() {
            before_open();
        }
        let file = source.open_file(path)?;
        let metadata = file.metadata()?;
        let mode = validate_mode(&metadata, false, budget.report_limit.is_some())?;
        let limit = budget
            .limits
            .max_archive_bytes
            .min(budget.limits.max_staging_bytes / 2);
        if let Some(limit) = budget.report_limit.filter(|&limit| metadata.len() > limit) {
            return Err(io::Error::other(format!(
                "private artifact exceeds {limit} bytes"
            )));
        }
        let remaining = limit
            .saturating_sub(budget.bytes)
            .min(budget.report_limit.unwrap_or(u64::MAX));
        let mut output = destination.create_file(path, mode)?;
        let copied = io::copy(&mut file.take(remaining.saturating_add(1)), &mut output)?;
        budget.bytes = budget.bytes.saturating_add(copied);
        if copied != metadata.len() || copied > remaining {
            return Err(invalid());
        }
    } else {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(unix)]
fn validate_mode(metadata: &std::fs::Metadata, directory: bool, report: bool) -> io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    let mode = metadata.mode() & 0o7777;
    if if directory {
        !metadata.is_dir() || mode != 0o755
    } else {
        !metadata.is_file()
            || metadata.nlink() != 1
            || !(matches!(mode, 0o644 | 0o755) || report && mode == 0o600)
    } {
        return Err(invalid());
    }
    Ok(mode)
}

#[cfg(not(unix))]
fn validate_mode(_: &std::fs::Metadata, _: bool, _: bool) -> io::Result<u32> {
    Err(invalid())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::time::Duration;

    #[tokio::test]
    async fn cancelled_workspace_report_holds_staging_admission_and_is_not_installed() {
        let scratch = Arc::new(tempfile::tempdir().unwrap());
        let workspace = tempfile::tempdir().unwrap();
        let storage = tempfile::tempdir().unwrap();
        let cache = CacheProvider::open_local(storage.path());
        let root = workspace.path().to_path_buf();
        let path = WorkspacePath::try_from("report").unwrap();
        std::fs::write(path.resolve(scratch.path()), b"fresh").unwrap();
        std::fs::write(path.resolve(&root), b"old").unwrap();
        let (arrival, release) =
            crate::outputs::producer_tests::pause_capture(path.resolve(scratch.path()));
        let pool = Arc::new(crate::ResourcePool::new(crate::ResourceLimits::new(
            1,
            1024 * 1024 * 1024,
        )));
        let resources = crate::ExecutorResources::new(pool);
        let lease = resources
            .acquire(crate::Executor::Local, &crate::ResourceRequest::default())
            .await;
        let task_lease = lease.clone();
        let task_root = root.clone();
        let task_path = path.clone();
        let task = tokio::spawn(async move {
            import_with_receipts(
                scratch,
                std::slice::from_ref(&task_path),
                &task_root,
                &cache,
                Some(&task_lease),
                Some(&BTreeMap::from([(task_path.clone(), 16)])),
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(5), arrival)
            .await
            .unwrap()
            .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(
            tokio::time::timeout(Duration::from_millis(30), lease.acquire_staging(1))
                .await
                .is_err()
        );
        release.send(()).unwrap();
        let _stage = tokio::time::timeout(Duration::from_secs(5), lease.acquire_staging(1))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(path.resolve(&root)).unwrap(), b"old");
    }

    #[allow(unsafe_code)]
    fn fifo(path: &Path) {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: the path is NUL-terminated and valid through the call.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o400) }, 0);
    }

    #[test]
    fn metadata_open_swaps_cannot_import_external_or_special_files() {
        for defect in ["symlink", "ancestor", "fifo", "hardlink"] {
            let source = tempfile::tempdir().unwrap();
            let workspace = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            std::fs::write(outside.path().join("secret"), b"outside sentinel").unwrap();
            std::fs::create_dir(source.path().join("tree")).unwrap();
            std::fs::write(source.path().join("tree/secret"), b"private output").unwrap();
            let staging =
                OutputStaging::create_limited(workspace.path(), RemoteIoLimits::default()).unwrap();
            let directory = Directory::open(source.path()).unwrap();
            let path = source.path().join("tree/secret");
            let tree = source.path().join("tree");
            let moved = source.path().join("moved");
            let external = outside.path().to_path_buf();
            let mut budget = Budget {
                limits: RemoteIoLimits::default(),
                bytes: 0,
                entries: 0,
                metadata: 0,
                report_limit: None,
                before_open: Some(Box::new(move || match defect {
                    "ancestor" => {
                        std::fs::rename(&tree, &moved).unwrap();
                        symlink(&external, &tree).unwrap();
                    }
                    "hardlink" => std::fs::hard_link(&path, tree.join("alias")).unwrap(),
                    "fifo" => {
                        std::fs::remove_file(&path).unwrap();
                        fifo(&path);
                    }
                    _ => {
                        std::fs::remove_file(&path).unwrap();
                        symlink(external.join("secret"), &path).unwrap();
                    }
                })),
            };
            assert!(
                copy(
                    &directory,
                    &staging.files_dir,
                    Path::new("tree/secret"),
                    &mut budget
                )
                .is_err(),
                "accepted {defect} swap"
            );
            assert_eq!(
                std::fs::read(outside.path().join("secret")).unwrap(),
                b"outside sentinel"
            );
            assert!(
                !staging.files().join("tree/secret").exists(),
                "copied {defect} swap into parent staging"
            );
            assert!(!workspace.path().join("tree").exists());
        }
    }

    #[tokio::test]
    async fn private_outputs_replace_trees_and_replay_owned_bytes() {
        let source = Arc::new(tempfile::tempdir().unwrap());
        let workspace = tempfile::tempdir().unwrap();
        let storage = tempfile::tempdir().unwrap();
        let cache = CacheProvider::open_local(storage.path());
        std::fs::create_dir(source.path().join("tree")).unwrap();
        std::fs::write(source.path().join("tree/generated"), b"new bytes").unwrap();
        std::fs::set_permissions(
            source.path().join("tree/generated"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::fs::create_dir(workspace.path().join("tree")).unwrap();
        std::fs::write(workspace.path().join("tree/stale"), b"old").unwrap();
        let outputs = vec![WorkspacePath::try_from("tree").unwrap()];
        let captured = import(
            Arc::clone(&source),
            &outputs,
            workspace.path(),
            &cache,
            None,
        )
        .await
        .unwrap();
        assert!(!workspace.path().join("tree/stale").exists());
        assert_eq!(
            std::fs::read(workspace.path().join("tree/generated")).unwrap(),
            b"new bytes"
        );
        std::fs::write(source.path().join("tree/generated"), b"later source").unwrap();
        std::fs::remove_dir_all(workspace.path().join("tree")).unwrap();
        let result = struo_cas::ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: captured,
        };
        crate::outputs::restore(&result, workspace.path(), &cache)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(workspace.path().join("tree/generated")).unwrap(),
            b"new bytes"
        );
        assert_eq!(
            std::fs::metadata(workspace.path().join("tree/generated"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
    }

    #[tokio::test]
    async fn invalid_private_outputs_preserve_every_destination() {
        for defect in ["missing", "symlink", "ancestor", "fifo", "mode", "hardlink"] {
            let source = Arc::new(tempfile::tempdir().unwrap());
            let workspace = tempfile::tempdir().unwrap();
            let storage = tempfile::tempdir().unwrap();
            let cache = CacheProvider::open_local(storage.path());
            std::fs::create_dir(source.path().join("tree")).unwrap();
            std::fs::write(source.path().join("first"), b"new first").unwrap();
            std::fs::write(source.path().join("tree/value"), b"new second").unwrap();
            std::fs::write(workspace.path().join("first"), b"old first").unwrap();
            std::fs::create_dir(workspace.path().join("tree")).unwrap();
            std::fs::write(workspace.path().join("tree/value"), b"old second").unwrap();
            let path = source.path().join("tree/value");
            match defect {
                "missing" => std::fs::remove_file(path).unwrap(),
                "symlink" | "fifo" => {
                    std::fs::remove_file(&path).unwrap();
                    if defect == "symlink" {
                        symlink(workspace.path().join("first"), path).unwrap();
                    } else {
                        fifo(&path);
                    }
                }
                "ancestor" => {
                    std::fs::rename(source.path().join("tree"), source.path().join("moved"))
                        .unwrap();
                    symlink(workspace.path().join("tree"), source.path().join("tree")).unwrap();
                }
                "hardlink" => std::fs::hard_link(&path, source.path().join("alias")).unwrap(),
                _ => {
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                        .unwrap();
                }
            }
            let outputs = vec![
                WorkspacePath::try_from("first").unwrap(),
                WorkspacePath::try_from("tree/value").unwrap(),
            ];
            assert!(
                import(source, &outputs, workspace.path(), &cache, None)
                    .await
                    .is_err(),
                "{defect}"
            );
            assert_eq!(
                std::fs::read(workspace.path().join("first")).unwrap(),
                b"old first",
                "{defect}"
            );
            assert_eq!(
                std::fs::read(workspace.path().join("tree/value")).unwrap(),
                b"old second",
                "{defect}"
            );
        }
    }
}
