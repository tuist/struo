use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::rustls;

use super::*;
use crate::SecretValue;

const SECRET: &str = "sk-test-0123456789";

/// A plain HTTP service on loopback that reports each request it receives.
async fn recording_upstream() -> (String, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let sender = sender.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                loop {
                    let read = stream.read(&mut buffer).await.unwrap();
                    request.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length: ")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if request.len() >= end + 4 + length || read == 0 {
                            break;
                        }
                    }
                    if read == 0 {
                        break;
                    }
                }
                sender
                    .send(String::from_utf8_lossy(&request).to_string())
                    .unwrap();
                stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello",
                    )
                    .await
                    .unwrap();
            });
        }
    });
    (url, receiver)
}

fn policy(url: &str) -> ProxyPolicy {
    ProxyPolicy {
        upstreams: vec![UpstreamPolicy {
            name: "model".into(),
            url: url.into(),
            header: "x-api-key".into(),
            value: "{secret}".into(),
            secret: SecretValue::for_test(SECRET),
            methods: vec!["POST".into()],
            path_prefixes: vec!["/v1/messages".into()],
            allow_private: true,
            body: Some(BodyPolicy {
                fields: vec!["model".into(), "messages".into(), "tools".into()],
                values: vec![BodyValueRule {
                    path: "tools[].type".into(),
                    allowed: vec!["custom".into()],
                }],
            }),
        }],
        allow: Vec::new(),
        budgets: ProxyBudgets {
            max_requests: 10,
            max_bytes_sent: 1 << 20,
            max_bytes_received: 1 << 20,
            wall_time: Duration::from_secs(30),
        },
        attribution: attribution(),
    }
}

fn attribution() -> crate::Attribution {
    crate::Attribution {
        run_id: "run-7".into(),
        step: "review".into(),
        attempt: 2,
        action_digest: None,
        lease_epoch: 3,
    }
}

/// Sends `head` and `body` as written, so paths reach the proxy without a
/// client normalizing them, and returns the status code and response.
async fn raw(address: SocketAddr, head: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!(
        "{head}\r\nhost: proxy\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let status = response[9..12].parse().unwrap();
    (status, response)
}

fn token(proxy: &StepProxy) -> String {
    let url = proxy.upstream_url("model").unwrap();
    url.split('/').nth(3).unwrap().to_owned()
}

#[tokio::test]
async fn upstream_adds_the_credential_the_sandbox_never_holds() {
    let (url, mut received) = recording_upstream().await;
    let proxy = StepProxy::start(policy(&url)).await.unwrap();
    let response = reqwest::Client::new()
        .post(format!(
            "{}/v1/messages?beta=1",
            proxy.upstream_url("model").unwrap()
        ))
        .header("x-api-key", "sandbox-guess")
        .header("x-http-method-override", "DELETE")
        .body(r#"{"model":"m","tools":[{"type":"custom"}]}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.text().await.unwrap(), "hello");

    let request = received.recv().await.unwrap().to_ascii_lowercase();
    assert!(
        request.starts_with("post /v1/messages?beta=1 http/1.1"),
        "{request}"
    );
    assert_eq!(request.matches("x-api-key").count(), 1, "{request}");
    assert!(
        request.contains(&format!("x-api-key: {SECRET}")),
        "{request}"
    );
    assert!(
        !request.contains("sandbox-guess") && !request.contains("method-override"),
        "{request}"
    );

    let audit = proxy.audit();
    assert_eq!(audit.len(), 1);
    // The response headers' names and values, then the five-byte body.
    let received = "content-length".len() + 1 + "connection".len() + "close".len() + 5;
    assert_eq!(
        (audit[0].status, audit[0].bytes_received),
        (Some(200), received as u64)
    );
    assert_eq!(audit[0].attribution, attribution());
    assert!(!format!("{audit:?}").contains(SECRET));
    assert!(!serde_json::to_string(&audit).unwrap().contains(SECRET));
}

#[tokio::test]
async fn upstream_refuses_requests_outside_its_policy() {
    let (url, mut received) = recording_upstream().await;
    let mut policy = policy(&url);
    policy.budgets.max_requests = 100;
    let proxy = StepProxy::start(policy).await.unwrap();
    let token = token(&proxy);
    let ok_body = r#"{"model":"m"}"#;
    let cases = [
        (
            "POST /wrong-token/model/v1/messages HTTP/1.1".to_owned(),
            ok_body,
            407,
        ),
        (
            format!("POST /{token}/other/v1/messages HTTP/1.1"),
            ok_body,
            404,
        ),
        (format!("GET /{token}/model/v1/messages HTTP/1.1"), "", 403),
        (
            format!("POST /{token}/model/v1/messagesX HTTP/1.1"),
            ok_body,
            403,
        ),
        (
            format!("POST /{token}/model/v1/admin HTTP/1.1"),
            ok_body,
            403,
        ),
        (
            format!("POST /{token}/model/v1/messages/../../admin HTTP/1.1"),
            ok_body,
            403,
        ),
        (
            format!("POST /{token}/model/v1/messages/%2E%2E/admin HTTP/1.1"),
            ok_body,
            403,
        ),
        (
            format!("POST /{token}/model/v1/messages%2Fx HTTP/1.1"),
            ok_body,
            403,
        ),
        (
            format!("POST /{token}/model/v1/messages HTTP/1.1"),
            r#"{"model":"m","system_override":1}"#,
            403,
        ),
        (
            format!("POST /{token}/model/v1/messages HTTP/1.1"),
            r#"{"tools":[{"type":"custom"},{"type":"web_search"}]}"#,
            403,
        ),
        (
            format!("POST /{token}/model/v1/messages HTTP/1.1"),
            r#"{"tools":[{"type":7}]}"#,
            403,
        ),
        (
            format!("POST /{token}/model/v1/messages HTTP/1.1"),
            r#"{"tools":[{"type":"web_search"}],"tools":[{"type":"custom"}]}"#,
            403,
        ),
        (
            format!("POST /{token}/model/v1/messages HTTP/1.1"),
            "[1]",
            403,
        ),
        ("POST http://example.com/ HTTP/1.1".to_owned(), "", 403),
    ];
    for (head, body, expected) in cases {
        let (status, response) = raw(proxy.address(), &head, body).await;
        assert_eq!(status, expected, "{head} {body}: {response}");
        assert!(response.contains("struo proxy refused"), "{response}");
    }
    assert!(
        received.try_recv().is_err(),
        "a refused request reached the upstream"
    );
    assert!(proxy.audit().iter().all(|record| record.refused.is_some()));
    assert!(proxy.budget_exceeded().is_none());
}

#[tokio::test]
async fn upstream_stops_when_the_request_budget_is_used_up() {
    let (url, _received) = recording_upstream().await;
    let mut policy = policy(&url);
    policy.budgets.max_requests = 1;
    let proxy = StepProxy::start(policy).await.unwrap();
    let token = token(&proxy);
    let refused = format!("POST /{token}/model/v1/admin HTTP/1.1");
    let head = format!("POST /{token}/model/v1/messages HTTP/1.1");
    assert_eq!(raw(proxy.address(), &refused, "{}").await.0, 403);
    assert_eq!(raw(proxy.address(), &head, "{}").await.0, 429);
    assert!(proxy.budget_exceeded().unwrap().contains("1 requests"));
}

#[tokio::test]
async fn upstream_response_that_stalls_ends_at_the_step_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buffer = [0; 4096];
        let _ = stream.read(&mut buffer).await;
        let head = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\nfirst\r\n";
        stream.write_all(head.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_secs(30)).await;
    });
    let mut policy = policy(&url);
    policy.budgets.wall_time = Duration::from_millis(500);
    let proxy = StepProxy::start(policy).await.unwrap();
    let response = reqwest::Client::new()
        .post(format!(
            "{}/v1/messages",
            proxy.upstream_url("model").unwrap()
        ))
        .body("{}")
        .send()
        .await
        .unwrap();
    let body = tokio::time::timeout(Duration::from_secs(5), response.text())
        .await
        .unwrap();
    assert!(body.is_err());
    let audit = proxy.audit();
    assert_eq!(
        audit[0].bytes_received,
        ("transfer-encoding".len() + "chunked".len() + 5) as u64
    );
    assert!(proxy.budget_exceeded().unwrap().contains("network time"));
    assert!(
        audit[0]
            .refused
            .as_deref()
            .unwrap()
            .contains("network time"),
        "{audit:?}"
    );
}

#[tokio::test]
async fn requests_without_the_token_cannot_crowd_forwarded_ones_out_of_the_audit() {
    let (url, _received) = recording_upstream().await;
    let proxy = StepProxy::start(policy(&url)).await.unwrap();
    for _ in 0..200 {
        let head = "POST /wrong-token/model/v1/messages HTTP/1.1";
        assert_eq!(raw(proxy.address(), head, "{}").await.0, 407);
    }
    let head = format!("POST /{}/model/v1/messages HTTP/1.1", token(&proxy));
    assert_eq!(raw(proxy.address(), &head, "{}").await.0, 200);
    let audit = proxy.audit();
    assert!(audit.iter().any(|record| record.status == Some(200)));
    assert!(audit.len() < 100, "{}", audit.len());
    // Refused requests are attributed to the step too.
    assert!(audit
        .iter()
        .all(|record| record.attribution == attribution()));
}

#[tokio::test]
async fn aborted_upload_fails_only_that_request() {
    let (url, _received) = recording_upstream().await;
    let proxy = StepProxy::start(policy(&url)).await.unwrap();
    let head = format!("POST /{}/model/v1/messages HTTP/1.1", token(&proxy));
    let mut stream = TcpStream::connect(proxy.address()).await.unwrap();
    let request = format!("{head}\r\nhost: proxy\r\ncontent-length: 100\r\n\r\n{{}}");
    stream.write_all(request.as_bytes()).await.unwrap();
    drop(stream);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(raw(proxy.address(), &head, "{}").await.0, 200);
    assert!(proxy.budget_exceeded().is_none());
}

#[tokio::test]
async fn clients_that_send_upstream_urls_through_the_proxy_reach_the_upstream() {
    let (url, mut received) = recording_upstream().await;
    let proxy = StepProxy::start(policy(&url)).await.unwrap();
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::http(proxy.proxy_url()).unwrap())
        .build()
        .unwrap();
    let response = client
        .post(format!(
            "{}/v1/messages",
            proxy.upstream_url("model").unwrap()
        ))
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(received.recv().await.unwrap().contains(SECRET));
}

#[test]
fn addresses_that_carry_or_name_internal_services_are_not_public() {
    use super::address::{classify, AddressClass};
    let cases = [
        ("8.8.8.8", AddressClass::Public),
        ("64:ff9b::808:808", AddressClass::Public),
        ("64:ff9b::a9fe:a9fe", AddressClass::LinkLocal),
        ("::ffff:169.254.169.254", AddressClass::LinkLocal),
        ("::a00:1", AddressClass::Private),
        ("64:ff9b:1::1", AddressClass::Private),
        ("fec0::1", AddressClass::Refused),
        ("fd00:ec2::254", AddressClass::LinkLocal),
        ("fd20:ce::254", AddressClass::LinkLocal),
        ("168.63.129.16", AddressClass::LinkLocal),
        ("100.100.100.200", AddressClass::LinkLocal),
        ("100.64.0.1", AddressClass::Private),
        ("::1", AddressClass::Loopback),
    ];
    for (ip, expected) in cases {
        assert_eq!(classify(ip.parse().unwrap()), expected, "{ip}");
    }
}

/// A TLS record holding a `ClientHello` with `extensions`.
fn client_hello(extensions: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut body = vec![3, 3];
    body.extend([0; 32]);
    body.extend([0, 0, 2, 0x13, 0x01, 1, 0]);
    let encoded: Vec<u8> = extensions
        .iter()
        .flat_map(|(kind, data)| {
            let mut out = kind.to_be_bytes().to_vec();
            out.extend(u16::try_from(data.len()).unwrap().to_be_bytes());
            out.extend(data);
            out
        })
        .collect();
    body.extend(u16::try_from(encoded.len()).unwrap().to_be_bytes());
    body.extend(encoded);
    let mut handshake = vec![1];
    handshake.extend(&u32::try_from(body.len()).unwrap().to_be_bytes()[1..]);
    handshake.extend(body);
    let mut record = vec![0x16, 3, 1];
    record.extend(u16::try_from(handshake.len()).unwrap().to_be_bytes());
    record.extend(handshake);
    record
}

fn server_names(hosts: &[&str]) -> Vec<u8> {
    let list: Vec<u8> = hosts
        .iter()
        .flat_map(|host| {
            let mut out = vec![0];
            out.extend(u16::try_from(host.len()).unwrap().to_be_bytes());
            out.extend(host.as_bytes());
            out
        })
        .collect();
    let mut data = u16::try_from(list.len()).unwrap().to_be_bytes().to_vec();
    data.extend(list);
    data
}

#[test]
fn client_hello_must_name_one_host_in_the_clear() {
    use super::sni::server_name;
    let allowed = server_names(&["Allowed.example"]);
    assert_eq!(
        server_name(&client_hello(&[(0, allowed.clone())]))
            .unwrap()
            .as_deref(),
        Some("allowed.example")
    );
    assert_eq!(
        server_name(&client_hello(&[(10, vec![0, 0])])).unwrap(),
        None
    );
    for refused in [
        vec![(0, allowed.clone()), (0xfe0d, vec![0])],
        vec![(0xffce, vec![0]), (0, allowed.clone())],
        vec![(0, allowed.clone()), (0, server_names(&["evil.example"]))],
        vec![(0, server_names(&["allowed.example", "evil.example"]))],
    ] {
        assert!(server_name(&client_hello(&refused)).is_err(), "{refused:?}");
    }
}

#[tokio::test]
async fn policy_refuses_plain_http_to_a_remote_host_and_link_local_upstreams() {
    for url in [
        "http://example.com",
        "https://169.254.169.254",
        "https://10.0.0.1",
    ] {
        let mut policy = policy(url);
        policy.upstreams[0].allow_private = url.contains("169");
        let error = StepProxy::start(policy).await.err().unwrap();
        assert!(
            error.to_string().contains("upstream `model`"),
            "{url}: {error}"
        );
    }
}

async fn connect_through(proxy: &StepProxy, target: &str, auth: bool) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(proxy.address()).await.unwrap();
    let credentials = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        format!("struo:{}", token(proxy)),
    );
    let header = if auth {
        format!("proxy-authorization: Basic {credentials}\r\n")
    } else {
        String::new()
    };
    stream
        .write_all(
            format!("CONNECT {target} HTTP/1.1\r\nhost: {target}\r\n{header}\r\n").as_bytes(),
        )
        .await
        .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        if stream.read(&mut byte).await.unwrap() == 0 {
            break;
        }
        head.push(byte[0]);
    }
    (stream, String::from_utf8_lossy(&head).to_string())
}

#[tokio::test]
async fn tunnel_refuses_unlisted_hosts_before_resolving_them() {
    let mut policy = policy("https://example.com");
    policy.allow = vec![
        AllowedHost {
            host: "index.crates.io".into(),
            port: 443,
            allow_private: false,
        },
        AllowedHost {
            host: "169.254.169.254".into(),
            port: 80,
            allow_private: true,
        },
    ];
    let proxy = StepProxy::start(policy).await.unwrap();

    let (_, head) = connect_through(&proxy, "index.crates.io:443", false).await;
    assert!(head.starts_with("HTTP/1.1 407"), "{head}");
    let (_, head) = connect_through(&proxy, "unresolvable.invalid:443", true).await;
    assert!(head.starts_with("HTTP/1.1 403"), "{head}");
    let (_, head) = connect_through(&proxy, "index.crates.io:80", true).await;
    assert!(head.starts_with("HTTP/1.1 403"), "{head}");
    let (_, head) = connect_through(&proxy, "169.254.169.254:80", true).await;
    assert!(head.starts_with("HTTP/1.1 403"), "{head}");

    let audit = proxy.audit();
    assert!(
        audit[1]
            .refused
            .as_deref()
            .unwrap()
            .contains("not on this step's allowlist"),
        "{audit:?}"
    );
    assert!(
        audit[3].refused.as_deref().unwrap().contains("LinkLocal"),
        "{audit:?}"
    );
}

async fn tls_echo_server() -> (u16, rustls::pki_types::CertificateDer<'static>) {
    let certificate =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "other.example".into()])
            .unwrap();
    let der = certificate.cert.der().clone();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![der.clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(certificate.signing_key.serialize_der()).into(),
    )
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = acceptor.accept(stream).await else {
                    return;
                };
                let mut buffer = [0; 64];
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                let _ = stream.write_all(&buffer[..read]).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    (port, der)
}

async fn tls_through(
    stream: TcpStream,
    name: &str,
    der: &rustls::pki_types::CertificateDer<'static>,
) -> std::io::Result<Vec<u8>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der.clone()).unwrap();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let mut tls = connector
        .connect(
            rustls::pki_types::ServerName::try_from(name.to_owned()).unwrap(),
            stream,
        )
        .await?;
    tls.write_all(b"ping").await?;
    let mut echoed = Vec::new();
    tls.read_to_end(&mut echoed).await?;
    Ok(echoed)
}

#[tokio::test]
async fn tunnel_carries_tls_only_to_the_host_it_was_opened_for() {
    let (port, der) = tls_echo_server().await;
    let mut policy = policy("https://example.com");
    policy.allow = vec![AllowedHost {
        host: "LocalHost.".into(),
        port,
        allow_private: true,
    }];
    let proxy = StepProxy::start(policy).await.unwrap();

    let (stream, head) = connect_through(&proxy, &format!("localhost:{port}"), true).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert_eq!(
        tls_through(stream, "localhost", &der).await.unwrap(),
        b"ping"
    );

    let (stream, head) = connect_through(&proxy, &format!("localhost:{port}"), true).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(tls_through(stream, "other.example", &der).await.is_err());

    tokio::time::sleep(Duration::from_millis(100)).await;
    let audit = proxy.audit();
    assert!(
        audit[0].refused.is_none() && audit[0].bytes_received > 0,
        "{audit:?}"
    );
    assert!(
        audit[1]
            .refused
            .as_deref()
            .unwrap()
            .contains("does not match"),
        "{audit:?}"
    );
}

#[tokio::test]
async fn dropping_the_proxy_closes_its_listener() {
    let proxy = StepProxy::start(policy("https://example.com"))
        .await
        .unwrap();
    let address = proxy.address();
    drop(proxy);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(TcpStream::connect(address).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn unix_socket_listener_serves_the_same_policy_and_token() {
    let (url, mut received) = recording_upstream().await;
    let proxy = StepProxy::start(policy(&url)).await.unwrap();
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("proxy.sock");
    proxy.listen_unix(&socket).unwrap();
    let send = |head: String| {
        let socket = socket.clone();
        async move {
            let mut stream = tokio::net::UnixStream::connect(socket).await.unwrap();
            let request = format!(
                "{head}\r\nhost: proxy\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}"
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            response
        }
    };
    let token = token(&proxy);
    let refused = send("POST /wrong-token/model/v1/messages HTTP/1.1".into()).await;
    assert!(refused.starts_with("HTTP/1.1 407"), "{refused}");
    let accepted = send(format!("POST /{token}/model/v1/messages HTTP/1.1")).await;
    assert!(accepted.starts_with("HTTP/1.1 200"), "{accepted}");
    assert!(received.recv().await.unwrap().contains(SECRET));
    assert_eq!(proxy.audit().len(), 2);
}
