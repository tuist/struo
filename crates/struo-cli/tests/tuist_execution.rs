#![cfg(unix)]

use std::fmt::Write as _;
use std::path::Path;
use std::process::Output;

#[path = "support/tuist_execution.rs"]
mod tuist_execution;

const MODULE: &str = r#"
def _impl(ctx):
    intermediate = declare_output("intermediate.txt")
    result = declare_output("result")
    run_action(
        argv = ["/bin/sh", "-c", "test ! -e secret && test -d scratch && test ! -e prune/stale && cat \"$1\" > \"$2\"", "sh", "input.txt", intermediate],
        inputs = ["input.txt", "prune"],
        outputs = [intermediate],
        clean_paths = ["prune/stale"],
        create_dirs = ["scratch"],
        identifier = "prepare",
    )
    run_action(
        argv = ["/bin/sh", "-c", "mkdir -p \"$2/nested\" && tr a-z A-Z < \"$1\" > \"$2/nested/upper.txt\" && echo remote-log", "sh", intermediate, result],
        inputs = [intermediate],
        outputs = [result],
        identifier = "consume",
    )
    return {}

distributed = target_kind(
    verbs = [verb("build", ["default"])],
    impl = _impl,
)
"#;

const PARALLEL: &str = r#"
def _piece_impl(ctx):
    stem = ctx["attr"]["stem"]
    out = declare_output(stem + ".txt")
    run_action(
        argv = ["sh", "-c", "tr a-z A-Z < \"$1\" > \"$2\"", "sh", stem + ".in", out],
        inputs = [stem + ".in"],
        outputs = [out],
        identifier = stem,
    )
    return {}

piece = target_kind(
    attrs = [attr("stem", "string", required = True)],
    providers = ["piece"],
    verbs = [verb("build", ["default"])],
    impl = _piece_impl,
)

distributed = target_kind(
    deps = [dep("pieces", ["piece"])],
    verbs = [verb("build", ["default"])],
    impl = lambda ctx: {},
)
"#;

/// Independent targets, so their actions can run at the same time.
const PIECES: &str = r#"
load("modules/distributed.star", "piece")

distributed(name = "app", dependencies = {"pieces": ["./a", "./b", "./c"]})

piece(name = "a", stem = "a")

piece(name = "b", stem = "b")

piece(name = "c", stem = "c")
"#;

const ABSENT: &str = r#"
def _impl(ctx):
    directory = declare_output("tree")
    out = declare_output("tree/never.txt")
    run_action(
        argv = ["mkdir", "-p", directory],
        outputs = [directory, out],
        identifier = "absent",
    )
    return {}

distributed = target_kind(
    verbs = [verb("build", ["default"])],
    impl = _impl,
)
"#;

fn workspace(url: &str, module: &str, targets: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("modules")).unwrap();
    std::fs::write(root.path().join("modules/distributed.star"), module).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        if targets.is_empty() {
            manifest(url, tuist_execution::IMAGE)
        } else {
            manifest(url, tuist_execution::IMAGE).replace("distributed(name = \"app\")\n", targets)
        },
    )
    .unwrap();
    root
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(bytes))
}

fn manifest(url: &str, image: &str) -> String {
    let pin = if image.is_empty() {
        String::new()
    } else {
        format!("execution_image = \"{image}\"")
    };
    format!(
        r#"
load("modules/distributed.star", "distributed")

modules(paths = ["modules/*.star"])

use_infrastructure(
    cache = {{"provider": "tuist"}},
    execution = {{"provider": "tuist"}},
)

infrastructure(
    name = "tuist",
    kind = "tuist",
    url = "{url}",
    account = "acme",
    project = "app",
    {pin}
)

distributed(name = "app")
"#
    )
}

async fn build(root: &Path, home: &Path) -> Output {
    build_with(root, home, &[], &[]).await
}

async fn build_with(root: &Path, home: &Path, global: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .current_dir(root)
        .args(global)
        .args(["--format", "json", "build", "--remote", "app"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("TUIST_TOKEN", "test-token")
        .env("STRUO_CHANGE_TRACKER", "0")
        .envs(env.iter().copied());
    command.output().await.unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const LOGGED: &str = r#"
def _impl(ctx):
    out = declare_output("result.txt")
    run_action(
        argv = ["/bin/sh", "-c", "echo log; echo warning >&2; echo product > \"$1\"", "sh", out],
        outputs = [out],
    )
    return {}
distributed = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#;

#[tokio::test(flavor = "multi_thread")]
async fn remote_logs_and_file_share_one_download() {
    let server = tuist_execution::start().await;
    let root = workspace(&server.url, LOGGED, "");
    let home = tempfile::tempdir().unwrap();
    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let state = server.service.state.lock().await;
    assert_eq!(state.batch_reads.len(), 1, "{:?}", state.batch_reads);
    for content in ["log\n", "warning\n", "product\n"] {
        let hash = sha256(content.as_bytes());
        assert!(state.batch_reads[0]
            .iter()
            .any(|digest| digest.hash == hash));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_output_does_not_discard_remote_diagnostics() {
    let server = tuist_execution::start().await;
    let root = workspace(&server.url, LOGGED, "");
    server
        .service
        .state
        .lock()
        .await
        .faults
        .push_back(tuist_execution::Fault::LoseOutput);
    let home = tempfile::tempdir().unwrap();
    let output = build(root.path(), home.path()).await;
    assert!(!output.status.success());
    let state = server.service.state.lock().await;
    let logs = state.batch_reads.last().unwrap();
    assert_eq!(logs.len(), 2, "{:?}", state.batch_reads);
    assert!(logs
        .iter()
        .any(|digest| digest.hash == sha256(b"warning\n")));
    assert!(logs.iter().any(|digest| digest.hash == sha256(b"log\n")));
}

#[tokio::test(flavor = "multi_thread")]
async fn many_remote_output_files_are_verified_and_downloaded_in_bounded_batches() {
    let server = tuist_execution::start().await;
    let root = workspace(
        &server.url,
        r#"
def _impl(ctx):
    out = declare_output("result")
    run_action(
        argv = ["/bin/sh", "-c", "mkdir -p \"$1\"; for i in $(seq 1 130); do printf 'result-%s' \"$i\" > \"$1/$i\"; done; cp \"$1/1\" \"$1/duplicate\"; : > \"$1/empty\"", "sh", out],
        outputs = [out],
    )
    return {}
distributed = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#,
        "",
    );
    let home = tempfile::tempdir().unwrap();
    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let result = record["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .find(|path| path.ends_with("/result"))
        .unwrap();
    for index in 1..=130 {
        assert_eq!(
            std::fs::read_to_string(root.path().join(result).join(index.to_string())).unwrap(),
            format!("result-{index}")
        );
    }
    assert_eq!(
        std::fs::read(root.path().join(result).join("duplicate")).unwrap(),
        b"result-1"
    );
    assert!(std::fs::read(root.path().join(result).join("empty"))
        .unwrap()
        .is_empty());
    let state = server.service.state.lock().await;
    assert!(state.batch_reads.iter().all(|batch| batch.len() <= 128));
    assert!(
        state.batch_reads.len() < 15,
        "one RPC per file: {} reads",
        state.batch_reads.len()
    );
}

/// Three actions that each read the previous one's output, the second of which
/// writes a directory and ends with `last`.
fn chain(last: &str) -> String {
    r#"
def _impl(ctx):
    first = declare_output("first.txt")
    tree = declare_output("tree")
    result = declare_output("result.txt")
    run_action(argv = ["/bin/sh", "-c", "cat input.txt > \"$1\"; echo first >> \"$1\"", "sh", first], inputs = ["input.txt"], outputs = [first], identifier = "first")
    run_action(argv = ["/bin/sh", "-c", "mkdir -p \"$2/nested\"; cat \"$1\" > \"$2/nested/file\"; echo second >> \"$2/nested/file\"; LAST", "sh", first, tree], inputs = [first], outputs = [tree], identifier = "second")
    run_action(argv = ["/bin/sh", "-c", "cat \"$1/nested/file\" > \"$2\"", "sh", tree, result], inputs = [tree], outputs = [result], identifier = "third", depends_on_prior_actions = False)
    return {}
distributed = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#
    .replace("LAST", last)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_action_runs_while_the_outputs_it_reads_are_downloading() {
    let server = tuist_execution::start().await;
    let root = workspace(&server.url, &chain("true"), "");
    std::fs::write(root.path().join("input.txt"), b"input\n").unwrap();
    let home = tempfile::tempdir().unwrap();
    server.service.state.lock().await.reads_wait_for = 2;

    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let result = record["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .find(|path| path.ends_with("/result.txt"))
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.path().join(result)).unwrap(),
        "input\nfirst\nsecond\n"
    );
    let state = server.service.state.lock().await;
    assert_eq!(state.executed.len(), 3, "each action runs once");
    assert_eq!(state.over_limit, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_action_that_fails_ahead_of_the_build_runs_once_and_stops_it() {
    let server = tuist_execution::start().await;
    let root = workspace(&server.url, &chain("echo broken >&2; exit 3"), "");
    std::fs::write(root.path().join("input.txt"), b"input\n").unwrap();
    let home = tempfile::tempdir().unwrap();
    server.service.state.lock().await.reads_wait_for = 2;

    let output = build(root.path(), home.path()).await;
    assert!(!output.status.success());
    assert!(stderr(&output).contains("broken"), "{}", stderr(&output));
    assert_eq!(server.service.state.lock().await.executed.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn graph_actions_run_on_the_tuist_execution_service_and_restore_from_its_cache() {
    let server = tuist_execution::start_with(None, 4, true, true).await;
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("modules")).unwrap();
    std::fs::write(root.path().join("modules/distributed.star"), MODULE).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        manifest(&server.url, tuist_execution::IMAGE),
    )
    .unwrap();
    std::fs::write(root.path().join("input.txt"), b"asymmetric Input").unwrap();
    std::fs::write(root.path().join("secret"), b"undeclared").unwrap();
    std::fs::create_dir(root.path().join("prune")).unwrap();
    std::fs::write(root.path().join("prune/stale"), b"host copy").unwrap();
    // The first action runs, then its operation is lost: Struo must submit it
    // again rather than fail or run it locally.
    server
        .service
        .state
        .lock()
        .await
        .faults
        .push_back(tuist_execution::Fault::Lose);

    let first = build(root.path(), home.path()).await;
    assert!(first.status.success(), "{}", stderr(&first));
    let record: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    let result = record["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .find(|path| path.ends_with("/result"))
        .expect("result directory is reported");
    assert_eq!(
        std::fs::read_to_string(root.path().join(result).join("nested/upper.txt")).unwrap(),
        "ASYMMETRIC INPUT"
    );
    assert_eq!(
        std::fs::read(root.path().join("prune/stale")).unwrap(),
        b"host copy"
    );
    assert!(
        !root.path().join("scratch").exists(),
        "setup stays on the worker"
    );
    {
        let state = server.service.state.lock().await;
        assert_eq!(
            state.executed.len(),
            3,
            "the lost action is submitted once more"
        );
        assert_eq!(state.executed[0], state.executed[1]);
        for platform in &state.platforms {
            assert_eq!(
                platform,
                &[
                    ("Arch".to_string(), "amd64".to_string()),
                    ("OSFamily".into(), "Linux".into()),
                    ("tuist-image".into(), tuist_execution::IMAGE.into()),
                ]
            );
        }
    }

    std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
    std::fs::remove_dir_all(home.path().join("cache")).unwrap();
    let second = build(root.path(), home.path()).await;
    assert!(second.status.success(), "{}", stderr(&second));
    assert_eq!(
        server.service.state.lock().await.executed.len(),
        3,
        "a clean checkout restores both actions from the project cache"
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join(result).join("nested/upper.txt")).unwrap(),
        "ASYMMETRIC INPUT"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dangling_workspace_output_links_survive_execution_and_cache_restore() {
    let server = tuist_execution::start().await;
    let root = workspace(
        &server.url,
        r#"
def _impl(ctx):
    out = declare_output("tree")
    run_action(
        argv = ["/bin/sh", "-c", "set -e; mkdir -p \"$1\"; printf payload > \"$1/file\"; p=\"${1#\"$PWD\"/}\"; up=; while [ \"$p\" != . ] && [ \"$p\" != / ]; do up=../$up; p=$(dirname \"$p\"); done; test \"$p\" = .; ln -s \"${up}assets/missing\" \"$1/link\"", "sh", out],
        outputs = [out],
        identifier = "links",
    )
    return {}

distributed = target_kind(
    verbs = [verb("build", ["default"])],
    impl = _impl,
)
"#,
        "",
    );
    let home = tempfile::tempdir().unwrap();
    let mut target = None;
    for cold_client in [false, true] {
        if cold_client {
            std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
            std::fs::remove_dir_all(home.path().join("cache")).unwrap();
        }
        let output = build(root.path(), home.path()).await;
        assert!(output.status.success(), "{}", stderr(&output));
        let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let out = record["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(serde_json::Value::as_str)
            .find(|path| path.ends_with("/tree"))
            .unwrap();
        let directory = root.path().join(out);
        assert_eq!(std::fs::read(directory.join("file")).unwrap(), b"payload");
        let link = std::fs::read_link(directory.join("link")).unwrap();
        assert!(!link.is_absolute());
        assert!(!directory.join("link").exists());
        if let Some(target) = &target {
            assert_eq!(&link, target, "cache preserves the exact link bytes");
        }
        target = Some(link);
        assert_eq!(server.service.state.lock().await.executed.len(), 1);
    }

    std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
    std::fs::remove_dir_all(home.path().join("cache")).unwrap();
    std::fs::create_dir(root.path().join("assets")).unwrap();
    std::fs::write(root.path().join("assets/missing"), b"coordinator only").unwrap();
    let output = build(root.path(), home.path()).await;
    assert!(
        !output.status.success(),
        "remote outputs must not capture coordinator data"
    );
    assert_eq!(
        std::fs::read(root.path().join("assets/missing")).unwrap(),
        b"coordinator only"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_image_must_match_and_an_unpinned_one_follows_the_service() {
    let server = tuist_execution::start().await;
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("modules")).unwrap();
    std::fs::write(root.path().join("modules/distributed.star"), MODULE).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        manifest(&server.url, "sha-stale"),
    )
    .unwrap();
    std::fs::write(root.path().join("input.txt"), b"input").unwrap();
    std::fs::create_dir(root.path().join("prune")).unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("execution_image `sha-stale` does not match the image `sha-test`"),
        "{}",
        stderr(&output)
    );
    assert!(server.service.state.lock().await.executed.is_empty());

    std::fs::write(root.path().join("struo.star"), manifest(&server.url, "")).unwrap();
    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let state = server.service.state.lock().await;
    assert!(!state.executed.is_empty());
    assert!(state.platforms.iter().all(|platform| platform.contains(&(
        "tuist-image".to_string(),
        tuist_execution::IMAGE.to_string()
    ))));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_execution_endpoint_override_replaces_an_unreachable_advertised_one() {
    let server = tuist_execution::start_with(None, 4, false, false).await;
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("modules")).unwrap();
    std::fs::write(root.path().join("modules/distributed.star"), MODULE).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        manifest(&server.url, tuist_execution::IMAGE),
    )
    .unwrap();
    std::fs::write(root.path().join("input.txt"), b"input").unwrap();
    std::fs::create_dir(root.path().join("prune")).unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(
        !output.status.success(),
        "the advertised endpoint is unreachable"
    );
    assert!(server.service.state.lock().await.executed.is_empty());

    let output = build_with(
        root.path(),
        home.path(),
        &[],
        &[("TUIST_EXECUTION_ENDPOINT", &server.grpc)],
    )
    .await;
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!server.service.state.lock().await.executed.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn redirected_streams_and_outputs_outside_cwd_are_restored_and_cached() {
    use std::os::unix::fs::PermissionsExt as _;

    let server = tuist_execution::start().await;
    let root = workspace(
        &server.url,
        r#"
def _impl(ctx):
    logs = declare_output("logs")
    out = declare_output("logs/stdout 'quoted'.txt")
    err = declare_output("logs/stderr.txt")
    merged = declare_output("logs/merged.txt")
    result = declare_output("result.txt")
    run_action(
        argv = ["/bin/sh", "-c", "cat input.txt > \"$1\"; printf '%s' \"$2\"; printf diagnostic >&2; exit 23", "sh", execution_path(result), "literal $HOME; $(touch injected)"],
        inputs = ["nested work/input.txt"],
        outputs = [result, logs, out, err],
        stdout = out,
        stderr = err,
        cwd = "nested work",
        success_exit_codes = [23],
        identifier = "separate",
    )
    run_action(
        argv = ["/bin/sh", "-c", "printf first >&2; printf second"],
        outputs = [merged],
        stdout = merged,
        stderr = merged,
        cwd = "empty work",
        create_dirs = ["empty work"],
        identifier = "merged",
    )
    return {}

distributed = target_kind(
    tools = [tool("sh", executables = ["sh"])],
    verbs = [verb("build", ["default"])],
    impl = _impl,
)
"#,
        "",
    );
    let home = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("mise.toml"), "[tools]\n").unwrap();
    let mise = home.path().join(format!(
        ".local/share/struo/tools/mise/{}/mise",
        struo_core::MANAGED_MISE_VERSION
    ));
    std::fs::create_dir_all(mise.parent().unwrap()).unwrap();
    std::fs::write(
        &mise,
        "#!/bin/sh\ncase \"$1\" in\nwhich) printf /bin/sh;;\nexec) exit 97;;\n*) exit 0;;\nesac\n",
    )
    .unwrap();
    std::fs::set_permissions(&mise, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir(root.path().join("nested work")).unwrap();
    std::fs::write(
        root.path().join("nested work/input.txt"),
        "from working directory",
    )
    .unwrap();

    for cold_client in [false, true] {
        if cold_client {
            std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
            std::fs::remove_dir_all(home.path().join("cache")).unwrap();
        }
        let output = build(root.path(), home.path()).await;
        assert!(output.status.success(), "{}", stderr(&output));
        let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let outputs = record["outputs"].as_array().unwrap();
        for (suffix, expected) in [
            ("/result.txt", "from working directory"),
            ("/stdout 'quoted'.txt", "literal $HOME; $(touch injected)"),
            ("/stderr.txt", "diagnostic"),
            ("/merged.txt", "firstsecond"),
        ] {
            let path = outputs
                .iter()
                .filter_map(serde_json::Value::as_str)
                .find(|path| path.ends_with(suffix))
                .expect("declared output is reported");
            assert_eq!(
                std::fs::read_to_string(root.path().join(path)).unwrap(),
                expected
            );
        }
        assert_eq!(server.service.state.lock().await.executed.len(), 2);
        assert!(
            !root.path().join("empty work").exists(),
            "setup stays remote"
        );
    }

    let module = root.path().join("modules/distributed.star");
    let source = std::fs::read_to_string(&module).unwrap();
    std::fs::write(
        &module,
        source.replace("success_exit_codes = [23]", "success_exit_codes = [0]"),
    )
    .unwrap();
    std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
    let failed = build(root.path(), home.path()).await;
    assert!(!failed.status.success());
    assert!(stderr(&failed).contains("23"), "{}", stderr(&failed));
    let diagnostic = walkdir::WalkDir::new(root.path().join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_name() == "stderr.txt")
        .expect("failed command diagnostics are restored");
    assert_eq!(
        std::fs::read_to_string(diagnostic.path()).unwrap(),
        "diagnostic"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn parallel_actions_respect_the_advertised_concurrency_and_upload_only_changed_inputs() {
    let server = tuist_execution::start_with(None, 1, false, true).await;
    let root = workspace(&server.url, PARALLEL, PIECES);
    let home = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        std::fs::write(
            root.path().join(format!("{name}.in")),
            format!("input {name}"),
        )
        .unwrap();
    }
    // A full queue is backpressure: Struo waits for room instead of failing.
    server.service.state.lock().await.refuse_queue = 2;

    let first = build(root.path(), home.path()).await;
    assert!(first.status.success(), "{}", stderr(&first));
    {
        let state = server.service.state.lock().await;
        assert_eq!(state.executed.len(), 3);
        assert_eq!(state.over_limit, 0, "Struo never exceeds max_concurrency");
        assert_eq!(state.max_in_flight, 1);
        assert_eq!(
            state.executed[0][0], "sh",
            "a bare program resolves on the worker PATH"
        );
    }

    let uploaded = server.service.state.lock().await.uploads.len();
    std::fs::write(root.path().join("b.in"), b"changed b").unwrap();
    let second = build(root.path(), home.path()).await;
    assert!(second.status.success(), "{}", stderr(&second));
    let state = server.service.state.lock().await;
    assert_eq!(
        state.executed.len(),
        4,
        "only the changed action runs again: {:?}",
        state.executed
    );
    let fresh = &state.uploads[uploaded..];
    assert!(fresh.contains(&sha256(b"changed b")));
    for unchanged in [b"input a".as_slice(), b"input c", b"input b"] {
        assert!(
            !fresh.contains(&sha256(unchanged)),
            "{} is uploaded again",
            String::from_utf8_lossy(unchanged)
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn more_remote_actions_run_at_once_than_the_host_capture_budget_holds() {
    // The host's capture budget fits eight hosted actions; Tuist results come
    // back as digests, so it must not cap remote work below the account.
    let stems = (0..10).map(|index| format!("p{index}")).collect::<Vec<_>>();
    let mut pieces = format!(
        "load('modules/distributed.star', 'piece')\ndistributed(name = 'app', dependencies = {{'pieces': [{}]}})\n",
        stems
            .iter()
            .map(|stem| format!("\"./{stem}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for stem in &stems {
        writeln!(pieces, "piece(name = '{stem}', stem = '{stem}')").unwrap();
    }
    let server = tuist_execution::start_with(None, stems.len(), false, true).await;
    let module = PARALLEL.replace("\"tr a-z", "\"sleep 2; tr a-z");
    let root = workspace(&server.url, &module, &pieces);
    let home = tempfile::tempdir().unwrap();
    for stem in &stems {
        std::fs::write(root.path().join(format!("{stem}.in")), stem).unwrap();
    }

    let output = build_with(root.path(), home.path(), &["--cpu-limit", "1"], &[]).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let state = server.service.state.lock().await;
    assert_eq!(state.executed.len(), stems.len());
    assert_eq!(state.over_limit, 0, "Struo never exceeds max_concurrency");
    assert_eq!(state.max_in_flight, stems.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_actions_use_the_advertised_concurrency_not_local_cpu_slots() {
    let server = tuist_execution::start_with(None, 3, false, true).await;
    let module = PARALLEL.replace("\"tr a-z", "\"sleep 1; tr a-z").replace(
        "identifier = stem,",
        "identifier = stem,\n        resources = {\"cpu_slots\": 8} if stem == \"a\" else {},",
    );
    let root = workspace(&server.url, &module, PIECES);
    let home = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        std::fs::write(root.path().join(format!("{name}.in")), name).unwrap();
    }

    let output = build_with(root.path(), home.path(), &["--cpu-limit", "1"], &[]).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let state = server.service.state.lock().await;
    assert_eq!(state.executed.len(), 3);
    assert_eq!(state.over_limit, 0, "Struo never exceeds max_concurrency");
    assert_eq!(
        state.max_in_flight, 3,
        "one local CPU slot must not serialize remote actions"
    );
    let memory = |platform: &Vec<(String, String)>| {
        platform
            .iter()
            .find(|(name, _)| name == "tuist-memory-gb")
            .map(|(_, value)| value.clone())
    };
    let mut sizes = state.platforms.iter().map(memory).collect::<Vec<_>>();
    sizes.sort();
    assert_eq!(
        sizes,
        [None, None, Some("8".to_string())],
        "eight declared CPU slots get the largest VM three concurrent default VMs hold"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_stream_reattaches_and_an_evicted_input_is_uploaded_again() {
    let server = tuist_execution::start().await;
    let root = workspace(&server.url, MODULE, "");
    let home = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.txt"), b"asymmetric Input").unwrap();
    std::fs::create_dir(root.path().join("prune")).unwrap();
    server
        .service
        .state
        .lock()
        .await
        .faults
        .extend([tuist_execution::Fault::Evict, tuist_execution::Fault::Break]);

    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let state = server.service.state.lock().await;
    assert_eq!(
        state.executed.len(),
        2,
        "a reattached action is not submitted again"
    );
    assert_eq!(
        state
            .uploads
            .iter()
            .filter(|hash| **hash == sha256(b"asymmetric Input"))
            .count(),
        2,
        "the evicted input is uploaded once more"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_output_evicted_before_its_consumer_runs_is_uploaded_from_this_machine() {
    // The first action's operation completes through a reattached stream, so
    // the eviction meets the second one, whose input only the worker uploaded.
    let (server, root) =
        faulted([tuist_execution::Fault::Break, tuist_execution::Fault::Evict]).await;
    let home = tempfile::tempdir().unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let result = record["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .find(|path| path.ends_with("/result"))
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.path().join(result).join("nested/upper.txt")).unwrap(),
        "ASYMMETRIC INPUT"
    );
    assert_eq!(server.service.state.lock().await.executed.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_build_publishes_the_actions_that_succeeded() {
    let server = tuist_execution::start().await;
    let failing = MODULE.replace("&& echo remote-log", "&& exit 3");
    let root = workspace(&server.url, &failing, "");
    std::fs::write(root.path().join("input.txt"), b"asymmetric Input").unwrap();
    std::fs::create_dir(root.path().join("prune")).unwrap();
    let home = tempfile::tempdir().unwrap();
    assert!(!build(root.path(), home.path()).await.status.success());

    // Another machine with nothing local reuses the action that succeeded.
    std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(!build(root.path(), elsewhere.path()).await.status.success());
    let state = server.service.state.lock().await;
    let ran = |needle: &str| {
        state
            .executed
            .iter()
            .filter(|argv| argv.iter().any(|argument| argument.contains(needle)))
            .count()
    };
    assert_eq!((ran("scratch"), ran("exit 3")), (1, 2));
}

/// A workspace for `MODULE` whose first action hits `faults` in order.
async fn faulted(
    faults: impl IntoIterator<Item = tuist_execution::Fault>,
) -> (tuist_execution::Server, tempfile::TempDir) {
    let server = tuist_execution::start().await;
    let root = workspace(&server.url, MODULE, "");
    std::fs::write(root.path().join("input.txt"), b"asymmetric Input").unwrap();
    std::fs::create_dir(root.path().join("prune")).unwrap();
    server.service.state.lock().await.faults.extend(faults);
    (server, root)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_credential_rejected_on_an_open_stream_is_refreshed_and_the_operation_reattached() {
    let (server, root) = faulted([tuist_execution::Fault::RejectToken]).await;
    let home = tempfile::tempdir().unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let state = server.service.state.lock().await;
    assert_eq!(
        state.executed.len(),
        2,
        "the accepted action is not submitted again"
    );
    assert_eq!(state.waits, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_worker_is_resubmitted_and_a_busy_gateway_is_waited_out() {
    let (server, root) = faulted([
        tuist_execution::Fault::WorkerFailure,
        tuist_execution::Fault::Break,
    ])
    .await;
    server.service.state.lock().await.busy_waits = 2;
    let home = tempfile::tempdir().unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let state = server.service.state.lock().await;
    assert_eq!(state.executed.len(), 2);
    assert_eq!(state.waits, 3, "two busy answers, then the reattach");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operation_lost_on_every_submission_fails_without_uploading_again() {
    let (server, root) = faulted([
        tuist_execution::Fault::Lose,
        tuist_execution::Fault::Lose,
        tuist_execution::Fault::Lose,
    ])
    .await;
    let home = tempfile::tempdir().unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("lost the operation"),
        "{}",
        stderr(&output)
    );
    let state = server.service.state.lock().await;
    assert_eq!(state.executed.len(), 3);
    assert_eq!(
        state
            .uploads
            .iter()
            .filter(|hash| **hash == sha256(b"asymmetric Input"))
            .count(),
        1,
        "a lost operation is not missing inputs"
    );
}

/// `copy_path` runs on this machine even with `--remote`.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn an_output_made_here_is_made_again_when_the_cache_that_holds_it_is_down() {
    const COPIES: &str = r#"
def _impl(ctx):
    out = declare_output("value")
    source = ctx["attr"].get("source")
    copy_path(source if source else ctx["deps"][0]["value"], out)
    return {"value": out}

distributed = target_kind(
    attrs = [attr("source", "string")],
    deps = [dep("deps", ["copy"])],
    providers = ["copy"],
    verbs = [verb("build", ["default"])],
    impl = _impl,
)
"#;
    let server = tuist_execution::start().await;
    let checkout = || {
        let root = workspace(
            &server.url,
            COPIES,
            r#"
distributed(name = "made", source = "src/made")
distributed(name = "beside", source = "src/beside", deps = ["made"])
distributed(name = "app", deps = ["made"])
"#,
        );
        // The file watcher starts over when an entry of the root changes.
        std::fs::create_dir(root.path().join("src")).unwrap();
        std::fs::write(root.path().join("src/made"), "made").unwrap();
        std::fs::write(root.path().join("src/beside"), "one").unwrap();
        (root, tempfile::tempdir().unwrap())
    };
    let build = async |root: &Path, home: &Path, target: &str| {
        let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root)
            .args(["build", "--remote", target])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home)
            .env("XDG_RUNTIME_DIR", home)
            .env("TUIST_TOKEN", "test-token")
            .env("STRUO_CHANGE_TRACKER", "1")
            .output()
            .await
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
    };
    let (first, first_home) = checkout();
    build(first.path(), first_home.path(), "beside").await;

    // Nothing here reads what `made` produced, so it stays in the cache.
    let (root, home) = checkout();
    for edit in ["two", "three"] {
        std::fs::write(root.path().join("src/beside"), edit).unwrap();
        build(root.path(), home.path(), "beside").await;
    }
    let value = |target: &str| {
        let directory = root.path().join(".struo/out").join(target);
        let configuration = std::fs::read_dir(directory).ok()?.next()?.unwrap();
        std::fs::read_to_string(configuration.path().join("value")).ok()
    };
    assert_eq!(value("beside").as_deref(), Some("three"));
    assert_eq!(value("made"), None, "an unread output was downloaded");

    server.service.state.lock().await.reads_unavailable = true;
    build(root.path(), home.path(), "app").await;
    assert_eq!(value("app").as_deref(), Some("made"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_output_larger_than_the_budget_is_refused_before_it_is_downloaded() {
    let (_server, root) = faulted([tuist_execution::Fault::Oversize]).await;
    let home = tempfile::tempdir().unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("output bytes limit"),
        "{}",
        stderr(&output)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_timed_out_action_fails_as_a_timeout() {
    let server = tuist_execution::start().await;
    let root = workspace(&server.url, PARALLEL, PIECES);
    let home = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        std::fs::write(
            root.path().join(format!("{name}.in")),
            format!("input {name}"),
        )
        .unwrap();
    }
    server
        .service
        .state
        .lock()
        .await
        .faults
        .push_back(tuist_execution::Fault::TimeOut);

    let output = build(root.path(), home.path()).await;
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("exceeded its timeout"),
        "{}",
        stderr(&output)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_declared_output_the_worker_did_not_produce_fails_the_action() {
    let server = tuist_execution::start().await;
    let root = workspace(&server.url, ABSENT, "");
    let home = tempfile::tempdir().unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("was not produced"),
        "{}",
        stderr(&output)
    );
}

fn worker_image() -> String {
    std::env::var("STRUO_TUIST_WORKER_IMAGE").expect(
        "set STRUO_TUIST_WORKER_IMAGE to a linux/amd64 image with /bin/sh, cat, tr and mkdir",
    )
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires Docker and STRUO_TUIST_WORKER_IMAGE"]
async fn graph_actions_run_in_a_simulated_linux_tuist_worker() {
    let server = tuist_execution::start_with(Some(worker_image()), 4, false, true).await;
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("modules")).unwrap();
    std::fs::write(root.path().join("modules/distributed.star"), MODULE).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        manifest(&server.url, tuist_execution::IMAGE),
    )
    .unwrap();
    std::fs::write(root.path().join("input.txt"), b"asymmetric Input").unwrap();
    std::fs::write(root.path().join("secret"), b"undeclared").unwrap();
    std::fs::create_dir(root.path().join("prune")).unwrap();
    std::fs::write(root.path().join("prune/stale"), b"host copy").unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let result = record["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .find(|path| path.ends_with("/result"))
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.path().join(result).join("nested/upper.txt")).unwrap(),
        "ASYMMETRIC INPUT"
    );
    assert_eq!(server.service.state.lock().await.executed.len(), 2);
}

const WAITS_FOR_A_WORKER: &str = r#"
def _piece(ctx):
    out = declare_output("result.txt")
    run_action(
        argv = ["/bin/sh", "-c", "cat input.txt > \"$1\"; echo $2 >> \"$1\"; until test -e \"$3\"; do sleep 0.02; done", "sh", out, ctx["attr"]["stem"], ctx["attr"]["go"]],
        inputs = ["input.txt"],
        outputs = [out],
    )
    return {"path": out}

def _impl(ctx):
    out = declare_output("all.txt")
    pieces = [dep["path"] for dep in ctx["deps"]]
    run_action(argv = ["/bin/sh", "-c", "cat \"$2\" \"$3\" > \"$1\"", "sh", out] + pieces, inputs = pieces, outputs = [out])
    return {}

piece = target_kind(
    attrs = [attr("stem", "string"), attr("go", "string")],
    providers = ["piece"],
    verbs = [verb("build", ["default"])],
    impl = _piece,
)

distributed = target_kind(
    deps = [dep("deps", ["piece"])],
    verbs = [verb("build", ["default"])],
    impl = _impl,
)
"#;

/// An action waits for a free worker with its key already computed, and sends
/// its sources only when one is free.
#[tokio::test(flavor = "multi_thread")]
async fn a_source_saved_while_an_action_waits_for_a_worker_stays_out_of_the_cache() {
    let server = tuist_execution::start_with(None, 1, false, true).await;
    let signals = tempfile::tempdir().unwrap();
    let go = signals.path().join("go");
    let checkout = || {
        let targets = ["a", "b"]
            .map(|stem| format!("piece(name = {stem:?}, stem = {stem:?}, go = {go:?})\n"))
            .concat();
        let root = workspace(
            &server.url,
            WAITS_FOR_A_WORKER,
            &format!(
                "load(\"modules/distributed.star\", \"piece\")\ndistributed(name = \"app\", deps = [\"./a\", \"./b\"])\n{targets}"
            ),
        );
        std::fs::write(root.path().join("input.txt"), "before\n").unwrap();
        root
    };
    let built = |root: &Path, output: &Output| {
        assert!(output.status.success(), "{}", stderr(output));
        let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let path = record["outputs"][0].as_str().unwrap();
        std::fs::read_to_string(root.join(path)).unwrap()
    };

    let first = checkout();
    let home = tempfile::tempdir().unwrap();
    let edit = async {
        while server
            .service
            .state
            .lock()
            .await
            .execution_policies
            .is_empty()
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        // Long enough for the other action to compute its key and wait.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        std::fs::write(first.path().join("input.txt"), "after\n").unwrap();
        std::fs::write(&go, "").unwrap();
    };
    let (output, ()) = tokio::join!(build(first.path(), home.path()), edit);
    let mixed = built(first.path(), &output);
    assert!(
        mixed.contains("before") && mixed.contains("after"),
        "the edit reached only the action that waited: {mixed}"
    );

    let second = checkout();
    let home = tempfile::tempdir().unwrap();
    let output = build(second.path(), home.path()).await;
    assert_eq!(built(second.path(), &output), "before\na\nbefore\nb\n");
}

/// One graph whose middle step needs macOS and whose last step reads what
/// both systems wrote.
const PLATFORMS: &str = r#"
genrule(name = "source", srcs = ["input.txt"], outs = ["source.txt"], cmd = "cat $< > $@; echo linux >> $@")

genrule(
    name = "mac",
    srcs = ["source"],
    outs = ["mac.txt"],
    cmd = "cat $(location source) > $@; echo mac >> $@",
    exec_properties = {"OSFamily": "Darwin", "tuist-xcode-version": "27.2"},
)

genrule(name = "app", srcs = ["source", "mac"], outs = ["report.txt"], cmd = "cat $(location source) $(location mac) > $@")
"#;

#[tokio::test(flavor = "multi_thread")]
async fn each_target_runs_on_the_platform_its_exec_properties_ask_for() {
    let server = tuist_execution::start().await;
    let root = workspace(&server.url, MODULE, PLATFORMS);
    let home = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.txt"), b"input\n").unwrap();

    let output = build(root.path(), home.path()).await;
    assert!(output.status.success(), "{}", stderr(&output));
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let report = record["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .find(|path| path.ends_with("/report.txt"))
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.path().join(report)).unwrap(),
        "input\nlinux\ninput\nlinux\nmac\n"
    );
    let property = |name: &str, value: &str| (name.to_string(), value.to_string());
    let linux = vec![
        property("Arch", "amd64"),
        property("OSFamily", "Linux"),
        property("tuist-image", tuist_execution::IMAGE),
    ];
    let macos = vec![
        property("Arch", "arm64"),
        property("OSFamily", "Darwin"),
        property("tuist-xcode-version", "27.2"),
    ];
    let state = server.service.state.lock().await;
    assert_eq!(state.platforms, [linux.clone(), macos, linux]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_for_another_platform_never_runs_on_this_machine() {
    let root = workspace(
        "http://127.0.0.1:1",
        MODULE,
        r#"genrule(name = "app", outs = ["out"], cmd = "echo ran > $@", exec_properties = {"OSFamily": "plan9"})"#,
    );
    let home = tempfile::tempdir().unwrap();
    let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root.path())
        .args(["build", "app"])
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .await
        .unwrap();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("target `app` runs on plan9/"),
        "{}",
        stderr(&output)
    );
}
