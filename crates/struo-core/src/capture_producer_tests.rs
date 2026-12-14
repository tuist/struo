use super::*;
use crate::{with_resource_permit, ResourceLimits, ResourcePool, ResourceRequest};
use std::sync::Arc;

type CaptureGate = (
    tokio::sync::oneshot::Sender<()>,
    std::sync::mpsc::Receiver<()>,
);
static CAPTURE_GATES: std::sync::LazyLock<std::sync::Mutex<BTreeMap<PathBuf, CaptureGate>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(BTreeMap::new()));

pub(crate) fn pause_capture(
    path: PathBuf,
) -> (
    tokio::sync::oneshot::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let (arrived, arrival) = tokio::sync::oneshot::channel();
    let (release, gate) = std::sync::mpsc::channel();
    assert!(CAPTURE_GATES
        .lock()
        .unwrap()
        .insert(path, (arrived, gate))
        .is_none());
    (arrival, release)
}

pub(crate) fn before_capture(path: &Path) {
    let gate = CAPTURE_GATES.lock().unwrap().remove(path);
    if let Some((arrived, gate)) = gate {
        let _ = arrived.send(());
        let _ = gate.recv_timeout(std::time::Duration::from_secs(5));
    }
}

#[tokio::test]
async fn fast_file_capture_borrows_spare_capacity_and_restores_identical_bytes() {
    use crate::{Executor, ExecutorResources};
    use futures::FutureExt;
    use std::task::Poll;
    use std::time::Duration;

    let threshold = 2 * 1024 * 1024;
    for (size, cpus, memory, cap, fills_pool) in [
        (threshold - 1, 3, 1024 * 1024 * 1024, 2, false),
        (threshold + 7, 3, 1024 * 1024 * 1024, 2, true),
        (threshold + 7, 3, 1024 * 1024 * 1024, 1, false),
        (threshold + 7, 1, 1024 * 1024 * 1024, 2, true),
        (threshold + 7, 3, 250 * 1024 * 1024, 2, true),
    ] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("file");
        let bytes = (0..size)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect::<Vec<_>>();
        std::fs::write(&path, &bytes).unwrap();
        let expected = digest_output_file(&path).unwrap().unwrap();
        let cache = CacheProvider::open_local(root.path().join("cas"));
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(cpus, memory)));
        let resources = ExecutorResources::new(Arc::clone(&pool));
        let lease = resources
            .acquire(Executor::Local, &ResourceRequest::default())
            .await;
        let output = WorkspacePath::try_from("file").unwrap();
        let mut filled = false;
        let mut capture = Box::pin(capture_output_file_uncompressed_with_workers(
            &output,
            root.path(),
            &cache,
            &lease,
            cap,
        ));
        let digest = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match futures::poll!(&mut capture) {
                    Poll::Ready(result) => break result.unwrap().unwrap(),
                    Poll::Pending => {
                        filled |= pool
                            .acquire(ResourceRequest::new(1, 1))
                            .now_or_never()
                            .is_none();
                        tokio::task::yield_now().await;
                    }
                }
            }
        })
        .await
        .expect("capture waited for optional capacity");
        assert_eq!(
            filled, fills_pool,
            "size {size}, CPUs {cpus}, memory {memory}, cap {cap}"
        );
        assert_eq!(digest, expected);
        drop(capture);
        drop(lease);
        assert!(pool
            .acquire(ResourceRequest::new(cpus, memory))
            .now_or_never()
            .is_some());
        std::fs::remove_file(&path).unwrap();
        restore(
            &ActionResult {
                exit_code: 0,
                stdout: None,
                stderr: None,
                outputs: BTreeMap::from([("file".to_owned(), digest)]),
            },
            root.path(),
            &cache,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}

#[tokio::test]
async fn large_file_capture_only_holds_a_fourth_slot_when_eligible_and_available() {
    use futures::FutureExt;
    use std::time::Duration;

    let threshold = 32 * 1024 * 1024;
    for (size, slots, free) in [
        (threshold - 1, 4, true),
        (threshold, 3, false),
        (threshold, 4, false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let path = workspace.join("file");
        std::fs::File::create(&path).unwrap().set_len(size).unwrap();
        let cache = CacheProvider::open_local(root.path().join("cas"));
        let output = WorkspacePath::try_from("file").unwrap();
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(
            slots,
            2 * 1024 * 1024 * 1024,
        )));
        let base = pool.acquire(ResourceRequest::default()).await;
        let (hash, start_producer) = pause_capture(path.clone());
        let task = tokio::spawn(async move {
            with_resource_permit(
                base,
                capture(&[output], &workspace, &cache, OutputSymlinkMode::default()),
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(5), hash)
            .await
            .unwrap()
            .unwrap();
        let (producing, finish_producer) = pause_capture(path);
        start_producer.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), producing)
            .await
            .unwrap()
            .unwrap();
        let probe = || pool.acquire(ResourceRequest::new(1, 1)).now_or_never();
        assert_eq!(probe().is_some(), free, "size {size}, slots {slots}");
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(
            probe().is_some(),
            free,
            "cancelled: size {size}, slots {slots}"
        );
        finish_producer.send(()).unwrap();
        let full = pool.acquire(ResourceRequest::new(slots, 1));
        drop(
            tokio::time::timeout(Duration::from_secs(5), full)
                .await
                .unwrap(),
        );
    }
}

#[tokio::test]
async fn admitted_direct_capture_preserves_staged_directory_and_file_identity() {
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("workspace");
    let tree = workspace.join("tree");
    std::fs::create_dir_all(tree.join("nested")).unwrap();
    std::fs::write(tree.join("nested/data"), vec![17; 512 * 1024 + 3]).unwrap();
    std::fs::write(workspace.join("file"), b"standalone").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            tree.join("nested/data"),
            std::fs::Permissions::from_mode(0o751),
        )
        .unwrap();
        std::fs::set_permissions(&tree, std::fs::Permissions::from_mode(0o750)).unwrap();
        std::os::unix::fs::symlink("nested/data", tree.join("link")).unwrap();
        std::os::unix::fs::symlink(workspace.join("file"), tree.join("external")).unwrap();
    }
    let paths = [
        WorkspacePath::try_from("tree").unwrap(),
        WorkspacePath::try_from("file").unwrap(),
    ];
    for cpu_slots in [1, 2] {
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(
            cpu_slots,
            1024 * 1024 * 1024,
        )));
        for mode in [
            OutputSymlinkMode::Preserve,
            OutputSymlinkMode::MaterializeExternal,
        ] {
            let staged =
                CacheProvider::open_local(root.path().join(format!("staged-{cpu_slots}-{mode:?}")));
            let direct =
                CacheProvider::open_local(root.path().join(format!("direct-{cpu_slots}-{mode:?}")));
            let expected = capture(&paths, &workspace, &staged, mode).await.unwrap();
            let permit = pool.acquire(ResourceRequest::default()).await;
            let actual = with_resource_permit(permit, capture(&paths, &workspace, &direct, mode))
                .await
                .unwrap();
            assert_eq!(actual, expected);
            let permit = pool.acquire(ResourceRequest::default()).await;
            assert_eq!(
                with_resource_permit(permit, capture(&paths, &workspace, &direct, mode))
                    .await
                    .unwrap(),
                expected
            );
            for digest in actual.values() {
                assert_eq!(
                    direct.get_blob(digest).await.unwrap(),
                    staged.get_blob(digest).await.unwrap()
                );
            }
        }
    }
}
