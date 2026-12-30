use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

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
    body: Arc<Mutex<&'static str>>,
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
        let body = Arc::new(Mutex::new("selected-17"));
        let worker = {
            let (status, requests, stop) = (status.clone(), requests.clone(), stop.clone());
            let answer = body.clone();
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
                                *answer.lock().unwrap()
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
            body,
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
        self.command().output().unwrap()
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .current_dir(self.0.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.0.path())
            .env("XDG_CACHE_HOME", self.0.path().join("cache"))
            .env("XDG_CONFIG_HOME", self.0.path().join("config"))
            .env("XDG_STATE_HOME", self.0.path().join("state"))
            .args(["--format", "json", "--cpu-limit", "2", "build", "resolved"]);
        command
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

/// A checkout that shares `store`, and whose product also reads its source and
/// what `read` lists.
fn sharing_checkout(server: &Server, store: &std::path::Path, read: &str) -> Workspace {
    let workspace = Workspace::new();
    let module = MODULE
        .replace(
            "    write_path(declare_output(\"value.txt\"), ctx[\"attr\"][\"value\"])\n",
            &r#"    out = declare_output("value.txt")
    inputs = ["source"READ]
    run_action(argv = ["/bin/sh", "-c", "out=$1; printf '%s ' \"$2\" > \"$out\"; shift 2; cat \"$@\" >> \"$out\"", "sh", out, ctx["attr"]["value"]] + inputs, inputs = inputs, outputs = [out])
"#
            .replace("READ", read),
        )
        // A graph is only replayed when the kinds allow every edge in it.
        .replace(
            "response = target_kind(",
            "response = target_kind(providers = [\"response\"], ",
        )
        .replace(
            "project = target_kind(",
            "project = target_kind(deps = [dep(\"deps\", [\"product\"])], ",
        )
        .replace(
            "product = target_kind(",
            "product = target_kind(deps = [dep(\"deps\", [\"response\"])], providers = [\"product\"], ",
        )
        .replace(
            "\"attrs\": {\"value\": value}",
            "\"attrs\": {\"value\": value}, \"deps\": [\"./probe\"]",
        );
    std::fs::write(workspace.0.path().join("metadata.star"), module).unwrap();
    std::fs::write(workspace.0.path().join("source"), "one").unwrap();
    workspace.configure(&server.url, "epoch-1", false);
    let manifest = workspace.0.path().join("struo.star");
    let configured = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        manifest,
        format!(
            "{configured}\nuse_infrastructure(cache = {{'provider': 'shared'}})\ninfrastructure(name = 'shared', kind = 'object_store', url = 'file://{}')\n",
            store.display()
        ),
    )
    .unwrap();
    workspace
}

/// Without a file watcher, as on macOS, every build visits every dependency.
fn build_untracked(workspace: &Workspace) -> String {
    success(
        workspace
            .command()
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap(),
    );
    workspace.value()
}

fn empty(directory: &std::path::Path) {
    std::fs::remove_dir_all(directory).unwrap();
    std::fs::create_dir(directory).unwrap();
}

#[test]
fn an_edit_asks_no_cache_for_answers_the_resolved_graph_already_used() {
    let server = Server::new(200);
    let store = tempfile::tempdir().unwrap();
    let checkout = || sharing_checkout(&server, store.path(), "");
    let build = build_untracked;
    assert_eq!(build(&checkout()), "selected-17 one");
    let restored = checkout();
    assert_eq!(build(&restored), "selected-17 one");
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);

    empty(store.path());
    std::fs::write(restored.0.path().join("source"), "two").unwrap();
    assert_eq!(build(&restored), "selected-17 two");
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);

    // Resolving again reads the answer, which nobody has any more.
    let module = restored.0.path().join("metadata.star");
    let changed = std::fs::read_to_string(&module).unwrap().replace(
        "return {\"targets\"",
        "value += \"!\"\n    return {\"targets\"",
    );
    std::fs::write(&module, changed).unwrap();
    assert_eq!(build(&restored), "selected-17! two");
    assert_eq!(server.requests.load(Ordering::SeqCst), 2);
}

#[test]
fn an_edit_reads_the_newest_answer_and_gets_a_new_one_when_every_cache_lost_it() {
    let server = Server::new(200);
    let store = tempfile::tempdir().unwrap();
    let checkout = || {
        sharing_checkout(
            &server,
            store.path(),
            ", \".struo/out/probe/response/body\"",
        )
    };
    let build = build_untracked;
    assert_eq!(build(&checkout()), "selected-17 oneselected-17");
    let restored = checkout();
    assert_eq!(build(&restored), "selected-17 oneselected-17");
    let root = restored.0.path();

    // The cache forgets which answer it had but keeps that answer's content, so
    // resolving again gets another one.
    for records in ["v2/ac", "v2/ac-bundle"] {
        empty(&store.path().join(records));
    }
    *server.body.lock().unwrap() = "selected-18";
    let module = root.join("metadata.star");
    let changed = std::fs::read_to_string(&module).unwrap() + "\n# changed\n";
    std::fs::write(&module, changed).unwrap();
    assert_eq!(build(&restored), "selected-18 oneselected-18");
    std::fs::write(root.join("source"), "two").unwrap();
    assert_eq!(build(&restored), "selected-18 twoselected-18");
    assert_eq!(server.requests.load(Ordering::SeqCst), 2);

    // The graph is settled, but only the origin still has what its target reads.
    empty(store.path());
    std::fs::remove_dir_all(root.join("cache/struo/cas/cas")).unwrap();
    std::fs::remove_dir_all(root.join(".struo/out/probe")).unwrap();
    std::fs::write(root.join("source"), "three").unwrap();
    assert_eq!(build(&restored), "selected-18 threeselected-18");
    assert_eq!(server.requests.load(Ordering::SeqCst), 3);
}

/// A test runs after the build of what it depends on, which then can no longer
/// start over.
#[test]
fn a_test_that_reads_an_answer_every_cache_lost_gets_a_new_one() {
    let server = Server::new(200);
    let store = tempfile::tempdir().unwrap();
    let checkout = || {
        let workspace = sharing_checkout(&server, store.path(), "");
        let root = workspace.0.path();
        let append = |file: &str, text: &str| {
            let contents = std::fs::read_to_string(root.join(file)).unwrap() + text;
            std::fs::write(root.join(file), contents).unwrap();
        };
        append(
            "metadata.star",
            r#"
def _between(ctx):
    write_path(declare_output("value.txt"), "between")
    return {}

def _check(ctx):
    out = declare_output("read.txt")
    inputs = ["source", ".struo/out/probe/response/body"]
    run_action(argv = ["/bin/sh", "-c", "out=$1; shift; cat \"$@\" > \"$out\"", "sh", out] + inputs, inputs = inputs, outputs = [out])
    return {}

between = target_kind(impl = _between, providers = ["between"], deps = [dep("deps", ["response"])], verbs = [verb("build", ["default"])])
check = target_kind(impl = _check, deps = [dep("deps", ["between"])], verbs = [verb("test", ["default"])])
"#,
        );
        append(
            "struo.star",
            "load(\"metadata.star\", \"between\", \"check\")\nbetween(name = \"between\", deps = [\"probe\"])\ncheck(name = \"check\", deps = [\"between\"])\n",
        );
        workspace
    };
    let test = |workspace: &Workspace| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        let built = workspace.command();
        command
            .current_dir(workspace.0.path())
            .env_clear()
            .envs(
                built
                    .get_envs()
                    .filter_map(|(name, value)| Some((name, value?))),
            )
            .args(["--format", "json", "test", "check"]);
        success(command.output().unwrap());
    };
    test(&checkout());
    let restored = checkout();
    test(&restored);
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);

    let root = restored.0.path();
    empty(store.path());
    std::fs::remove_dir_all(root.join("cache/struo/cas/cas")).unwrap();
    std::fs::write(root.join("source"), "two").unwrap();
    test(&restored);
    assert_eq!(server.requests.load(Ordering::SeqCst), 2);
}
