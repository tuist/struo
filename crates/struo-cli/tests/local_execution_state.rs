#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::path::Path;
use std::process::{Command, Output};

#[test]
fn in_place_action_consumes_the_unsigned_version_and_restores_the_signed_one() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("fixture.star"),
        r#"
def _impl(ctx):
    out = ctx["build_dir"] + "/bundle/binary"
    state = local_execution_state("fixture.inplace.v1", ["link"], "v1", 1024)
    run_action(argv = ["/bin/sh", "-c", 'printf original > "$1"; printf L >> runs', "sh", out],
        create_dirs = [ctx["build_dir"] + "/bundle"], outputs = [out], local_state = state)
    run_action(argv = ["/bin/sh", "-c", 'cat signature >> "$1"; printf S >> runs', "sh", out],
        inputs = [out, "signature"], outputs = [out])
    return {}
inplace = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"load("fixture.star", "inplace")
modules(paths = ["fixture.star"])
local_execution_state(enabled = True, max_size = "8MiB")
inplace(name = "app")
"#,
    )
    .unwrap();
    let bundle = root.path().join(".struo/out/app/bundle");
    for (signature, runs) in [("A", "LS"), ("B", "LSS"), ("A", "LSS")] {
        std::fs::write(root.path().join("signature"), signature).unwrap();
        success(&command(root.path(), home.path(), "app").output().unwrap());
        assert_eq!(
            std::fs::read_to_string(bundle.join("binary")).unwrap(),
            format!("original{signature}")
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("runs")).unwrap(),
            runs
        );
        std::fs::remove_dir_all(&bundle).unwrap();
    }
}

#[test]
fn timestamp_dependent_state_resets_ambiguous_edits_and_publishes_private_files() {
    use std::fs::{File, FileTimes};
    use std::time::{Duration, UNIX_EPOCH};

    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("fixture.star"), r#"
def _impl(ctx):
    out = ctx["build_dir"] + "/value"
    state = local_execution_state("fixture.timestamps.v1", ["compile"], "v1", 1024,
        timestamp_inputs = ["source"], outputs = {out: "result"})
    run_action(
        argv = ["/bin/sh", "-c", 'set -eu; previous=$(cat "$1/result" 2>/dev/null || printf empty); value=$(cat source); printf "%s/%s" "$previous" "$value" > "$1/result"; if [ "$value" = missing ]; then rm "$1/result"; fi; [ "$value" != fail ]', "sh", state["path"]],
        inputs = ["source"], outputs = [out], local_state = state)
    return {}
timestamp_fixture = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"load("fixture.star", "timestamp_fixture")

local_execution_state(
    enabled = True,
    max_size = "8MiB",
)

modules(
    paths = ["fixture.star"],
)

timestamp_fixture(
    name = "app",
)
"#,
    )
    .unwrap();
    let edit = |value: &str, seconds, nanos| {
        let path = root.path().join("source");
        std::fs::write(&path, value).unwrap();
        File::open(path)
            .unwrap()
            .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::new(seconds, nanos)))
            .unwrap();
    };
    let run = |expected: &str| {
        success(&command(root.path(), home.path(), "app").output().unwrap());
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/app/value")).unwrap(),
            expected
        );
    };
    edit("A", 100, 0);
    run("empty/A");
    edit("B", 100, 500_000_000);
    run("empty/B");
    edit("C", 102, 0);
    run("empty/B/C");
    edit("D", 102, 0);
    run("empty/D");
    std::fs::write(root.path().join(".struo/out/app/value"), "tampered").unwrap();
    edit("E", 104, 0);
    run("empty/D/E");
    edit("fail", 106, 0);
    assert!(!command(root.path(), home.path(), "app")
        .output()
        .unwrap()
        .status
        .success());
    edit("F", 108, 0);
    run("empty/F");
    edit("missing", 110, 0);
    let missing = command(root.path(), home.path(), "app").output().unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("reading local state output source"));
    edit("G", 112, 0);
    run("empty/G");
}

const MODULE: &str = r#"
def _impl(ctx):
    out = ctx["build_dir"] + "/value"
    if ctx["label"]["name"] == "producer":
        artifact = ctx["build_dir"] + "/artifact"
        out = artifact + "/value"
        state = local_execution_state(
            namespace = "fixture.history.v1",
            key = [ctx["label"]["id"]],
            compatibility = {"version": host_file_read("compatibility")},
            estimated_growth_bytes = 1024,
        )
        run_action(
            argv = ["/bin/sh", "-c", 'value=$(cat source); previous=$(cat "$1/history" 2>/dev/null || printf empty); printf %s "$value" > "$1/history"; printf "%s/%s" "$previous" "$value" > "$2"; printf p >> runs.log; [ "$value" != fail ]', "sh", state["path"], out],
            inputs = ["source"], outputs = [artifact if ctx["attr"].get("directory_output", False) else out],
            create_dirs = [artifact], local_state = state,
        )
        if ctx["attr"].get("wait_for_consumer", False):
            run_action(
                argv = ["/bin/sh", "-c", 'set -eu; for i in $(seq 1 500); do [ -f .struo/out/consumer/value ] && break; sleep 0.01; done; test -f .struo/out/consumer/value; printf finished > "$1"', "sh", ctx["build_dir"] + "/finished"],
                outputs = [ctx["build_dir"] + "/finished"],
            )
        if ctx["attr"].get("replace_parent", False):
            run_action(
                argv = ["/bin/sh", "-c", 'printf replacement > "$1"', "sh", out],
                outputs = [artifact if ctx["attr"].get("directory_output", False) else out], clean_paths = [ctx["build_dir"]],
                create_dirs = [artifact],
            )
    else:
        run_action(
            argv = ["/bin/sh", "-c", 'cat "$1" > "$2"; printf c >> runs.log', "sh", ".struo/out/producer/artifact/value", out],
            inputs = [".struo/out/producer/artifact"], outputs = [out],
            create_dirs = [ctx["build_dir"]],
        )
    return {}

history_fixture = target_kind(
    accepts_ready_dependencies = True,
    attrs = [attr("wait_for_consumer", "bool"), attr("replace_parent", "bool"), attr("directory_output", "bool")],
    verbs = [verb("build", ["default"])], impl = _impl,
)
"#;

#[test]
fn a_command_that_loses_the_state_it_requires_fails_again() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("fixture.star"),
        r#"
def _impl(ctx):
    out = ctx["build_dir"] + "/value"
    state = local_execution_state("fixture.budget.v1", ["app"], "v1", 1024)
    run_action(argv = ["/bin/sh", "-c", 'dd if=/dev/zero of="$1/big" bs=1024 count=2048 2>/dev/null; printf built > "$2"; printf r >> runs', "sh", state["path"], out],
        create_dirs = [ctx["build_dir"]], outputs = [out], local_state = state)
    return {}
budget = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"load("fixture.star", "budget")
modules(paths = ["fixture.star"])
local_execution_state(enabled = True, max_size = "1MiB")
budget(name = "app")
"#,
    )
    .unwrap();
    for runs in ["r", "rr"] {
        let output = command(root.path(), home.path(), "app").output().unwrap();
        assert!(!output.status.success(), "attempt {runs} reused a result");
        assert_eq!(
            std::fs::read_to_string(root.path().join("runs")).unwrap(),
            runs,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn command(root: &Path, home: &Path, target: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .current_dir(root)
        .args(["--format", "json", "build", target])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("CACHE_TOKEN", "fixture-secret")
        .env("STRUO_CHANGE_TRACKER", "0");
    command.env(
        "RUSTUP_HOME",
        std::env::var_os("RUSTUP_HOME").unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap())
                .join(".rustup")
                .into_os_string()
        }),
    );
    if let Some(toolchain) = std::env::var_os("RUSTUP_TOOLCHAIN") {
        command.env("RUSTUP_TOOLCHAIN", toolchain);
    }
    command
}

async fn build(root: &Path, home: &Path) -> Output {
    let mut command = command(root, home, "consumer");
    tokio::task::spawn_blocking(move || command.output().unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn successful_private_output_releases_consumers_before_later_producer_actions() {
    for directory_output in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("fixture.star"), MODULE).unwrap();
        std::fs::write(root.path().join("compatibility"), "v1").unwrap();
        std::fs::write(root.path().join("source"), "A").unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            format!(
                r#"
load("fixture.star", "history_fixture")

modules(paths = ["fixture.star"])

local_execution_state(enabled = True, max_size = "8MiB")

history_fixture(
    name = "producer",
    wait_for_consumer = True,
    directory_output = {},
)

history_fixture(name = "consumer", deps = ["producer"])
"#,
                if directory_output { "True" } else { "False" }
            ),
        )
        .unwrap();
        success(&build(root.path(), home.path()).await);
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/consumer/value")).unwrap(),
            "empty/A"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/producer/finished")).unwrap(),
            "finished"
        );
        let manifest = root.path().join("struo.star");
        let contents = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            &manifest,
            contents.replace("wait_for_consumer = True", "replace_parent = True"),
        )
        .unwrap();
        std::fs::write(root.path().join("source"), "B").unwrap();
        success(&build(root.path(), home.path()).await);
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/consumer/value")).unwrap(),
            "replacement"
        );
    }
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn private_history_reuses_matching_results_and_recovers_failed_attempts() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let directory = remote.path().to_owned();
    let server = tokio::spawn(async move {
        struo_cas::server::serve(
            listener,
            directory,
            "fixture-secret".into(),
            16 * 1024 * 1024,
            struo_cas::TransferBudget::default(),
        )
        .await
        .unwrap();
    });
    std::fs::write(root.path().join("fixture.star"), MODULE).unwrap();
    std::fs::write(root.path().join("compatibility"), "v1").unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        format!(
            r#"
load("fixture.star", "history_fixture")

modules(paths = ["fixture.star"])

local_execution_state(enabled = True, max_size = "8MiB")

infrastructure(
    name = "shared",
    kind = "http_cache",
    url = "http://{address}",
    auth = {{"kind": "bearer", "token_env": "CACHE_TOKEN"}},
)

use_infrastructure(cache = {{"provider": "shared"}})

history_fixture(name = "producer")

history_fixture(name = "consumer", deps = ["producer"])
"#
        ),
    )
    .unwrap();
    let output = root.path().join(".struo/out/consumer/value");
    for (source, expected, runs) in [
        ("A", "empty/A", "pc"),
        ("A", "empty/A", "pc"),
        ("B", "A/B", "pcpc"),
        // Any stored result for these inputs is valid, whatever history made it.
        ("A", "empty/A", "pcpc"),
    ] {
        std::fs::write(root.path().join("source"), source).unwrap();
        success(&build(root.path(), home.path()).await);
        assert_eq!(std::fs::read_to_string(&output).unwrap(), expected);
        assert_eq!(
            std::fs::read_to_string(root.path().join("runs.log")).unwrap(),
            runs
        );
    }
    std::fs::write(root.path().join("source"), "fail").unwrap();
    assert!(!build(root.path(), home.path()).await.status.success());
    std::fs::write(root.path().join("source"), "C").unwrap();
    success(&build(root.path(), home.path()).await);
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "empty/C");
    std::fs::write(root.path().join("compatibility"), "v2").unwrap();
    std::fs::write(root.path().join("source"), "D").unwrap();
    success(&build(root.path(), home.path()).await);
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "empty/D");
    assert!(
        std::fs::read_dir(remote.path()).unwrap().next().is_none(),
        "stateful outputs or their stateless consumer leaked into the shared cache"
    );
    server.abort();
}

#[test]
fn sandboxed_builds_use_the_shareable_command_and_leave_state_alone() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("fixture.star"),
        r#"
def _impl(ctx):
    out = ctx["build_dir"] + "/value"
    if local_execution_state_enabled():
        state = local_execution_state("fixture.fallback.v1", [ctx["label"]["id"]], "v1", 1024)
        run_action(
            argv = ["/bin/sh", "-c", 'cat source >> "$1/history"; cat "$1/history" > "$2"', "sh", state["path"], out],
            inputs = ["source"], outputs = [out], create_dirs = [ctx["build_dir"]], local_state = state,
        )
    else:
        run_action(
            argv = ["/bin/sh", "-c", 'printf "clean-" > "$1"; cat source >> "$1"', "sh", out],
            inputs = ["source"], outputs = [out], create_dirs = [ctx["build_dir"]],
        )
    return {}

fallback = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"load("fixture.star", "fallback")
modules(paths = ["fixture.star"])
local_execution_state(enabled = True, max_size = "8MiB")
fallback(name = "app")
"#,
    )
    .unwrap();
    for (source, sandbox, expected) in [
        ("A", false, "A"),
        // The same source again, so a kept result can't answer for the sandbox.
        ("A", true, "clean-A"),
        ("B", true, "clean-B"),
        // The sandboxed build of B added nothing to the state.
        ("C", false, "AC"),
        ("B", true, "clean-B"),
        ("C", false, "AC"),
    ] {
        std::fs::write(root.path().join("source"), source).unwrap();
        let mut command = command(root.path(), home.path(), "app");
        if sandbox {
            command.args(["--sandbox", "inputs"]);
        }
        success(&command.output().unwrap());
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/app/value")).unwrap(),
            expected
        );
    }
}

/// Starts a shared cache and returns its address, for a manifest to name.
async fn shared_cache(directory: &Path) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let directory = directory.to_owned();
    let server = tokio::spawn(async move {
        struo_cas::server::serve(
            listener,
            directory,
            "fixture-secret".into(),
            64 * 1024 * 1024,
            struo_cas::TransferBudget::default(),
        )
        .await
        .unwrap();
    });
    (address, server)
}

fn shared_manifest(address: std::net::SocketAddr, state: bool, targets: &str) -> String {
    let state = if state {
        "local_execution_state(enabled = True, max_size = \"1GiB\")\n"
    } else {
        "local_execution_state(enabled = False)\n"
    };
    format!(
        r#"{state}infrastructure(
    name = "shared",
    kind = "http_cache",
    url = "http://{address}",
    auth = {{"kind": "bearer", "token_env": "CACHE_TOKEN"}},
)
use_infrastructure(cache = {{"provider": "shared"}})
{targets}"#
    )
}

/// `producer` writes the source its state last saw, or `clean` without state.
const OPTIONAL_MODULE: &str = r#"
def _impl(ctx):
    out = ctx["build_dir"] + "/value"
    if ctx["label"]["name"] == "producer":
        state = None
        if local_execution_state_enabled(optional = True):
            state = local_execution_state("fixture.optional.v1", [ctx["label"]["id"]], "v1", 1024, intact_exit_codes = [3])
        run_action(
            argv = ["/bin/sh", "-c", 'case "$(cat source)" in broken) exit 3;; crashed) exit 4;; esac; before=clean; if [ $# -gt 1 ]; then before=$(cat "$2/history" 2>/dev/null || printf empty); cat source > "$2/history"; fi; printf "%s/%s" "$before" "$(cat source)" > "$1"; printf p >> runs.log', "sh", out],
            inputs = ["source"], outputs = [out], create_dirs = [ctx["build_dir"]],
            local_state = state, local_args = [state["path"]] if state else [],
        )
    else:
        # Reads nothing private, so it stays shared next to a private step.
        run_action(
            argv = ["/bin/sh", "-c", 'printf same > "$1"; printf s >> runs.log', "sh", ctx["build_dir"] + "/same"],
            outputs = [ctx["build_dir"] + "/same"], create_dirs = [ctx["build_dir"]],
        )
        run_action(
            argv = ["/bin/sh", "-c", 'cat "$1" > "$2"; printf c >> runs.log', "sh", ".struo/out/producer/value", out],
            inputs = [".struo/out/producer/value"], outputs = [out], depends_on_prior_actions = False,
        )
    return {}

optional = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#;

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn automatic_state_starts_with_the_first_rebuild_and_never_fails_a_build() {
    let remote = tempfile::tempdir().unwrap();
    let (address, server) = shared_cache(remote.path()).await;
    let checkout = || {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("fixture.star"), OPTIONAL_MODULE).unwrap();
        let shared = shared_manifest(
            address,
            false,
            "optional(name = \"producer\")\noptional(name = \"consumer\", deps = [\"producer\"])\n",
        );
        std::fs::write(
            root.path().join("struo.star"),
            format!(
                "load(\"fixture.star\", \"optional\")\nmodules(paths = [\"fixture.star\"])\n{}",
                shared.split_once('\n').unwrap().1
            ),
        )
        .unwrap();
        (root, tempfile::tempdir().unwrap())
    };
    let dev = checkout();
    let teammate = checkout();
    let records = dev.0.path().join(".struo/local-execution-state/records");
    let owner = dev.0.path().join(".struo/locks/local-state-owner.lock");
    let nothing: fn(&Path) = |_| {};
    let break_records: fn(&Path) = |records| {
        for record in std::fs::read_dir(records).unwrap() {
            let record = record.unwrap().path();
            std::fs::remove_file(&record).unwrap();
            std::fs::create_dir_all(record.join("in-the-way")).unwrap();
        }
    };
    let break_state: fn(&Path) = |records| {
        let state = records.parent().unwrap();
        std::fs::remove_dir_all(state).unwrap();
        std::fs::write(state, "in the way").unwrap();
    };
    for (step, (root, home), source, before, ci, busy, expected) in [
        (
            "a first build is shared",
            &dev,
            "A",
            nothing,
            false,
            false,
            "clean/A",
        ),
        (
            "so others reuse it",
            &teammate,
            "A",
            nothing,
            false,
            false,
            "clean/A",
        ),
        (
            "a rebuild keeps state",
            &dev,
            "B",
            nothing,
            false,
            false,
            "empty/B",
        ),
        (
            "the next one uses it",
            &dev,
            "C",
            nothing,
            false,
            false,
            "B/C",
        ),
        (
            "nobody else sees it",
            &teammate,
            "C",
            nothing,
            false,
            false,
            "empty/C",
        ),
        (
            "CI shares every build",
            &dev,
            "D",
            nothing,
            true,
            false,
            "clean/D",
        ),
        (
            "another build has the state",
            &dev,
            "E",
            nothing,
            false,
            true,
            "clean/E",
        ),
        (
            "a failure that keeps the state",
            &dev,
            "broken",
            nothing,
            false,
            false,
            "",
        ),
        ("it is idle again", &dev, "F", nothing, false, false, "C/F"),
        (
            "a failure that may have damaged it",
            &dev,
            "crashed",
            nothing,
            false,
            false,
            "",
        ),
        (
            "starts from none",
            &dev,
            "I",
            nothing,
            false,
            false,
            "empty/I",
        ),
        (
            "the state can't be written",
            &dev,
            "G",
            break_records,
            false,
            false,
            "clean/G",
        ),
        (
            "the state can't be opened",
            &dev,
            "H",
            break_state,
            false,
            false,
            "clean/H",
        ),
    ] {
        before(&records);
        std::fs::write(root.path().join("source"), source).unwrap();
        let mut command = command(root.path(), home.path(), "consumer");
        if ci {
            command.env("CI", "true");
        }
        let held = busy.then(|| {
            let file = std::fs::File::open(&owner).unwrap();
            file.lock().unwrap();
            file
        });
        let output = tokio::task::spawn_blocking(move || command.output().unwrap())
            .await
            .unwrap();
        drop(held);
        if expected.is_empty() {
            assert!(!output.status.success(), "{step}");
            continue;
        }
        success(&output);
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/consumer/value")).unwrap(),
            expected,
            "{step}"
        );
    }
    let ran = std::fs::read_to_string(teammate.0.path().join("runs.log")).unwrap();
    assert_eq!(ran, "pc", "the teammate built only C");
    server.abort();
}

/// Two builds of one workspace, where the first can't finish before the second.
#[test]
fn automatic_state_does_not_make_another_build_wait() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("fixture.star"),
        r#"
def _impl(ctx):
    name = ctx["label"]["name"]
    out = ctx["build_dir"] + "/value"
    state = local_execution_state("fixture.pair.v1", [name], "v1", 1024) if local_execution_state_enabled(optional = True) else None
    run_action(
        argv = ["/bin/sh", "-c", 'while [ "$(cat "$1")" = wait ] && [ ! -e released ]; do sleep 0.05; done; if [ $# -gt 2 ]; then cp "$1" "$3/history"; fi; cat "$1" > "$2"', "sh", name + ".txt", out],
        inputs = [name + ".txt"], outputs = [out], create_dirs = [ctx["build_dir"]],
        local_state = state, local_args = [state["path"]] if state else [],
    )
    return {}

pair = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        "load(\"fixture.star\", \"pair\")\nmodules(paths = [\"fixture.star\"])\npair(name = \"slow\")\npair(name = \"quick\")\n",
    )
    .unwrap();
    let write = |name: &str, contents: &str| {
        std::fs::write(root.path().join(name), contents).unwrap();
    };
    for name in ["slow", "quick"] {
        write(&format!("{name}.txt"), "one");
        success(&command(root.path(), home.path(), name).output().unwrap());
    }
    write("slow.txt", "wait");
    write("quick.txt", "two");
    let mut slow = command(root.path(), home.path(), "slow")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let state = root.path().join(".struo/local-execution-state/records");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::fs::read_dir(&state).unwrap().next().is_none() {
        assert!(std::time::Instant::now() < deadline, "slow never started");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    success(&command(root.path(), home.path(), "quick").output().unwrap());
    assert_eq!(
        std::fs::read_to_string(root.path().join(".struo/out/quick/value")).unwrap(),
        "two"
    );
    assert!(slow.try_wait().unwrap().is_none());
    write("released", "");
    success(&slow.wait_with_output().unwrap());
}

/// Two builds of one workspace that need the same step, where only one can have
/// the state. The second waits for the first and reuses what it built, since
/// building again would replace files the first is already reading.
#[tokio::test(flavor = "multi_thread")]
async fn builds_with_and_without_state_share_one_run_of_a_step() {
    share_one_run("None", false).await;
    // Like a compiler that reports what it read. Results for older sources
    // are then stored under the same key.
    share_one_run(
        r#"{"depfile": out + ".d", "record": out + ".json", "candidates": [name + ".txt"]}"#,
        false,
    )
    .await;
    // A build that keeps state stores a large output only after it ends.
    share_one_run("None", true).await;
}

#[allow(clippy::too_many_lines)]
async fn share_one_run(discovery: &str, large: bool) {
    use std::process::{Child, Stdio};
    use std::time::{Duration, Instant};

    const MODULE: &str = r#"
def _impl(ctx):
    name = ctx["label"]["name"]
    out = ctx["build_dir"] + "/value"
    if name == "consumer":
        run_action(argv = ["/bin/sh", "-c", 'head -n 1 "$1" > "$2"; cat "$2" >> consumer.log', "sh", ".struo/out/step/value", out],
            inputs = [".struo/out/step/value"], outputs = [out], create_dirs = [ctx["build_dir"]])
        return {}
    state = local_execution_state("fixture.forms.v1", [name], "v1", 1024) if local_execution_state_enabled(optional = True) else None
    run_action(
        argv = ["/bin/sh", "-c", 'form=clean; [ $# -gt 3 ] && form=state; source=$(cat "$1"); echo "$form/$source" >> "$3.log"; while [ "$source" != one ] && [ -e "$3.hold" ]; do sleep 0.05; done; echo "$form/$source" > "$2"; [ -e large ] && head -c 67108864 /dev/zero >> "$2"; printf "value: %s\\n" "$1" > "$2.d"', "sh", name + ".txt", out, name],
        inputs = [name + ".txt"], outputs = [out], create_dirs = [ctx["build_dir"]],
        local_state = state, local_args = [state["path"]] if state else [],
        input_discovery = DISCOVERY,
    )
    return {}

forms = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#;
    fn start(root: &Path, home: &Path, target: &str) -> Child {
        command(root, home, target)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }
    fn wait_for_run(root: &Path, name: &str, run: &str) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !std::fs::read_to_string(root.join(format!("{name}.log")))
            .unwrap_or_default()
            .contains(run)
        {
            assert!(Instant::now() < deadline, "`{name}` never ran as {run}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    let remote = tempfile::tempdir().unwrap();
    let (address, server) = shared_cache(remote.path()).await;
    let checkout = |state: bool| {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("fixture.star"),
            MODULE.replace("DISCOVERY", discovery),
        )
        .unwrap();
        let targets = "forms(name = \"step\")\nforms(name = \"other\")\nforms(name = \"consumer\", deps = [\"step\"])\n";
        let mut manifest = shared_manifest(address, state, targets);
        if state {
            // A build waits for state the manifest asks for, but not for
            // automatic state.
            manifest = manifest.split_once('\n').unwrap().1.to_string();
        }
        std::fs::write(
            root.path().join("struo.star"),
            format!(
                "load(\"fixture.star\", \"forms\")\nmodules(paths = [\"fixture.star\"])\n{manifest}"
            ),
        )
        .unwrap();
        for name in ["step", "other"] {
            std::fs::write(root.path().join(format!("{name}.txt")), "one").unwrap();
        }
        if large {
            std::fs::write(root.path().join("large"), "").unwrap();
        }
        (root, tempfile::tempdir().unwrap())
    };
    let (root, home) = checkout(true);
    let (root, home) = (root.path(), home.path());
    for target in ["step", "other"] {
        success(&command(root, home, target).output().unwrap());
    }

    // The build with state runs first.
    std::fs::write(root.join("step.txt"), "two").unwrap();
    std::fs::write(root.join("step.hold"), "").unwrap();
    let first = start(root, home, "step");
    wait_for_run(root, "step", "state/two");
    let second = start(root, home, "consumer");
    std::thread::sleep(Duration::from_secs(2));
    std::fs::remove_file(root.join("step.hold")).unwrap();
    success(&first.wait_with_output().unwrap());
    success(&second.wait_with_output().unwrap());
    let value = || std::fs::read_to_string(root.join(".struo/out/consumer/value")).unwrap();
    assert_eq!(value(), "state/two\n");

    // The build without state runs first, while `other` has the state.
    std::fs::write(root.join("other.txt"), "three").unwrap();
    std::fs::write(root.join("step.txt"), "three").unwrap();
    std::fs::write(root.join("other.hold"), "").unwrap();
    std::fs::write(root.join("step.hold"), "").unwrap();
    let other = start(root, home, "other");
    wait_for_run(root, "other", "state/three");
    let first = start(root, home, "step");
    wait_for_run(root, "step", "clean/three");
    std::fs::remove_file(root.join("other.hold")).unwrap();
    success(&other.wait_with_output().unwrap());
    let second = start(root, home, "consumer");
    std::thread::sleep(Duration::from_secs(2));
    std::fs::remove_file(root.join("step.hold")).unwrap();
    success(&first.wait_with_output().unwrap());
    success(&second.wait_with_output().unwrap());
    assert_eq!(value(), "clean/three\n");

    // The second build read a result without private bytes, so the next one
    // finds what it built from it.
    success(&command(root, home, "consumer").output().unwrap());
    assert_eq!(
        std::fs::read_to_string(root.join("consumer.log")).unwrap(),
        "state/two\nclean/three\n"
    );

    let runs = std::fs::read_to_string(root.join("step.log")).unwrap();
    assert_eq!(runs, "clean/one\nstate/two\nclean/three\n");

    // What came from the state stays on this machine, also in the consumer.
    let (root, home) = checkout(false);
    std::fs::write(root.path().join("step.txt"), "two").unwrap();
    success(
        &command(root.path(), home.path(), "consumer")
            .output()
            .unwrap(),
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join(".struo/out/consumer/value")).unwrap(),
        "clean/two\n"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_results_come_first_and_private_ones_never_leave() {
    let remote = tempfile::tempdir().unwrap();
    let (address, server) = shared_cache(remote.path()).await;
    let checkout = |state: bool| {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("fixture.star"), OPTIONAL_MODULE).unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            format!(
                "load(\"fixture.star\", \"optional\")\nmodules(paths = [\"fixture.star\"])\n{}",
                shared_manifest(
                    address,
                    state,
                    "optional(name = \"producer\")\noptional(name = \"consumer\", deps = [\"producer\"])\n"
                )
            ),
        )
        .unwrap();
        (root, tempfile::tempdir().unwrap())
    };
    let ci = checkout(false);
    let dev = checkout(true);
    let teammate = checkout(false);
    for (who, (root, home), source, expected, runs) in [
        ("ci", &ci, "A", "clean/A", "cps"),
        ("dev", &dev, "A", "clean/A", ""),
        ("dev", &dev, "B", "empty/B", "cp"),
        ("dev", &dev, "D", "B/D", "ccpp"),
        // Nobody else sees what dev built with its state.
        ("teammate", &teammate, "B", "clean/B", "cp"),
        ("ci", &ci, "C", "clean/C", "ccpps"),
        // What CI built is reused over compiling again, and its bytes replace
        // dev's own for a source both have built.
        ("dev", &dev, "C", "clean/C", "ccpp"),
        ("dev", &dev, "B", "clean/B", "ccpp"),
        // The state still holds D, the last source it compiled.
        ("dev", &dev, "E", "D/E", "cccppp"),
    ] {
        std::fs::write(root.path().join("source"), source).unwrap();
        success(&build(root.path(), home.path()).await);
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/consumer/value")).unwrap(),
            expected,
            "{who} built {source}"
        );
        let mut ran = std::fs::read(root.path().join("runs.log")).unwrap_or_default();
        ran.sort_unstable();
        assert_eq!(
            String::from_utf8(ran).unwrap(),
            runs,
            "{who} built {source}"
        );
    }
    server.abort();
}

/// `core` is used by `left` and `right`, which exchange its type in `app`, so
/// the program only links when every crate agrees on which `core` it means.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn rust_programs_mix_shared_and_private_crates() {
    let remote = tempfile::tempdir().unwrap();
    let (address, server) = shared_cache(remote.path()).await;
    let checkout = |state: bool| {
        let root = tempfile::tempdir().unwrap();
        let write = |path: &str, contents: &str| {
            let path = root.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        };
        write(
            "Cargo.toml",
            "[workspace]\nresolver = '2'\nmembers = ['core', 'left', 'right', 'app']\n[profile.dev]\ndebug = 0\n",
        );
        for (name, deps) in [
            ("core", &[][..]),
            ("left", &["core"][..]),
            ("right", &["core"][..]),
            ("app", &["core", "left", "right"][..]),
        ] {
            use std::fmt::Write as _;
            let mut manifest = format!(
                "[package]\nname = 'd_{name}'\nversion = '0.1.0'\nedition = '2021'\n[dependencies]\n"
            );
            for dep in deps {
                writeln!(manifest, "d_{dep} = {{ path = '../{dep}' }}").unwrap();
            }
            write(&format!("{name}/Cargo.toml"), &manifest);
        }
        write(
            "right/src/lib.rs",
            "use d_core::{Shape, Named};\npub fn show(shape: &Shape) -> String { format!(\"{}:{}:{}\", shape.name(), d_core::twice(shape.side), d_core::plain()) }\n",
        );
        write(
            "app/src/main.rs",
            "fn main() { let shape = d_left::make(); println!(\"{} {} {:?} {}\", d_right::show(&shape), d_core::LIMIT, d_core::environment(), d_core::place()); }\n",
        );
        write("struo.star", &shared_manifest(address, state, ""));
        (root, tempfile::tempdir().unwrap())
    };
    let core = |field: &str, limit: u32| {
        format!(
            "pub const LIMIT: u32 = {limit};\n\
             pub struct Shape {{ {field}pub side: u32 }}\n\
             impl Shape {{ pub fn new(side: u32) -> Self {{ Shape {{ side, ..Shape::zero() }} }} fn zero() -> Self {{ unsafe {{ std::mem::zeroed() }} }} }}\n\
             pub trait Named {{ fn name(&self) -> String {{ \"shape\".into() }} }}\n\
             impl Named for Shape {{}}\n\
             #[inline] pub fn twice<T: Copy + std::ops::Add<Output = T>>(value: T) -> T {{ value + value }}\n\
             pub fn plain() -> u32 {{ LIMIT + 1 }}\n\
             pub fn environment() -> Option<&'static str> {{ option_env!(\"RUSTC_BOOTSTRAP\") }}\n\
             pub fn place() -> &'static str {{ file!() }}\n"
        )
    };
    let left = |side: u32| {
        format!("pub fn make() -> d_core::Shape {{ d_core::Shape::new({side} + d_core::LIMIT) }}\n")
    };
    let run = |(root, home): &(tempfile::TempDir, tempfile::TempDir)| {
        let mut command = command(root.path(), home.path(), "cargo_d_app_bin_d_app");
        let program = root.path().join(".struo/out/cargo_d_app_bin_d_app/d_app");
        async move {
            tokio::task::spawn_blocking(move || {
                success(&command.output().unwrap());
                let output = Command::new(program).output().unwrap();
                success(&output);
                String::from_utf8(output.stdout).unwrap()
            })
            .await
            .unwrap()
        }
    };
    let ci = checkout(false);
    let dev = checkout(true);
    let wide = "pub extra: [u64; 4], ";
    for (step, on_ci, field, limit, side) in [
        ("everything comes from CI", true, "", 1, 1),
        ("private left, shared core", false, "", 1, 2),
        ("private core and dependents", false, "", 5, 2),
        ("CI caught up", true, "", 5, 2),
        ("private left on CI's core", false, "", 5, 3),
        ("core reverted", false, "", 1, 3),
        ("a new layout", false, wide, 1, 3),
        ("CI built the new layout", true, wide, 1, 4),
        ("private left on the new layout", false, wide, 1, 5),
        ("the old layout again", false, "", 1, 5),
    ] {
        let builders = if on_ci { vec![&ci, &dev] } else { vec![&dev] };
        for builder in builders {
            std::fs::write(builder.0.path().join("core/src/lib.rs"), {
                std::fs::create_dir_all(builder.0.path().join("core/src")).unwrap();
                core(field, limit)
            })
            .unwrap();
            std::fs::create_dir_all(builder.0.path().join("left/src")).unwrap();
            std::fs::write(builder.0.path().join("left/src/lib.rs"), left(side)).unwrap();
            assert_eq!(
                run(builder).await,
                format!(
                    "shape:{}:{} {limit} None core/src/lib.rs\n",
                    2 * (side + limit),
                    limit + 1
                ),
                "{step}"
            );
        }
    }
    server.abort();
}

#[tokio::test]
async fn checkouts_share_stateful_results_but_not_their_state() {
    let home = tempfile::tempdir().unwrap();
    let checkout = |source: &str| {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("fixture.star"), MODULE).unwrap();
        std::fs::write(root.path().join("compatibility"), "v1").unwrap();
        std::fs::write(root.path().join("source"), source).unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            r#"
load("fixture.star", "history_fixture")

modules(paths = ["fixture.star"])

local_execution_state(enabled = True, max_size = "8MiB")

history_fixture(name = "producer")

history_fixture(name = "consumer", deps = ["producer"])
"#,
        )
        .unwrap();
        root
    };
    let value =
        |root: &Path| std::fs::read_to_string(root.join(".struo/out/consumer/value")).unwrap();
    let first = checkout("A");
    success(&build(first.path(), home.path()).await);
    std::fs::write(first.path().join("source"), "B").unwrap();
    success(&build(first.path(), home.path()).await);
    assert_eq!(value(first.path()), "A/B");

    let second = checkout("B");
    success(&build(second.path(), home.path()).await);
    assert_eq!(value(second.path()), "A/B");
    assert!(
        !second.path().join("runs.log").exists(),
        "the second checkout ran an action the first already stored"
    );
    std::fs::write(second.path().join("source"), "C").unwrap();
    success(&build(second.path(), home.path()).await);
    assert_eq!(value(second.path()), "empty/C");
}

#[tokio::test]
async fn portable_state_seeds_first_edit_in_a_second_checkout() {
    let home = tempfile::tempdir().unwrap();
    let portable_module = MODULE.replace(
        "estimated_growth_bytes = 1024,",
        "estimated_growth_bytes = 1024,\n            portable = True,",
    );
    let checkout = |source: &str| {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("fixture.star"), &portable_module).unwrap();
        std::fs::write(root.path().join("compatibility"), "v1").unwrap();
        std::fs::write(root.path().join("source"), source).unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            r#"
load("fixture.star", "history_fixture")

modules(paths = ["fixture.star"])

local_execution_state(enabled = True, max_size = "8MiB")

history_fixture(name = "producer")

history_fixture(name = "consumer", deps = ["producer"])
"#,
        )
        .unwrap();
        root
    };
    let value =
        |root: &Path| std::fs::read_to_string(root.join(".struo/out/consumer/value")).unwrap();
    let first = checkout("A");
    success(&build(first.path(), home.path()).await);
    std::fs::write(first.path().join("source"), "B").unwrap();
    success(&build(first.path(), home.path()).await);
    assert_eq!(value(first.path()), "A/B");

    let second = checkout("B");
    success(&build(second.path(), home.path()).await);
    assert_eq!(value(second.path()), "A/B");
    assert!(!second.path().join("runs.log").exists());

    // Editing in the second checkout seeds from the first checkout's committed
    // portable state (`B`) rather than starting empty.
    std::fs::write(second.path().join("source"), "C").unwrap();
    success(&build(second.path(), home.path()).await);
    assert_eq!(value(second.path()), "B/C");
}

#[test]
fn rust_second_checkout_reuses_results_and_compiles_its_first_edit() {
    let home = tempfile::tempdir().unwrap();
    let make_checkout = |value: u32| {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("src")).unwrap();
        std::fs::write(
            root.path().join("Cargo.toml"),
            "[package]\nname = 'demo'\nversion = '0.1.0'\nedition = '2021'\n[profile.dev]\ndebug = 0\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            r#"local_execution_state(
    enabled = True,
    max_size = "1GiB",
)
"#,
        )
        .unwrap();
        std::fs::write(
            root.path().join("src/main.rs"),
            "fn main() { println!(\"{}\", demo::value()); }\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("src/lib.rs"),
            format!("pub fn value() -> u32 {{ {value} }}\n"),
        )
        .unwrap();
        root
    };

    let first = make_checkout(11);
    success(
        &command(first.path(), home.path(), "cargo_demo_bin_demo")
            .output()
            .unwrap(),
    );

    let second = make_checkout(11);
    let hit = command(second.path(), home.path(), "cargo_demo_bin_demo")
        .output()
        .unwrap();
    success(&hit);
    assert!(
        String::from_utf8_lossy(&hit.stdout).contains(r#""cache":"hit""#),
        "{}",
        String::from_utf8_lossy(&hit.stdout)
    );
    // Still no local state in the second checkout until an edit misses.
    assert!(
        std::fs::read_dir(second.path().join(".struo/local-execution-state/data"))
            .unwrap()
            .next()
            .is_none()
    );

    // First edit in the second checkout compiles and produces the updated binary.
    std::fs::write(
        second.path().join("src/lib.rs"),
        "pub fn value() -> u32 { 22 }\n",
    )
    .unwrap();
    success(
        &command(second.path(), home.path(), "cargo_demo_bin_demo")
            .output()
            .unwrap(),
    );
    let output = Command::new(second.path().join(".struo/out/cargo_demo_bin_demo/demo"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(output.stdout, b"22\n");
}

#[test]
fn rust_workspace_edits_and_reverts_produce_current_executable_behavior() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(
        root.path().join("Cargo.toml"),
        "[package]\nname = 'demo'\nversion = '0.1.0'\nedition = '2021'\n[profile.dev]\ndebug = 0\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"local_execution_state(
    enabled = True,
    max_size = "1GiB",
)
"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("src/main.rs"),
        "fn main() { println!(\"{}\", demo::value()); }\n",
    )
    .unwrap();
    let source = root.path().join("src/lib.rs");
    for value in [31, 73, 31] {
        std::fs::write(&source, format!("pub fn value() -> u32 {{ {value} }}\n")).unwrap();
        success(
            &command(root.path(), home.path(), "cargo_demo_bin_demo")
                .output()
                .unwrap(),
        );
        let output = Command::new(root.path().join(".struo/out/cargo_demo_bin_demo/demo"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{value}\n")
        );
    }
    std::fs::write(&source, "this is not valid Rust\n").unwrap();
    assert!(!command(root.path(), home.path(), "cargo_demo_bin_demo")
        .output()
        .unwrap()
        .status
        .success());
    std::fs::write(&source, "pub fn value() -> u32 { 97 }\n").unwrap();
    let binary = root.path().join(".struo/out/cargo_demo_bin_demo/demo");
    // A replaced or deleted executable must be restored from the local cache
    // with the right bytes, never trusted as it is or compiled again.
    for damage in [None, Some("replace"), Some("delete")] {
        match damage {
            Some("replace") => std::fs::write(&binary, "#!/bin/sh\necho 13\n").unwrap(),
            Some(_) => std::fs::remove_file(&binary).unwrap(),
            None => {}
        }
        let build = command(root.path(), home.path(), "cargo_demo_bin_demo")
            .output()
            .unwrap();
        success(&build);
        if damage.is_some() {
            assert!(
                String::from_utf8_lossy(&build.stdout).contains(r#""cache":"hit""#),
                "after {damage:?}: {}",
                String::from_utf8_lossy(&build.stdout)
            );
        }
        let output = Command::new(&binary).output().unwrap();
        success(&output);
        assert_eq!(output.stdout, b"97\n", "after {damage:?}");
    }
}

// Waits on /proc for the build to hold its locks; macOS has no equivalent.
#[cfg(target_os = "linux")]
#[test]
fn a_source_edited_while_queued_cannot_publish_under_its_previous_key() {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("fixture.star"), MODULE).unwrap();
    std::fs::write(root.path().join("compatibility"), "v1").unwrap();
    std::fs::write(root.path().join("source"), "A").unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r"load('fixture.star', 'history_fixture')
modules(paths = ['fixture.star'])
local_execution_state(enabled = True, max_size = '8MiB')
history_fixture(name = 'producer')
",
    )
    .unwrap();
    success(
        &command(root.path(), home.path(), "producer")
            .output()
            .unwrap(),
    );
    let lock_paths = std::fs::read_dir(root.path().join(".struo/locks/actions"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<std::collections::BTreeSet<_>>();
    assert!(!lock_paths.is_empty());
    let locks = lock_paths
        .iter()
        .map(|path| {
            let file = std::fs::File::options()
                .read(true)
                .write(true)
                .open(path)
                .unwrap();
            file.lock().unwrap();
            file
        })
        .collect::<Vec<_>>();
    std::fs::write(root.path().join("source"), "B").unwrap();
    let mut child = command(root.path(), home.path(), "producer")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let holds_locks = |child: &std::process::Child| {
        let opened = std::fs::read_dir(format!("/proc/{}/fd", child.id()))
            .unwrap()
            .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
            .collect::<std::collections::BTreeSet<_>>();
        lock_paths.is_subset(&opened)
    };
    // A new process still has this one's descriptors, locks included, for an
    // instant after `spawn` returns.
    let inherited = Instant::now() + Duration::from_secs(1);
    while holds_locks(&child) && Instant::now() < inherited {}
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut queued = false;
    while Instant::now() < deadline {
        if holds_locks(&child) {
            queued = true;
            break;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "build exited before admission"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::write(root.path().join("source"), "C").unwrap();
    drop(locks);
    let output = child.wait_with_output().unwrap();
    assert!(queued, "build did not reach its output lock");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("inputs changed"));
    std::fs::write(root.path().join("source"), "B").unwrap();
    success(
        &command(root.path(), home.path(), "producer")
            .output()
            .unwrap(),
    );
    assert_eq!(
        std::fs::read(root.path().join(".struo/out/producer/artifact/value")).unwrap(),
        b"A/B"
    );
    assert_eq!(std::fs::read(root.path().join("runs.log")).unwrap(), b"pp");
}

const RACE_STATE: &str = r#"local_execution_state("fixture.race.v1", ["compile"], "v1", 1024)"#;

/// Edit `source` after a command has read it and before the command ends.
/// Returns what that build reported.
fn edit_source_during_build(
    root: &Path,
    home: &Path,
    state: &str,
    state_args: &str,
    candidates: &str,
) -> Output {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    std::fs::write(root.join("fixture.star"), format!(r#"
def _impl(ctx):
    out = ctx["build_dir"] + "/value"
    depfile = ctx["build_dir"] + "/reads.d"
    run_action(
        argv = ["/bin/sh", "-c", 'cat source > "$1"; printf "value: source\\n" > "$2"; touch started; i=0; while [ ! -f release ] && [ "$i" -lt 500 ]; do sleep 0.01; i=$((i+1)); done; [ -f release ]', "sh", out, depfile],
        inputs = {candidates}, outputs = [out], create_dirs = [ctx["build_dir"]],
        local_state = {state}, local_args = {state_args},
        input_discovery = {{"depfile": depfile, "record": ctx["build_dir"] + "/reads.json", "candidates": {candidates}}},
    )
    return {{}}
race_fixture = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#)).unwrap();
    std::fs::write(
        root.join("struo.star"),
        r#"load("fixture.star", "race_fixture")

local_execution_state(
    enabled = True,
    max_size = "8MiB",
)

modules(
    paths = ["fixture.star"],
)

race_fixture(
    name = "app",
)
"#,
    )
    .unwrap();
    std::fs::write(root.join("unrelated"), "").unwrap();
    // Optional state starts with the first rebuild.
    std::fs::write(root.join("source"), "first").unwrap();
    std::fs::write(root.join("release"), "").unwrap();
    success(&command(root, home, "app").output().unwrap());
    std::fs::remove_file(root.join("release")).unwrap();
    std::fs::remove_file(root.join("started")).unwrap();
    std::fs::write(root.join("source"), "A").unwrap();
    // Far enough back that only the edit below counts as recent.
    std::thread::sleep(Duration::from_millis(100));
    let child = command(root, home, "app")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !root.join("started").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        root.join("started").exists(),
        "fixture did not read its source"
    );
    std::fs::write(root.join("source"), "B").unwrap();
    std::fs::write(root.join("release"), "").unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn a_discovered_source_edited_during_execution_cannot_publish_a_working_result() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let output =
        edit_source_during_build(root.path(), home.path(), RACE_STATE, "[]", r#"["source"]"#);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("inputs changed"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    success(&command(root.path(), home.path(), "app").output().unwrap());
    assert_eq!(
        std::fs::read(root.path().join(".struo/out/app/value")).unwrap(),
        b"B"
    );
}

/// The command read the old source, so its result must not be stored as the
/// result of the new one, whether or not the source was declared.
#[test]
fn a_result_is_not_cached_when_a_discovered_source_changed_during_execution() {
    for (state, state_args, candidates) in [
        ("None", "[]", r#"["source"]"#),
        ("None", "[]", r#"["unrelated"]"#),
        (RACE_STATE, r#"["with-state"]"#, r#"["source"]"#),
    ] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let build = |expected: &str| {
            success(&command(root.path(), home.path(), "app").output().unwrap());
            assert_eq!(
                std::fs::read_to_string(root.path().join(".struo/out/app/value")).unwrap(),
                expected,
                "state {state}, candidates {candidates}"
            );
        };
        success(&edit_source_during_build(
            root.path(),
            home.path(),
            state,
            state_args,
            candidates,
        ));
        let records = root.path().join(".struo/local-execution-state/records");
        let kept = std::fs::read_dir(records).map_or(0, Iterator::count);
        assert_eq!(kept > 0, state != "None");
        build("B");
        std::fs::write(root.path().join("source"), "A").unwrap();
        build("A");
        // Both versions were built from settled sources, so both are cached.
        std::fs::remove_file(root.path().join("started")).unwrap();
        for source in ["B", "A"] {
            std::fs::write(root.path().join("source"), source).unwrap();
            build(source);
        }
        assert!(!root.path().join("started").exists(), "{candidates}");
    }
}

/// A compiler whose output names the state it started from, and which waits
/// for `released` when its source starts with `slow` and it has state to fill.
/// With the source `daemon`, it leaves a process outside its group that also waits.
/// A source that starts with `large` makes the output large, and one that starts
/// with `large-random` makes it different each time.
/// With the source `fail`, it says whether it found an output and writes none.
/// With the source `late`, a build interrupts the warm-up as the compiler exits.
const WARM_MODULE: &str = r#"
def _impl(ctx):
    dir = ctx["build_dir"]
    state = None
    if local_execution_state_enabled(optional = True):
        state = local_execution_state("fixture.warm.v1", [ctx["label"]["name"]], "v1", 1024, output_dir = dir)
    script = """
source=$(cat "$1"); out="$2"; state="$3"
touch "$out.temporary"; rm "$out.temporary"
if [ "$source" = fail ]; then
    [ -e "$out" ] && echo present > before || echo absent > before
    exit 1
fi
if [ -n "$state" ]; then
    history=empty; [ ! -f "$state/history" ] || history=$(cat "$state/history")
    echo "$$" > pid
    while [ "$source" = slow ] && [ ! -e released ]; do sleep 0.05; done
    if [ "$source" = daemon ]; then
        setsid /bin/sh -c 'echo "$$" > daemon; while [ ! -e released ] && [ -e daemon ]; do sleep 0.05; done' </dev/null >/dev/null 2>&1 &
        while [ ! -s daemon ]; do sleep 0.05; done
    fi
    printf %s "$source" > "$state/history"
else
    history=clean
fi
printf %s/%s "$history" "$source" > "$out"
case "$source" in
large-random*) head -c 50331648 /dev/urandom | base64 -w0 >> "$out" ;;
large*) head -c 67108864 /dev/zero >> "$out" ;;
esac
if [ "$source" = late ] && [ -n "$state" ]; then
    exec rm -f .struo/local-execution-state/warm-up/active
fi
"""
    run_action(
        argv = ["/bin/sh", "-c", script, "sh", "source", dir + "/value"],
        inputs = ["source"], outputs = [dir + "/value"], create_dirs = [dir],
        local_state = state, local_args = [state["path"]] if state else [],
        depends_on_prior_actions = False,
    )
    return {}

warm = target_kind(deps = [dep("deps", ["gate"])], verbs = [verb("build", ["default"])], impl = _impl)
"#;

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct WarmFixture {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl WarmFixture {
    fn new(source: &str) -> Self {
        let fixture = Self {
            root: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
        };
        fixture.write("fixture.star", WARM_MODULE);
        fixture.write(
            "struo.star",
            "load(\"fixture.star\", \"warm\")\nmodules(paths = [\"fixture.star\"])\nwarm(name = \"app\")\n",
        );
        fixture.write("source", source);
        fixture
    }

    fn write(&self, path: &str, contents: &str) {
        std::fs::write(self.root.path().join(path), contents).unwrap();
    }

    fn build(&self, environment: &[(&str, &str)]) -> String {
        // The warm-up inherits this, so a write beyond a limit only fails.
        let build = command(self.root.path(), self.home.path(), "app");
        let output = Command::new("/bin/sh")
            .args(["-c", "trap '' XFSZ; exec \"$@\"", "sh"])
            .arg(build.get_program())
            .args(build.get_args())
            .current_dir(self.root.path())
            .env_clear()
            .envs(
                build
                    .get_envs()
                    .filter_map(|(name, value)| Some((name, value?))),
            )
            .env("STRUO_TEST_WARM_UP_DEMAND", self.home.path().join("demand"))
            // macOS leaves it off otherwise.
            .envs(cfg!(target_os = "macos").then_some(("STRUO_WARM_UP", "1")))
            .envs(environment.iter().copied())
            .output()
            .unwrap();
        success(&output);
        self.value()
    }

    /// How many processors other programs want, as the warm-up sees it.
    fn demand(&self, processors: &str) {
        std::fs::write(self.home.path().join("demand"), processors).unwrap();
    }

    fn value(&self) -> String {
        std::fs::read_to_string(self.root.path().join(".struo/out/app/value")).unwrap()
    }

    fn wait_until(&self, what: &str, ready: impl Fn(&Path) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !ready(self.root.path()) {
            assert!(std::time::Instant::now() < deadline, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn compiler(&self) -> Option<nix::unistd::Pid> {
        let pid = std::fs::read_to_string(self.root.path().join("pid")).ok()?;
        Some(nix::unistd::Pid::from_raw(pid.trim().parse().ok()?))
    }

    /// Wait for the process that writes its id to `file`.
    #[cfg(target_os = "linux")]
    fn process(&self, file: &str) -> nix::unistd::Pid {
        let read = |root: &Path| std::fs::read_to_string(root.join(file)).unwrap_or_default();
        self.wait_until("the warm-up never started", |root| {
            read(root).ends_with('\n')
        });
        nix::unistd::Pid::from_raw(read(self.root.path()).trim().parse().unwrap())
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn alive(process: nix::unistd::Pid) -> bool {
    nix::sys::signal::kill(process, None).is_ok()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn warm_up_idle(root: &Path) -> bool {
    let warm_up = root.join(".struo/local-execution-state/warm-up");
    !warm_up.join("active").exists()
        && std::fs::read_dir(warm_up.join("requests"))
            .is_ok_and(|mut requests| requests.next().is_none())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_build_fills_state_in_the_background_for_the_first_edit() {
    let warmed = WarmFixture::new("A");
    assert_eq!(warmed.build(&[]), "clean/A");
    let modified = || {
        std::fs::metadata(warmed.root.path().join(".struo/out/app"))
            .unwrap()
            .modified()
            .unwrap()
    };
    let built = modified();
    warmed.wait_until("the warm-up never finished", warm_up_idle);
    assert_eq!(warmed.value(), "clean/A", "the real output stays");
    // A change there would make the next build check every output again.
    assert_eq!(modified(), built, "so does its directory");
    let digests: serde_json::Value = serde_json::from_slice(
        &std::fs::read(warmed.root.path().join(".struo/source-digests.json")).unwrap(),
    )
    .unwrap();
    let output = &digests["output_entries"][".struo/out/app/value"]["fingerprint"];
    assert!(output.is_object(), "{digests}");
    assert!(
        output["unsettled"].is_null(),
        "the next build would read it again: {output}"
    );
    warmed.write("source", "B");
    assert_eq!(warmed.build(&[]), "A/B");

    for off in [("STRUO_WARM_UP", "0"), ("CI", "true")] {
        let cold = WarmFixture::new("A");
        assert_eq!(cold.build(&[off]), "clean/A");
        // Longer than a warm-up waits before it starts its first command.
        std::thread::sleep(std::time::Duration::from_secs(4));
        assert!(cold.compiler().is_none(), "{off:?} must not warm up");
    }
}

/// A build only hashes a large output. Undoing an edit restores one the warm-up
/// stored, and produces one again that it never got to.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_large_output_is_stored_after_the_build() {
    let fixture = WarmFixture::new("A");
    let waiting = |root: &Path| {
        std::fs::read_dir(root.join(".struo/local-execution-state/warm-up/stores"))
            .map_or(0, Iterator::count)
    };
    let build = |source: &str| {
        fixture.write("source", source);
        let _ = std::fs::remove_file(fixture.root.path().join("pid"));
        let value = fixture.build(&[]);
        (
            value.trim_end_matches('\0').to_owned(),
            fixture.compiler().is_some(),
        )
    };
    fixture.demand("0");
    assert_eq!(build("A").0, "clean/A");
    fixture.wait_until("the warm-up never finished", warm_up_idle);

    assert_eq!(build("large-stored"), ("A/large-stored".to_owned(), true));
    fixture.wait_until("the output was never stored", |root| waiting(root) == 0);
    let lock = ".struo/locks/local-state-warm-up.lock";
    let lock = std::fs::File::open(fixture.root.path().join(lock)).unwrap();
    fixture.wait_until("the warm-up never ended", |_| lock.try_lock().is_ok());
    assert_eq!(
        build("large-lost"),
        ("large-stored/large-lost".to_owned(), true)
    );
    assert_eq!(waiting(fixture.root.path()), 1);
    assert_eq!(build("B"), ("large-lost/B".to_owned(), true));

    assert_eq!(build("large-stored"), ("A/large-stored".to_owned(), false));
    assert_eq!(build("large-lost"), ("B/large-lost".to_owned(), true));
    std::fs::remove_file(fixture.root.path().join(".struo/out/app/value")).unwrap();
    assert_eq!(
        build("large-lost"),
        ("large-lost/large-lost".to_owned(), true)
    );

    let off = [("STRUO_WARM_UP", "0")];
    fixture.write("source", "large-off");
    fixture.build(&off);
    fixture.write("source", "B");
    fixture.build(&off);
    assert_eq!(
        build("large-off"),
        ("large-lost/large-off".to_owned(), false)
    );
}

/// A large output is stored only after its build. A build that was already
/// running then can't know about it from its own records, so it has to look.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_build_reuses_a_large_output_that_another_one_finished_meanwhile() {
    const GATE: &str = r#"
def _gate(ctx):
    out = ctx["build_dir"] + "/value"
    run_action(
        argv = ["/bin/sh", "-c", 'touch waiting; while [ -e hold ]; do sleep 0.05; done; cp gate.txt "$1"', "sh", out],
        inputs = ["gate.txt"], outputs = [out], create_dirs = [ctx["build_dir"]],
    )
    return {"gate": True}

gate = target_kind(providers = ["gate"], verbs = [verb("build", ["default"])], impl = _gate)
"#;
    let fixture = WarmFixture::new("A");
    fixture.write("fixture.star", &format!("{WARM_MODULE}{GATE}"));
    fixture.write(
        "struo.star",
        "load(\"fixture.star\", \"gate\", \"warm\")\nmodules(paths = [\"fixture.star\"])\ngate(name = \"gate\")\nwarm(name = \"app\", deps = [\"gate\"])\n",
    );
    fixture.write("gate.txt", "one");
    fixture.demand("0");
    fixture.build(&[]);
    fixture.wait_until("the warm-up never finished", warm_up_idle);
    // Keeps the output from being stored while the test runs.
    let lock = ".struo/locks/local-state-warm-up.lock";
    let lock = std::fs::File::open(fixture.root.path().join(lock)).unwrap();
    fixture.wait_until("the warm-up never ended", |_| lock.try_lock().is_ok());

    std::fs::remove_file(fixture.root.path().join("waiting")).unwrap();
    fixture.write("source", "large");
    fixture.write("gate.txt", "two");
    fixture.write("hold", "");
    let mut second = command(fixture.root.path(), fixture.home.path(), "app");
    let second = second
        .envs(cfg!(target_os = "macos").then_some(("STRUO_WARM_UP", "1")))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    fixture.wait_until("the second build never started", |root| {
        root.join("waiting").exists()
    });
    fixture.write("gate.txt", "one");
    let _ = std::fs::remove_file(fixture.root.path().join("pid"));
    assert!(fixture.build(&[]).starts_with("A/large"));
    let compiler = fixture.compiler();
    assert!(compiler.is_some());
    let stores = ".struo/local-execution-state/warm-up/stores";
    let stores = std::fs::read_dir(fixture.root.path().join(stores)).unwrap();
    assert_eq!(stores.count(), 1, "the output is not stored yet");

    std::fs::remove_file(fixture.root.path().join("hold")).unwrap();
    success(&second.wait_with_output().unwrap());
    assert_eq!(fixture.compiler(), compiler, "it compiled again");
    assert!(fixture.value().starts_with("A/large"));
}

/// Replacing a large file can be much slower than creating one, so the compiler
/// writes elsewhere first. An edit that fails or is killed must not cost the
/// last output that worked.
#[cfg(target_os = "linux")]
#[test]
fn a_large_output_stays_until_the_new_one_is_complete() {
    let fixture = WarmFixture::new("A");
    let off = [("STRUO_WARM_UP", "0")];
    fixture.build(&off);
    fixture.write("source", "large");
    let large = fixture.build(&off);
    assert!(large.starts_with("empty/large"));

    fixture.write("source", "fail");
    let mut build = command(fixture.root.path(), fixture.home.path(), "app");
    assert!(!build.envs(off).output().unwrap().status.success());
    let before = std::fs::read_to_string(fixture.root.path().join("before")).unwrap();
    assert_eq!(before, "absent\n");
    assert!(fixture.value() == large, "the failed edit cost the output");

    std::fs::remove_file(fixture.root.path().join("pid")).unwrap();
    fixture.write("source", "slow");
    let mut build = command(fixture.root.path(), fixture.home.path(), "app");
    let mut build = build.envs(off).spawn().unwrap();
    fixture.wait_until("the compiler runs", |root| root.join("pid").exists());
    assert!(
        fixture.value() == large,
        "the output left before its successor came"
    );
    build.kill().unwrap();
    build.wait().unwrap();
    assert!(fixture.value() == large, "the killed edit cost the output");

    fixture.write("released", "");
    let staged = || {
        let state = fixture.root.path().join(".struo/local-execution-state");
        ["staged", "warm-up/outputs"]
            .iter()
            .filter_map(|directory| std::fs::read_dir(state.join(directory)).ok())
            .map(Iterator::count)
            .sum::<usize>()
    };
    assert!(fixture.build(&off).ends_with("/slow"));
    assert_eq!(staged(), 1, "the old output");
    fixture.write("source", "B");
    fixture.build(&off);
    assert_eq!(staged(), 0);

    fixture.write("source", "large-first");
    fixture.build(&off);
    fixture.write("source", "large-second");
    fixture.build(&[]);
    fixture.wait_until("the warm-up left the old output", |_| staged() == 0);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn the_warm_up_pauses_while_other_programs_need_the_processors() {
    let stopped = |pid: nix::unistd::Pid| {
        let output = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .starts_with('T')
    };
    let fixture = WarmFixture::new("slow");
    fixture.demand("0");
    assert_eq!(fixture.build(&[]), "clean/slow");
    fixture.wait_until("the warm-up never started", |_| {
        fixture.compiler().is_some()
    });
    let compiler = fixture.compiler().unwrap();
    fixture.demand("2");
    fixture.wait_until("the compiler never paused", |_| stopped(compiler));
    fixture.demand("0");
    fixture.wait_until("the compiler never went on", |_| !stopped(compiler));
    fixture.write("released", "");
    fixture.wait_until("the warm-up never finished", warm_up_idle);
    fixture.write("source", "B");
    assert_eq!(fixture.build(&[]), "slow/B");
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_build_or_a_deleted_checkout_stops_the_warm_up() {
    let edited = WarmFixture::new("slow");
    assert_eq!(edited.build(&[]), "clean/slow");
    edited.wait_until("the warm-up never started", |_| edited.compiler().is_some());
    let compiler = edited.compiler().unwrap();
    edited.write("source", "B");
    // The interrupted state is discarded, not used half written.
    assert_eq!(edited.build(&[]), "empty/B");
    edited.wait_until("the compiler survived the build", |_| !alive(compiler));
    edited.write("source", "C");
    assert_eq!(edited.build(&[]), "B/C");

    let deleted = WarmFixture::new("slow");
    assert_eq!(deleted.build(&[]), "clean/slow");
    deleted.wait_until("the warm-up never started", |_| {
        deleted.compiler().is_some()
    });
    let compiler = deleted.compiler().unwrap();
    let moved = deleted.home.path().join("trash");
    std::fs::rename(deleted.root.path(), &moved).unwrap();
    deleted.wait_until("the compiler survived its checkout", |_| !alive(compiler));
}

/// The build may have replaced what the compiler read, even though the compiler
/// itself succeeded.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_warm_up_that_finishes_as_a_build_starts_keeps_no_state() {
    let fixture = WarmFixture::new("late");
    assert_eq!(fixture.build(&[]), "clean/late");
    fixture.wait_until("the warm-up never started", |_| {
        fixture.compiler().is_some()
    });
    let lock = fixture
        .root
        .path()
        .join(".struo/locks/local-state-warm-up.lock");
    fixture.wait_until("the warm-up never stopped", |_| {
        std::fs::File::open(&lock).unwrap().try_lock().is_ok()
    });
    fixture.write("source", "B");
    assert_eq!(fixture.build(&[]), "empty/B");
}

/// The kernel keeps the state locked for as long as such a process lives.
#[cfg(target_os = "linux")]
#[test]
fn a_process_the_compiler_leaves_behind_holds_up_neither_the_warm_up_nor_a_build() {
    let fixture = WarmFixture::new("daemon");
    assert_eq!(fixture.build(&[]), "clean/daemon");
    let daemon = fixture.process("daemon");
    std::fs::remove_file(
        fixture
            .root
            .path()
            .join(".struo/local-execution-state/warm-up/active"),
    )
    .unwrap();
    let lock = fixture
        .root
        .path()
        .join(".struo/locks/local-state-warm-up.lock");
    fixture.wait_until("the warm-up never stopped", |_| {
        std::fs::File::open(&lock).unwrap().try_lock().is_ok()
    });
    assert!(alive(daemon), "the warm-up waited for the process");
    // Another warm-up would fill the state between the builds below.
    fixture.demand("2");
    fixture.write("source", "B");
    assert_eq!(fixture.build(&[]), "clean/B");
    assert!(alive(daemon), "the build waited for the process");
    fixture.write("released", "");
    fixture.wait_until("the process never ended", |_| !alive(daemon));
    fixture.write("source", "C");
    assert_eq!(fixture.build(&[]), "empty/C");
    fixture.write("source", "D");
    assert_eq!(fixture.build(&[]), "C/D");
}

/// The system does this when memory runs out.
#[cfg(target_os = "linux")]
#[test]
fn a_killed_warm_up_takes_its_compiler_with_it() {
    let fixture = WarmFixture::new("slow");
    assert_eq!(fixture.build(&[]), "clean/slow");
    let compiler = fixture.process("pid");
    let stat = std::fs::read_to_string(format!("/proc/{compiler}/stat")).unwrap();
    let parent = stat.rsplit(')').next().unwrap().split_whitespace().nth(1);
    let warm_up = nix::unistd::Pid::from_raw(parent.unwrap().parse().unwrap());
    nix::sys::signal::kill(warm_up, nix::sys::signal::Signal::SIGKILL).unwrap();
    fixture.wait_until("the compiler survived its warm-up", |_| !alive(compiler));
    fixture.write("source", "B");
    assert_eq!(fixture.build(&[]), "empty/B");
}

/// Build outputs that are large and different each time, until the warm-up is
/// caught while it writes one to the cache. It is stopped there, as when the
/// machine goes to sleep. Returns that output with its source.
#[cfg(target_os = "linux")]
fn stop_while_storing(fixture: &WarmFixture) -> (nix::unistd::Pid, String, String) {
    use nix::sys::signal::{kill, Signal};
    let root = fixture.root.path().canonicalize().unwrap();
    let scratch = fixture.home.path().join("cache/struo/cas/scratch");
    let writing = || {
        std::fs::read_dir(&scratch).is_ok_and(|mut files| {
            files.any(|file| file.is_ok_and(|file| file.metadata().is_ok_and(|m| m.len() > 0)))
        })
    };
    let warm_up = || {
        std::fs::read_dir("/proc").unwrap().find_map(|process| {
            let process = process.ok()?;
            let arguments = std::fs::read_to_string(process.path().join("cmdline")).ok()?;
            (arguments.contains("__warm-up") && arguments.contains(root.to_str()?))
                .then(|| process.file_name().to_str()?.parse().ok())?
                .map(nix::unistd::Pid::from_raw)
        })
    };
    for attempt in 0..20 {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let source = format!("large-random-{attempt}");
        fixture.write("source", &source);
        let value = fixture.build(&[]);
        let mut process = None;
        while !writing() && pending_stores(fixture) > 0 {
            assert!(std::time::Instant::now() < deadline, "nothing was stored");
            process = process.or_else(warm_up);
        }
        let Some(process) = process.or_else(warm_up) else {
            continue;
        };
        if kill(process, Signal::SIGSTOP).is_err() {
            continue;
        }
        fixture.wait_until("the warm-up never stopped", |_| {
            std::fs::read_to_string(format!("/proc/{process}/stat"))
                .map_or(true, |stat| stat.contains(") T ") || stat.contains(") Z "))
        });
        if writing() && pending_stores(fixture) == 1 {
            return (process, source, value);
        }
        let _ = kill(process, Signal::SIGCONT);
        fixture.wait_until("the warm-up never finished", warm_up_idle);
    }
    panic!("the warm-up was never caught while it stored an output");
}

#[cfg(target_os = "linux")]
fn pending_stores(fixture: &WarmFixture) -> usize {
    let stores = ".struo/local-execution-state/warm-up/stores";
    std::fs::read_dir(fixture.root.path().join(stores)).map_or(0, Iterator::count)
}

/// Build `source` and say whether that took the compiler.
#[cfg(target_os = "linux")]
fn rebuild(fixture: &WarmFixture, source: &str) -> (String, bool) {
    let _ = std::fs::remove_file(fixture.root.path().join("pid"));
    fixture.write("source", source);
    let value = fixture.build(&[]);
    (value, fixture.compiler().is_some())
}

#[cfg(target_os = "linux")]
fn warmed_fixture() -> WarmFixture {
    let fixture = WarmFixture::new("A");
    fixture.demand("0");
    fixture.build(&[]);
    fixture.wait_until("the warm-up never finished", warm_up_idle);
    fixture
}

#[cfg(target_os = "linux")]
#[test]
fn an_edit_while_an_output_is_stored_mixes_up_neither() {
    let fixture = warmed_fixture();
    let (warm_up, first_source, first) = stop_while_storing(&fixture);
    let (second, compiled) = rebuild(&fixture, "large-random-edited");
    assert!(compiled);
    nix::sys::signal::kill(warm_up, nix::sys::signal::Signal::SIGCONT).unwrap();
    fixture.wait_until("the warm-up never ended", |_| !alive(warm_up));
    assert_eq!(fixture.value().len(), second.len());
    assert!(
        fixture.value() == second,
        "the workspace has the new output"
    );

    assert!(
        rebuild(&fixture, "large-random-edited") == (second.clone(), false),
        "an unchanged build keeps the output"
    );
    fixture.wait_until("the output was never stored", |_| {
        pending_stores(&fixture) == 0
    });
    let (undone, compiled) = rebuild(&fixture, &first_source);
    assert!(
        compiled || undone == first,
        "the old key has other contents"
    );
    assert!(
        rebuild(&fixture, "large-random-edited") == (second, false),
        "the new key has other contents"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_store_that_was_killed_is_done_after_the_next_build() {
    let fixture = warmed_fixture();
    let (warm_up, source, value) = stop_while_storing(&fixture);
    nix::sys::signal::kill(warm_up, nix::sys::signal::Signal::SIGKILL).unwrap();
    fixture.wait_until("the warm-up never ended", |_| !alive(warm_up));

    assert!(
        rebuild(&fixture, &source) == (value.clone(), false),
        "an unchanged build keeps the output"
    );
    fixture.wait_until("the output was never stored", |_| {
        pending_stores(&fixture) == 0
    });
    assert!(rebuild(&fixture, "B").1);
    assert!(
        rebuild(&fixture, &source) == (value, false),
        "undoing the edit restores the output"
    );
}

/// A limit on the size of its files fails the writes of the warm-up like a full
/// disk does.
#[cfg(target_os = "linux")]
#[test]
fn an_output_that_does_not_fit_on_the_disk_is_built_again() {
    let fixture = warmed_fixture();
    let (warm_up, source, _) = stop_while_storing(&fixture);
    let limited = Command::new("prlimit")
        .args(["--pid", &warm_up.to_string(), "--fsize=4096"])
        .status()
        .unwrap();
    assert!(limited.success());
    nix::sys::signal::kill(warm_up, nix::sys::signal::Signal::SIGCONT).unwrap();
    fixture.wait_until("the warm-up never ended", |_| !alive(warm_up));
    assert_eq!(
        pending_stores(&fixture),
        0,
        "it would fail after every build"
    );
    let scratch = fixture.home.path().join("cache/struo/cas/scratch");
    assert_eq!(std::fs::read_dir(scratch).unwrap().count(), 0);

    assert!(rebuild(&fixture, "B").1);
    let (again, compiled) = rebuild(&fixture, &source);
    assert!(compiled && again.contains(&source));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn checkouts_fill_their_state_one_after_another() {
    let first = WarmFixture::new("slow");
    let mut second = WarmFixture::new("slow");
    second.home = tempfile::tempdir_in(first.home.path()).unwrap();
    let shared = first.home.path().join("cache");
    std::os::unix::fs::symlink(&shared, second.home.path().join("cache")).unwrap();
    first.demand("0");
    second.demand("0");
    first.build(&[]);
    first.wait_until("the warm-up never started", |_| first.compiler().is_some());
    second.build(&[]);
    // Longer than a warm-up waits before it starts its first command.
    std::thread::sleep(std::time::Duration::from_secs(4));
    assert!(second.compiler().is_none(), "two compilers ran at once");
    first.write("released", "");
    second.write("released", "");
    second.wait_until("the second never got its turn", warm_up_idle);
    second.write("source", "B");
    assert_eq!(second.build(&[]), "slow/B");
}
