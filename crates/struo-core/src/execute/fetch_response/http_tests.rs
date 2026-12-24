use super::tests::{action, execute, lease, serve};
use crate::{Action, RemoteIoLimits};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

fn policy(url: String, capture: bool, redirects: bool) -> Action {
    let mut requested = action(url);
    if let Action::FetchResponse {
        capture_errors,
        follow_redirects,
        ..
    } = &mut requested
    {
        *capture_errors = capture;
        *follow_redirects = redirects;
    }
    requested
}

fn metadata(workspace: &std::path::Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(workspace.join("response/response.json")).unwrap())
        .unwrap()
}

#[test]
fn policies_partition_both_identities_without_changing_legacy_defaults() {
    let url = "https://example.test/data".to_owned();
    let original = action(url.clone());
    let serialized = serde_json::to_value(&original).unwrap();
    assert!(serialized.get("capture_errors").is_none());
    assert!(serialized.get("follow_redirects").is_none());
    assert_eq!(original, serde_json::from_value(serialized).unwrap());
    let variants = [(false, false), (true, false), (false, true), (true, true)]
        .map(|(capture, redirects)| policy(url.clone(), capture, redirects));
    for (index, first) in variants.iter().enumerate() {
        for second in &variants[index + 1..] {
            assert_ne!(first.digest(), second.digest());
            assert_ne!(
                crate::observation::key(first).unwrap(),
                crate::observation::key(second).unwrap()
            );
        }
    }
}

#[tokio::test]
async fn captured_statuses_distinguish_absence_failure_and_auth_refusal() {
    let permit = lease(RemoteIoLimits::default()).await;
    for (status, expected) in [
        (200, "found"),
        (404, "not_found"),
        (410, "not_found"),
        (500, "error"),
        (302, "error"),
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let url = serve(format!(
            "HTTP/1.1 {status} Test\r\nContent-Length: 3\r\n\r\nabc"
        ))
        .await;
        execute(&policy(url, true, false), workspace.path(), &permit)
            .await
            .unwrap();
        let value = metadata(workspace.path());
        assert_eq!(value["status"], expected);
        assert_eq!(value["http_status"], status);
        assert_eq!(
            value.get("error_kind").and_then(serde_json::Value::as_str),
            (expected == "error").then_some("http")
        );
        assert_eq!(
            std::fs::read(workspace.path().join("response/body")).unwrap(),
            if status == 200 {
                b"abc".as_slice()
            } else {
                b""
            }
        );
    }
    for status in [401, 403, 407] {
        let workspace = tempfile::tempdir().unwrap();
        let url = serve(format!(
            "HTTP/1.1 {status} Auth\r\nContent-Length: 0\r\n\r\n"
        ))
        .await;
        assert!(
            execute(&policy(url, true, false), workspace.path(), &permit)
                .await
                .is_err()
        );
        assert!(!workspace.path().join("response").exists());
    }
    // A 403 for a used up allowance is a 429 by another name.
    let workspace = tempfile::tempdir().unwrap();
    let url =
        serve(b"HTTP/1.1 403 Limit\r\nX-RateLimit-Remaining: 0\r\nContent-Length: 0\r\n\r\n").await;
    execute(&policy(url, true, false), workspace.path(), &permit)
        .await
        .unwrap();
    assert_eq!(metadata(workspace.path())["status"], "error");
    assert_eq!(metadata(workspace.path())["http_status"], 403);
}

#[tokio::test]
async fn captured_incomplete_stream_is_empty_but_resource_and_integrity_failures_are_fatal() {
    let permit = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let url = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nabc").await;
    execute(&policy(url, true, false), workspace.path(), &permit)
        .await
        .unwrap();
    assert_eq!(metadata(workspace.path())["error_kind"], "transport");
    assert!(std::fs::read(workspace.path().join("response/body"))
        .unwrap()
        .is_empty());
    for oversized in [true, false] {
        let workspace = tempfile::tempdir().unwrap();
        let url = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc").await;
        let mut requested = policy(url, true, false);
        if let Action::FetchResponse {
            max_bytes,
            integrity,
            ..
        } = &mut requested
        {
            if oversized {
                *max_bytes = 2;
            } else {
                *integrity = Some(crate::Integrity::new("sha256", &"00".repeat(32)).unwrap());
            }
        }
        assert!(execute(&requested, workspace.path(), &permit)
            .await
            .is_err());
        assert!(!workspace.path().join("response").exists());
    }
}

#[tokio::test]
async fn redirects_are_independent_and_strip_cross_origin_authorization() {
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_url = format!("http://{}/target", target.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = target.accept().await.unwrap();
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            bytes.push(socket.read_u8().await.unwrap());
        }
        assert!(!String::from_utf8(bytes)
            .unwrap()
            .to_lowercase()
            .contains("authorization:"));
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            .await
            .unwrap();
    });
    let url = serve(format!(
        "HTTP/1.1 302 Found\r\nLocation: {target_url}\r\nContent-Length: 0\r\n\r\n"
    ))
    .await;
    let mut requested = policy(url, false, true);
    let auth_env = "STRUO_RESPONSE_REDIRECT_TEST_AUTH";
    std::env::set_var(auth_env, "Bearer disposable-test");
    if let Action::FetchResponse {
        authorization_env, ..
    } = &mut requested
    {
        *authorization_env = Some(auth_env.into());
    }
    let permit = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    execute(&requested, workspace.path(), &permit)
        .await
        .unwrap();
    std::env::remove_var(auth_env);
    server.await.unwrap();
    assert_eq!(
        metadata(workspace.path()),
        serde_json::json!({"version":1,"status":"found"})
    );
    assert_eq!(
        std::fs::read(workspace.path().join("response/body")).unwrap(),
        b"ok"
    );
    for location in [
        "file:///etc/passwd",
        "http://user:password@example.invalid/",
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let url = serve(format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n"
        ))
        .await;
        assert!(execute(&policy(url, true, true), workspace.path(), &permit)
            .await
            .is_err());
        assert!(!workspace.path().join("response").exists());
    }
}

#[tokio::test]
async fn capture_network_timeouts_drops_partial_body() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/slow", listener.local_addr().unwrap());
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        assert!(socket.read(&mut request).await.unwrap() > 0);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nabc")
            .await
            .unwrap();
        let _ = released.await;
    });
    let workspace = tempfile::tempdir().unwrap();
    let permit = lease(RemoteIoLimits {
        stall_timeout: std::time::Duration::from_millis(100),
        ..RemoteIoLimits::default()
    })
    .await;
    execute(&policy(url, true, false), workspace.path(), &permit)
        .await
        .unwrap();
    release.send(()).unwrap();
    server.await.unwrap();
    assert_eq!(metadata(workspace.path())["error_kind"], "timeout");
    assert!(std::fs::read(workspace.path().join("response/body"))
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn tls_trust_failure_is_fatal_even_when_transport_errors_are_captured() {
    let certificate = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![certificate.cert.der().clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(certificate.signing_key.serialize_der()).into(),
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "https://localhost:{}/data",
        listener.local_addr().unwrap().port()
    );
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let _ = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config))
            .accept(socket)
            .await;
    });
    let workspace = tempfile::tempdir().unwrap();
    let permit = lease(RemoteIoLimits::default()).await;
    let error = execute(&policy(url, true, true), workspace.path(), &permit)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("TLS policy"), "{error}");
    assert!(!workspace.path().join("response").exists());
    server.await.unwrap();
}

#[tokio::test]
async fn redirect_cycle_stops_before_an_eleventh_request() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/cycle", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for _ in 0..10 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            assert!(socket.read(&mut request).await.unwrap() > 0);
            socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: /cycle\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
        }
    });
    let workspace = tempfile::tempdir().unwrap();
    let permit = lease(RemoteIoLimits::default()).await;
    let error = execute(&policy(url, true, true), workspace.path(), &permit)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("redirect violates"), "{error}");
    assert!(!workspace.path().join("response").exists());
    server.await.unwrap();
}

#[tokio::test]
async fn proxy_connect_authentication_is_fatal_when_errors_are_captured() {
    const CHILD: &str = "STRUO_FETCH_RESPONSE_PROXY_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let workspace = tempfile::tempdir().unwrap();
        let permit = lease(RemoteIoLimits::default()).await;
        let result = execute(
            &policy("https://example.invalid/data".into(), true, false),
            workspace.path(),
            &permit,
        )
        .await;
        assert!(result.is_err(), "proxy authentication must not be captured");
        assert!(!workspace.path().join("response").exists());
        return;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        assert!(request.starts_with(b"CONNECT example.invalid:443 "));
        socket
            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
    });
    let child = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "execute::fetch_response::http_tests::proxy_connect_authentication_is_fatal_when_errors_are_captured",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env_remove("https_proxy")
        .env_remove("no_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .env("HTTPS_PROXY", proxy)
        .env("NO_PROXY", "")
        .output()
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), server)
        .await
        .expect("proxy did not receive the CONNECT request")
        .unwrap();
    assert!(child.status.success(), "{child:?}");
}

#[test]
fn captured_transfer_keeps_filesystem_writes_deadline_bounded() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/data", listener.local_addr().unwrap());
        let (release, released) = std::sync::mpsc::channel();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            assert!(socket.read(&mut request).await.unwrap() > 0);
            let (started, running) = tokio::sync::oneshot::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                started.send(()).unwrap();
                released.recv().unwrap();
            });
            running.await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc")
                .await
                .unwrap();
            blocker.await.unwrap();
        });
        let workspace = tempfile::tempdir().unwrap();
        let permit = lease(RemoteIoLimits {
            artifact_download_timeout: std::time::Duration::from_millis(200),
            ..RemoteIoLimits::default()
        })
        .await;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            execute(&policy(url, true, false), workspace.path(), &permit),
        )
        .await;
        release.send(()).unwrap();
        server.await.unwrap();
        assert!(
            matches!(result, Ok(Err(crate::Error::Timeout(_)))),
            "{result:?}"
        );
        assert!(!workspace.path().join("response").exists());
    });
}
