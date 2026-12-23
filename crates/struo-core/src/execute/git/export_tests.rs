use super::*;

#[tokio::test]
async fn git_acquire_rejects_tag_objects_and_missing_commits() {
    let origin = tempfile::tempdir().unwrap();
    repository(origin.path());
    git(origin.path(), &["tag", "-a", "fixture", "-m", "annotated"]);
    let tag = git(origin.path(), &["rev-parse", "refs/tags/fixture"]);
    let tree = git(origin.path(), &["rev-parse", "HEAD^{tree}"]);
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    for revision in [tag, tree, "0".repeat(40)] {
        assert!(runner.run(&action(origin.path(), &revision)).await.is_err());
        assert!(!workspace.path().join("out/source").exists());
    }
}

#[tokio::test]
async fn git_acquire_accepts_sha256_commit_ids() {
    let origin = tempfile::tempdir().unwrap();
    git(
        origin.path(),
        &["init", "--quiet", "--object-format=sha256"],
    );
    let revision = repository(origin.path());
    assert_eq!(revision.len(), 64);
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    runner.run(&action(origin.path(), &revision)).await.unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("out/source/data")).unwrap(),
        b"raw\0content\r\n"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn git_acquire_preserves_executable_bits_and_safe_links_on_cache_restore() {
    use std::os::unix::fs::PermissionsExt as _;
    let origin = tempfile::tempdir().unwrap();
    repository(origin.path());
    std::fs::set_permissions(
        origin.path().join("data"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::os::unix::fs::symlink("data", origin.path().join("link")).unwrap();
    git(origin.path(), &["add", "."]);
    git(origin.path(), &["commit", "--quiet", "-m", "mode and link"]);
    let revision = git(origin.path(), &["rev-parse", "HEAD"]);
    let workspace = tempfile::tempdir().unwrap();
    let other_workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let requested = action(origin.path(), &revision);
    runner.run(&requested).await.unwrap();
    origin.close().unwrap();
    let other_runner = Runner::new(
        Cas::open(storage.path()),
        other_workspace.path(),
        RunOpts::default(),
    );
    assert_eq!(
        other_runner.run(&requested).await.unwrap().cache,
        CacheState::Hit
    );
    let output = other_workspace.path().join("out/source");
    assert_eq!(
        std::fs::metadata(output.join("data"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(
        std::fs::read_link(output.join("link")).unwrap(),
        Path::new("data")
    );
    assert_eq!(
        std::fs::metadata(&output).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[cfg(unix)]
#[tokio::test]
async fn git_acquire_rejects_links_that_could_import_host_data() {
    let origin = tempfile::tempdir().unwrap();
    repository(origin.path());
    std::os::unix::fs::symlink("../../outside-secret", origin.path().join("link")).unwrap();
    git(origin.path(), &["add", "."]);
    git(origin.path(), &["commit", "--quiet", "-m", "escaping link"]);
    let revision = git(origin.path(), &["rev-parse", "HEAD"]);
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("outside-secret"), "not-an-output").unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let error = runner
        .run(&action(origin.path(), &revision))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("symbolic link"), "{error}");
    assert!(!workspace.path().join("out/source").exists());
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("outside-secret")).unwrap(),
        "not-an-output"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn git_acquire_refuses_symlinked_destinations_before_cache_restore() {
    let origin = tempfile::tempdir().unwrap();
    let revision = repository(origin.path());
    let workspace = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let requested = action(origin.path(), &revision);
    runner.run(&requested).await.unwrap();
    std::fs::remove_dir_all(workspace.path().join("out")).unwrap();
    std::os::unix::fs::symlink(external.path(), workspace.path().join("out")).unwrap();
    assert!(runner.run(&requested).await.is_err());
    assert!(!external.path().join("source").exists());
}

#[tokio::test]
async fn git_acquire_rejects_explicit_empty_subtrees_preserving_previous_output() {
    use std::io::Write as _;
    use std::process::Stdio;

    fn plumbing(root: &Path, args: &[&str], input: &[u8]) -> String {
        let mut child = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    let origin = tempfile::tempdir().unwrap();
    repository(origin.path());
    let empty = plumbing(origin.path(), &["mktree"], b"");
    let link = plumbing(origin.path(), &["hash-object", "-w", "--stdin"], b"empty");
    let root = plumbing(
        origin.path(),
        &["mktree"],
        format!("040000 tree {empty}\tempty\n120000 blob {link}\tlink\n").as_bytes(),
    );
    let revision = plumbing(
        origin.path(),
        &["commit-tree", &root],
        b"explicit empty subtree\n",
    );
    git(
        origin.path(),
        &["update-ref", "refs/heads/empty-subtree", &revision],
    );
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join("out/source")).unwrap();
    std::fs::write(workspace.path().join("out/source/previous"), b"unchanged").unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let error = runner
        .run(&action(origin.path(), &revision))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("empty subtree"), "{error}");
    assert_eq!(
        std::fs::read(workspace.path().join("out/source/previous")).unwrap(),
        b"unchanged"
    );
    assert!(!workspace.path().join("out/source/link").exists());
}

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
#[tokio::test]
async fn git_acquire_misses_and_retained_cache_results_exchange_existing_roots() {
    use std::os::unix::fs::MetadataExt as _;

    let origin = tempfile::tempdir().unwrap();
    let revision = repository(origin.path());
    let workspace = tempfile::tempdir().unwrap();
    let output = workspace.path().join("out/source");
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("previous"), b"previous").unwrap();
    let previous = std::fs::File::open(&output).unwrap();
    let storage = tempfile::tempdir().unwrap();
    let cache = struo_cas::CacheProvider::open_local(storage.path());
    let runner = Runner::with_cache(cache.clone(), workspace.path(), RunOpts::default());
    let requested = action(origin.path(), &revision);
    let acquired = runner.run(&requested).await.unwrap();
    assert_eq!(acquired.cache, CacheState::Miss);
    assert_ne!(
        previous.metadata().unwrap().ino(),
        std::fs::metadata(&output).unwrap().ino()
    );
    assert!(!output.join("previous").exists());
    let digest = acquired.result.outputs["out/source"];
    assert!(cache
        .get_blob(&digest)
        .await
        .unwrap()
        .starts_with(crate::directory_blob::ATOMIC_DIRECTORY_BLOB_MAGIC));

    origin.close().unwrap();
    std::fs::write(output.join("data"), b"modified").unwrap();
    let previous = std::fs::File::open(&output).unwrap();
    assert_eq!(runner.run(&requested).await.unwrap().cache, CacheState::Hit);
    assert_ne!(
        previous.metadata().unwrap().ino(),
        std::fs::metadata(&output).unwrap().ino()
    );
    assert_eq!(
        std::fs::read(output.join("data")).unwrap(),
        b"raw\0content\r\n"
    );

    std::fs::write(output.join("data"), b"modified again").unwrap();
    let previous = std::fs::File::open(&output).unwrap();
    // Retained graph outcomes only carry output digests, not the producing Action.
    crate::outputs::restore(&acquired.result, workspace.path(), &cache)
        .await
        .unwrap();
    assert_ne!(
        previous.metadata().unwrap().ino(),
        std::fs::metadata(&output).unwrap().ino()
    );
    assert_eq!(
        std::fs::read(output.join("data")).unwrap(),
        b"raw\0content\r\n"
    );
}

#[cfg(windows)]
#[tokio::test]
async fn git_acquire_writes_links_as_files_on_windows_and_restores_them() {
    let origin = tempfile::tempdir().unwrap();
    repository(origin.path());
    std::fs::write(origin.path().join("target"), "docs/data").unwrap();
    let link = git(origin.path(), &["hash-object", "-w", "target"]);
    let script = git(origin.path(), &["rev-parse", "HEAD:data"]);
    git(
        origin.path(),
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{link},link"),
        ],
    );
    git(
        origin.path(),
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100755,{script},script"),
        ],
    );
    git(
        origin.path(),
        &["commit", "--quiet", "-m", "link and script"],
    );
    let revision = git(origin.path(), &["rev-parse", "HEAD"]);
    let storage = tempfile::tempdir().unwrap();
    let requested = action(origin.path(), &revision);
    for expected in [CacheState::Miss, CacheState::Hit] {
        let workspace = tempfile::tempdir().unwrap();
        let runner = Runner::new(
            Cas::open(storage.path()),
            workspace.path(),
            RunOpts::default(),
        );
        assert_eq!(runner.run(&requested).await.unwrap().cache, expected);
        let output = workspace.path().join("out/source");
        assert_eq!(std::fs::read(output.join("link")).unwrap(), b"docs/data");
        assert_eq!(
            std::fs::read(output.join("script")).unwrap(),
            b"raw\0content\r\n"
        );
    }
}
