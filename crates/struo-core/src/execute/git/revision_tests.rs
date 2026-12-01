use super::*;

fn observation(origin: &Path, expression: &str) -> Action {
    serde_json::from_value(serde_json::json!({
        "kind": "fetch_response",
        "url": format!("git+{}", reqwest::Url::from_file_path(origin).unwrap()),
        "git_revision": expression,
        "destination": "revision",
        "trust_identity": "fixture-v1",
        "refresh_identity": "first",
        "max_bytes": 1024,
    }))
    .unwrap()
}

#[tokio::test]
async fn object_prefix_observations_ignore_hexadecimal_refs() {
    for format in ["sha1", "sha256"] {
        let origin = tempfile::tempdir().unwrap();
        git(
            origin.path(),
            &["init", "--quiet", &format!("--object-format={format}")],
        );
        let first = repository(origin.path());
        std::fs::write(origin.path().join("second"), "second").unwrap();
        git(origin.path(), &["add", "."]);
        git(origin.path(), &["commit", "--quiet", "-m", "second"]);
        let second = git(origin.path(), &["rev-parse", "HEAD"]);
        git(origin.path(), &["branch", &first[..7], &second]);
        git(origin.path(), &["branch", &second[..7], &first]);
        git(origin.path(), &["branch", "deadbeef", &second]);
        git(
            origin.path(),
            &["update-ref", &format!("refs/heads/{first}"), &second],
        );
        git(
            origin.path(),
            &["update-ref", &format!("refs/tags/{first}"), &second],
        );
        git(
            origin.path(),
            &["update-ref", &format!("refs/heads/{second}"), &first],
        );
        git(
            origin.path(),
            &["update-ref", &format!("refs/tags/{second}"), &first],
        );
        git(
            origin.path(),
            &["tag", "-a", "annotated", "-m", "tag", "HEAD"],
        );
        let annotated = git(origin.path(), &["rev-parse", "refs/tags/annotated"]);
        let workspace = tempfile::tempdir().unwrap();
        let storage = tempfile::tempdir().unwrap();
        let runner = Runner::new(
            Cas::open(storage.path()),
            workspace.path(),
            RunOpts::default(),
        );
        for (expression, expected) in [
            (first[..7].to_owned(), format!("{first}\n")),
            (format!("{}~1", &second[..7]), format!("{first}\n")),
            (first.clone(), format!("{first}\n")),
            (format!("{second}~1"), format!("{first}\n")),
            (format!("{}^{{}}~1", &annotated[..8]), format!("{first}\n")),
            (first[..8].to_uppercase(), format!("{first}\n")),
        ] {
            let mut value = serde_json::to_value(observation(origin.path(), &expression)).unwrap();
            value["git_object_prefix"] = true.into();
            let requested: Action = serde_json::from_value(value).unwrap();
            assert_eq!(runner.run(&requested).await.unwrap().result.exit_code, 0);
            assert_eq!(
                std::fs::read_to_string(workspace.path().join("revision/body")).unwrap(),
                expected
            );
        }
        let mut value = serde_json::to_value(observation(origin.path(), "deadbeef")).unwrap();
        value["git_object_prefix"] = true.into();
        assert!(runner
            .run(&serde_json::from_value(value).unwrap())
            .await
            .is_err());
        let ordinary = observation(origin.path(), &first[..7]);
        runner.run(&ordinary).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("revision/body")).unwrap(),
            format!("{second}\n")
        );
        let mut value = serde_json::to_value(observation(origin.path(), &first[..7])).unwrap();
        value["git_object_prefix"] = true.into();
        value["cache_only"] = true.into();
        value["destination"] = "remapped".into();
        value["input_digest"] =
            serde_json::to_value(struo_cas::Digest::of_bytes(b"other context")).unwrap();
        std::fs::remove_dir_all(origin.path()).unwrap();
        assert_eq!(
            runner
                .run(&serde_json::from_value(value).unwrap())
                .await
                .unwrap()
                .cache,
            CacheState::Hit
        );
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("remapped/body")).unwrap(),
            format!("{first}\n")
        );
    }
}

#[tokio::test]
async fn object_prefix_ambiguity_is_checked_before_commit_peeling() {
    use sha1::Digest as _;
    let origin = tempfile::tempdir().unwrap();
    let first = repository(origin.path());
    let bytes = (0..2_000_000)
        .find_map(|index| {
            let bytes = format!("collision-{index}");
            let object = format!("blob {}\0{bytes}", bytes.len());
            let hash = format!("{:x}", sha1::Sha1::digest(object.as_bytes()));
            hash.starts_with(&first[..4]).then_some(bytes)
        })
        .expect("bounded fixture search should find a four-digit collision");
    std::fs::write(origin.path().join("collision"), bytes).unwrap();
    git(origin.path(), &["add", "."]);
    git(
        origin.path(),
        &["commit", "--quiet", "-m", "retain collision"],
    );
    assert!(
        git(
            origin.path(),
            &["rev-parse", &format!("--disambiguate={}", &first[..4])]
        )
        .lines()
        .count()
            >= 2
    );
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let mut value = serde_json::to_value(observation(origin.path(), &first[..4])).unwrap();
    value["git_object_prefix"] = true.into();
    assert!(runner
        .run(&serde_json::from_value(value).unwrap())
        .await
        .is_err());
    assert!(!workspace.path().join("revision/body").exists());
}

#[tokio::test]
async fn historical_revision_observations_are_exact_and_replay_without_the_origin() {
    let origin = tempfile::tempdir().unwrap();
    let first = repository(origin.path());
    git(origin.path(), &["branch", "-M", "main"]);
    git(origin.path(), &["tag", "-a", "old", "-m", "annotated"]);
    git(
        origin.path(),
        &["tag", "-a", "annotated/answer+42", "-m", "annotated"],
    );
    std::fs::write(origin.path().join("second"), "second").unwrap();
    git(origin.path(), &["add", "."]);
    git(origin.path(), &["commit", "--quiet", "-m", "second"]);
    let second = git(origin.path(), &["rev-parse", "HEAD"]);
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let mut raw = observation(origin.path(), "unused");
    if let Action::FetchResponse { git_revision, .. } = &mut raw {
        *git_revision = None;
    }
    runner.run(&raw).await.unwrap();
    assert!(
        std::fs::read_to_string(workspace.path().join("revision/body"))
            .unwrap()
            .contains("\tHEAD\n")
    );
    std::fs::remove_dir_all(workspace.path().join("revision")).unwrap();
    for (expression, expected) in [
        (&first[..8], &first),
        ("origin/main~1", &first),
        ("old", &first),
        ("main~1", &first),
        ("HEAD~1", &first),
        ("HEAD", &second),
        ("refs/heads/main", &second),
        ("refs/tags/old", &first),
        ("annotated/answer+42^{}", &first),
        ("annotated/answer+42^{commit}", &first),
    ] {
        let requested = observation(origin.path(), expression);
        assert_eq!(runner.run(&requested).await.unwrap().result.exit_code, 0);
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("revision/body")).unwrap(),
            format!("{expected}\n")
        );
        std::fs::remove_dir_all(workspace.path().join("revision")).unwrap();
    }
    let mut requested = observation(origin.path(), "origin/main~1");
    if let Action::FetchResponse {
        cache_only,
        destination,
        input_digest,
        ..
    } = &mut requested
    {
        *cache_only = true;
        *destination = "remapped".try_into().unwrap();
        *input_digest = Some(struo_cas::Digest::of_bytes(b"different lowering context"));
    }
    std::fs::remove_dir_all(origin.path()).unwrap();
    assert_eq!(runner.run(&requested).await.unwrap().cache, CacheState::Hit);
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("remapped/body")).unwrap(),
        format!("{first}\n")
    );
    if let Action::FetchResponse {
        refresh_identity, ..
    } = &mut requested
    {
        *refresh_identity = "uncaptured-refresh".into();
    }
    assert!(runner.run(&requested).await.is_err());
}

#[tokio::test]
async fn invalid_revision_observations_never_fall_back_to_head() {
    let origin = tempfile::tempdir().unwrap();
    repository(origin.path());
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    for expression in [
        "missing~1",
        "--help",
        "HEAD:data",
        "",
        "HEAD\n",
        "HEAD^{tree}",
        "HEAD..HEAD",
    ] {
        assert!(
            runner
                .run(&observation(origin.path(), expression))
                .await
                .is_err(),
            "{expression:?}"
        );
        assert!(!workspace.path().join("revision/body").exists());
    }
}

#[tokio::test]
async fn historical_observations_bind_refresh_and_trust_to_the_selected_expression() {
    let origin = tempfile::tempdir().unwrap();
    let first = repository(origin.path());
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let mut requested = observation(origin.path(), "HEAD");
    runner.run(&requested).await.unwrap();
    std::fs::write(origin.path().join("new"), "changed").unwrap();
    git(origin.path(), &["add", "."]);
    git(origin.path(), &["commit", "--quiet", "-m", "new"]);
    let second = git(origin.path(), &["rev-parse", "HEAD"]);
    std::fs::remove_dir_all(workspace.path().join("revision")).unwrap();
    runner.run(&requested).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("revision/body")).unwrap(),
        format!("{first}\n")
    );
    if let Action::FetchResponse {
        refresh_identity, ..
    } = &mut requested
    {
        *refresh_identity = "next".into();
    }
    runner.run(&requested).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("revision/body")).unwrap(),
        format!("{second}\n")
    );
    let mut response_files: Vec<_> = std::fs::read_dir(workspace.path().join("revision"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    response_files.sort();
    assert_eq!(response_files, ["body", "response.json"]);
    if let Action::FetchResponse {
        trust_identity,
        cache_only,
        ..
    } = &mut requested
    {
        *trust_identity = "changed-policy".into();
        *cache_only = true;
    }
    assert!(runner.run(&requested).await.is_err());
}

#[tokio::test]
async fn historical_observations_resolve_named_refs_when_remote_head_is_dangling() {
    let origin = tempfile::tempdir().unwrap();
    let revision = repository(origin.path());
    git(origin.path(), &["branch", "-M", "main"]);
    git(origin.path(), &["tag", "known"]);
    git(
        origin.path(),
        &["symbolic-ref", "HEAD", "refs/heads/missing"],
    );
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    for expression in ["refs/heads/main", "known", &revision[..8]] {
        runner
            .run(&observation(origin.path(), expression))
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("revision/body")).unwrap(),
            format!("{revision}\n")
        );
    }
    assert!(runner
        .run(&observation(origin.path(), "HEAD"))
        .await
        .is_err());
}

#[tokio::test]
async fn historical_observations_use_the_remote_object_format() {
    let origin = tempfile::tempdir().unwrap();
    git(
        origin.path(),
        &["init", "--quiet", "--object-format=sha256"],
    );
    let revision = repository(origin.path());
    assert_eq!(revision.len(), 64);
    git(origin.path(), &["tag", "known"]);
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    runner
        .run(&observation(origin.path(), "known"))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("revision/body")).unwrap(),
        format!("{revision}\n")
    );
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[tokio::test]
async fn historical_observations_ignore_unrelated_non_utf8_ref_names() {
    use std::os::unix::ffi::OsStringExt;
    let origin = tempfile::tempdir().unwrap();
    let revision = repository(origin.path());
    git(origin.path(), &["branch", "-M", "main"]);
    let status = Command::new("git")
        .arg("-C")
        .arg(origin.path())
        .arg("update-ref")
        .arg(std::ffi::OsString::from_vec(
            b"refs/heads/nonutf8-\xff".to_vec(),
        ))
        .arg(&revision)
        .status()
        .unwrap();
    assert!(status.success());
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    runner
        .run(&observation(origin.path(), "main"))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("revision/body")).unwrap(),
        format!("{revision}\n")
    );
}

#[tokio::test]
async fn historical_observations_wait_for_the_whole_shared_staging_allowance() {
    let origin = tempfile::tempdir().unwrap();
    repository(origin.path());
    let workspace = tempfile::tempdir().unwrap();
    let resources = crate::ExecutorResources::new(std::sync::Arc::new(crate::ResourcePool::new(
        crate::ResourceLimits::new(1, 1024 * 1024 * 1024),
    )))
    .with_remote_io_limits(crate::RemoteIoLimits {
        max_staging_bytes: 256 * 1024,
        ..crate::RemoteIoLimits::default()
    });
    let lease = resources
        .acquire(crate::Executor::Local, &crate::ResourceRequest::default())
        .await;
    let occupied = lease.acquire_staging(128 * 1024).await.unwrap();
    let requested = observation(origin.path(), "HEAD");
    let mut future = Box::pin(crate::execute::fetch_response::fetch_response(
        &requested,
        workspace.path(),
        Some(&lease),
    ));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(200), &mut future)
            .await
            .is_err()
    );
    assert!(!workspace.path().join("revision/body").exists());
    drop(occupied);
    tokio::time::timeout(std::time::Duration::from_secs(5), future)
        .await
        .unwrap()
        .unwrap();
    assert!(workspace.path().join("revision/body").is_file());
}
