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
fn rust_second_checkout_reuses_seeded_state_and_still_rejects_unstable_features() {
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

    // Portable CWD remapping on stable uses RUSTC_BOOTSTRAP=<crate> with
    // `-Z allow-features=`, so unstable `#![feature(...)]` gates must still fail.
    let version = Command::new("rustc").arg("--version").output().unwrap();
    if !String::from_utf8_lossy(&version.stdout).contains("nightly") {
        std::fs::write(
            second.path().join("src/lib.rs"),
            "#![feature(try_blocks)]\npub fn value() -> u32 { try { 33 }.unwrap_or(0) }\n",
        )
        .unwrap();
        let rejected = command(second.path(), home.path(), "cargo_demo_bin_demo")
            .output()
            .unwrap();
        assert!(
            !rejected.status.success(),
            "stable rustc must still reject #![feature(...)] under portable local state"
        );
    }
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

/// Edit `source` after a command has read it and before the command ends.
/// Returns what that build reported.
fn edit_source_during_build(root: &Path, home: &Path, state: &str, candidates: &str) -> Output {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    std::fs::write(root.join("fixture.star"), format!(r#"
def _impl(ctx):
    out = ctx["build_dir"] + "/value"
    depfile = ctx["build_dir"] + "/reads.d"
    run_action(
        argv = ["/bin/sh", "-c", 'cat source > "$1"; printf "value: source\\n" > "$2"; touch started; i=0; while [ ! -f release ] && [ "$i" -lt 500 ]; do sleep 0.01; i=$((i+1)); done; [ -f release ]', "sh", out, depfile],
        inputs = {candidates}, outputs = [out], create_dirs = [ctx["build_dir"]],
        local_state = {state},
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
    let output = edit_source_during_build(
        root.path(),
        home.path(),
        r#"local_execution_state("fixture.race.v1", ["compile"], "v1", 1024)"#,
        r#"["source"]"#,
    );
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
    for candidates in [r#"["source"]"#, r#"["unrelated"]"#] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let build = |expected: &str| {
            success(&command(root.path(), home.path(), "app").output().unwrap());
            assert_eq!(
                std::fs::read_to_string(root.path().join(".struo/out/app/value")).unwrap(),
                expected,
                "candidates {candidates}"
            );
        };
        success(&edit_source_during_build(
            root.path(),
            home.path(),
            "None",
            candidates,
        ));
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
