use std::sync::{Arc, Mutex};

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::{Compute, Graph, Remote, RemoteAction, Target};

/// An HTTP server that has nothing and remembers the head of each request.
struct Server {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    async fn start(status: &'static str) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::<Mutex<Vec<String>>>::default();
        let seen = Arc::clone(&requests);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let seen = Arc::clone(&seen);
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
                        match stream.read_u8().await {
                            Ok(byte) => head.push(byte),
                            Err(_) => return,
                        }
                    }
                    seen.lock()
                        .unwrap()
                        .push(String::from_utf8_lossy(&head).to_lowercase());
                    let response = format!(
                        "HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                });
            }
        });
        Self { url, requests }
    }

    fn count(&self, text: &str) -> usize {
        let requests = self.requests.lock().unwrap();
        requests.iter().filter(|head| head.contains(text)).count()
    }

    fn total(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

fn http_cache(server: &Server, token: &str) -> Infrastructure {
    Infrastructure::new()
        .provider(
            "shared",
            json!({
                "kind": "http_cache",
                "url": server.url,
                "auth": {"kind": "bearer", "token_env": "STRUO_TEST_SHARED_TOKEN"},
            }),
        )
        .cache("shared")
        .credential("STRUO_TEST_SHARED_TOKEN", token)
}

#[tokio::test]
async fn each_cache_sends_its_own_credential_to_the_overriding_provider() {
    let server = Server::start("404 Not Found").await;
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"
infrastructure(name = "shared", kind = "http_cache", url = "http://127.0.0.1:1")
use_infrastructure(cache = {"provider": "local"})
"#,
    )
    .unwrap();
    let open = |token| {
        CacheOptions::new()
            .workspace(root.path())
            .infrastructure(http_cache(&server, token))
            .open()
            .unwrap()
    };
    let (first, second) = (open("first"), open("second"));
    let absent = struo_cas::Digest::of_bytes(b"struo runtime infrastructure test");
    assert_eq!(second.get_action_result(absent).await.unwrap(), None);
    let after_second = server.total();
    assert!(after_second > 0);
    assert_eq!(server.count("authorization: bearer second"), after_second);
    assert_eq!(first.get_action_result(absent).await.unwrap(), None);
    assert!(server.total() > after_second);
    assert_eq!(
        server.count("authorization: bearer first"),
        server.total() - after_second
    );
}

#[tokio::test]
async fn sandboxes_use_the_key_of_the_cache_that_ran_them() {
    let server = Server::start("400 Bad Request").await;
    let root = tempfile::tempdir().unwrap();
    let open = |customer: &str, infrastructure: Infrastructure| {
        CacheOptions::new()
            .root(root.path().join(customer).join("cache"))
            .infrastructure(infrastructure.execution("boxes"))
            .open()
            .unwrap()
    };
    // A build runs its commands on tasks of its own.
    let build = |customer: &str| {
        let sources = root.path().join(customer);
        std::fs::create_dir_all(&sources).unwrap();
        let build = Graph::new(sources)
            .target(
                Target::new("genrule", "out")
                    .set("outs", vec!["out.txt"])
                    .set("cmd", "echo > $@"),
            )
            .build()
            .remote(Remote::Workspace)
            .cache(open(
                customer,
                Infrastructure::new()
                    .provider("boxes", json!({"kind": "sprites"}))
                    .credential("STRUO_SPRITES_API_URL", &server.url)
                    .credential("STRUO_SPRITES_TOKEN", format!("key-of-{customer}")),
            ));
        async move { build.run(|_| {}).await.unwrap_err() }
    };
    let (first, second) = tokio::join!(build("first"), build("second"));
    for (customer, error) in [("first", first), ("second", second)] {
        let key = format!("authorization: bearer key-of-{customer}");
        assert!(server.count(&key) > 0, "{customer}: {error}");
        assert!(!error.to_string().contains("key-of-"), "{error}");
    }

    let single = open(
        "single",
        Infrastructure::new()
            .provider("boxes", json!({"kind": "e2b", "template": "base"}))
            .credential("STRUO_E2B_API_URL", &server.url)
            .credential("STRUO_E2B_API_KEY", "key-of-single"),
    );
    let error = Compute::from_cache(&single, None)
        .unwrap()
        .with_state_root(root.path().join("state"))
        .run(&single, RemoteAction::new(["true"]))
        .await
        .unwrap_err();
    assert!(server.count("x-api-key: key-of-single") > 0, "{error}");
    assert_eq!(
        server.count("key-of-"),
        server.total(),
        "a request went without a customer's key"
    );
}

#[test]
fn the_variable_that_overrides_a_workspace_does_not_override_a_program() {
    let _env_lock = crate::TEST_ENV_LOCK.lock().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        "infrastructure(name = \"files\", kind = \"object_store\", url = \"file:///nonexistent\")\n",
    )
    .unwrap();
    let open = |infrastructure| {
        CacheOptions::new()
            .workspace(root.path())
            .infrastructure(infrastructure)
            .open()
            .unwrap()
    };
    std::env::set_var("STRUO_CACHE_PROVIDER", "files");
    let overridden = open(Infrastructure::new());
    let chosen = open(Infrastructure::new().cache("local"));
    std::env::remove_var("STRUO_CACHE_PROVIDER");
    assert!(overridden.provider().has_remote());
    assert!(!chosen.provider().has_remote());
}

#[test]
fn a_missing_credential_is_an_error_when_the_program_chose_the_cache() {
    let infrastructure = Infrastructure::new()
        .provider(
            "farm",
            json!({
                "kind": "reapi",
                "url": "grpcs://farm.invalid",
                "auth": {"kind": "bearer", "token_env": "STRUO_TEST_ABSENT_TOKEN"},
            }),
        )
        .cache("farm");
    let error = CacheOptions::new()
        .infrastructure(infrastructure)
        .open()
        .err()
        .unwrap();
    assert_eq!(error.kind_name(), "unauthenticated", "{error}");
    assert!(error.to_string().contains("STRUO_TEST_ABSENT_TOKEN"));
}

#[test]
fn a_program_may_name_the_server_that_exchanges_its_identity() {
    let infrastructure = Infrastructure::new()
        .provider(
            "farm",
            json!({
                "kind": "http_cache",
                "url": "https://farm.invalid",
                "auth": {"kind": "oidc", "authorization_server": "https://login.invalid"},
            }),
        )
        .cache("farm");
    let cache = CacheOptions::new()
        .infrastructure(infrastructure)
        .open()
        .unwrap();
    assert!(cache.provider().has_remote());
}

#[test]
fn mistakes_are_named_and_secrets_are_not() {
    let message = |value: serde_json::Value| match serde_json::from_value::<Infrastructure>(value) {
        Err(error) => error.to_string(),
        Ok(infrastructure) => CacheOptions::new()
            .infrastructure(infrastructure)
            .open()
            .err()
            .unwrap()
            .to_string(),
    };
    for (value, expected) in [
        (json!({"credentials": {"TOKEN": 424_242}}), "`TOKEN`"),
        (
            json!({"credentials": "424242"}),
            "credentials must be a map",
        ),
        (json!({"provider": "farm"}), "`provider`"),
        (
            json!({"providers": {"farm": {"kind": "reapi", "url": "grpc://a", "tokn": "424242"}}}),
            "provider `farm`: unknown field `tokn`",
        ),
        (json!({"cache": "farm"}), "farm"),
        (json!({"cache": {"provider": " "}}), "cache"),
    ] {
        let message = message(value);
        assert!(message.contains(expected), "{message}");
        assert!(!message.contains("424242"), "{message}");
    }
    let printed = format!("{:?}", Infrastructure::new().credential("TOKEN", "424242"));
    assert!(printed.contains("TOKEN") && !printed.contains("424242"));
}
