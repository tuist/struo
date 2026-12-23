use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::Arc;

const MODULE: &str = r#"
def _fetch(ctx):
    fetch_response(
        url = ctx["attr"]["url"], destination = declare_output("response"),
        trust_identity = "public-fixture", refresh_identity = ctx["attr"]["refresh"],
        max_bytes = 1024, allow_not_found = True, cache_only = ctx["attr"]["cache_only"],
    )
    return {}

def _resolve(ctx):
    return {"deferred": [defer_graph(
        key = "observe", after = ["./probe"], implementation = "expand",
        promises = {"resolved": "product"}, read = {"./probe": ["response.json", "body"]},
    )]}

def expand(ctx):
    record = ctx["inputs"]["probe"][0]
    if record["kind"] != "tree":
        fail("response must be a declared tree")
    metadata = json_decode(record["files"]["response.json"])
    value = record["files"]["body"] if metadata["status"] == "found" else "absent"
    return {"targets": [{"name": "resolved", "kind": "product", "attrs": {"value": value}}]}

def _product(ctx):
    write_path(declare_output("value.txt"), ctx["attr"]["value"])
    return {}

response = target_kind(impl = _fetch, attrs = [
    attr("url", "string", required = True), attr("refresh", "string", required = True),
    attr("cache_only", "bool", required = True),
], verbs = [verb("build", ["default"])])
project = target_kind(resolver = _resolve, verbs = [verb("build", ["default"])])
product = target_kind(impl = _product, attrs = [attr("value", "string", required = True)], verbs = [verb("build", ["default"])])
"#;

struct Server {
    url: String,
    status: Arc<AtomicU16>,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn new(status: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/metadata", listener.local_addr().unwrap());
        let status = Arc::new(AtomicU16::new(status));
        let requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = {
            let (status, requests, stop) = (status.clone(), requests.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            stream.set_nonblocking(false).unwrap();
                            stream
                                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                                .unwrap();
                            let mut request = [0; 4096];
                            let _ = stream.read(&mut request);
                            requests.fetch_add(1, Ordering::SeqCst);
                            let status = status.load(Ordering::SeqCst);
                            let body = if status == 200 {
                                "selected-17"
                            } else {
                                "ignored-error-body"
                            };
                            let _ = write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        Err(error) => panic!("{error}"),
                    }
                }
            })
        };
        Self {
            url,
            status,
            requests,
            stop,
            worker: Some(worker),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.worker.take().unwrap().join().unwrap();
    }
}

struct Workspace(tempfile::TempDir);

impl Workspace {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("metadata.star"), MODULE).unwrap();
        Self(root)
    }

    fn configure(&self, url: &str, refresh: &str, cache_only: bool) {
        std::fs::write(
            self.0.path().join("struo.star"),
            format!(
                r#"
load("metadata.star", "project", "response")

modules(paths = ["metadata.star"])

project(name = "catalog")

response(name = "probe", url = {url:?}, refresh = {refresh:?}, cache_only = {})
"#,
                if cache_only { "True" } else { "False" }
            ),
        )
        .unwrap();
    }

    fn build(&self) -> Output {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(self.0.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.0.path())
            .env("XDG_CACHE_HOME", self.0.path().join("cache"))
            .env("XDG_CONFIG_HOME", self.0.path().join("config"))
            .env("XDG_STATE_HOME", self.0.path().join("state"))
            .args(["--format", "json", "--cpu-limit", "2", "build", "resolved"])
            .output()
            .unwrap()
    }

    fn value(&self) -> String {
        std::fs::read_to_string(self.0.path().join(".struo/out/resolved/value.txt")).unwrap()
    }
}

#[allow(clippy::needless_pass_by_value)]
fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn response_observations_feed_deferred_graphs_and_replay_without_source_access() {
    for (status, expected) in [(200, "selected-17"), (404, "absent")] {
        let server = Server::new(status);
        let workspace = Workspace::new();
        workspace.configure(&server.url, "epoch-1", false);
        success(workspace.build());
        assert_eq!(workspace.value(), expected);
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);

        server.status.store(503, Ordering::SeqCst);
        std::fs::remove_dir_all(workspace.0.path().join(".struo/out")).unwrap();
        workspace.configure(&server.url, "epoch-1", true);
        success(workspace.build());
        assert_eq!(workspace.value(), expected);
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);

        workspace.configure(&server.url, "epoch-2", true);
        let output = workspace.build();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("cache_only"));
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn authorization_and_server_failures_are_not_metadata_absence() {
    let server = Server::new(401);
    let workspace = Workspace::new();
    for status in [401, 403, 500] {
        server.status.store(status, Ordering::SeqCst);
        workspace.configure(&server.url, &format!("status-{status}"), false);
        let output = workspace.build();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(&format!("HTTP status {status}")),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!workspace
            .0
            .path()
            .join(".struo/out/resolved/value.txt")
            .exists());
    }
    assert_eq!(server.requests.load(Ordering::SeqCst), 3);
}
