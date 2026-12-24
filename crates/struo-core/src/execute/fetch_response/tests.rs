use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{
    Action, ExecutionPermit, Executor, ExecutorResources, Integrity, RemoteIoLimits,
    ResourceLimits, ResourcePool, ResourceRequest, WorkspacePath,
};

pub(super) fn action(url: String) -> Action {
    Action::FetchResponse {
        url,
        git_revision: None,
        git_object_prefix: false,
        destination: WorkspacePath::try_from("response").unwrap(),
        trust_identity: "public-source-v1".into(),
        refresh_identity: "observation-1".into(),
        max_bytes: 1024,
        request_headers: std::collections::BTreeMap::default(),
        response_headers: Vec::new(),
        allow_not_found: false,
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

pub(super) async fn lease(limits: RemoteIoLimits) -> ExecutionPermit {
    ExecutorResources::new(Arc::new(ResourcePool::new(ResourceLimits::new(1, 1 << 30))))
        .with_remote_io_limits(limits)
        .acquire(Executor::Local, &ResourceRequest::default())
        .await
}

pub(super) async fn execute(
    action: &Action,
    workspace: &std::path::Path,
    permit: &ExecutionPermit,
) -> crate::Result<()> {
    super::fetch_response(action, workspace, Some(permit)).await
}

pub(super) async fn serve(response: impl AsRef<[u8]>) -> String {
    let response = response.as_ref().to_vec();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = socket.read(&mut request).await;
        let _ = socket.write_all(&response).await;
    });
    format!("http://{address}/metadata")
}

fn assert_response(workspace: &std::path::Path, status: &str, body: &[u8]) {
    let metadata: serde_json::Value =
        serde_json::from_slice(&std::fs::read(workspace.join("response/response.json")).unwrap())
            .unwrap();
    assert_eq!(
        metadata,
        serde_json::json!({"version": 1, "status": status})
    );
    assert_eq!(
        std::fs::read(workspace.join("response/body")).unwrap(),
        body
    );
    assert_eq!(
        std::fs::read_dir(workspace.join("response"))
            .unwrap()
            .count(),
        2
    );
}

#[tokio::test]
async fn http_headers_are_keyed_and_repeated_selected_values_are_retained() {
    let workspace = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let original = action(format!(
        "http://{}/metadata",
        listener.local_addr().unwrap()
    ));
    let mut encoded = serde_json::to_value(&original).unwrap();
    encoded["request_headers"] = serde_json::json!({"accept": "application/example+json"});
    encoded["response_headers"] = serde_json::json!(["content-type", "link"]);
    let requested: Action = serde_json::from_value(encoded).unwrap();
    assert_ne!(original.digest(), requested.digest());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        loop {
            let byte = socket.read_u8().await.unwrap();
            request.push(byte);
            if request.ends_with(b"\r\n\r\n") {
                break;
            }
            assert!(request.len() < 8192);
        }
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Type: application/example+json\r\nLink: </page/2>; rel=next\r\nLink: </page/9>; rel=last\r\nSet-Cookie: private=value\r\n\r\n{}").await.unwrap();
        String::from_utf8(request).unwrap()
    });
    let storage = tempfile::tempdir().unwrap();
    let runner = crate::Runner::new(
        struo_cas::Cas::open(storage.path()),
        workspace.path(),
        crate::RunOpts::default(),
    );
    runner.run(&requested).await.unwrap();
    let request = server.await.unwrap();
    assert!(request
        .to_ascii_lowercase()
        .contains("accept: application/example+json\r\n"));
    let metadata: serde_json::Value = serde_json::from_slice(
        &std::fs::read(workspace.path().join("response/response.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        metadata["headers"],
        serde_json::json!({
            "content-type": ["application/example+json"],
            "link": ["</page/2>; rel=next", "</page/9>; rel=last"],
        })
    );
    assert_eq!(
        std::fs::read(workspace.path().join("response/body")).unwrap(),
        b"{}"
    );
    std::fs::remove_dir_all(workspace.path().join("response")).unwrap();
    let mut replay = requested.clone();
    if let Action::FetchResponse { cache_only, .. } = &mut replay {
        *cache_only = true;
    }
    assert_eq!(
        runner.run(&replay).await.unwrap().cache,
        crate::CacheState::Hit
    );
    for change_request in [false, true] {
        let mut changed = replay.clone();
        if let Action::FetchResponse {
            request_headers,
            response_headers,
            ..
        } = &mut changed
        {
            if change_request {
                request_headers.insert("accept".into(), "application/other+json".into());
            } else {
                response_headers.clear();
            }
        }
        assert!(matches!(
            runner.run(&changed).await.unwrap_err(),
            crate::Error::FetchResponseCacheOnlyMiss { .. }
        ));
    }
}

#[tokio::test]
async fn invalid_or_excessive_headers_fail_without_publication() {
    let workspace = tempfile::tempdir().unwrap();
    let permit = lease(RemoteIoLimits::default()).await;
    for (request, retained) in [
        (
            serde_json::json!({"authorization": "private"}),
            serde_json::json!([]),
        ),
        (
            serde_json::json!({"host": "other.invalid"}),
            serde_json::json!([]),
        ),
        (
            serde_json::json!({"Accept": "text/plain"}),
            serde_json::json!([]),
        ),
        (
            serde_json::json!({"accept": "bad\r\ninjected: value"}),
            serde_json::json!([]),
        ),
        (
            serde_json::json!({"accept": "x".repeat(65536)}),
            serde_json::json!([]),
        ),
        (serde_json::json!({}), serde_json::json!(["set-cookie"])),
        (serde_json::json!({}), serde_json::json!(["link", "link"])),
    ] {
        let mut encoded =
            serde_json::to_value(action("https://example.invalid/metadata".into())).unwrap();
        encoded["request_headers"] = request;
        encoded["response_headers"] = retained;
        let requested: Action = serde_json::from_value(encoded).unwrap();
        let error = execute(&requested, workspace.path(), &permit)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("header"), "{error}");
        assert!(std::fs::read_dir(workspace.path())
            .unwrap()
            .next()
            .is_none());
    }
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nLink: {}\r\nLink: {}\r\n\r\n",
        "x".repeat(33000),
        "y".repeat(33000)
    );
    let mut requested = action(serve(response).await);
    if let Action::FetchResponse {
        response_headers, ..
    } = &mut requested
    {
        response_headers.push("link".into());
    }
    let error = execute(&requested, workspace.path(), &permit)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("64 KiB"), "{error}");
    assert!(!workspace.path().join("response").exists());
}

#[tokio::test]
async fn file_response_preserves_binary_bytes_and_does_not_read_http_auth() {
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("source");
    std::fs::write(&source, [0, 255, 10]).unwrap();
    let mut action = action(reqwest::Url::from_file_path(source).unwrap().to_string());
    if let Action::FetchResponse {
        authorization_env, ..
    } = &mut action
    {
        *authorization_env = Some("STRUO_FETCH_RESPONSE_TEST_UNSET_AUTH".into());
    }
    execute(
        &action,
        workspace.path(),
        &lease(RemoteIoLimits::default()).await,
    )
    .await
    .unwrap();
    assert_response(workspace.path(), "found", &[0, 255, 10]);
}

#[tokio::test]
async fn only_allowed_missing_regular_file_sources_are_absence() {
    let workspace = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let missing = source.path().join("missing");
    let permit = lease(RemoteIoLimits::default()).await;
    for allowed in [false, true] {
        let mut action = action(reqwest::Url::from_file_path(&missing).unwrap().to_string());
        if let Action::FetchResponse {
            allow_not_found, ..
        } = &mut action
        {
            *allow_not_found = allowed;
        }
        let result = execute(&action, workspace.path(), &permit).await;
        if allowed {
            result.unwrap();
            assert_response(workspace.path(), "not_found", b"");
        } else {
            assert!(result.is_err());
        }
    }
    let mut directory = action(
        reqwest::Url::from_directory_path(source.path())
            .unwrap()
            .to_string(),
    );
    if let Action::FetchResponse {
        allow_not_found, ..
    } = &mut directory
    {
        *allow_not_found = true;
    }
    assert!(execute(&directory, workspace.path(), &permit)
        .await
        .is_err());
    assert_response(workspace.path(), "not_found", b"");
}

#[tokio::test]
async fn only_explicit_http_404_is_absence() {
    let permit = lease(RemoteIoLimits::default()).await;
    for allowed in [false, true] {
        let workspace = tempfile::tempdir().unwrap();
        let url = serve(b"HTTP/1.1 404 Not Found\r\ncontent-length: 6\r\n\r\nsecret").await;
        let mut action = action(url);
        if let Action::FetchResponse {
            allow_not_found, ..
        } = &mut action
        {
            *allow_not_found = allowed;
        }
        let result = execute(&action, workspace.path(), &permit).await;
        if allowed {
            result.unwrap();
            assert_response(workspace.path(), "not_found", b"");
        } else {
            assert!(result.unwrap_err().to_string().contains("404"));
            assert!(!workspace.path().join("response").exists());
        }
    }
}

#[tokio::test]
async fn other_statuses_and_redirects_are_fatal_even_when_absence_is_allowed() {
    let permit = lease(RemoteIoLimits::default()).await;
    for response in [
        b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\n\r\n".as_slice(),
        b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n",
        b"HTTP/1.1 410 Gone\r\ncontent-length: 0\r\n\r\n",
        b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\r\n",
        b"HTTP/1.1 204 No Content\r\ncontent-length: 0\r\n\r\n",
        b"HTTP/1.1 206 Partial Content\r\ncontent-length: 0\r\n\r\n",
        b"HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:1/secret\r\ncontent-length: 0\r\n\r\n",
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let mut action = action(serve(response).await);
        if let Action::FetchResponse {
            allow_not_found, ..
        } = &mut action
        {
            *allow_not_found = true;
        }
        let error = execute(&action, workspace.path(), &permit)
            .await
            .unwrap_err();
        let status = std::str::from_utf8(response)
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap();
        assert!(
            error.to_string().contains(&format!("HTTP status {status}")),
            "{error}"
        );
        assert!(!workspace.path().join("response").exists());
    }
}

#[tokio::test]
async fn failures_leave_previous_response_unchanged() {
    let permit = lease(RemoteIoLimits::default()).await;
    for response in [
        b"HTTP/1.1 200 OK\r\ncontent-length: 1025\r\n\r\n".as_slice(),
        b"HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nshort",
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n4\r\nabcd\r\n0\r\n\r\n",
    ] {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir(workspace.path().join("response")).unwrap();
        std::fs::write(workspace.path().join("response/old"), b"keep").unwrap();
        let mut action = action(serve(response).await);
        if let Action::FetchResponse { max_bytes, .. } = &mut action {
            *max_bytes = if response
                .windows(18)
                .any(|part| part == b"content-length: 10\r")
            {
                1024
            } else {
                3
            };
        }
        assert!(execute(&action, workspace.path(), &permit).await.is_err());
        assert_eq!(
            std::fs::read(workspace.path().join("response/old")).unwrap(),
            b"keep"
        );
        assert_eq!(std::fs::read_dir(workspace.path()).unwrap().count(), 1);
    }
}

#[tokio::test]
async fn exact_bound_and_empty_body_are_successful_found_responses() {
    let permit = lease(RemoteIoLimits::default()).await;
    for (response, body) in [
        (
            b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\nabc".as_slice(),
            b"abc".as_slice(),
        ),
        (b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n", b""),
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let mut action = action(serve(response).await);
        if let Action::FetchResponse { max_bytes, .. } = &mut action {
            *max_bytes = 3;
        }
        execute(&action, workspace.path(), &permit).await.unwrap();
        assert_response(workspace.path(), "found", body);
    }
}

#[tokio::test]
async fn integrity_mismatch_and_runtime_response_limit_are_fatal() {
    for limits in [
        RemoteIoLimits::default(),
        RemoteIoLimits {
            max_response_bytes: 2,
            ..RemoteIoLimits::default()
        },
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let mut action = action(serve(b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\nabc").await);
        if let Action::FetchResponse { integrity, .. } = &mut action {
            if limits.max_response_bytes > 2 {
                *integrity = Some(Integrity::new("sha256", &"00".repeat(32)).unwrap());
            }
        }
        assert!(execute(&action, workspace.path(), &lease(limits).await)
            .await
            .is_err());
        assert!(!workspace.path().join("response").exists());
    }
}

#[tokio::test]
async fn invalid_sources_and_contracts_fail_without_leaking_url_secrets() {
    let permit = lease(RemoteIoLimits::default()).await;
    for url in [
        "https://private-user:private-password@example.invalid/data?private-query#private-fragment",
        "https://example.invalid/data#private-fragment",
        "ftp://example.invalid/data",
        "relative/path",
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let error = execute(&action(url.into()), workspace.path(), &permit)
            .await
            .unwrap_err();
        let message = error.to_string();
        for secret in [
            "private-user",
            "private-password",
            "private-query",
            "private-fragment",
        ] {
            assert!(!message.contains(secret), "{message}");
        }
    }
    for field in ["max_bytes", "trust_identity", "refresh_identity"] {
        let workspace = tempfile::tempdir().unwrap();
        let mut action = action("http://127.0.0.1:1/data".into());
        if let Action::FetchResponse {
            max_bytes,
            trust_identity,
            refresh_identity,
            ..
        } = &mut action
        {
            match field {
                "max_bytes" => *max_bytes = 0,
                "trust_identity" => trust_identity.clear(),
                _ => refresh_identity.clear(),
            }
        }
        assert!(execute(&action, workspace.path(), &permit)
            .await
            .unwrap_err()
            .to_string()
            .contains(field));
    }
}

#[tokio::test]
async fn staging_and_header_wait_are_bounded() {
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("source");
    std::fs::write(&source, b"abc").unwrap();
    let action = action(reqwest::Url::from_file_path(source).unwrap().to_string());
    let permit = lease(RemoteIoLimits {
        max_staging_bytes: 0,
        ..RemoteIoLimits::default()
    })
    .await;
    assert!(execute(&action, workspace.path(), &permit).await.is_err());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/data", listener.local_addr().unwrap());
    let permit = lease(RemoteIoLimits {
        stall_timeout: Duration::from_millis(25),
        ..RemoteIoLimits::default()
    })
    .await;
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        execute(&self::action(url), workspace.path(), &permit),
    )
    .await;
    assert!(result.expect("header wait was unbounded").is_err());
}

#[test]
fn response_identity_keys_observation_contract_but_not_auth_reference() {
    let base = action("https://example.test/data".into());
    let encoded = serde_json::to_value(&base).unwrap();
    for (field, value) in [
        ("url", serde_json::json!("https://other.test/data")),
        ("trust_identity", serde_json::json!("other-trust")),
        ("refresh_identity", serde_json::json!("observation-2")),
        ("max_bytes", serde_json::json!(2048)),
        ("allow_not_found", serde_json::json!(true)),
        (
            "integrity",
            serde_json::json!({"algorithm":"sha256","hex":"00".repeat(32)}),
        ),
    ] {
        let mut changed = encoded.clone();
        changed[field] = value;
        let changed: Action = serde_json::from_value(changed).unwrap();
        assert_ne!(base.digest(), changed.digest(), "{field}");
    }
    let mut authenticated = encoded;
    authenticated["authorization_env"] = serde_json::json!("OTHER_AUTH");
    let authenticated: Action = serde_json::from_value(authenticated).unwrap();
    assert_eq!(base.digest(), authenticated.digest());
    assert_eq!(
        base,
        serde_json::from_value(serde_json::to_value(&base).unwrap()).unwrap()
    );
}

#[tokio::test]
async fn blake3_integrity_parses_and_download_verifies_content() {
    let digest = blake3::hash(b"abc").to_hex().to_string();
    let integrity = Integrity::new("blake3", &digest.to_uppercase()).unwrap();
    assert_eq!(integrity.algorithm.name(), "blake3");
    assert_eq!(integrity.hex, digest);
    assert!(Integrity::new("blake3", "abcd").is_err());
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("source");
    std::fs::write(&source, b"abc").unwrap();
    let urls = [reqwest::Url::from_file_path(source).unwrap().to_string()];
    let destination = WorkspacePath::try_from("downloaded").unwrap();
    let permit = lease(RemoteIoLimits::default()).await;
    super::super::download::download(
        super::super::download::DownloadRequest {
            urls: &urls,
            integrity: &integrity,
            extract: None,
            strip_components: 0,
            executables: &[],
            request_headers: &std::collections::BTreeMap::new(),
            destination: &destination,
            authorization_env: None,
        },
        workspace.path(),
        Some(&permit),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("downloaded")).unwrap(),
        b"abc"
    );
}

#[tokio::test]
async fn cached_found_and_absent_responses_replay_without_source_or_auth() {
    for absent in [false, true] {
        let workspace = tempfile::tempdir().unwrap();
        let cache_root = tempfile::tempdir().unwrap();
        let response = if absent {
            b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".as_slice()
        } else {
            b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\nabc".as_slice()
        };
        let mut action = action(serve(response).await);
        if let Action::FetchResponse {
            allow_not_found, ..
        } = &mut action
        {
            *allow_not_found = absent;
        }
        let cas = struo_cas::Cas::open(cache_root.path());
        let runner = crate::Runner::new(cas, workspace.path(), crate::RunOpts::default());
        assert_eq!(
            runner.run(&action).await.unwrap().cache,
            crate::CacheState::Miss
        );
        std::fs::remove_dir_all(workspace.path().join("response")).unwrap();
        if let Action::FetchResponse {
            authorization_env,
            cache_only,
            ..
        } = &mut action
        {
            *authorization_env = Some("STRUO_FETCH_RESPONSE_REPLAY_UNSET_AUTH".into());
            *cache_only = true;
        }
        assert_eq!(
            runner.run(&action).await.unwrap().cache,
            crate::CacheState::Hit
        );
        assert_response(
            workspace.path(),
            if absent { "not_found" } else { "found" },
            if absent { b"" } else { b"abc" },
        );
    }
}

#[tokio::test]
async fn atomic_publication_replaces_the_entire_old_response() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir(workspace.path().join("response")).unwrap();
    std::fs::write(workspace.path().join("response/stale"), b"old").unwrap();
    let action = action(serve(b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\nabc").await);
    execute(
        &action,
        workspace.path(),
        &lease(RemoteIoLimits::default()).await,
    )
    .await
    .unwrap();
    assert_response(workspace.path(), "found", b"abc");
    assert_eq!(std::fs::read_dir(workspace.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn missing_auth_and_transport_failures_are_not_absence_or_cached_errors() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cas = struo_cas::Cas::open(cache_root.path());
    let runner = crate::Runner::new(cas.clone(), workspace.path(), crate::RunOpts::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/data?private-query",
        listener.local_addr().unwrap()
    );
    drop(listener);
    for authenticated in [false, true] {
        let mut action = action(url.clone());
        if let Action::FetchResponse {
            allow_not_found,
            authorization_env,
            ..
        } = &mut action
        {
            *allow_not_found = true;
            if authenticated {
                *authorization_env = Some("STRUO_FETCH_RESPONSE_MISSING_UNSET_AUTH".into());
            }
        }
        let error = runner.run(&action).await.unwrap_err().to_string();
        assert!(!error.contains("private-query"), "{error}");
        if authenticated {
            assert!(error.contains("authorization_env"), "{error}");
        }
        assert!(cas
            .get_action_result(&action.digest())
            .await
            .unwrap()
            .is_none());
        assert!(!workspace.path().join("response").exists());
    }
}

#[tokio::test]
async fn trickling_body_is_bounded_by_absolute_deadline() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/data", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = socket.read(&mut request).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 1024\r\n\r\n")
            .await
            .unwrap();
        loop {
            if socket.write_all(b"x").await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let workspace = tempfile::tempdir().unwrap();
    let limits = RemoteIoLimits {
        artifact_download_timeout: Duration::from_millis(100),
        stall_timeout: Duration::from_secs(1),
        ..RemoteIoLimits::default()
    };
    let permit = lease(limits).await;
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        execute(&action(url), workspace.path(), &permit),
    )
    .await
    .expect("absolute deadline was not enforced");
    assert!(matches!(result, Err(crate::Error::Timeout(_))));
    assert!(!workspace.path().join("response").exists());
    server.abort();
}

#[tokio::test]
async fn file_limit_and_non_regular_sources_are_fatal() {
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("source");
    std::fs::write(&source, b"abcd").unwrap();
    let permit = lease(RemoteIoLimits::default()).await;
    for path in [&source, &workspace.path().to_path_buf()] {
        let mut action = action(reqwest::Url::from_file_path(path).unwrap().to_string());
        if let Action::FetchResponse { max_bytes, .. } = &mut action {
            *max_bytes = 3;
        }
        assert!(execute(&action, workspace.path(), &permit).await.is_err());
    }
}

#[test]
fn cancelled_write_retains_staging_file_and_execution_permit() {
    use std::sync::mpsc;

    const BOUND: Duration = Duration::from_secs(30);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let resources =
            ExecutorResources::new(Arc::new(ResourcePool::new(ResourceLimits::new(1, 1 << 30))))
                .with_remote_io_limits(RemoteIoLimits {
                    max_staging_bytes: 65536,
                    ..RemoteIoLimits::default()
                });
        let request = ResourceRequest::default();
        let permit = resources.acquire(Executor::Local, &request).await;
        let staging = permit.acquire_staging(65536).await.unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().to_path_buf();
        let body = std::fs::File::create(path.join("body")).unwrap();
        let staged = Arc::new(super::StagedResponse {
            directory,
            body: std::sync::Mutex::new(Some(body)),
            _staging: Some(staging),
        });
        let (started, started_rx) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let blocker = tokio::task::spawn_blocking(move || {
            started.send(()).unwrap();
            let _ = release_rx.recv_timeout(BOUND);
        });
        started_rx.recv_timeout(BOUND).unwrap();
        let mut write = Box::pin(super::append(
            staged,
            bytes::Bytes::from_static(b"abc"),
            Some(&permit),
        ));
        assert!(futures::poll!(&mut write).is_pending());
        drop(write);
        drop(permit);
        let observer = resources.acquire_materialization().await;
        let mut staging_wait = Box::pin(observer.acquire_staging(65536));
        let mut admission_wait = Box::pin(resources.acquire(Executor::Local, &request));
        let file_kept = path.join("body").exists();
        let staging_kept = futures::poll!(&mut staging_wait).is_pending();
        let admission_kept = futures::poll!(&mut admission_wait).is_pending();
        release.send(()).unwrap();
        blocker.await.unwrap();
        assert!(file_kept);
        assert!(staging_kept);
        assert!(admission_kept);
        tokio::time::timeout(BOUND, staging_wait)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(BOUND, admission_wait).await.unwrap();
        assert!(!path.exists());
    });
}
