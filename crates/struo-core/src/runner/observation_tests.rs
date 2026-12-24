use super::*;
use std::collections::BTreeMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn observation(url: String) -> Action {
    Action::FetchResponse {
        url,
        git_revision: None,
        git_object_prefix: false,
        destination: "response".try_into().unwrap(),
        trust_identity: "public".into(),
        refresh_identity: "first".into(),
        max_bytes: 1024,
        request_headers: BTreeMap::default(),
        response_headers: Vec::new(),
        allow_not_found: true,
        capture_errors: false,
        follow_redirects: false,
        cache_only: false,
        integrity: None,
        record_sha256: false,
        authorization_env: None,
        input_digest: None,
        resources: crate::ResourceRequest::network(0),
    }
}

#[tokio::test]
async fn retained_observation_missing_blob_requires_refresh_without_reacquiring() {
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), b"first").unwrap();
    let action = observation(
        reqwest::Url::from_file_path(source.path())
            .unwrap()
            .to_string(),
    );
    let cas = Cas::open(storage.path());
    let runner = Runner::new(cas.clone(), workspace.path(), RunOpts::default());
    let original = runner.run(&action).await.unwrap().result;
    std::fs::remove_dir_all(storage.path().join("cas")).unwrap();
    std::fs::write(source.path(), b"changed").unwrap();
    let error = runner
        .run(&action)
        .await
        .expect_err("must not replace the observation");
    assert!(error.to_string().contains("refresh_identity"), "{error}");
    assert_eq!(
        crate::lookup_retained_observation(&action, runner.cache())
            .await
            .unwrap(),
        Some(original)
    );
    assert_eq!(
        std::fs::read(workspace.path().join("response/body")).unwrap(),
        b"first"
    );
    let mut refreshed = action.clone();
    if let Action::FetchResponse {
        refresh_identity, ..
    } = &mut refreshed
    {
        *refresh_identity = "second".into();
    }
    assert_eq!(
        runner.run(&refreshed).await.unwrap().cache,
        CacheState::Miss
    );
    assert_eq!(
        std::fs::read(workspace.path().join("response/body")).unwrap(),
        b"changed"
    );
}

#[tokio::test]
async fn simultaneous_observations_restore_the_shared_store_winner() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let action = observation(format!(
        "http://{}/metadata",
        listener.local_addr().unwrap()
    ));
    let server = tokio::spawn(async move {
        let mut sockets = Vec::new();
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            assert_ne!(socket.read(&mut request).await.unwrap(), 0);
            sockets.push(socket);
        }
        for (mut socket, response) in sockets.into_iter().zip([
            b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nfirst".as_slice(),
            b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".as_slice(),
        ]) {
            socket.write_all(response).await.unwrap();
        }
    });
    let storage = tempfile::tempdir().unwrap();
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    let a = Runner::new(Cas::open(storage.path()), left.path(), RunOpts::default());
    let b = Runner::new(Cas::open(storage.path()), right.path(), RunOpts::default());
    let (a, b) = Box::pin(tokio::time::timeout(
        std::time::Duration::from_secs(10),
        async { tokio::join!(a.run(&action), b.run(&action)) },
    ))
    .await
    .unwrap();
    server.await.unwrap();
    assert_eq!(a.unwrap().result, b.unwrap().result);
    for file in ["body", "response.json"] {
        assert_eq!(
            std::fs::read(left.path().join("response").join(file)).unwrap(),
            std::fs::read(right.path().join("response").join(file)).unwrap()
        );
    }
}

#[tokio::test]
async fn fresh_execution_cannot_replace_an_established_observation() {
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), b"first").unwrap();
    let action = observation(
        reqwest::Url::from_file_path(source.path())
            .unwrap()
            .to_string(),
    );
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let original = runner.run(&action).await.unwrap().result;
    std::fs::write(source.path(), b"second").unwrap();
    let error = runner
        .run_fresh(&action, false)
        .await
        .expect_err("fresh execution must not bypass observation authority");
    assert!(error.to_string().contains("refresh_identity"), "{error}");
    let error = run_uncached(&action, workspace.path(), runner.cache(), false)
        .await
        .expect_err("uncached execution must not bypass observation authority");
    assert!(error.to_string().contains("refresh_identity"), "{error}");
    let error = run_uncached_admitted_leaving_outputs(
        &action,
        workspace.path(),
        runner.cache(),
        None,
        None,
    )
    .await
    .expect_err("leaving outputs must not bypass observation authority");
    assert!(error.to_string().contains("refresh_identity"), "{error}");
    let permit = runner
        .resources
        .acquire(Executor::Local, action.resource_request())
        .await;
    let error = run_uncached_admitted(
        &action,
        workspace.path(),
        runner.cache(),
        false,
        None,
        permit,
    )
    .await
    .expect_err("admitted execution must not bypass observation authority");
    assert!(error.to_string().contains("refresh_identity"), "{error}");
    assert_eq!(
        std::fs::read(workspace.path().join("response/body")).unwrap(),
        b"first"
    );
    assert_eq!(runner.run(&action).await.unwrap().result, original);
}

#[tokio::test]
async fn parent_output_lock_excludes_nested_observation_publication() {
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), b"first").unwrap();
    let mut action = observation(
        reqwest::Url::from_file_path(source.path())
            .unwrap()
            .to_string(),
    );
    if let Action::FetchResponse { destination, .. } = &mut action {
        *destination = "parent/response".try_into().unwrap();
    }
    let directory = workspace.path().join(".struo/locks/actions");
    std::fs::create_dir_all(&directory).unwrap();
    let key = Digest::of_bytes(Path::new("parent").as_os_str().as_encoded_bytes());
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(format!("{key}.lock")))
        .unwrap();
    lock.lock().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let mut pending = Box::pin(runner.run(&action));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), pending.as_mut())
            .await
            .is_err()
    );
    assert!(!workspace.path().join("parent/response").exists());
    lock.unlock().unwrap();
    pending.await.unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("parent/response/body")).unwrap(),
        b"first"
    );
}

#[tokio::test]
async fn observation_authority_survives_destination_and_input_identity_changes() {
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), b"first").unwrap();
    let action = observation(
        reqwest::Url::from_file_path(source.path())
            .unwrap()
            .to_string(),
    );
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let original = runner.run(&action).await.unwrap().result;
    std::fs::write(source.path(), b"second").unwrap();
    let mut renamed = action.clone();
    if let Action::FetchResponse {
        destination,
        input_digest,
        cache_only,
        ..
    } = &mut renamed
    {
        *destination = "renamed/response".try_into().unwrap();
        *input_digest = Some(Digest::of_bytes(b"different owner inputs"));
        *cache_only = true;
    }
    assert_ne!(action.digest(), renamed.digest());
    let replay = runner.run(&renamed).await.unwrap();
    assert_eq!(replay.cache, CacheState::Hit);
    assert_eq!(
        replay
            .result
            .outputs
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["renamed/response"]
    );
    assert_eq!(
        replay.result.outputs["renamed/response"],
        original.outputs["response"]
    );
    assert_eq!(
        std::fs::read(workspace.path().join("renamed/response/body")).unwrap(),
        b"first"
    );
}

#[tokio::test]
async fn shared_workspace_observations_do_not_publish_speculative_losers() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let action = observation(format!(
        "http://{}/metadata",
        listener.local_addr().unwrap()
    ));
    let server = tokio::spawn(async move {
        let (mut first, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        assert_ne!(first.read(&mut request).await.unwrap(), 0);
        let second =
            tokio::time::timeout(std::time::Duration::from_millis(250), listener.accept()).await;
        first
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nfirst")
            .await
            .unwrap();
        if let Ok(Ok((mut second, _))) = second {
            assert_ne!(second.read(&mut request).await.unwrap(), 0);
            second
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 6\r\n\r\nsecond")
                .await
                .unwrap();
            2
        } else {
            1
        }
    });
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let left = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let right = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let (left, right) = Box::pin(tokio::time::timeout(
        std::time::Duration::from_secs(10),
        async { tokio::join!(left.run(&action), right.run(&action)) },
    ))
    .await
    .unwrap();
    assert_eq!(
        server.await.unwrap(),
        1,
        "only the workspace lock holder may acquire an unestablished observation"
    );
    assert_eq!(left.unwrap().result, right.unwrap().result);
    assert_eq!(
        std::fs::read(workspace.path().join("response/body")).unwrap(),
        b"first"
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn many_simultaneous_observations_fit_the_default_descriptor_limit() {
    use rustix::process::{getrlimit, setrlimit, Resource};
    const CHILD: &str = "STRUO_TEST_OBSERVATION_DESCRIPTOR_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "runner::observation_tests::many_simultaneous_observations_fit_the_default_descriptor_limit",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    // macOS starts shells with a soft limit of 256 descriptors.
    let mut limit = getrlimit(Resource::Nofile);
    limit.current = Some(limit.maximum.unwrap_or(u64::MAX).min(256));
    setrlimit(Resource::Nofile, limit).unwrap();

    let sources = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let actions: Vec<Action> = (0..600)
        .map(|index| {
            let path = sources.path().join(index.to_string());
            std::fs::write(&path, index.to_string()).unwrap();
            let mut action = observation(reqwest::Url::from_file_path(&path).unwrap().to_string());
            if let Action::FetchResponse { destination, .. } = &mut action {
                *destination = format!("observations/{index}/response").try_into().unwrap();
            }
            action
        })
        .collect();
    let outcomes = futures::future::join_all(actions.iter().map(|action| runner.run(action))).await;
    for (index, outcome) in outcomes.into_iter().enumerate() {
        outcome.unwrap_or_else(|error| panic!("observation {index}: {error}"));
        assert_eq!(
            std::fs::read_to_string(
                workspace
                    .path()
                    .join(format!("observations/{index}/response/body"))
            )
            .unwrap(),
            index.to_string()
        );
    }
}
