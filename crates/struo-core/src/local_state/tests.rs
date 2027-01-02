use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::lease::{lock_file, try_lock};
use super::records::{self, Record};
use super::*;

const A: &str = ".struo/local-execution-state/data/a";
const B: &str = ".struo/local-execution-state/data/b";
const BUDGET: u64 = 128 * 1024;

async fn setup() -> (
    tempfile::TempDir,
    std::sync::Arc<WorkspaceExecutionLease>,
    LocalExecutionState,
) {
    let workspace = tempfile::tempdir().unwrap();
    let lease = WorkspaceExecutionLease::acquire(workspace.path(), true)
        .await
        .unwrap();
    let state = LocalExecutionState::open(workspace.path(), BUDGET).unwrap();
    (workspace, lease, state)
}

#[tokio::test]
async fn source_independence_compatibility_and_dirty_recovery() {
    let (workspace, _lease, state) = setup().await;
    let data = workspace.path().join(A).join("history");
    let first = state.begin(A, "compiler-one", 100, false).await.unwrap();
    first.check_capacity().unwrap();
    fs::write(&data, "old-source").unwrap();
    first.commit().await.unwrap();
    fs::write(workspace.path().join("source"), "new-source").unwrap();
    let second = state.begin(A, "compiler-one", 100, false).await.unwrap();
    assert_eq!(fs::read_to_string(&data).unwrap(), "old-source");
    second.commit().await.unwrap();
    let incompatible = state.begin(A, "compiler-two", 0, false).await.unwrap();
    assert!(!data.exists());
    fs::write(&data, "partial").unwrap();
    drop(incompatible);
    let recovered = state.begin(A, "compiler-two", 0, false).await.unwrap();
    assert!(!data.exists());
    recovered.commit().await.unwrap();
}

/// A process that another test is starting can briefly share a lock, so taking
/// one that was just released may need a few attempts.
async fn retry<T>(mut attempt: impl FnMut() -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(value) = attempt() {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the lock was not released")
}

/// A command without an output directory leaves the link alone, and must not
/// pass for the warm-up that used the state before it.
#[cfg(unix)]
#[tokio::test]
async fn only_the_last_holder_of_state_can_pass_for_a_leftover_warm_up() {
    let (workspace, _lease, state) = setup().await;
    let lock = async || {
        let path = ".struo/locks/local-execution-state/a.lock";
        let file = lock_file(&workspace.path().join(path)).unwrap();
        retry(|| try_lock(&file, true).ok()).await;
        file
    };
    let warm_up = state.begin(A, "same", 0, false).await.unwrap();
    let outputs = warm_up::outputs(&workspace.path().canonicalize().unwrap());
    warm_up.link_outputs(&outputs).unwrap();
    drop(warm_up);
    let leftover = lock().await;
    tokio::time::timeout(Duration::from_secs(20), state.held_by_leftover_warm_up(A))
        .await
        .expect("the warm-up's command holds the state");
    drop(leftover);

    drop(state.begin(A, "same", 0, false).await.unwrap());
    let _leftover = lock().await;
    tokio::time::timeout(Duration::from_secs(2), state.held_by_leftover_warm_up(A))
        .await
        .expect_err("a build's command holds the state");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn staged_outputs_replace_files_and_leave_directories_in_place() {
    let (workspace, _lease, state) = setup().await;
    let outputs = workspace.path().canonicalize().unwrap().join("outputs");
    fs::create_dir_all(outputs.join("metadata")).unwrap();
    fs::write(outputs.join("library"), "old").unwrap();
    fs::write(outputs.join("other"), "kept").unwrap();
    fs::write(outputs.join("skipped"), "old").unwrap();
    let transaction = state.begin(A, "same", 0, false).await.unwrap();
    transaction.link_outputs(&outputs).unwrap();
    let link = fs::canonicalize(workspace.path())
        .unwrap()
        .join(".struo/local-execution-state/links/a");
    let text = |path: &str| fs::read_to_string(outputs.join(path)).unwrap();

    let staged = transaction.stage_outputs(&outputs).unwrap();
    assert!(!link.join("library").exists());
    fs::write(link.join("library"), "new").unwrap();
    fs::write(link.join("added"), "new").unwrap();
    fs::write(link.join("metadata/early"), "new").unwrap();
    assert_eq!(
        (text("library"), text("metadata/early")),
        ("old".into(), "new".into())
    );
    for missing in ["skipped", "metadata/skipped"] {
        let declared = ["library", missing].map(|name| format!("outputs/{name}"));
        let error = staged.publish(&declared).unwrap_err();
        assert!(error.to_string().contains(missing), "{error}");
    }
    assert_eq!(
        (text("library"), text("skipped")),
        ("old".into(), "old".into()),
        "a command that failed cost the last outputs"
    );
    let declared = ["library", "metadata/early"].map(|name| format!("outputs/{name}"));
    staged.publish(&declared).unwrap();
    drop(staged);
    assert_eq!(
        (text("library"), text("added")),
        ("new".into(), "new".into())
    );
    assert_eq!(
        (text("other"), text("metadata/early")),
        ("kept".into(), "new".into())
    );
    assert!(outputs
        .join("metadata")
        .symlink_metadata()
        .unwrap()
        .is_dir());
    assert_eq!(fs::read_link(&link).unwrap(), outputs);
}

#[tokio::test]
async fn workspace_copy_and_boot_change_fence_ready_state() {
    let (workspace, lease, state) = setup().await;
    let transaction = state.begin(A, "same", 0, false).await.unwrap();
    fs::write(workspace.path().join(A).join("history"), "private").unwrap();
    transaction.commit().await.unwrap();
    let original_key = state.workspace_key();
    drop(state);
    drop(lease);
    let copy = tempfile::tempdir().unwrap();
    assert!(Command::new("cp")
        .arg("-a")
        .arg(workspace.path().join(".struo"))
        .arg(copy.path())
        .status()
        .unwrap()
        .success());
    let _copy_lease = WorkspaceExecutionLease::acquire(copy.path(), true)
        .await
        .unwrap();
    let copied = LocalExecutionState::open(copy.path(), BUDGET).unwrap();
    assert_ne!(original_key, copied.workspace_key());
    let transaction = copied.begin(A, "same", 0, false).await.unwrap();
    assert!(!copy.path().join(A).join("history").exists());
    transaction.commit().await.unwrap();
    let _lease = WorkspaceExecutionLease::acquire(workspace.path(), true)
        .await
        .unwrap();
    let state = LocalExecutionState::open(workspace.path(), BUDGET).unwrap();
    assert_eq!(original_key, state.workspace_key());
    let path = workspace
        .path()
        .join(".struo/local-execution-state/records/a.json");
    let mut record: Record = records::read(&path).unwrap();
    record.boot = "a-previous-boot".into();
    records::write(&path, &record).unwrap();
    let transaction = state.begin(A, "same", 0, false).await.unwrap();
    assert!(!workspace.path().join(A).join("history").exists());
    transaction.commit().await.unwrap();
}

#[tokio::test]
async fn aliases_pins_reservations_eviction_and_actual_overrun() {
    let (workspace, _lease, state) = setup().await;
    let a = state.begin(A, "same", 80 * 1024, false).await.unwrap();
    assert!(state.clone().begin(A, "same", 0, false).await.is_err());
    let other_manager = LocalExecutionState::open(workspace.path(), BUDGET).unwrap();
    assert!(other_manager.begin(A, "same", 0, false).await.is_err());
    // Growth that cannot fit beside an active writer waits for its release,
    // while growth beyond the whole budget fails at once.
    assert!(state.begin(B, "same", 2 * BUDGET, false).await.is_err());
    let waiting = tokio::spawn({
        let state = state.clone();
        async move { state.begin(B, "same", 80 * 1024, false).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiting.is_finished());
    assert!(workspace.path().join(A).is_dir());
    a.commit().await.unwrap();
    drop(
        tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    let b = state.begin(B, "same", 0, false).await.unwrap();
    fs::write(workspace.path().join(B).join("large"), vec![0; 90 * 1024]).unwrap();
    b.commit().await.unwrap();
    let a = state.begin(A, "same", 80 * 1024, false).await.unwrap();
    assert!(!workspace.path().join(B).exists());
    fs::write(
        workspace.path().join(A).join("too-large"),
        vec![0; 150 * 1024],
    )
    .unwrap();
    assert!(a.commit().await.is_err());
    assert!(!workspace.path().join(A).exists());
    let record: Record = records::read(
        &workspace
            .path()
            .join(".struo/local-execution-state/records/a.json"),
    )
    .unwrap();
    assert!(!record.ready);
}

#[tokio::test]
async fn rejects_unleased_traversal_symlinks_and_oversized_records() {
    let workspace = tempfile::tempdir().unwrap();
    assert!(LocalExecutionState::open(workspace.path(), BUDGET).is_err());
    let shared = WorkspaceExecutionLease::acquire(workspace.path(), false)
        .await
        .unwrap();
    assert!(LocalExecutionState::open(workspace.path(), BUDGET).is_err());
    drop(shared);
    let _exclusive = WorkspaceExecutionLease::acquire(workspace.path(), true)
        .await
        .unwrap();
    let state = LocalExecutionState::open(workspace.path(), BUDGET).unwrap();
    for path in [
        "/tmp/outside",
        ".struo/local-execution-state/data/../other",
        ".struo/local-execution-state/data/a/b",
    ] {
        assert!(state.begin(path, "same", 0, false).await.is_err());
    }
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), workspace.path().join(A)).unwrap();
    assert!(state.begin(A, "same", 0, false).await.is_err());
    assert!(outside.path().is_dir());
    fs::remove_file(workspace.path().join(A)).unwrap();
    fs::write(
        workspace
            .path()
            .join(".struo/local-execution-state/records/a.json"),
        vec![b'x'; 20000],
    )
    .unwrap();
    let transaction = state.begin(A, "same", 0, false).await.unwrap();
    transaction.commit().await.unwrap();
}

#[tokio::test]
async fn shared_gates_coexist_but_exclusive_wait_is_cancellable() {
    let workspace = tempfile::tempdir().unwrap();
    let first = WorkspaceExecutionLease::acquire(workspace.path(), false)
        .await
        .unwrap();
    let second = WorkspaceExecutionLease::acquire(workspace.path(), false)
        .await
        .unwrap();
    assert!(tokio::time::timeout(
        Duration::from_millis(100),
        WorkspaceExecutionLease::acquire(workspace.path(), true)
    )
    .await
    .is_err());
    drop(first);
    drop(second);
    let exclusive = WorkspaceExecutionLease::acquire(workspace.path(), true)
        .await
        .unwrap();
    assert!(tokio::time::timeout(
        Duration::from_millis(100),
        WorkspaceExecutionLease::acquire(workspace.path(), false)
    )
    .await
    .is_err());
    drop(exclusive);
}

#[tokio::test]
async fn unrelated_exec_does_not_inherit_leases_and_commit_waits_for_writers() {
    let (workspace, lease, state) = setup().await;
    let transaction = state.begin(A, "same", 0, false).await.unwrap();
    // /proc names each open descriptor's file; macOS has no equivalent.
    #[cfg(target_os = "linux")]
    {
        let output = Command::new("/bin/sh")
            .args(["-c", "ls -l /proc/self/fd"])
            .output()
            .unwrap();
        let lease_path = workspace
            .path()
            .join(".struo/locks/workspace-build.lock")
            .canonicalize()
            .unwrap();
        assert!(!String::from_utf8_lossy(&output.stdout).contains(lease_path.to_str().unwrap()));
    }
    // A child that leaked family B's lease descriptor would hold its lock and delay the commit.
    let other = state.begin(B, "same", 0, false).await.unwrap();
    let mut unrelated = Command::new("/bin/sleep").arg("5").spawn().unwrap();
    tokio::time::timeout(Duration::from_secs(1), other.commit())
        .await
        .expect("an unrelated child must not hold family leases")
        .unwrap();
    unrelated.kill().unwrap();
    unrelated.wait().unwrap();
    let mut command = tokio::process::Command::new("/bin/sleep");
    command.arg("0.3");
    inherit_workspace_execution_lease(workspace.path(), &mut command).unwrap();
    let mut writer = command.spawn().unwrap();
    drop(command);
    let mut commit = Box::pin(transaction.commit());
    assert!(tokio::time::timeout(Duration::from_millis(75), &mut commit)
        .await
        .is_err());
    writer.wait().await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), commit)
        .await
        .unwrap()
        .unwrap();
    drop(state);
    drop(lease);
}

#[tokio::test]
async fn independent_families_admit_together_and_cancelled_commit_stays_dirty() {
    let (workspace, _lease, state) = setup().await;
    let (a, b) = tokio::join!(
        state.begin(A, "same", 100, false),
        state.begin(B, "same", 100, false)
    );
    let a = a.unwrap();
    let b = b.unwrap();
    let mut command = tokio::process::Command::new("/bin/sleep");
    command.arg("10");
    inherit_workspace_execution_lease(workspace.path(), &mut command).unwrap();
    let mut writer = command.spawn().unwrap();
    drop(command);
    assert!(tokio::time::timeout(Duration::from_millis(50), a.commit())
        .await
        .is_err());
    let record_path = workspace
        .path()
        .join(".struo/local-execution-state/records/a.json");
    assert!(!records::read::<Record>(&record_path).unwrap().ready);
    writer.kill().await.unwrap();
    writer.wait().await.unwrap();
    b.commit().await.unwrap();
    assert!(!records::read::<Record>(&record_path).unwrap().ready);
    state
        .begin(A, "same", 0, false)
        .await
        .unwrap()
        .commit()
        .await
        .unwrap();
}

#[tokio::test]
async fn writer_owner_subprocess() {
    let Some(workspace) = std::env::var_os("STRUO_LEASE_TEST_WORKSPACE") else {
        return;
    };
    let workspace = Path::new(&workspace);
    let _lease = WorkspaceExecutionLease::acquire(workspace, true)
        .await
        .unwrap();
    let state = LocalExecutionState::open(workspace, BUDGET).unwrap();
    let _transaction = state.begin(A, "same", 0, false).await.unwrap();
    // The bounded descendant keeps writing after its CLI and leader die.
    let script = "(echo $$ > writer-ready; i=0; while [ ! -f stop ] && [ $i -lt 500 ]; do printf x >> .struo/local-execution-state/data/a/history; i=$((i+1)); sleep 0.02; done) & wait";
    if std::env::var_os("STRUO_LEASE_TEST_DIRECT").is_some() {
        let mut command = tokio::process::Command::new("/bin/sh");
        command
            .args(["-c", script])
            .current_dir(workspace)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        inherit_workspace_execution_lease(workspace, &mut command).unwrap();
        let mut child = crate::ActionProcessGroup::spawn(&mut command).unwrap();
        child.reap().await.unwrap();
    } else {
        let cache = struo_cas::CacheProvider::Local(struo_cas::Cas::open(workspace.join("cas")));
        let argv = vec!["/bin/sh".into(), "-c".into(), script.into()];
        crate::local::execute_command(
            crate::local::Invocation {
                guard_prefix: 0,
                argv: &argv,
                env: &BTreeMap::new(),
                cwd: None,
                timeout_ms: None,
                redirect: crate::local::Redirect::default(),
                network: crate::NetworkPolicy::Unrestricted,
                read_only_workspace: false,
                workspace_artifacts: None,
                outputs: &[],
                success_exit_codes: &[0],
                lease: None,
                trace: None,
            },
            workspace,
            &cache,
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn sigkill_owner_keeps_gate_and_family_locked_until_orphan_writes_stop() {
    for direct in [false, true] {
        let workspace = tempfile::tempdir().unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "local_state::tests::writer_owner_subprocess",
                "--nocapture",
            ])
            .env("STRUO_LEASE_TEST_WORKSPACE", workspace.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if direct {
            command.env("STRUO_LEASE_TEST_DIRECT", "1");
        }
        let mut owner = command.spawn().unwrap();
        let history = workspace.path().join(A).join("history");
        tokio::time::timeout(Duration::from_secs(5), async {
            while fs::metadata(&history).map_or(0, |m| m.len()) < 2 {
                assert!(
                    owner.try_wait().unwrap().is_none(),
                    "owner exited before writer started"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        owner.kill().unwrap();
        owner.wait().unwrap();
        let leader = fs::read_to_string(workspace.path().join("writer-ready")).unwrap();
        assert!(Command::new("kill")
            .args(["-9", leader.trim()])
            .status()
            .unwrap()
            .success());
        let before = fs::metadata(&history).unwrap().len();
        tokio::time::sleep(Duration::from_millis(125)).await;
        assert!(
            fs::metadata(&history).unwrap().len() > before,
            "orphan must demonstrably keep writing after owner SIGKILL"
        );
        for path in [
            ".struo/locks/workspace-build.lock",
            ".struo/locks/local-execution-state/a.lock",
        ] {
            let file = lock_file(&workspace.path().join(path)).unwrap();
            assert_eq!(
                try_lock(&file, true).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
        assert!(tokio::time::timeout(
            Duration::from_millis(100),
            WorkspaceExecutionLease::acquire(workspace.path(), true)
        )
        .await
        .is_err());
        fs::write(workspace.path().join("stop"), "").unwrap();
        let _lease = tokio::time::timeout(
            Duration::from_secs(5),
            WorkspaceExecutionLease::acquire(workspace.path(), true),
        )
        .await
        .unwrap()
        .unwrap();
        let state = LocalExecutionState::open(workspace.path(), BUDGET).unwrap();
        let transaction = state.begin(A, "same", 0, false).await.unwrap();
        assert!(
            !history.exists(),
            "recovery discards interrupted state only after writers exit"
        );
        transaction.commit().await.unwrap();
    }
}

#[tokio::test]
async fn scoped_leases_do_not_block_unrelated_family_commits() {
    let (workspace, _gate, state) = setup().await;
    let a = state.begin(A, "same", 0, false).await.unwrap();
    let b = state.begin(B, "same", 0, false).await.unwrap();

    let resources = crate::ExecutorResources::new(std::sync::Arc::new(crate::ResourcePool::new(
        crate::ResourceLimits::new(2, 1 << 30),
    )));
    let permit_b = resources
        .acquire(crate::Executor::Local, &crate::ResourceRequest::default())
        .await
        .with_local_state_lease(Some(&b));
    let cache = struo_cas::CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cas")));

    let workspace_path = workspace.path().to_path_buf();
    let b_cache = cache.clone();
    let runner_b = tokio::spawn(async move {
        let argv = vec!["/bin/sleep".into(), "0.4".into()];
        crate::local::execute_command(
            crate::local::Invocation {
                guard_prefix: 0,
                argv: &argv,
                env: &BTreeMap::new(),
                cwd: None,
                timeout_ms: None,
                redirect: crate::local::Redirect::default(),
                network: crate::NetworkPolicy::Unrestricted,
                read_only_workspace: false,
                workspace_artifacts: None,
                outputs: &[],
                success_exit_codes: &[0],
                lease: Some(&permit_b),
                trace: None,
            },
            &workspace_path,
            &b_cache,
        )
        .await
        .unwrap();
    });

    // Give child B time to spawn and inherit its scoped lease.
    tokio::time::sleep(Duration::from_millis(60)).await;

    // Family A has no writer and must commit immediately without waiting for B's child.
    tokio::time::timeout(Duration::from_millis(100), a.commit())
        .await
        .expect("family A commit must not block on unrelated family B child")
        .unwrap();

    // Family B must still wait for its own writer to exit before committing.
    let mut commit_b = Box::pin(b.commit());
    assert!(
        tokio::time::timeout(Duration::from_millis(75), &mut commit_b)
            .await
            .is_err(),
        "family B commit must still wait for its own writer"
    );
    runner_b.await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), commit_b)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn portable_state_seeds_new_checkout_without_sharing_inodes_or_blocking_busy_donors() {
    use std::os::unix::fs::MetadataExt;

    let donors = tempfile::tempdir().unwrap();
    let open = |workspace: &Path| {
        LocalExecutionState::open_with_donors(workspace, BUDGET, donors.path().to_path_buf())
            .unwrap()
    };
    let assert_does_not_seed = |compat: &'static str, portable: bool| {
        let donor_dir = donors.path().to_path_buf();
        async move {
            let receiver = tempfile::tempdir().unwrap();
            let lease = WorkspaceExecutionLease::acquire(receiver.path(), true)
                .await
                .unwrap();
            let state =
                LocalExecutionState::open_with_donors(receiver.path(), BUDGET, donor_dir).unwrap();
            let tx = state.begin(A, compat, 1024, portable).await.unwrap();
            assert!(!receiver.path().join(A).join("session/graph.bin").exists());
            drop(tx);
            drop(lease);
        }
    };

    // Donor commits portable state with nested files.
    let first = tempfile::tempdir().unwrap();
    let first_lease = WorkspaceExecutionLease::acquire(first.path(), true)
        .await
        .unwrap();
    let first_state = open(first.path());
    let tx = first_state.begin(A, "compat-v1", 1024, true).await.unwrap();
    let nested = first.path().join(A).join("session");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("graph.bin"), "seeded-bytes").unwrap();
    tx.commit().await.unwrap();
    let donor_ino = fs::metadata(nested.join("graph.bin")).unwrap().ino();

    // Busy donor is skipped without blocking.
    assert_does_not_seed("compat-v1", true).await;

    // Release donor gate and confirm the kernel sees it unlocked (sibling tests
    // in this binary fork subprocesses that briefly hold CLOEXEC FDs until exec).
    drop(first_state);
    drop(first_lease);
    drop(
        WorkspaceExecutionLease::acquire(first.path(), false)
            .await
            .unwrap(),
    );

    // Non-portable requests and mismatched compatibility never import donor state.
    assert_does_not_seed("compat-v1", false).await;
    assert_does_not_seed("compat-v2", true).await;

    // A compatible portable receiver clones the donor's state into independent files.
    let second = tempfile::tempdir().unwrap();
    let second_lease = WorkspaceExecutionLease::acquire(second.path(), true)
        .await
        .unwrap();
    let second_state = open(second.path());
    let tx = second_state
        .begin(A, "compat-v1", 1024, true)
        .await
        .unwrap();
    let cloned = second.path().join(A).join("session/graph.bin");
    assert_eq!(fs::read_to_string(&cloned).unwrap(), "seeded-bytes");
    assert_ne!(
        fs::metadata(&cloned).unwrap().ino(),
        donor_ino,
        "seeded file must not share a mutable inode with its donor"
    );
    fs::write(&cloned, "receiver-edit").unwrap();
    assert_eq!(
        fs::read_to_string(nested.join("graph.bin")).unwrap(),
        "seeded-bytes"
    );
    tx.commit().await.unwrap();

    // Deleting the original donor leaves a third checkout seeding cleanly from the second.
    drop(first);
    drop(second_state);
    drop(second_lease);
    drop(
        WorkspaceExecutionLease::acquire(second.path(), false)
            .await
            .unwrap(),
    );
    let third = tempfile::tempdir().unwrap();
    let _third_lease = WorkspaceExecutionLease::acquire(third.path(), true)
        .await
        .unwrap();
    let third_state = open(third.path());
    let tx = third_state.begin(A, "compat-v1", 1024, true).await.unwrap();
    assert_eq!(
        fs::read_to_string(third.path().join(A).join("session/graph.bin")).unwrap(),
        "receiver-edit"
    );
    drop(tx);
}

#[tokio::test]
async fn failed_begin_preserves_prior_family_usage_for_later_eviction() {
    let (workspace, _lease, state) = setup().await;
    let first = state.begin(A, "compat-v1", 1024, false).await.unwrap();
    let payload = workspace.path().join(A).join("retained.bin");
    fs::write(&payload, vec![b'x'; 90 * 1024]).unwrap();
    first.commit().await.unwrap();
    assert!(payload.exists());

    // Incompatible attempt that fails budget admission must not zero out A's
    // tracked usage while its 90 KiB directory is still on disk.
    let err = state
        .begin(A, "compat-v2", BUDGET + 1, false)
        .await
        .err()
        .expect("growth above budget should fail");
    assert!(err.to_string().contains("disk budget"), "{err:#}");
    assert!(payload.exists());

    // Family B requesting 60 KiB pushes total (90 + 60 = 150 KiB) past the
    // 128 KiB budget and must evict A.
    let second = state.begin(B, "compat-v1", 60 * 1024, false).await.unwrap();
    assert!(
        !payload.exists(),
        "retained bytes of family A should have been evicted after failed begin"
    );
    drop(second);
}

#[tokio::test]
async fn failed_prepare_without_data_dir_does_not_poison_later_begin() {
    let (workspace, _lease, state) = setup().await;
    // Block persisting records/a.json with a directory so prepared fails before
    // data/a is ever created (works regardless of filesystem permissions or UID).
    let record_blocker = workspace
        .path()
        .join(".struo/local-execution-state/records/a.json");
    fs::create_dir(&record_blocker).unwrap();
    let err = state
        .begin(A, "compat-v1", 1024, false)
        .await
        .err()
        .expect("persisting a record over a directory should fail");
    assert!(
        !workspace.path().join(A).exists(),
        "data dir should not exist after write failure: {err:#}"
    );

    let tx = state
        .begin(B, "compat-v1", 1024, false)
        .await
        .expect("subsequent begin for another family must not fail with ENOENT");
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn uncertain_family_missing_data_dir_is_cleared_during_reserve() {
    let (workspace, _lease, state) = setup().await;
    let first = state.begin(A, "compat-v1", 1024, false).await.unwrap();
    // Simulate a failed reset or external removal before an uncommitted drop.
    fs::remove_dir_all(workspace.path().join(A)).unwrap();
    drop(first);

    let second = state
        .begin(B, "compat-v1", 1024, false)
        .await
        .expect("reserve must drop missing uncertain family instead of failing");
    second.commit().await.unwrap();
}

#[tokio::test]
async fn idle_state_opens_beside_stateless_builds_and_remembers_built_steps() {
    let workspace = tempfile::tempdir().unwrap();
    let _build = WorkspaceExecutionLease::acquire(workspace.path(), false)
        .await
        .unwrap();
    let open = || LocalExecutionState::open_if_idle(workspace.path(), BUDGET).unwrap();
    let state = open().unwrap();
    assert!(!state.has_built(A));
    state.mark_built(A).unwrap();
    assert!(state.has_built(A) && !state.has_built(B));
    drop(state);
    let elsewhere = fs::File::open(workspace.path().join(".struo/locks/local-state-owner.lock"));
    let elsewhere = elsewhere.unwrap();
    retry(|| try_lock(&elsewhere, true).ok()).await;
    assert!(open().is_none());
    drop(elsewhere);
    let state = retry(open).await;
    assert!(state.has_built(A) && !state.has_built(B));
}

#[test]
fn boot_identity_is_a_stable_uuid_on_supported_hosts() {
    let boot = records::boot().unwrap();
    assert!(uuid::Uuid::parse_str(&boot).is_ok(), "{boot}");
    assert_eq!(boot, records::boot().unwrap());
}
