//! A build that reuses the persistent cache after the process exits must put
//! back what it needs without rerunning work the cache still answers for,
//! and must recover an output whose bytes vanished after the cache probe
//! said it could be reused. Spawns the real binary against an isolated cache.
#![cfg(unix)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sha2::Digest as _;

const MODULE: &str = r#"
def _wide_impl(ctx):
    out = ctx["build_dir"]
    files = [out + "/file-{}".format(i) for i in range(512)]
    run_action(
        argv = ["/bin/sh", "-ec", "printf run >> runs.log; for f do printf '%s' \"$f\" > \"$f\"; done", "sh"] + files,
        outputs = files,
        create_dirs = [out],
    )
    return {}

wide = target_kind(verbs = [verb("build", ["default"])], impl = _wide_impl)

def _two_step_impl(ctx):
    out = ctx["build_dir"]
    run_action(
        argv = ["/bin/sh", "-c", "printf object > " + out + "/main.o; printf compile >> runs.log"],
        outputs = [out + "/main.o"],
        create_dirs = [out],
        identifier = "compile",
        intermediate = True,
    )
    run_action(
        argv = ["/bin/sh", "-c", "cat " + out + "/main.o > " + out + "/app; printf link >> runs.log"],
        inputs = [out + "/main.o"],
        outputs = [out + "/app"],
        identifier = "link",
    )
    return {}

def _recovering_impl(ctx):
    out = ctx["build_dir"]
    run_action(
        argv = ["/bin/sh", "-c", "printf first > " + out + "/produced.txt; printf produce >> runs.log"],
        outputs = [out + "/produced.txt"],
        create_dirs = [out],
        identifier = "produce",
    )
    run_action(
        argv = ["/bin/sh", "-c", "printf cleaned > " + out + "/cleaned.txt"],
        outputs = [out + "/cleaned.txt"],
        clean_paths = [out + "/produced.txt"],
        cacheable = False,
        identifier = "clean",
    )
    run_action(
        argv = ["/bin/sh", "-c", "cat " + out + "/produced.txt > " + out + "/consumed.txt"],
        inputs = [out + "/produced.txt"],
        outputs = [out + "/consumed.txt"],
        cacheable = False,
        identifier = "consume",
    )
    return {}

two_step = target_kind(
    verbs = [verb("build", ["default"])],
    impl = _two_step_impl,
)

recovering = target_kind(
    verbs = [verb("build", ["default"])],
    impl = _recovering_impl,
)

def _receipt_root_impl(ctx):
    out = declare_output("app")
    run_action(
        argv = ["/bin/sh", "-c", "printf app > \"$1\"", "sh", out],
        outputs = [out],
    )
    return {}

def _mandatory_check_impl(ctx):
    run_action(
        argv = ["/bin/sh", "-c", "printf check >> \"$1\"", "sh", host_env("HOME") + "/checks"],
        cacheable = ctx["attr"]["cacheable"],
    )
    return {}

receipt_root = target_kind(
    deps = [dep("plugins", ["check"])],
    verbs = [verb("build", ["default"])],
    impl = _receipt_root_impl,
)

mandatory_check = target_kind(
    attrs = [attr("cacheable", "bool", required = True)],
    providers = ["check"],
    verbs = [verb("build", ["default"])],
    impl = _mandatory_check_impl,
)

def _overlap_impl(ctx):
    if ctx["label"]["name"] == "writer":
        run_action(
            argv = ["/bin/sh", "-c", "printf retained > shared/bundle/record; touch writer-ready; for i in $(seq 1 1500); do [ -f release ] && exit 0; sleep 0.02; done; exit 1"],
            outputs = ["shared/bundle/record"],
            create_dirs = ["shared/bundle"],
        )
    else:
        mode = ctx["attr"]["mode"]
        root = "shared/neighbor" if mode in ["sibling", "cleanup"] else "shared/bundle"
        run_action(argv = ["/bin/sh", "-c", "touch contender-ready"], outputs = ["contender-ready"])
        run_action(
            argv = ["/bin/sh", "-c", "printf changed > " + root + "/changed"],
            inputs = ["contender-ready"],
            outputs = [root],
            clean_paths = ["shared/bundle" if mode == "cleanup" else root],
            create_dirs = [root],
            cacheable = mode != "uncached",
        )
    return {}

overlap = target_kind(
    attrs = [attr("mode", "string", default = "cached")],
    verbs = [verb("build", ["default"])],
    impl = _overlap_impl,
)

def _chain_impl(ctx):
    name = ctx["label"]["name"]
    out = ctx["build_dir"] + "/value"
    unused = ctx["build_dir"] + "/unused"
    source = "source-" + name
    inputs = [source]
    if name == "middle":
        inputs.append(".struo/out/leaf/value")
    elif name == "app":
        inputs.append(".struo/out/middle/value")
    run_action(
        argv = ["/bin/sh", "-c", "cat \"$@\" > " + out + "; printf unused > " + unused + "; printf " + name + " >> runs.log", "sh"] + inputs,
        inputs = inputs,
        outputs = [out, unused],
        create_dirs = [ctx["build_dir"]],
    )
    return {}

chain = target_kind(
    verbs = [verb("build", ["default"])],
    impl = _chain_impl,
)

def _group_impl(ctx):
    return {}

group = target_kind(
    verbs = [verb("build", ["default"])],
    impl = _group_impl,
)

def _split_producer_impl(ctx):
    out = ctx["build_dir"]
    sources = glob(["src/producer.txt", "src/unread*.txt"]) + walk_workspace_files("src/walked")
    run_action(
        argv = ["/bin/sh", "-c", "printf needed > " + out + "/needed; python3 -c 'import sys; sys.stdout.write(\"\".join(f\"{i:08x}\" for i in range(16384)))' > " + out + "/skipped; printf 'needed: src/producer.txt\\n' > " + out + "/reads.d; printf produce >> logs/runs.log"],
        inputs = sources,
        outputs = [out + "/needed", out + "/skipped"],
        input_discovery = {"depfile": out + "/reads.d", "record": out + "/reads.json", "candidates": sources},
        create_dirs = [out],
        identifier = "produce",
    )
    return {}

split_producer = target_kind(
    verbs = [verb("build", ["default"])],
    impl = _split_producer_impl,
)

def _split_consumer_impl(ctx):
    out = ctx["build_dir"]
    want = ctx["attr"]["want"]
    src = ctx["attr"]["src"]
    run_action(
        argv = ["/bin/sh", "-c", "cat \"$1\" \"$2\" > \"$3\"; printf consume >> logs/runs.log", "sh", src, want, out + "/out"],
        inputs = [src, want],
        outputs = [out + "/out"],
        create_dirs = [out],
        identifier = "consume",
    )
    return {}

split_consumer = target_kind(
    attrs = [
        attr("want", "string", required = True),
        attr("src", "string", required = True),
    ],
    verbs = [verb("build", ["default"])],
    impl = _split_consumer_impl,
)
"#;

struct Workspace {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
}

#[test]
fn repairs_more_outputs_than_the_descriptor_limit_without_rerunning() {
    let workspace = Workspace::new("wide");
    workspace.build_succeeds();
    let expected = (0..512)
        .map(|i| {
            let path = workspace.output(&format!("file-{i}"));
            let bytes = std::fs::read(&path).unwrap();
            if i % 2 == 0 {
                std::fs::remove_file(&path).unwrap();
            } else {
                std::fs::write(&path, b"damaged").unwrap();
            }
            (path, bytes)
        })
        .collect::<Vec<_>>();
    let mut shell = Command::new("/bin/sh");
    shell.args([
        "-c",
        "ulimit -n 256 && exec \"$@\"",
        "repair",
        env!("CARGO_BIN_EXE_struo"),
    ]);
    let result = workspace
        .configure(shell)
        .args(["build", "app"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(workspace.runs(), "run");
    for (path, bytes) in expected {
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}

impl Workspace {
    fn new(kind: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let modules = root.path().join("modules");
        std::fs::create_dir_all(&modules).unwrap();
        std::fs::write(modules.join("kinds.star"), MODULE).unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            format!("load('modules/kinds.star', '{kind}')\nmodules(paths = ['modules/*.star'])\n{kind}(name = 'app')\n"),
        )
        .unwrap();
        Self {
            root,
            home: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn build(&self) -> Output {
        self.command().arg("build").arg("app").output().unwrap()
    }

    fn command(&self) -> Command {
        self.configure(Command::new(env!("CARGO_BIN_EXE_struo")))
    }

    fn configure(&self, mut command: Command) -> Command {
        let home = self.home.path();
        command
            .arg("-C")
            .arg(self.path())
            .arg("--format")
            .arg("json")
            .env("HOME", home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN");
        command
    }

    fn build_succeeds(&self) -> serde_json::Value {
        let output = self.build();
        assert!(
            output.status.success(),
            "build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!(
                "build record did not decode: {error}; stdout: {}",
                String::from_utf8_lossy(&output.stdout)
            )
        })
    }

    fn runs(&self) -> String {
        std::fs::read_to_string(self.path().join("runs.log")).unwrap_or_default()
    }

    fn tracked_build(&self) -> Output {
        let output = self
            .command()
            .env("STRUO_CHANGE_TRACKER", "1")
            .env("RUST_LOG", "struo_engine=trace,struo_session=trace")
            .args(["build", "app"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "tracked build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    fn output(&self, name: &str) -> PathBuf {
        self.path().join(".struo/out/app").join(name)
    }

    /// Where the cache keeps the blob an action result names for `output`.
    fn cached_output_blob(&self, output: &str) -> PathBuf {
        let cache = self.home.path().join("cache/struo/cas");
        let digest = walk(&cache.join("actions"))
            .into_iter()
            .find_map(|path| {
                let result: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
                result["outputs"][output].as_str().map(str::to_string)
            })
            .unwrap_or_else(|| panic!("no cached action result names `{output}`"));
        let (prefix, rest) = digest.split_at(2);
        cache.join("cas").join(prefix).join(rest)
    }
}

fn walk(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[test]
fn a_restarted_build_restores_removed_outputs_without_rerunning_actions() {
    let workspace = Workspace::new("two_step");
    workspace.build_succeeds();
    assert_eq!(workspace.runs(), "compilelink");

    std::fs::remove_dir_all(workspace.path().join(".struo/out")).unwrap();
    let record = workspace.build_succeeds();

    assert_eq!(workspace.runs(), "compilelink", "no action ran again");
    assert_eq!(record["cache"], "hit");
    assert_eq!(std::fs::read(workspace.output("app")).unwrap(), b"object");
    assert!(
        !workspace.output("main.o").exists(),
        "the intermediate stays in the cache when nothing needs it on disk"
    );
}

#[test]
fn cached_dependencies_materialize_only_when_an_action_reads_them() {
    let workspace = Workspace::new("chain");
    std::fs::write(
        workspace.path().join("struo.star"),
        r"load('modules/kinds.star', 'chain', 'group')

modules(paths = ['modules/*.star'])

chain(name = 'leaf')

chain(name = 'middle', deps = ['leaf'])

chain(name = 'app', deps = ['middle'])

group(name = 'all', deps = ['app'])
",
    )
    .unwrap();
    for name in ["leaf", "middle", "app"] {
        std::fs::write(workspace.path().join(format!("source-{name}")), name).unwrap();
    }
    workspace.build_succeeds();
    assert_eq!(workspace.runs(), "leafmiddleapp");

    std::fs::remove_dir_all(workspace.path().join(".struo/out")).unwrap();
    let record = workspace.build_succeeds();
    assert_eq!(record["cache"], "hit");
    assert_eq!(workspace.runs(), "leafmiddleapp");
    assert_eq!(
        std::fs::read(workspace.output("value")).unwrap(),
        b"appmiddleleaf"
    );
    assert_eq!(
        std::fs::read(workspace.output("unused")).unwrap(),
        b"unused"
    );
    assert!(!workspace.path().join(".struo/out/middle/value").exists());
    assert!(!workspace.path().join(".struo/out/leaf/value").exists());

    std::fs::remove_dir_all(workspace.path().join(".struo/out")).unwrap();
    std::fs::write(workspace.path().join("source-app"), "changed").unwrap();
    workspace.build_succeeds();
    assert_eq!(workspace.runs(), "leafmiddleappapp");
    assert_eq!(
        std::fs::read(workspace.output("value")).unwrap(),
        b"changedmiddleleaf"
    );
    assert_eq!(
        std::fs::read(workspace.path().join(".struo/out/middle/value")).unwrap(),
        b"middleleaf"
    );
    assert!(!workspace.path().join(".struo/out/middle/unused").exists());
    assert!(!workspace.path().join(".struo/out/leaf/value").exists());

    std::fs::remove_dir_all(workspace.path().join(".struo/out")).unwrap();
    let output = workspace.command().args(["build", "all"]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(workspace.runs(), "leafmiddleappapp");
    for (name, expected) in [
        ("leaf", "leaf"),
        ("middle", "middleleaf"),
        ("app", "changedmiddleleaf"),
    ] {
        assert_eq!(
            std::fs::read(workspace.path().join(format!(".struo/out/{name}/value"))).unwrap(),
            expected.as_bytes()
        );
    }
}

#[test]
fn an_action_cache_build_reruns_after_gc_evicts_its_intermediate() {
    let workspace = Workspace::new("two_step");
    workspace.build_succeeds();
    assert_eq!(workspace.runs(), "compilelink");
    let output = workspace
        .command()
        .args(["cache", "gc", "--max-size", "0"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "GC failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_file(workspace.output("main.o")).unwrap();
    workspace.build_succeeds();
    assert_eq!(workspace.runs(), "compilelinkcompilelink");
    assert_eq!(std::fs::read(workspace.output("app")).unwrap(), b"object");
    workspace.build_succeeds();
    assert_eq!(workspace.runs(), "compilelinkcompilelink");
}

#[test]
fn concurrent_tree_writers_do_not_remove_active_child_outputs() {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    for mode in ["cached", "uncached", "cleanup", "restore", "sibling"] {
        let workspace = Workspace::new("overlap");
        std::fs::write(
            workspace.path().join("struo.star"),
            format!(
                r"load('modules/kinds.star', 'overlap')

modules(paths = ['modules/*.star'])

overlap(name = 'writer')

overlap(name = 'contender', mode = '{mode}')
"
            ),
        )
        .unwrap();
        if mode == "restore" {
            let warm = workspace
                .command()
                .args(["build", "contender"])
                .output()
                .unwrap();
            assert!(
                warm.status.success(),
                "{}",
                String::from_utf8_lossy(&warm.stderr)
            );
            std::fs::remove_file(workspace.path().join("contender-ready")).unwrap();
        }
        let mut writer = workspace.command();
        let writer = writer
            .args(["build", "writer"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let wait_for = |path: &str| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while !workspace.path().join(path).exists() {
                assert!(Instant::now() < deadline, "{mode}: waiting for {path}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait_for("writer-ready");
        let mut contender = workspace.command();
        let contender = contender
            .args(["build", "contender"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if mode == "sibling" {
            wait_for("shared/neighbor/changed");
        } else {
            if mode != "restore" {
                wait_for("contender-ready");
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        let retained = std::fs::read(workspace.path().join("shared/bundle/record")).ok();
        std::fs::write(workspace.path().join("release"), "").unwrap();
        let writer = writer.wait_with_output().unwrap();
        let contender = contender.wait_with_output().unwrap();
        assert_eq!(retained.as_deref(), Some(b"retained".as_slice()), "{mode}");
        for output in [writer, contender] {
            assert!(
                output.status.success(),
                "{mode}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}

#[test]
fn an_output_replaced_after_its_producer_ran_is_restored_for_its_reader() {
    let workspace = Workspace::new("recovering");

    workspace.build_succeeds();

    assert_eq!(workspace.runs(), "produce");
    assert_eq!(
        std::fs::read(workspace.output("consumed.txt")).unwrap(),
        b"first"
    );
}

#[test]
fn an_output_evicted_after_the_cache_probe_reruns_only_its_producer() {
    let workspace = Workspace::new("recovering");
    workspace.build_succeeds();
    let blob = workspace.cached_output_blob(".struo/out/app/produced.txt");
    assert!(blob.exists(), "the produced bytes were cached");
    std::fs::remove_file(&blob).unwrap();

    workspace.build_succeeds();

    assert_eq!(workspace.runs(), "produceproduce");
    assert_eq!(
        std::fs::read(workspace.output("consumed.txt")).unwrap(),
        b"first"
    );
    assert!(blob.exists(), "running the producer cached its bytes again");

    // With the bytes back, the next build needs no repair.
    workspace.build_succeeds();
    assert_eq!(workspace.runs(), "produceproduce");
}

#[test]
fn a_corrupt_cached_output_fails_instead_of_rerunning_its_producer() {
    let workspace = Workspace::new("recovering");
    workspace.build_succeeds();
    std::fs::write(
        workspace.cached_output_blob(".struo/out/app/produced.txt"),
        b"not the cached bytes",
    )
    .unwrap();

    let output = workspace.build();

    assert!(!output.status.success());
    assert_eq!(workspace.runs(), "produce", "corruption is not absence");
}

fn receipt_workspace(cacheable: bool) -> Workspace {
    let workspace = Workspace::new("receipt_root");
    std::fs::write(
        workspace.path().join("struo.star"),
        format!(
            r#"load("modules/kinds.star", "mandatory_check", "receipt_root")

modules(paths = ["modules/*.star"])

receipt_root(name = "app", dependencies = {{"plugins": ["./check"]}})

mandatory_check(name = "check", cacheable = {})
"#,
            if cacheable { "True" } else { "False" }
        ),
    )
    .unwrap();
    workspace
}

#[test]
fn tracked_build_receipts_do_not_skip_mandatory_dependency_actions() {
    let workspace = receipt_workspace(false);
    for invocation in 1..=4 {
        let output = workspace.tracked_build();
        assert_eq!(
            std::fs::read_to_string(workspace.home.path().join("checks")).unwrap(),
            "check".repeat(invocation),
            "mandatory dependency action must run on invocation {invocation}"
        );
        if invocation > 1 {
            let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(record["cache"], "hit", "the root action stays cached");
        }
    }
}

#[test]
fn tracked_cacheable_builds_still_reuse_whole_build_receipts() {
    let workspace = receipt_workspace(true);
    let mut reused_receipt = false;
    for _ in 0..4 {
        let output = workspace.tracked_build();
        reused_receipt |=
            String::from_utf8_lossy(&output.stderr).contains("reused unchanged build receipt");
    }
    assert_eq!(
        std::fs::read_to_string(workspace.home.path().join("checks")).unwrap(),
        "check"
    );
    assert!(reused_receipt, "the cacheable control must reuse a receipt");
}

#[test]
fn tracked_builds_clear_existing_receipts_when_a_dependency_becomes_uncacheable() {
    let workspace = receipt_workspace(true);
    for _ in 0..4 {
        workspace.tracked_build();
    }
    let receipts = workspace.path().join(".struo/build-receipts");
    assert!(!walk(&receipts).is_empty());

    let manifest = workspace.path().join("struo.star");
    let content = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        content.replace("cacheable = True", "cacheable = False"),
    )
    .unwrap();
    for checks in 2..=3 {
        workspace.tracked_build();
        assert_eq!(
            std::fs::read_to_string(workspace.home.path().join("checks")).unwrap(),
            "check".repeat(checks)
        );
        assert!(walk(&receipts).is_empty(), "the stale receipt was cleared");
    }
}

#[test]
fn skipped_remote_output_evicted_from_server_rebuilds_producer_when_later_needed() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let cache_url = format!("http://{}", listener.local_addr().unwrap());
    let server = runtime.spawn(struo_cas::server::serve(
        listener,
        remote.path().to_owned(),
        "test-secret".to_owned(),
        64 * 1024 * 1024,
        struo_cas::TransferBudget::default(),
    ));

    let manifest = format!(
        r#"load("modules/kinds.star", "split_producer", "split_consumer")
modules(paths = ["modules/*.star"])
infrastructure(
    name = "cache",
    kind = "http_cache",
    url = "{cache_url}",
    auth = {{"kind": "bearer", "token_env": "TEST_CACHE_TOKEN"}},
)
use_infrastructure(cache = {{"provider": "cache"}})
split_producer(name = "producer")
split_consumer(name = "first", deps = ["producer"], want = ".struo/out/producer/needed", src = "src/first.txt")
split_consumer(name = "second", deps = ["producer"], want = ".struo/out/producer/skipped", src = "src/second.txt")
"#
    );

    let setup_checkout = || {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let modules = root.path().join("modules");
        std::fs::create_dir_all(&modules).unwrap();
        // The file watcher starts over when an entry of the root changes.
        std::fs::create_dir_all(root.path().join("src/walked")).unwrap();
        std::fs::create_dir(root.path().join("logs")).unwrap();
        std::fs::write(modules.join("kinds.star"), MODULE).unwrap();
        std::fs::write(root.path().join("struo.star"), &manifest).unwrap();
        std::fs::write(root.path().join("src/producer.txt"), "read").unwrap();
        std::fs::write(root.path().join("src/unread.txt"), "not read").unwrap();
        std::fs::write(root.path().join("src/first.txt"), "one:").unwrap();
        std::fs::write(root.path().join("src/second.txt"), "two:").unwrap();
        (root, home)
    };

    let run = |root: &Path, home: &Path, target: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args(["build", target, "--format", "json"])
            .env("HOME", home)
            .env("XDG_RUNTIME_DIR", home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "1")
            .env("STRUO_PROGRESS", home.join("progress.jsonl"))
            .env("TEST_CACHE_TOKEN", "test-secret")
            .env_remove("STRUO_CACHE_PROVIDER")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "building {target} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };

    // Seed the remote cache from checkout A.
    let (seed_root, seed_home) = setup_checkout();
    run(seed_root.path(), seed_home.path(), "first");
    run(seed_root.path(), seed_home.path(), "second");

    // In fresh checkout B, edit `first.txt` so `first` runs and downloads only
    // `producer/needed`, skipping `producer/skipped`.
    let (fresh_root, fresh_home) = setup_checkout();
    std::fs::write(fresh_root.path().join("src/first.txt"), "edited-one:").unwrap();
    run(fresh_root.path(), fresh_home.path(), "first");
    assert_eq!(
        std::fs::read_to_string(fresh_root.path().join(".struo/out/first/out")).unwrap(),
        "edited-one:needed"
    );
    assert!(
        fresh_root
            .path()
            .join(".struo/out/producer/needed")
            .exists(),
        "needed output was materialized"
    );
    assert!(
        !fresh_root
            .path()
            .join(".struo/out/producer/skipped")
            .exists(),
        "unused output download was skipped"
    );
    assert_eq!(
        std::fs::read_to_string(fresh_root.path().join("logs/runs.log")).unwrap(),
        "consume",
        "producer came from remote cache without running locally"
    );

    // Delete the skipped output's blob from the remote cache server.
    let skipped_digest = walk(&seed_home.path().join("cache/struo/cas/actions"))
        .into_iter()
        .find_map(|path| {
            let result: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
            result["outputs"][".struo/out/producer/skipped"]
                .as_str()
                .map(str::to_string)
        })
        .expect("seed cache stored producer action result");
    let remote_blob = remote.path().join(format!("v1.cas.{skipped_digest}"));
    assert!(
        remote_blob.exists(),
        "remote server stored the skipped blob before eviction: {}",
        remote_blob.display()
    );
    std::fs::remove_file(&remote_blob).unwrap();
    // Confirm fresh checkout's local CAS never downloaded the skipped blob.
    let (prefix, rest) = skipped_digest.split_at(2);
    assert!(
        !fresh_home
            .path()
            .join("cache/struo/cas/cas")
            .join(prefix)
            .join(rest)
            .exists(),
        "fresh checkout never downloaded the skipped blob"
    );

    let forget_results = || {
        for path in walk(&fresh_home.path().join("cache/struo/cas/actions")) {
            std::fs::remove_file(path).unwrap();
        }
        for path in walk(remote.path()) {
            let name = path.file_name().unwrap().to_string_lossy();
            if name.starts_with("v1.ac") {
                std::fs::remove_file(&path).unwrap();
            }
        }
    };
    let tracked = cfg!(target_os = "linux");
    if tracked {
        // The first build started the file watcher, and this one records what it
        // covers. Without a watcher, as on macOS, every build visits the producer.
        std::fs::write(fresh_root.path().join("src/first.txt"), "next-one:").unwrap();
        run(fresh_root.path(), fresh_home.path(), "first");

        // Neither tier knows the producer's result any more either. An edit that
        // doesn't read the skipped output must not ask about it.
        forget_results();
        std::fs::write(fresh_root.path().join("src/first.txt"), "again-one:").unwrap();
        run(fresh_root.path(), fresh_home.path(), "first");
        assert_eq!(
            std::fs::read_to_string(fresh_root.path().join(".struo/out/first/out")).unwrap(),
            "again-one:needed"
        );
        assert_eq!(
            std::fs::read_to_string(fresh_root.path().join("logs/runs.log")).unwrap(),
            "consumeconsumeconsume",
            "an unread output was looked up"
        );
    }

    // Edit `second.txt` so `second` must materialize `producer/skipped`, which
    // was skipped earlier and has now been deleted from the remote server.
    let expected_skipped = (0..16384u32).fold(String::with_capacity(16384 * 8), |mut acc, i| {
        let _ = write!(acc, "{i:08x}");
        acc
    });
    std::fs::write(fresh_root.path().join("src/second.txt"), "edited-two:").unwrap();
    run(fresh_root.path(), fresh_home.path(), "second");
    assert_eq!(
        std::fs::read_to_string(fresh_root.path().join(".struo/out/second/out")).unwrap(),
        format!("edited-two:{expected_skipped}")
    );
    assert_eq!(
        std::fs::read_to_string(fresh_root.path().join(".struo/out/producer/skipped")).unwrap(),
        expected_skipped
    );
    assert_eq!(
        std::fs::read_to_string(fresh_root.path().join("logs/runs.log")).unwrap(),
        if tracked {
            "consumeconsumeconsumeproduceconsume"
        } else {
            "consumeproduceconsume"
        },
        "missing skipped remote blob triggered producer rebuild"
    );
    // The build starts over to look the producer up, which nobody should see as
    // more targets or as a failure.
    let progress = std::fs::read_to_string(fresh_home.path().join("progress.jsonl")).unwrap();
    let last: serde_json::Value = serde_json::from_str(progress.lines().last().unwrap()).unwrap();
    assert_eq!(
        (&last["planned"], &last["done"], &last["failed"]),
        (&2.into(), &2.into(), &0.into()),
        "{last}"
    );

    if tracked {
        // The producer's result is gone each time, so visiting it runs it.
        let produced = |file: &str| {
            run(fresh_root.path(), fresh_home.path(), "first");
            forget_results();
            let runs = || {
                let log = std::fs::read_to_string(fresh_root.path().join("logs/runs.log")).unwrap();
                log.matches("produce").count()
            };
            let before = runs();
            std::fs::write(fresh_root.path().join("src").join(file), "edited").unwrap();
            run(fresh_root.path(), fresh_home.path(), "first");
            runs() - before
        };
        assert_eq!(produced("unread.txt"), 0, "no action reads the edited file");
        for added in ["unread-too.txt", "walked/added.txt"] {
            assert_eq!(produced(added), 1, "{added} joins the inputs");
        }
        assert_eq!(
            produced("producer.txt"),
            1,
            "the action reads the edited file"
        );
    }

    server.abort();
}

/// Checkouts of one chain of steps that share a remote cache.
struct Steps {
    store: tempfile::TempDir,
    made: String,
}

impl Steps {
    fn new() -> Self {
        Self {
            store: tempfile::tempdir().unwrap(),
            // A cache keeps smaller outputs inside the result that names them.
            made: "made".repeat(10_000),
        }
    }

    fn checkout(&self) -> StepsCheckout {
        const STEPS: &str = r#"
def _step(ctx):
    out = declare_output("value")
    inputs = ["src/" + ctx["label"]["name"]] + ctx["attr"].get("reads", [])
    run_action(
        argv = ["/bin/sh", "-c", "out=$1; shift; cat \"$@\" > \"$out\"", "sh", out] + inputs,
        inputs = inputs,
        outputs = [out],
    )
    return {}

step = target_kind(
    attrs = [attr("reads", "list<string>")],
    deps = [dep("deps", ["step"])],
    providers = ["step"],
    verbs = [verb("build", ["default"])],
    impl = _step,
)
"#;
        let checkout = StepsCheckout {
            root: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
        };
        let root = checkout.root.path();
        // The file watcher starts over when an entry of the root changes.
        std::fs::create_dir(root.join("src")).unwrap();
        checkout.edit("made", &self.made);
        for name in ["middle", "app"] {
            checkout.edit(name, &format!("{name} "));
        }
        std::fs::write(root.join("steps.star"), STEPS).unwrap();
        std::fs::write(
            root.join("struo.star"),
            format!(
                r#"load("steps.star", "step")
modules(paths = ["steps.star"])
infrastructure(name = "shared", kind = "object_store", url = "file://{}")
use_infrastructure(cache = {{"provider": "shared"}})
step(name = "made")
step(name = "middle", deps = ["made"], reads = [".struo/out/made/value"])
step(name = "app", deps = ["middle"], reads = [".struo/out/middle/value"])
"#,
                self.store.path().display()
            ),
        )
        .unwrap();
        checkout
    }

    /// Both caches keep the results and lose what they name.
    fn lose_content(&self, checkout: &StepsCheckout) {
        std::fs::remove_dir_all(self.store.path().join("v2/cas")).unwrap();
        std::fs::remove_dir_all(checkout.home.path().join(".cache/struo/cas/cas")).unwrap();
    }
}

struct StepsCheckout {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
}

impl StepsCheckout {
    fn edit(&self, name: &str, contents: &str) {
        std::fs::write(self.root.path().join("src").join(name), contents).unwrap();
    }

    /// Run a command that has to succeed and return what it printed.
    fn build(&self, target: &str) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(self.root.path())
            .args(["build", target])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.home.path())
            .env("XDG_RUNTIME_DIR", self.home.path())
            .env("STRUO_CHANGE_TRACKER", "1")
            .output()
            .unwrap();
        let report = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{report}");
        report
    }

    fn value(&self, target: &str) -> Option<String> {
        let path = self.root.path().join(".struo/out").join(target);
        std::fs::read_to_string(path.join("value")).ok()
    }
}

/// Making `middle` again needs `made`, which this build only knows as a
/// dependency that an earlier build left in the cache.
#[test]
fn a_step_whose_input_the_cache_also_lost_is_made_again() {
    let steps = Steps::new();
    let made = &steps.made;
    let seed = steps.checkout();
    seed.build("app");
    seed.edit("middle", "changed ");
    seed.build("app");

    let fresh = steps.checkout();
    for app in ["one ", "two "] {
        fresh.edit("app", app);
        fresh.build("app");
        assert_eq!(fresh.value("app").unwrap(), format!("{app}middle {made}"));
    }
    assert_eq!(fresh.value("made"), None);
    steps.lose_content(&fresh);
    fresh.edit("app", "three ");
    fresh.edit("middle", "changed ");
    let report = fresh.build("app");
    assert_eq!(fresh.value("app").unwrap(), format!("three changed {made}"));
    for target in ["made", "middle", "app"] {
        let lines = report.matches(&format!("✓ {target} ")).count();
        assert_eq!(lines, 1, "{target} is reported once:\n{report}");
    }
}

/// The second run makes `stamp` again, so what the first one read from it no
/// longer describes the file its readers get.
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS looks up every dependency, so this build does not start over"
)]
fn a_build_that_starts_over_hashes_generated_files_again() {
    let steps = Steps::new();
    let seed = steps.checkout();
    seed.build("app");
    seed.edit("middle", "changed ");
    seed.build("app");

    let fresh = steps.checkout();
    let append = |file: &str, text: &str| {
        let path = fresh.root.path().join(file);
        let contents = std::fs::read_to_string(&path).unwrap() + text;
        std::fs::write(path, contents).unwrap();
    };
    append(
        "steps.star",
        r#"
def _stamp(ctx):
    out = declare_output("value")
    run_action(argv = ["/bin/sh", "-c", "echo run >> src/runs; echo same > src/tree/file; cat src/runs > \"$1\"", "sh", out], outputs = [out], cacheable = False)
    return {}

def _watched(ctx):
    first = declare_output("first")
    out = declare_output("value")
    run_action(argv = ["/bin/sh", "-c", "cat src/tree/file > \"$1\"", "sh", first], inputs = ["src/tree"], outputs = [first], cacheable = False)
    run_action(argv = ["/bin/sh", "-c", "echo run >> src/tree-runs; cat src/tree/file > \"$1\"", "sh", out], inputs = ["src/tree"], outputs = [out])
    return {}

def _hashed(ctx):
    stamp = workspace_root() + "/.struo/out/stamp"
    write_path(declare_output("value"), host_file_sha256(stamp + "/value"))
    write_path(declare_output("printed"), host_command(["/bin/cat", stamp + "/value"]))
    write_path(declare_output("listed"), host_tree_sha256(stamp))
    materialize_host_tree(stamp, declare_output("copied"))
    return {}

stamp = target_kind(impl = _stamp, providers = ["step"], verbs = [verb("build", ["default"])])
watched = target_kind(impl = _watched, deps = [dep("deps", ["step"])], providers = ["step"], verbs = [verb("build", ["default"])])
hashed = target_kind(impl = _hashed, deps = [dep("deps", ["step"])], providers = ["step"], verbs = [verb("build", ["default"])])
"#,
    );
    append(
        "struo.star",
        r#"load("steps.star", "hashed", "stamp", "watched")
stamp(name = "stamp")
hashed(name = "hashed", deps = ["stamp"])
watched(name = "watched", deps = ["stamp"])
step(name = "reader", deps = ["stamp"], reads = ["src/runs"])
step(name = "last", deps = ["made", "hashed", "reader", "watched"], reads = [".struo/out/made/value"])
"#,
    );
    fresh.edit("last", "last ");
    fresh.edit("reader", "");
    std::fs::create_dir(fresh.root.path().join("src/tree")).unwrap();
    fresh.edit("tree/file", "same\n");
    for app in ["one ", "two "] {
        fresh.edit("app", app);
        fresh.build("app");
    }
    steps.lose_content(&fresh);
    // Only `last` reads `made`, after the others have read what `stamp` wrote.
    fresh.build("last");
    let stamp = fresh.value("stamp").unwrap();
    assert_eq!(stamp, "run\nrun\n", "the build started over");
    assert_eq!(fresh.value("reader").unwrap(), stamp);
    // `stamp` wrote the same bytes twice, which is no edit during the build.
    let runs = std::fs::read_to_string(fresh.root.path().join("src/tree-runs")).unwrap();
    assert_eq!(runs, "run\n");
    assert_eq!(
        fresh.value("hashed").unwrap(),
        hex::encode(sha2::Sha256::digest(&stamp))
    );
    let hashed = |output: &str| {
        let path = fresh.root.path().join(".struo/out/hashed").join(output);
        std::fs::read_to_string(path).unwrap()
    };
    assert_eq!(hashed("printed").trim(), stamp.trim());
    assert_eq!(hashed("copied/value"), stamp);
    let tree = fresh.root.path().join(".struo/out/stamp");
    assert_eq!(
        hashed("listed"),
        struo_host_tree::host_tree_sha256_hex(&tree).unwrap()
    );
}
