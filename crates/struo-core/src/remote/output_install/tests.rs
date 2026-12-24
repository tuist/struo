use super::*;
use crate::{Executor, ExecutorResources, ResourceLimits, ResourcePool, ResourceRequest};
use std::sync::Arc;
use std::time::Duration;

thread_local! {
    static FAIL_BACKUP_CREATION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn fail_backup_creation() -> Result<()> {
    if FAIL_BACKUP_CREATION.replace(false) {
        return Err(host_error(
            "create_remote_output_staging",
            Path::new("backup"),
            std::io::ErrorKind::StorageFull.into(),
        ));
    }
    Ok(())
}

#[test]
fn failed_staging_initialization_removes_the_partial_root() {
    let workspace = tempfile::tempdir().unwrap();
    FAIL_BACKUP_CREATION.set(true);
    assert!(matches!(
        OutputStaging::create(workspace.path()),
        Err(Error::FileAction { source, .. }) if source.kind() == std::io::ErrorKind::StorageFull
    ));
    assert_eq!(
        std::fs::read_dir(workspace.path().join(".struo/tmp"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn many_replaced_outputs_fit_a_small_descriptor_budget() {
    const CHILD: &str = "STRUO_OUTPUT_DESCRIPTOR_TEST";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new("/bin/sh")
            .args(["-c", "ulimit -n 256 && exec \"$@\"", "output-descriptors"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "remote::output_install::tests::many_replaced_outputs_fit_a_small_descriptor_budget",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            for (separate_parents, missing_last) in
                [(false, false), (true, false), (true, true), (false, false)]
            {
                let workspace = tempfile::tempdir().unwrap();
                let staging = OutputStaging::create(workspace.path()).unwrap();
                let outputs = (0..100)
                    .map(|index| {
                        let path = if separate_parents {
                            format!("dir{index}/out")
                        } else {
                            format!("shared/out{index}")
                        };
                        for root in [workspace.path(), staging.files()] {
                            std::fs::create_dir_all(root.join(&path).parent().unwrap()).unwrap();
                        }
                        std::fs::write(workspace.path().join(&path), b"old").unwrap();
                        if !(missing_last && index == 99) {
                            std::fs::write(staging.files().join(&path), b"new").unwrap();
                        }
                        WorkspacePath::try_from(path).unwrap()
                    })
                    .collect::<Vec<_>>();
                let result = staging.install(&outputs, workspace.path()).await;
                assert_eq!(result.is_ok(), !missing_last, "{result:?}");
                for output in outputs {
                    assert_eq!(
                        std::fs::read(workspace.path().join(output.as_str())).unwrap(),
                        if missing_last { b"old" } else { b"new" }
                    );
                }
            }
        });
}

fn restore_lock(workspace: &Path) -> fd_lock::RwLock<std::fs::File> {
    std::fs::create_dir_all(workspace.join(".struo/locks")).unwrap();
    fd_lock::RwLock::new(
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(workspace.join(".struo/locks/output-restore.lock"))
            .unwrap(),
    )
}

#[tokio::test]
async fn installer_uses_the_existing_output_restore_lock() {
    let workspace = tempfile::tempdir().unwrap();
    let staging = OutputStaging::create(workspace.path()).unwrap();
    std::fs::write(staging.files().join("out"), b"new").unwrap();
    let mut lock = restore_lock(workspace.path());
    let guard = lock.write().unwrap();
    let root = workspace.path().to_path_buf();
    let install = tokio::spawn(async move {
        staging
            .install(&[WorkspacePath::try_from("out").unwrap()], &root)
            .await
    });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!workspace.path().join("out").exists());
    drop(guard);
    install.await.unwrap().unwrap();
    assert_eq!(std::fs::read(workspace.path().join("out")).unwrap(), b"new");
}

#[test]
fn private_install_does_not_publish_after_cancellation_or_deadline_at_restore_lock() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build().unwrap().block_on(async {
            for cancel in [true, false] {
                let workspace = tempfile::tempdir().unwrap();
                let staging = OutputStaging::create(workspace.path()).unwrap();
                let stage = staging.root.clone();
                std::fs::write(staging.files().join("out"), b"new").unwrap();
                std::fs::write(workspace.path().join("out"), b"old").unwrap();
                let mut lock = restore_lock(workspace.path());
                let guard = lock.write().unwrap();
                let outputs = [WorkspacePath::try_from("out").unwrap()];
                let deadline = tokio::time::Instant::now() + Duration::from_millis(60);
                let mut install = Box::pin(staging.install_before(&outputs, PhasePermit::default(), (!cancel).then_some(deadline)));
                assert!(futures::poll!(&mut install).is_pending());
                tokio::time::sleep_until(deadline).await;
                assert_eq!(std::fs::read(workspace.path().join("out")).unwrap(), b"old");
                if cancel {
                    drop(install);
                    drop(guard);
                    tokio::task::spawn_blocking(|| {}).await.unwrap();
                } else {
                    drop(guard);
                    assert!(matches!(install.await, Err(Error::FileAction { source, .. }) if source.kind() == std::io::ErrorKind::TimedOut));
                }
                assert!(!stage.exists());
                assert_eq!(std::fs::read(workspace.path().join("out")).unwrap(), b"old");
            }
        });
}

#[tokio::test]
async fn private_install_preserves_outputs_when_cancelled_after_preflight() {
    let workspace = tempfile::tempdir().unwrap();
    let mut staging = OutputStaging::create(workspace.path()).unwrap();
    let stage = staging.root.clone();
    let out = workspace.path().join("out");
    std::fs::write(&out, b"old").unwrap();
    std::fs::write(staging.files().join("out"), b"new").unwrap();
    let (arrived, ready) = tokio::sync::oneshot::channel();
    let (release, paused) = std::sync::mpsc::channel();
    let paused = std::sync::Mutex::new(paused);
    staging.after_preflight = Some(Box::new(move || {
        arrived.send(()).unwrap();
        let _ = paused
            .into_inner()
            .unwrap()
            .recv_timeout(Duration::from_secs(5));
    }));
    let outputs = [WorkspacePath::try_from("out").unwrap()];
    let mut install = Box::pin(staging.install_before(&outputs, PhasePermit::default(), None));
    tokio::select! {
        result = &mut install => panic!("installer returned before preflight gate: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(5), ready) => result.unwrap().unwrap(),
    }
    assert_eq!(std::fs::read(&out).unwrap(), b"old");
    drop(install);
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while stage.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(std::fs::read(out).unwrap(), b"old");
}

#[tokio::test]
async fn lock_acquisition_rejects_symlink_ancestors_and_leaves() {
    for swap_parent in [true, false] {
        let workspace = tempfile::tempdir().unwrap();
        let sibling = tempfile::tempdir().unwrap();
        std::fs::write(sibling.path().join("secret"), b"coordinator only").unwrap();
        let staging = OutputStaging::create(workspace.path()).unwrap();
        std::fs::write(staging.files().join("out"), b"new").unwrap();
        if swap_parent {
            std::fs::rename(
                workspace.path().join(".struo"),
                workspace.path().join("saved-struo"),
            )
            .unwrap();
            std::os::unix::fs::symlink(sibling.path(), workspace.path().join(".struo")).unwrap();
        } else {
            std::fs::create_dir(workspace.path().join(".struo/locks")).unwrap();
            std::os::unix::fs::symlink(
                sibling.path().join("secret"),
                workspace.path().join(".struo/locks/output-restore.lock"),
            )
            .unwrap();
        }
        assert!(staging
            .install(&[WorkspacePath::try_from("out").unwrap()], workspace.path())
            .await
            .is_err());
        assert!(!workspace.path().join("out").exists());
        assert!(!sibling.path().join("locks").exists());
        assert_eq!(
            std::fs::read(sibling.path().join("secret")).unwrap(),
            b"coordinator only"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_later_unsafe_parent_rolls_back_an_already_published_tree() {
    let workspace = tempfile::tempdir().unwrap();
    let sibling = tempfile::tempdir().unwrap();
    std::fs::create_dir(workspace.path().join("first")).unwrap();
    std::fs::write(workspace.path().join("first/original"), b"original").unwrap();
    std::fs::write(sibling.path().join("secret"), b"coordinator only").unwrap();
    std::os::unix::fs::symlink(sibling.path(), workspace.path().join("alias")).unwrap();
    let staging = OutputStaging::create(workspace.path()).unwrap();
    std::fs::create_dir(staging.files().join("first")).unwrap();
    std::fs::write(staging.files().join("first/new"), b"new").unwrap();
    std::fs::create_dir(staging.files().join("alias")).unwrap();
    std::fs::write(staging.files().join("alias/secret"), b"overwrite").unwrap();
    assert!(staging
        .install(
            &[
                WorkspacePath::try_from("first").unwrap(),
                WorkspacePath::try_from("alias/secret").unwrap(),
            ],
            workspace.path()
        )
        .await
        .is_err());
    assert_eq!(
        std::fs::read(workspace.path().join("first/original")).unwrap(),
        b"original"
    );
    assert!(!workspace.path().join("first/new").exists());
    assert_eq!(
        std::fs::read(sibling.path().join("secret")).unwrap(),
        b"coordinator only"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn rejects_publication_beneath_a_host_symlink() {
    let workspace = tempfile::tempdir().unwrap();
    let sibling = tempfile::tempdir().unwrap();
    std::fs::write(sibling.path().join("secret"), b"coordinator only").unwrap();
    std::os::unix::fs::symlink(sibling.path(), workspace.path().join("alias")).unwrap();
    let staging = OutputStaging::create(workspace.path()).unwrap();
    std::fs::create_dir(staging.files().join("alias")).unwrap();
    std::fs::write(staging.files().join("alias/secret"), b"replacement").unwrap();
    assert!(staging
        .install(
            &[WorkspacePath::try_from("alias/secret").unwrap()],
            workspace.path(),
        )
        .await
        .is_err());
    assert_eq!(
        std::fs::read(sibling.path().join("secret")).unwrap(),
        b"coordinator only"
    );
}

#[test]
fn cancelled_capture_keeps_staging_and_transfer_budget_until_producer_finishes() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        for (directory, scoped) in [(false, false), (true, false), (false, true), (true, true)] {
            let workspace = tempfile::tempdir().unwrap();
            let storage = tempfile::tempdir().unwrap();
            let cache = struo_cas::CacheProvider::open_local(storage.path());
            let resources = ExecutorResources::new(Arc::new(ResourcePool::new(
                ResourceLimits::new(2, 1024 * 1024 * 1024),
            )));
            let lease = resources
                .acquire(Executor::Local, &ResourceRequest::default())
                .await;
            let phase =
                crate::remote::phase_permit(Some(&lease), lease.io_limits().max_staging_bytes)
                    .await
                    .unwrap();
            let staging = OutputStaging::create(workspace.path()).unwrap();
            let path = staging.files().join("out");
            if directory {
                std::fs::create_dir(&path).unwrap();
                std::fs::write(path.join("file"), b"owned bytes").unwrap();
            } else {
                std::fs::write(&path, b"owned bytes").unwrap();
            }
            let staging_path = staging.root.clone();
            let (arrival, release) = crate::outputs::producer_tests::pause_capture(path);
            let capture_lease = lease.clone();
            let capture = tokio::spawn(async move {
                let outputs = [WorkspacePath::try_from("out").unwrap()];
                let work = Box::pin(staging.capture_owned(&outputs, &outputs, &cache, phase));
                if scoped {
                    crate::with_execution_permit(capture_lease, work).await
                } else {
                    work.await
                }
            });
            arrival.await.unwrap();
            capture.abort();
            assert!(matches!(capture.await, Err(error) if error.is_cancelled()));
            assert!(
                staging_path.exists(),
                "cancelled capture removed active producer input"
            );
            assert!(
                tokio::time::timeout(Duration::from_millis(20), lease.acquire_staging(1))
                    .await
                    .is_err(),
                "cancelled capture released active transfer reservation"
            );
            release.send(()).unwrap();
            let _next = tokio::time::timeout(Duration::from_secs(5), lease.acquire_staging(1))
                .await
                .unwrap()
                .unwrap();
            assert!(
                !staging_path.exists(),
                "completed producer retained staging"
            );
            assert!(
                !workspace.path().join("out").exists(),
                "cancelled capture published outputs"
            );
        }
    });
}

#[test]
fn abandoned_private_copy_removes_staging_before_releasing_action_owner() {
    struct ObserveDrop(PathBuf, std::sync::mpsc::Sender<bool>);
    impl Drop for ObserveDrop {
        fn drop(&mut self) {
            let empty = std::fs::read_dir(&self.0).unwrap().next().is_none();
            let _ = self.1.send(empty);
        }
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        let workspace = tempfile::tempdir().unwrap();
        let scratch = Arc::new(tempfile::tempdir().unwrap());
        let storage = tempfile::tempdir().unwrap();
        let cache = struo_cas::CacheProvider::open_local(storage.path());
        std::fs::write(scratch.path().join("out"), b"private").unwrap();
        let (arrival, release) =
            crate::outputs::producer_tests::pause_capture(scratch.path().into());
        let (observed, observation) = std::sync::mpsc::channel();
        let resources =
            ExecutorResources::new(Arc::new(ResourcePool::new(ResourceLimits::new(1, 0))));
        let lease = resources
            .acquire(Executor::Local, &ResourceRequest::default())
            .await
            .with_lifetime_owner(ObserveDrop(workspace.path().join(".struo/tmp"), observed));
        let root = workspace.path().to_owned();
        let task = tokio::spawn(async move {
            private::import(
                scratch,
                &[WorkspacePath::try_from("out").unwrap()],
                &root,
                &cache,
                Some(&lease),
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(5), arrival)
            .await
            .unwrap()
            .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(observation.try_recv().is_err());
        release.send(()).unwrap();
        tokio::task::spawn_blocking(|| {}).await.unwrap();
        assert!(
            observation.recv_timeout(Duration::from_secs(5)).unwrap(),
            "action owner dropped before private copy staging"
        );
        assert!(!workspace.path().join("out").exists());
    });
}

#[test]
fn cancelled_installer_keeps_staging_and_admission_until_blocking_work_finishes() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        let workspace = tempfile::tempdir().unwrap();
        let staging = OutputStaging::create(workspace.path()).unwrap();
        std::fs::write(staging.files().join("out"), b"complete").unwrap();
        let staging_path = staging.root.clone();
        let resources =
            ExecutorResources::new(Arc::new(ResourcePool::new(ResourceLimits::new(1, 0))));
        let lease = resources
            .acquire(Executor::Local, &ResourceRequest::default())
            .await;
        let phase = PhasePermit {
            _action: Some(lease),
            ..PhasePermit::default()
        };
        let (release, gate) = std::sync::mpsc::channel();
        let (arrived, arrival) = tokio::sync::oneshot::channel();
        let blocker = tokio::task::spawn_blocking(move || {
            arrived.send(()).unwrap();
            gate.recv().unwrap();
        });
        arrival.await.unwrap();
        let root = workspace.path().to_path_buf();
        let install = tokio::spawn(async move {
            staging
                .install_admitted(&[WorkspacePath::try_from("out").unwrap()], &root, phase)
                .await
        });
        tokio::task::yield_now().await;
        install.abort();
        assert!(install.await.unwrap_err().is_cancelled());
        assert!(
            staging_path.exists(),
            "cancelled observer must not remove staging from the queued installer"
        );
        assert!(tokio::time::timeout(
            Duration::from_millis(20),
            resources.acquire(Executor::Local, &ResourceRequest::default())
        )
        .await
        .is_err());
        release.send(()).unwrap();
        blocker.await.unwrap();
        let _next = tokio::time::timeout(
            Duration::from_secs(5),
            resources.acquire(Executor::Local, &ResourceRequest::default()),
        )
        .await
        .unwrap();
        assert!(
            !workspace.path().join("out").exists(),
            "cancelled install published"
        );
        assert!(!staging_path.exists());
    });
}

#[tokio::test]
async fn failed_multi_output_install_rolls_back_every_published_output() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("first"), b"old first").unwrap();
    std::fs::write(workspace.path().join("second"), b"old second").unwrap();
    let staging = OutputStaging::create(workspace.path()).unwrap();
    std::fs::write(staging.files().join("first"), b"new first").unwrap();
    let outputs = [
        WorkspacePath::try_from("first").unwrap(),
        WorkspacePath::try_from("second").unwrap(),
    ];
    assert!(staging.install(&outputs, workspace.path()).await.is_err());
    assert_eq!(
        std::fs::read(workspace.path().join("first")).unwrap(),
        b"old first"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("second")).unwrap(),
        b"old second"
    );
}

#[tokio::test]
async fn remote_snapshots_preserve_links_and_recheck_coordinator_targets_on_restore() {
    use std::os::unix::fs::symlink;
    use struo_cas::{ActionResult, CacheProvider};

    let workspace = tempfile::tempdir().unwrap();
    let cas = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(cas.path().to_path_buf());
    let roots = ["out", "other"].map(|path| WorkspacePath::try_from(path).unwrap());
    let mut staging = OutputStaging::create(workspace.path()).unwrap();
    std::fs::create_dir(staging.files().join("out")).unwrap();
    std::fs::create_dir(staging.files().join("other")).unwrap();
    std::fs::write(staging.files().join("other/file"), b"worker bytes").unwrap();
    symlink("../assets/missing", staging.files().join("out/dangling")).unwrap();
    symlink("../other/file", staging.files().join("out/cross-output")).unwrap();
    let mut outputs = staging.capture(&roots, &roots, &cache).await.unwrap();
    staging.install(&roots, workspace.path()).await.unwrap();
    std::fs::create_dir(workspace.path().join("local")).unwrap();
    std::fs::write(workspace.path().join("local/file"), b"local copy bytes").unwrap();
    std::fs::create_dir(workspace.path().join("local/child")).unwrap();
    std::fs::write(
        workspace.path().join("local/child/stale"),
        b"old child bytes",
    )
    .unwrap();
    outputs.extend(
        crate::outputs::capture(
            &[WorkspacePath::try_from("local").unwrap()],
            workspace.path(),
            &cache,
            crate::OutputSymlinkMode::Preserve,
        )
        .await
        .unwrap(),
    );
    std::fs::write(workspace.path().join("local/file"), b"updated copy bytes").unwrap();
    outputs.extend(
        crate::outputs::capture(
            &[WorkspacePath::try_from("local/file").unwrap()],
            workspace.path(),
            &cache,
            crate::OutputSymlinkMode::Preserve,
        )
        .await
        .unwrap(),
    );
    std::fs::remove_file(workspace.path().join("local/child/stale")).unwrap();
    std::fs::write(
        workspace.path().join("local/child/current"),
        b"new child bytes",
    )
    .unwrap();
    outputs.extend(
        crate::outputs::capture(
            &[WorkspacePath::try_from("local/child").unwrap()],
            workspace.path(),
            &cache,
            crate::OutputSymlinkMode::Preserve,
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
    for _ in 0..2 {
        assert_eq!(
            std::fs::read_link(workspace.path().join("out/dangling")).unwrap(),
            Path::new("../assets/missing")
        );
        assert_eq!(
            std::fs::read(workspace.path().join("out/cross-output")).unwrap(),
            b"worker bytes"
        );
        assert_eq!(
            std::fs::read(workspace.path().join("local/file")).unwrap(),
            b"updated copy bytes"
        );
        assert_eq!(
            std::fs::read(workspace.path().join("local/child/current")).unwrap(),
            b"new child bytes"
        );
        assert!(!workspace.path().join("local/child/stale").exists());
        std::fs::remove_dir_all(workspace.path().join("local")).unwrap();
        std::fs::remove_dir_all(workspace.path().join("out")).unwrap();
        std::fs::remove_dir_all(workspace.path().join("other")).unwrap();
        crate::materialize_outputs(&result, workspace.path(), &cache)
            .await
            .unwrap();
    }
    std::fs::create_dir(workspace.path().join("assets")).unwrap();
    std::fs::write(workspace.path().join("assets/missing"), b"coordinator only").unwrap();
    assert!(crate::outputs::restore(&result, workspace.path(), &cache)
        .await
        .is_err());
    assert_eq!(
        std::fs::read(workspace.path().join("assets/missing")).unwrap(),
        b"coordinator only"
    );
}

#[tokio::test]
async fn unsafe_remote_links_are_rejected_before_capture_and_on_cached_restore() {
    use std::os::unix::fs::symlink;
    use struo_cas::{ActionResult, CacheProvider};

    for target in [
        "/etc/passwd",
        "../../escape",
        "cycle",
        "../assets/file",
        "../alias/absent",
        "../assets",
        "../alias/../missing",
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let cas = tempfile::tempdir().unwrap();
        let cache = CacheProvider::open_local(cas.path().to_path_buf());
        std::fs::create_dir(workspace.path().join("assets")).unwrap();
        std::fs::write(workspace.path().join("assets/file"), b"private").unwrap();
        symlink("assets", workspace.path().join("alias")).unwrap();
        std::fs::write(workspace.path().join("out"), b"original").unwrap();
        let mut staging = OutputStaging::create(workspace.path()).unwrap();
        std::fs::create_dir(staging.files().join("out")).unwrap();
        symlink(target, staging.files().join("out/cycle")).unwrap();
        let roots = [WorkspacePath::try_from("out").unwrap()];
        assert!(
            staging.capture(&roots, &roots, &cache).await.is_err(),
            "{target}"
        );

        // Model a cache blob supplied without the producer's validation.
        let outputs = crate::outputs::capture_remote(&roots, staging.files(), &cache)
            .await
            .unwrap();
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs,
        };
        assert!(
            crate::outputs::restore(&result, workspace.path(), &cache)
                .await
                .is_err(),
            "{target}"
        );
        assert_eq!(
            std::fs::read(workspace.path().join("out")).unwrap(),
            b"original"
        );
        assert_eq!(
            std::fs::read(workspace.path().join("assets/file")).unwrap(),
            b"private"
        );
    }
}

#[tokio::test]
async fn remote_snapshot_decoder_rejects_writes_through_links_before_publication() {
    use struo_cas::{ActionResult, CacheProvider};
    let workspace = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let cas = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(cas.path().to_path_buf());
    std::fs::write(workspace.path().join("out"), b"original").unwrap();
    std::fs::write(external.path().join("secret"), b"private").unwrap();
    let mut blob = crate::outputs::REMOTE_OUTPUT_MAGIC.to_vec();
    blob.extend_from_slice(crate::directory_blob::DIRECTORY_BLOB_MAGIC);
    let mut parent_blob = Vec::new();
    for (kind, path, content) in [
        (3_u8, "link", external.path().to_str().unwrap().as_bytes()),
        (1, "link/secret", b"overwrite".as_slice()),
    ] {
        blob.push(kind);
        blob.extend_from_slice(&u32::try_from(path.len()).unwrap().to_le_bytes());
        blob.extend_from_slice(&0o755_u32.to_le_bytes());
        blob.extend_from_slice(&(content.len() as u64).to_le_bytes());
        blob.extend_from_slice(path.as_bytes());
        blob.extend_from_slice(content);
        if kind == 3 {
            parent_blob = blob.clone();
        }
    }
    let mut marker = crate::outputs::REMOTE_OUTPUT_MAGIC.to_vec();
    marker.extend_from_slice(b"safe");
    let marker = cache.put_blob(&marker).await.unwrap();
    for (snapshot, separate_child) in [(&blob, false), (&parent_blob, true)] {
        for enveloped in [true, false] {
            let bytes = if enveloped {
                &snapshot[..]
            } else {
                &snapshot[crate::outputs::REMOTE_OUTPUT_MAGIC.len()..]
            };
            let digest = cache.put_blob(bytes).await.unwrap();
            let mut outputs = BTreeMap::from([("out".into(), digest), ("marker".into(), marker)]);
            if separate_child {
                outputs.insert("out/link/secret".into(), marker);
            }
            let result = ActionResult {
                exit_code: 0,
                stdout: None,
                stderr: None,
                outputs,
            };
            assert!(
                crate::materialize_outputs(&result, workspace.path(), &cache)
                    .await
                    .is_err()
            );
        }
    }
    assert_eq!(
        std::fs::read(external.path().join("secret")).unwrap(),
        b"private"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("out")).unwrap(),
        b"original"
    );
}
