#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

#[allow(dead_code)]
#[path = "support/tuist_execution.rs"]
mod remote_cache;

const MODULE: &str = r#"
def _seed(ctx):
    state = json_decode(ctx["attr"]["state"])
    return {
        "roots": ["./selection"],
        "deferred": [defer_graph(key = "seed", after = [], implementation = "swift_package_resolution_round", promises = {"selection": "swift_package_metadata"}, args = state)],
    }

def _project(ctx):
    output = declare_output("selection.json")
    copy_path(ctx["deps"][0]["metadata"], output)
    return {}

swiftpm_fixture_project = target_kind(attrs = [attr("state", "string", required = True)], deps = [dep("deps", ["swift_package_metadata"])], verbs = [verb("build", ["default"])], resolver = _seed, impl = _project)
"#;

fn run_git(repository: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(repository)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn immutable_swift_package_sources_restore_in_an_independent_checkout_from_remote_cache() {
    let server = remote_cache::start().await;
    let origin = tempfile::tempdir().unwrap();
    let repository = origin.path().join("Library");
    std::fs::create_dir(&repository).unwrap();
    run_git(&repository, &["init", "-q"]);
    run_git(&repository, &["config", "user.name", "Fixture"]);
    run_git(
        &repository,
        &["config", "user.email", "fixture@example.invalid"],
    );
    std::fs::write(
        repository.join("Package.swift"),
        "// immutable selected package\n",
    )
    .unwrap();
    run_git(&repository, &["add", "."]);
    run_git(&repository, &["commit", "-qm", "fixture"]);
    let revision = run_git(&repository, &["rev-parse", "HEAD"]);
    let configure = |workspace: &Path, remote: bool, marker: &str| {
        std::fs::create_dir(workspace.join("modules")).unwrap();
        std::fs::write(workspace.join("modules/consumer.star"), r#"
def _consume(ctx):
    source = ctx["deps"][0]["metadata"] + "/Package.swift"
    output = declare_output("consumed.txt")
    run_action(argv = ["/bin/sh", "-c", "cat \"$1\" \"$2\"", "sh", source, "marker.txt"], inputs = [source, "marker.txt"], outputs = [output], stdout = output, cacheable = False)
    return {}
selected_source_consumer = target_kind(deps = [dep("deps", ["swift_package_metadata"])], verbs = [verb("build", ["default"])], impl = _consume)
"#).unwrap();
        std::fs::write(workspace.join("marker.txt"), marker).unwrap();
        let infrastructure = if remote {
            format!(
                r"
use_infrastructure(cache = {{'provider': 'tuist'}})
infrastructure(name = 'tuist', kind = 'tuist', url = {:?}, account = 'test', project = 'swiftpm')
",
                server.url
            )
        } else {
            String::new()
        };
        std::fs::write(workspace.join("struo.star"), format!(r"load('modules/consumer.star', 'selected_source_consumer')
modules(paths = ['modules/*.star'])
selected_source_consumer(name = 'consumer', deps = ['./source'])
swift_package_metadata(name = 'source', operation = 'source', location = {}, revision = {revision:?})
{infrastructure}", serde_json::to_string(repository.to_str().unwrap()).unwrap())).unwrap();
    };
    let build = |workspace: &Path, home: &Path, remote: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .args([
                "-C",
                workspace.to_str().unwrap(),
                "--format",
                "json",
                "build",
                "consumer",
            ])
            .env("HOME", home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env(
                "STRUO_CACHE_PROVIDER",
                if remote { "tuist" } else { "local" },
            )
            .env_remove("TUIST_TOKEN");
        if remote {
            command
                .env("TUIST_TOKEN", "fixture-token")
                .env("TUIST_CACHE_ENDPOINT", &server.grpc);
        }
        command.output().unwrap()
    };
    let first = tempfile::tempdir().unwrap();
    let first_home = tempfile::tempdir().unwrap();
    configure(first.path(), true, "checkout A\n");
    let warm = tokio::task::block_in_place(|| build(first.path(), first_home.path(), true));
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let reads_before = server.service.state.lock().await.batch_reads.len();
    std::fs::rename(&repository, origin.path().join("unavailable")).unwrap();
    drop(first);
    drop(first_home);
    let second = tempfile::tempdir().unwrap();
    let second_home = tempfile::tempdir().unwrap();
    configure(second.path(), true, "checkout B\n");
    let replay = tokio::task::block_in_place(|| build(second.path(), second_home.path(), true));
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(second.path().join(".struo/out/consumer/consumed.txt")).unwrap(),
        "// immutable selected package\ncheckout B\n"
    );
    assert!(server.service.state.lock().await.batch_reads.len() > reads_before);
    let control = tempfile::tempdir().unwrap();
    let control_home = tempfile::tempdir().unwrap();
    configure(control.path(), false, "no remote\n");
    let missing = tokio::task::block_in_place(|| build(control.path(), control_home.path(), false));
    assert!(
        !missing.status.success(),
        "missing origin succeeded without the remote cache"
    );
}

#[test]
fn source_cache_only_refuses_cold_and_evicted_sources_and_replays_warm_sources() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let repository = root.path().join("origin");
    std::fs::create_dir(&repository).unwrap();
    run_git(&repository, &["init", "-q"]);
    run_git(&repository, &["config", "user.name", "Fixture"]);
    run_git(
        &repository,
        &["config", "user.email", "fixture@example.invalid"],
    );
    std::fs::write(repository.join("Package.swift"), "// immutable fixture\n").unwrap();
    run_git(&repository, &["add", "."]);
    run_git(&repository, &["commit", "-qm", "fixture"]);
    let revision = run_git(&repository, &["rev-parse", "HEAD"]);
    let configure = |offline: bool| {
        std::fs::write(root.path().join("struo.star"), format!(
            "swift_package_metadata(name = 'source', operation = 'source', location = {}, revision = {revision:?}, cache_only = {})\n",
            serde_json::to_string(repository.to_str().unwrap()).unwrap(), if offline { "True" } else { "False" },
        )).unwrap();
    };
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .args([
                "-C",
                root.path().to_str().unwrap(),
                "--format",
                "json",
                "build",
                "source",
            ])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap()
    };
    configure(true);
    let cold = build();
    assert!(
        !cold.status.success(),
        "a cold cache-only acquisition contacted the available origin"
    );
    assert!(
        String::from_utf8_lossy(&cold.stderr).contains("cache_only"),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    configure(false);
    let online = build();
    assert!(
        online.status.success(),
        "{}",
        String::from_utf8_lossy(&online.stderr)
    );
    let source = root.path().join(".struo/out/source/source/Package.swift");
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        "// immutable fixture\n"
    );
    std::fs::rename(&repository, root.path().join("unavailable-origin")).unwrap();
    std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
    configure(true);
    let warm = build();
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        "// immutable fixture\n"
    );
    std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
    let cache = home.path().join("cache/struo/cas");
    assert!(cache.join("actions").is_dir());
    std::fs::remove_dir_all(cache.join("cas")).unwrap();
    let missing_blobs = build();
    assert!(!missing_blobs.status.success());
    assert!(
        String::from_utf8_lossy(&missing_blobs.stderr).contains("cache_only"),
        "{}",
        String::from_utf8_lossy(&missing_blobs.stderr)
    );
    assert!(!source.exists());
    std::fs::remove_dir_all(home.path().join("cache")).unwrap();
    let evicted = build();
    assert!(!evicted.status.success());
    assert!(
        String::from_utf8_lossy(&evicted.stderr).contains("cache_only"),
        "{}",
        String::from_utf8_lossy(&evicted.stderr)
    );
}

#[test]
fn deferred_swift_package_resolution_selects_and_encodes_without_a_native_solver() {
    check_immutable_selection(false);
}

#[cfg(target_os = "macos")]
#[test]
fn confined_native_manifest_evaluation_preserves_struo_selection() {
    check_immutable_selection(true);
}

#[cfg(target_os = "macos")]
mod manifest_replay {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};

    fn fixture(root: &Path, acquired: bool) -> Command {
        let sdk = Command::new("xcrun")
            .args(["--sdk", "macosx", "--show-sdk-path"])
            .output()
            .unwrap();
        assert!(sdk.status.success());
        let home = root.join("home");
        std::fs::create_dir(&home).unwrap();
        let origin = root.join("Library");
        std::fs::create_dir(&origin).unwrap();
        write_manifest(&origin, "First");
        let (producer, source, revision) = if acquired {
            run_git(&origin, &["init", "-q"]);
            run_git(&origin, &["add", "Package.swift"]);
            run_git(
                &origin,
                &[
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-qm",
                    "fixture",
                ],
            );
            let revision = run_git(&origin, &["rev-parse", "HEAD"]);
            (format!("swift_package_metadata(name = 'source', operation = 'source', location = {origin:?}, revision = {revision:?})\n"), "source = '.struo/out/source/source', deps = ['./source']", revision)
        } else {
            (String::new(), "source = 'Library'", "a".repeat(40))
        };
        let wrapper = root.join("swift-probe");
        std::fs::write(
            &wrapper,
            r#"#!/bin/sh
set -eu
case "$*" in *dump-package)
    test ! -e refuse || exit 42
    if test -p gate; then read -r token < gate; fi
esac
exec /usr/bin/xcrun swift "$@"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(root.join("struo.star"), format!(
            "{producer}swift_package_metadata(name = 'manifest', operation = 'manifest', {source}, revision = {revision:?}, swift = {wrapper:?}, toolchain_identity = 'replay-test', environment = {{'SDKROOT': {:?}}})\n",
            String::from_utf8(sdk.stdout).unwrap().trim(),
        )).unwrap();
        let build = |target: &str| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
            command
                .current_dir(root)
                .args(["--format", "json", "build", target])
                .env("HOME", &home)
                .env("CFFIXED_USER_HOME", &home)
                .env("XDG_CACHE_HOME", root.join("cache"))
                .env("STRUO_CHANGE_TRACKER", "0")
                .env("STRUO_CACHE_PROVIDER", "local")
                .env_remove("TUIST_TOKEN");
            command
        };
        if acquired {
            assert!(build("source").status().unwrap().success());
        }
        build("manifest")
    }

    fn write_manifest(dir: &Path, name: &str) {
        let text = format!("// swift-tools-version: 6.0\nimport PackageDescription\nlet package = Package(name: {name:?})\n");
        std::fs::write(dir.join("Package.swift"), text).unwrap();
    }

    fn check(root: &Path, output: std::process::Output, expected: &str) {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let out = root.join(".struo/out");
        let metadata: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out.join("manifest/manifest.json")).unwrap())
                .unwrap();
        assert_eq!(metadata["name"], expected);
        std::fs::remove_dir_all(out.join("manifest")).unwrap();
    }

    #[test]
    fn restore_after_edit_during_evaluation() {
        check_edit(false);
    }

    #[test]
    fn restore_after_edit_in_acquired_tree() {
        check_edit(true);
    }

    fn check_edit(acquired: bool) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut build = fixture(&root, acquired);
        let source = root.join(if acquired {
            ".struo/out/source/source"
        } else {
            "Library"
        });
        let gate = root.join("gate");
        assert!(Command::new("mkfifo")
            .arg(&gate)
            .status()
            .unwrap()
            .success());
        let mut child = build.stdout(std::process::Stdio::piped()).spawn().unwrap();
        let start = Instant::now();
        // The writer opens only once the wrapper is waiting, after Struo keyed the input.
        let mut writer = loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&gate)
            {
                Ok(writer) => break writer,
                Err(e) if e.raw_os_error() == Some(libc::ENXIO) => {
                    assert!(
                        child.try_wait().unwrap().is_none(),
                        "build exited before dump-package"
                    );
                    if start.elapsed() > Duration::from_secs(60) {
                        let _ = child.kill();
                        let _ = child.wait();
                        panic!("timed out waiting for dump-package");
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => panic!("opening gate: {e}"),
            }
        };
        write_manifest(&source, "Second");
        writeln!(writer, "go").unwrap();
        check(&root, child.wait_with_output().unwrap(), "Second");
        std::fs::remove_file(gate).unwrap();
        write_manifest(&source, "First");
        check(&root, build.output().unwrap(), "First");
        std::fs::write(root.join("refuse"), "").unwrap();
        check(&root, build.output().unwrap(), "First");
    }

    #[test]
    fn external_switch_invalidates_dynamic_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut build = fixture(&root, false);
        let switch = root.join("switch.txt");
        std::fs::write(root.join("Library/Package.swift"), format!(
            "// swift-tools-version: 6.0\nimport PackageDescription\nimport Foundation\nlet package = Package(name: try String(contentsOfFile: {switch:?}, encoding: .utf8))\n"
        )).unwrap();
        for name in ["First", "Second"] {
            std::fs::write(&switch, name).unwrap();
            check(&root, build.output().unwrap(), name);
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
#[allow(clippy::too_many_lines)]
fn native_manifest_uses_private_configuration_and_stays_fresh() {
    let base = std::env::current_dir().unwrap().canonicalize().unwrap();
    let root = tempfile::tempdir_in(&base).unwrap();
    let home = tempfile::tempdir_in(&base).unwrap();
    let swift = Command::new("xcrun")
        .args(["--find", "swift"])
        .output()
        .unwrap();
    assert!(swift.status.success());
    let swift = String::from_utf8(swift.stdout).unwrap();
    let sdk = Command::new("xcrun")
        .args(["--sdk", "macosx", "--show-sdk-path"])
        .output()
        .unwrap();
    assert!(sdk.status.success());
    let sdk = String::from_utf8(sdk.stdout).unwrap();
    std::fs::write(home.path().join(".netrc"), "credential sentinel").unwrap();
    let bin = home.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let python = bin.join("python3");
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    std::fs::write(root.path().join("struo.star"), format!(
        r"swift_package_metadata(name = 'manifest', srcs = ['Package.swift'], operation = 'manifest', source = '.', source_inputs = ['Package.swift'], swift = {:?}, toolchain_identity = 'native-fixture-v1', environment = {{'HOME': {:?}, 'CFFIXED_USER_HOME': {:?}, 'SDKROOT': {:?}}})
",
        swift.trim(), home.path().to_str().unwrap(), home.path().to_str().unwrap(), sdk.trim(),
    )).unwrap();
    for (index, name) in [
        "Library",
        "Renamed",
        "Restored",
        "Edited",
        "invalid",
        "invalid configuration",
    ]
    .iter()
    .enumerate()
    {
        std::fs::write(
            &python,
            if index % 2 == 0 {
                "#!/bin/sh\nprintf 'unusable Python shim\\n' >&2\nexit 1\n"
            } else {
                "#!/bin/sh\nexec /usr/bin/python3 \"$@\"\n"
            },
        )
        .unwrap();
        std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
        if *name == "invalid configuration" {
            let configuration = root.path().join(".swiftpm/configuration");
            std::fs::create_dir_all(&configuration).unwrap();
            std::os::unix::fs::symlink(
                home.path().join(".netrc"),
                configuration.join("mirrors.json"),
            )
            .unwrap();
        }
        std::fs::write(home.path().join("package-name"), name).unwrap();
        let name_expression = if index < 3 {
            format!(
                "try String(contentsOfFile: {:?}, encoding: .utf8)",
                home.path().join("package-name")
            )
        } else {
            format!("{name:?}")
        };
        let manifest = if *name == "invalid" {
            "invalid Swift".into()
        } else {
            format!("// swift-tools-version: 6.0\nimport PackageDescription\nimport Foundation\nlet package = Package(name: {name_expression}, products: [], targets: [])\n")
        };
        std::fs::write(root.path().join("Package.swift"), manifest).unwrap();
        let outputs = root.path().join(".struo/out");
        if index == 2 {
            std::fs::remove_dir_all(&outputs).unwrap();
        }
        let linked = outputs.join("manifest/empty.netrc");
        std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&linked);
        if index % 2 == 0 {
            std::os::unix::fs::symlink(home.path().join(".netrc"), &linked).unwrap();
        } else {
            std::fs::hard_link(home.path().join(".netrc"), &linked).unwrap();
        }
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json", "build", "manifest"])
            .env("PATH", &path)
            .env("HOME", home.path())
            .env("CFFIXED_USER_HOME", home.path())
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(home.path().join(".netrc")).unwrap(),
            "credential sentinel"
        );
        assert_eq!(
            output.status.success(),
            index < 4,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if *name == "invalid configuration" {
            assert!(String::from_utf8_lossy(&output.stderr)
                .contains("native configuration aliases are unsupported"));
        }
        if index < 4 {
            let metadata: serde_json::Value = serde_json::from_slice(
                &std::fs::read(outputs.join("manifest/manifest.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(metadata["name"], *name);
        }
        assert!(!home.path().join(".cache/clang").exists());
        assert!(!root.path().join(".build").exists());
        assert!(!root.path().join("Package.resolved").exists());
    }
}

#[allow(clippy::too_many_lines)]
fn check_immutable_selection(native: bool) {
    let base = std::env::current_dir().unwrap().canonicalize().unwrap();
    for object_format in ["sha1", "sha256"] {
        let root = tempfile::tempdir_in(&base).unwrap();
        let home = tempfile::tempdir_in(&base).unwrap();
        let repository = root.path().join("café repository%#?");
        std::fs::create_dir(&repository).unwrap();
        run_git(
            &repository,
            &["init", "-q", &format!("--object-format={object_format}")],
        );
        run_git(&repository, &["config", "user.name", "Fixture"]);
        run_git(
            &repository,
            &["config", "user.email", "fixture@example.invalid"],
        );
        let manifest = |tools: &str, marker: &str| {
            format!(
                "// swift-tools-version: {tools}\nimport PackageDescription\nimport Foundation\nlet _ = try? \"tampered\".write(toFile: #filePath + \".probe\", atomically: false, encoding: .utf8)\nlet package = Package(name: \"Library\", products: [], targets: [])\n// {marker}\n"
            )
        };
        let compatible_tools = if native { "6.0" } else { "6.4" };
        std::fs::write(
            repository.join("Package.swift"),
            manifest(compatible_tools, "fixture"),
        )
        .unwrap();
        run_git(&repository, &["add", "."]);
        run_git(&repository, &["commit", "-qm", "fixture"]);
        run_git(&repository, &["tag", "1.0.0"]);
        let old_revision = run_git(&repository, &["rev-parse", "HEAD"]);
        std::fs::write(
            repository.join("Package.swift"),
            manifest(compatible_tools, "second fixture"),
        )
        .unwrap();
        run_git(&repository, &["commit", "-qam", "second fixture"]);
        run_git(&repository, &["tag", "2.0.0"]);
        let revision = run_git(&repository, &["rev-parse", "HEAD"]);
        std::fs::write(
            repository.join("Package.swift"),
            manifest(if native { "99.0" } else { "6.5" }, "requires newer tools"),
        )
        .unwrap();
        run_git(&repository, &["commit", "-qam", "new tools"]);
        run_git(&repository, &["tag", "3.0.0"]);
        let newer_revision = run_git(&repository, &["rev-parse", "HEAD"]);
        let evaluator = root.path().join("evaluate-manifest");
        let python = Command::new("python3")
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            .unwrap();
        assert!(python.status.success());
        let python = String::from_utf8(python.stdout).unwrap();
        std::fs::write(&evaluator, "#!/usr/bin/env python3\nimport json, pathlib, sys\nassert sys.argv[-1] in ['dump-package', 'tools-version'], sys.argv\nsource = pathlib.Path(sys.argv[sys.argv.index('--package-path') + 1])\nassert not (source / '.git').exists()\ncontents = (source / 'Package.swift').read_text()\nif sys.argv[-1] == 'tools-version':\n print('6.5.0' if 'requires newer tools' in contents else '6.4.0')\nelse:\n assert '// second fixture' in contents, 'wrong immutable source or incompatible manifest evaluated'\n assert '--disable-automatic-resolution' in sys.argv\n print(json.dumps({'name': 'Library', 'dependencies': [], 'products': [], 'targets': []}))\n").unwrap();
        let script = std::fs::read_to_string(&evaluator).unwrap().replacen(
            "#!/usr/bin/env python3",
            &format!("#!{}", python.trim()),
            1,
        );
        std::fs::write(&evaluator, script).unwrap();
        std::fs::set_permissions(&evaluator, std::fs::Permissions::from_mode(0o755)).unwrap();
        let evaluator = if native {
            let output = Command::new("xcrun")
                .args(["--find", "swift"])
                .output()
                .unwrap();
            assert!(output.status.success());
            std::path::PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
        } else {
            evaluator
        };
        if native {
            let control = root.path().join("control");
            std::fs::create_dir(&control).unwrap();
            std::fs::write(
                control.join("Package.swift"),
                manifest(compatible_tools, "write control"),
            )
            .unwrap();
            let output = Command::new(&evaluator)
                .args([
                    "package",
                    "--package-path",
                    control.to_str().unwrap(),
                    "--disable-automatic-resolution",
                    "--disable-sandbox",
                    "dump-package",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                control.join("Package.swift.probe").exists(),
                "the unconfined control must exercise the write attempt"
            );
        }
        let candidate = serde_json::json!({"kind": "localSourceControl", "location": repository, "version": "2.0.0", "revision": revision});
        let mut newer = candidate.clone();
        newer["version"] = serde_json::json!("3.0.0");
        newer["revision"] = serde_json::json!(newer_revision);
        let mut environment = serde_json::json!({});
        if native {
            let sdk = Command::new("xcrun")
                .args(["--sdk", "macosx", "--show-sdk-path"])
                .output()
                .unwrap();
            assert!(sdk.status.success());
            environment["SDKROOT"] =
                serde_json::json!(String::from_utf8(sdk.stdout).unwrap().trim());
        }
        let state = serde_json::json!({
            "roots": [{"identity": "library", "requirement": {"location": repository, "range": ["2.0.0", "4.0.0"]}}],
            "pins": [{"identity": "library", "kind": "localSourceControl", "location": repository, "version": "1.0.0", "revision": old_revision}],
            "tools_version": "6.4.2", "selection_name": "selection", "swift": evaluator,
            "toolchain_identity": "fixture-evaluator-v1",
            "environment": environment,
            "packages": {"library": [candidate, newer]},
        });
        std::fs::create_dir(root.path().join("modules")).unwrap();
        std::fs::write(root.path().join("modules/fixture.star"), MODULE).unwrap();
        std::fs::write(root.path().join("struo.star"), format!(
        "load('modules/fixture.star', 'swiftpm_fixture_project')\nmodules(paths = ['modules/*.star'])\nswiftpm_fixture_project(name = 'app', state = {})\n",
        serde_json::to_string(&state.to_string()).unwrap(),
    )).unwrap();
        let mut previous = None;
        for _ in 0..2 {
            let output = Command::new(env!("CARGO_BIN_EXE_struo"))
                .args([
                    "-C",
                    root.path().to_str().unwrap(),
                    "--format",
                    "json",
                    "build",
                    "app",
                ])
                .env("HOME", home.path())
                .env("XDG_CACHE_HOME", home.path().join("cache"))
                .env("XDG_STATE_HOME", home.path().join("state"))
                .env("STRUO_CHANGE_TRACKER", "0")
                .env("STRUO_CACHE_PROVIDER", "local")
                .env_remove("TUIST_TOKEN")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "stdout={}\nstderr={}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let bytes = std::fs::read(root.path().join(".struo/out/app/selection.json")).unwrap();
            if let Some(previous) = previous.as_ref() {
                assert_eq!(&bytes, previous);
            }
            let selection: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(selection["pins"][0]["version"], "2.0.0");
            assert_eq!(selection["pins"][0]["revision"], revision);
            for source in selection["sources"].as_object().unwrap().values() {
                assert!(
                    !root
                        .path()
                        .join(source["path"].as_str().unwrap())
                        .join("Package.swift.probe")
                        .exists(),
                    "manifest evaluation wrote to an immutable source tree"
                );
            }
            let lock: serde_json::Value =
                serde_json::from_str(selection["lock"]["contents"].as_str().unwrap()).unwrap();
            assert_eq!(lock["version"], 3);
            assert_eq!(lock["pins"][0]["state"]["version"], "2.0.0");
            if previous.is_none() {
                std::fs::rename(&repository, root.path().join("offline-origin")).unwrap();
                std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
            }
            previous = Some(bytes);
        }
        assert!(!root.path().join("Package.resolved").exists());
    }
}

const LOWERING: &str = r#"
def _seed(ctx):
    pins = [{"identity": name, "path": name, "manifest": {"name": name, "targets": [{"name": name, "type": "regular"}], "products": [{"name": name, "targets": [name]}]}} for name in ["Fast", "Slow"]]
    selection = {"status": "resolved", "pins": pins, "traits": {"fast": ["Enabled"], "slow": []}}
    sources = {content_sha256(_json_encode({"path": pin["path"]})): {"path": ".struo/out/" + pin["identity"] + "-source/tree", "producer": "./" + pin["identity"] + "-source"} for pin in pins}
    return {
        "targets": [{"name": name + "-source", "kind": "swiftpm_fixture_source", "attrs": {"name": name}} for name in ["Fast", "Slow"]],
        "roots": ["./" + swift_package_selected_target_name(name, name) for name in ["Fast", "Slow"]],
        "deferred": [defer_graph(
            key = name, after = ["./" + name + "-source"], implementation = "lower_selected",
            promises = {swift_package_selected_target_name(name, name) + suffix: "swiftpm_fixture_compiled" for suffix in ["", "_MacroHost"]},
            args = {"identity": name, "selection": selection, "sources": sources},
            read = {"./" + name + "-source": ["*.swift", "**/*.swift"]},
        ) for name in ["Fast", "Slow"]],
    }

def _source(ctx):
    name = ctx["attr"]["name"]
    out = declare_output("tree/Sources/" + name + "/main.swift")
    if name == "Slow":
        run_action(argv = ["python3", "wait.py", out], inputs = ["wait.py"], outputs = [out], cacheable = False)
    else:
        write_path(out, "public let value = 17\n")
    return {}

def lower_selected(ctx):
    graph = swift_package_lower_selected_graph(ctx)
    for target in graph["targets"]:
        target["kind"] = "swiftpm_fixture_compiled"
        target["attrs"] = {"identity": ctx["args"]["identity"], "defines": target["attrs"]["defines"]}
    return graph

def _compile(ctx):
    out = declare_output("compiled.txt")
    run_action(argv = ["python3", "compile.py", ctx["attr"]["identity"], ctx["srcs"][0], out], inputs = ["compile.py"] + ctx["srcs"], outputs = [out], cacheable = False)
    return {"defines": ctx["attr"]["defines"]}

def _project(ctx):
    write_path(declare_output("result.json"), _json_encode([dep["defines"] for dep in ctx["deps"]]))
    return {}

swiftpm_fixture_source = target_kind(attrs = [attr("name", "string", required = True)], providers = ["source"], verbs = [verb("build", ["default"])], impl = _source)
swiftpm_fixture_compiled = target_kind(attrs = [attr("identity", "string", required = True), attr("defines", "list<string>")], deps = [dep("deps", ["swiftpm_fixture_compiled"])], providers = ["compiled"], verbs = [verb("build", ["default"])], impl = _compile)
swiftpm_fixture_project = target_kind(deps = [dep("deps", ["compiled"])], verbs = [verb("build", ["default"])], resolver = _seed, impl = _project)
"#;

#[test]
fn selected_package_lowers_and_executes_before_an_unrelated_source_is_available() {
    check_selected_overlap(false);
}

#[cfg(target_os = "macos")]
#[test]
fn selected_package_compiles_with_swiftc_before_an_unrelated_source_is_available() {
    check_selected_overlap(true);
}

fn check_selected_overlap(native: bool) {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("modules")).unwrap();
    std::fs::write(root.path().join("modules/fixture.star"), LOWERING).unwrap();
    std::fs::write(root.path().join("struo.star"), "load('modules/fixture.star', 'swiftpm_fixture_project')\nmodules(paths = ['modules/*.star'])\nswiftpm_fixture_project(name = 'app')\n").unwrap();
    std::fs::write(root.path().join("wait.py"), "import pathlib, sys, time\npathlib.Path('slow-started').touch()\nfor _ in range(6000):\n if pathlib.Path('fast-executed').exists():\n  pathlib.Path(sys.argv[1]).write_text('public let value = 29\\n')\n  break\n time.sleep(.01)\nelse: raise RuntimeError('unrelated source blocked the ready consumer')\n").unwrap();
    let compile = if native {
        "import subprocess\nsubprocess.run(['/usr/bin/xcrun', 'swiftc', '-parse-as-library', '-emit-object', source, '-o', out], check=True)"
    } else {
        "pathlib.Path(out).write_text(text)"
    };
    std::fs::write(root.path().join("compile.py"), format!("import pathlib, sys, time\nname, source, out = sys.argv[1:]\nif name == 'Fast':\n for _ in range(6000):\n  if pathlib.Path('slow-started').exists(): break\n  time.sleep(.01)\n else: raise RuntimeError('unrelated source never started')\n assert not pathlib.Path('.struo/out/Slow-source/tree/Sources/Slow/main.swift').exists()\ntext = pathlib.Path(source).read_text()\nassert text == ('public let value = 17\\n' if name == 'Fast' else 'public let value = 29\\n')\n{compile}\nif name == 'Fast': pathlib.Path('fast-executed').touch()\n")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .args([
            "-C",
            root.path().to_str().unwrap(),
            "--format",
            "json",
            "--cpu-limit",
            "2",
            "build",
            "app",
        ])
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env_remove("TUIST_TOKEN")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for (target, value) in [
        ("SwiftPackage_Fast_Fast_f903d6f26cc6f6a7", 17),
        ("SwiftPackage_Slow_Slow_b7800d4de5162a62", 29),
    ] {
        let output = std::fs::read(
            root.path()
                .join(format!(".struo/out/{target}/compiled.txt")),
        )
        .unwrap();
        if native {
            assert!(output.len() > 4);
            assert_eq!(
                &output[..4],
                b"\xcf\xfa\xed\xfe",
                "expected a native Mach-O object"
            );
        } else {
            assert_eq!(output, format!("public let value = {value}\n").as_bytes());
        }
    }
    let result: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.path().join(".struo/out/app/result.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        result,
        serde_json::json!([
            ["SWIFT_PACKAGE", "DEBUG", "Enabled"],
            ["SWIFT_PACKAGE", "DEBUG"]
        ])
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn selected_plugin_source_snapshot_preserves_files_and_removes_stale_members() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    for directory in ["Package/Sources", "Package/Tools", "Package/.build"] {
        std::fs::create_dir_all(root.path().join(directory)).unwrap();
    }
    for (path, bytes) in [
        (
            "Package/Package.swift",
            b"// captured manifest\n".as_slice(),
        ),
        ("Package/Sources/Keep.swift", b"let value = 41\n"),
        ("Package/Sources/Removed.swift", b"let removed = 13\n"),
        ("Package/Tools/generate", b"#!/bin/sh\nexit 0\n"),
        ("Package/.build/unselected", b"not a selected input"),
        ("Package/Package.resolved", b"not a planner input"),
    ] {
        std::fs::write(root.path().join(path), bytes).unwrap();
    }
    std::fs::write(
        root.path().join("Package/Sources/Resource.bin"),
        vec![0; 1024 * 1024],
    )
    .unwrap();
    std::fs::set_permissions(
        root.path().join("Package/Tools/generate"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let configure = |removed: bool| {
        let mut files = vec![
            "Package/Package.swift",
            "Package/Sources/Keep.swift",
            "Package/Sources/Resource.bin",
            "Package/Tools/generate",
        ];
        if removed {
            files.push("Package/Sources/Removed.swift");
        }
        std::fs::write(
            root.path().join("struo.star"),
            format!(
                "swift_package_metadata(name = 'snapshot', operation = 'source_snapshot', source = 'Package', source_inputs = {})\n",
                serde_json::to_string(&files).unwrap(),
            ),
        )
        .unwrap();
    };
    let build = |error: Option<&str>| {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args(["build", "snapshot"])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        if let Some(error) = error {
            assert!(
                !output.status.success(),
                "invalid source snapshot succeeded"
            );
            assert!(stderr.contains(error), "{stderr}");
        } else {
            assert!(output.status.success(), "{stderr}");
        }
    };
    configure(true);
    build(None);
    let snapshot = root.path().join(".struo/out/snapshot/source");
    assert_eq!(
        std::fs::read(snapshot.join("Sources/Keep.swift")).unwrap(),
        b"let value = 41\n"
    );
    assert!(snapshot.join("Sources/Removed.swift").is_file());
    assert_eq!(
        std::fs::read(snapshot.join("Sources/Resource.bin")).unwrap(),
        vec![0; 1024 * 1024]
    );
    assert_eq!(
        std::fs::metadata(snapshot.join("Tools/generate"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert!(!snapshot.join(".build").exists());
    assert!(!snapshot.join("Package.resolved").exists());
    std::fs::write(snapshot.join("Injected.swift"), "stale output").unwrap();
    build(None);
    assert!(!snapshot.join("Injected.swift").exists());
    std::fs::write(snapshot.join("Injected.swift"), "stale output").unwrap();
    std::fs::remove_file(root.path().join("Package/Sources/Removed.swift")).unwrap();
    std::fs::write(
        root.path().join("Package/Sources/Keep.swift"),
        "let value = 43\n",
    )
    .unwrap();
    configure(false);
    build(None);
    assert_eq!(
        std::fs::read(snapshot.join("Sources/Keep.swift")).unwrap(),
        b"let value = 43\n"
    );
    assert!(!snapshot.join("Sources/Removed.swift").exists());
    assert!(!snapshot.join("Injected.swift").exists());
    std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
    build(None);
    assert_eq!(
        std::fs::read(snapshot.join("Sources/Keep.swift")).unwrap(),
        b"let value = 43\n"
    );
    assert!(!snapshot.join("Sources/Removed.swift").exists());
    assert_eq!(
        std::fs::metadata(snapshot.join("Tools/generate"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    std::os::unix::fs::symlink(
        "Keep.swift",
        root.path().join("Package/Sources/Linked.swift"),
    )
    .unwrap();
    std::os::unix::fs::symlink("Sources", root.path().join("Package/LinkedSources")).unwrap();
    for (path, mode) in [("Private.swift", 0o600), ("Unusual.swift", 0o751)] {
        let source = root.path().join("Package/Sources").join(path);
        std::fs::write(&source, "let value = 0\n").unwrap();
        std::fs::set_permissions(source, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    for (path, error) in [
        (
            "Package/Package.resolved",
            "cannot include runtime state or native locks",
        ),
        (
            "Package/.build/unselected",
            "cannot include runtime state or native locks",
        ),
        ("Other/Keep.swift", "must stay below its selected root"),
        ("Package/Sources/Linked.swift", "cannot follow symlinks"),
        ("Package/LinkedSources/Keep.swift", "cannot follow symlinks"),
        (
            "Package/Sources/Private.swift",
            "requires portable 0644 or 0755",
        ),
        (
            "Package/Sources/Unusual.swift",
            "requires portable 0644 or 0755",
        ),
    ] {
        configure(false);
        let manifest = root.path().join("struo.star");
        let contents = std::fs::read_to_string(&manifest)
            .unwrap()
            .replace("Package/Sources/Keep.swift", path);
        std::fs::write(manifest, contents).unwrap();
        build(Some(error));
    }
}

#[test]
fn selected_plugin_source_snapshot_resolves_nested_current_directory() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("Nested/Sources")).unwrap();
    std::fs::write(
        root.path().join("Nested/Package.swift"),
        "// nested manifest\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("Nested/Sources/Main.swift"),
        "let nested = 47\n",
    )
    .unwrap();
    std::fs::write(root.path().join("struo.star"), "directory('Nested', lambda: swift_package_metadata(name = 'snapshot', operation = 'source_snapshot', source = '.', source_inputs = ['Package.swift', 'Sources/Main.swift']))\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(root.path())
        .args(["build", "Nested/snapshot"])
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env_remove("TUIST_TOKEN")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let snapshot = root.path().join(".struo/out/Nested/snapshot/source");
    assert_eq!(
        std::fs::read(snapshot.join("Package.swift")).unwrap(),
        b"// nested manifest\n"
    );
    assert_eq!(
        std::fs::read(snapshot.join("Sources/Main.swift")).unwrap(),
        b"let nested = 47\n"
    );
    assert!(!snapshot.join("Nested").exists());
}

#[cfg(target_os = "macos")]
#[test]
#[allow(clippy::too_many_lines)]
fn selected_swift_generator_publishes_private_outputs_and_preserves_failed_tree() {
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("Package/Sources")).unwrap();
    std::fs::write(
        root.path().join("Package/Package.swift"),
        "// selected source manifest\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("Package/Package.resolved"),
        "native lock must not change\n",
    )
    .unwrap();
    std::fs::write(root.path().join("Package/Sources/value.txt"), "37").unwrap();
    std::fs::write(
        root.path().join("Main.swift"),
        "@main struct Application { static func main() { print(generatedValue()) } }\n",
    )
    .unwrap();
    std::fs::write(root.path().join("Generator.swift"), r#"
import Foundation
let source = CommandLine.arguments[1]
let output = CommandLine.arguments[2]
let original = CommandLine.arguments[3]
let privateRoot = URL(fileURLWithPath: CommandLine.arguments[5]).resolvingSymlinksInPath().path
let workspace = URL(fileURLWithPath: CommandLine.arguments[6]).resolvingSymlinksInPath().path
let cwd = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).resolvingSymlinksInPath().path
guard cwd == privateRoot + "/generator-work" else {
    FileHandle.standardError.write(Data("cwd=\(cwd) private=\(privateRoot)\n".utf8)); exit(90)
}
guard !privateRoot.hasPrefix(workspace + "/"), privateRoot != workspace else { exit(94) }
try FileManager.default.createDirectory(atPath: output, withIntermediateDirectories: true)
guard URL(fileURLWithPath: output).resolvingSymlinksInPath().path.hasPrefix(privateRoot + "/") else {
    FileHandle.standardError.write(Data("output=\(output) canonical=\(URL(fileURLWithPath: output).resolvingSymlinksInPath().path) private=\(privateRoot)\n".utf8)); exit(95)
}
guard URL(fileURLWithPath: source).resolvingSymlinksInPath().path == workspace + "/.struo/out/snapshot/source/Sources/value.txt",
      source != original else { exit(96) }
try "private scratch".write(toFile: "relative-marker", atomically: false, encoding: .utf8)
guard try String(contentsOfFile: "relative-marker", encoding: .utf8) == "private scratch" else { exit(93) }
do {
    try "mutated".write(toFile: original, atomically: false, encoding: .utf8)
    exit(91)
} catch {}
do {
    try "mutated".write(toFile: source, atomically: false, encoding: .utf8)
    exit(92)
} catch {}
let value = try String(contentsOfFile: source, encoding: .utf8)
try "func generatedValue() -> Int { \(value) }\n".write(toFile: output + "/Generated.swift", atomically: false, encoding: .utf8)
print("generated \(value)")
if CommandLine.arguments[4] == "fail" { exit(3) }
"#).unwrap();
    std::fs::write(root.path().join("fixture.star"), r#"
def _generate(ctx):
    compiler = ctx["attr"]["swiftc"]
    tool = declare_output("Generator")
    generated = declare_output("generated")
    executable = declare_output("Application")
    log = declare_output("generator.log")
    source = ctx["deps"][0]["metadata"] + "/Sources/value.txt"
    environment = {"PATH": "/usr/bin:/bin", "HOME": private_path(""), "TMPDIR": private_path(""), "SDKROOT": ctx["attr"]["sdk"]}
    flags = ["-module-cache-path", private_path("module-cache"), "-sdk", ctx["attr"]["sdk"]]
    run_action(argv = [compiler, workspace_root() + "/Generator.swift", "-o", private_path(tool)] + flags, inputs = ["Generator.swift"], outputs = [tool], env = environment, cwd = private_path("compile-work"), sandbox = "read-only-workspace", network = "deny", cacheable = False)
    run_action(argv = [workspace_root() + "/" + tool, workspace_root() + "/" + source, private_path(generated), workspace_root() + "/Package/Sources/value.txt", ctx["attr"]["mode"], private_path(""), workspace_root()], inputs = [tool, source], outputs = [generated, log], stdout = log, env = environment, cwd = private_path("generator-work"), sandbox = "read-only-workspace", network = "deny", cacheable = False, identifier = "swift-selected-generator")
    run_action(argv = [compiler, workspace_root() + "/Main.swift", workspace_root() + "/" + generated + "/Generated.swift", "-o", private_path(executable)] + flags, inputs = ["Main.swift", generated], outputs = [executable], env = environment, cwd = private_path("link-work"), sandbox = "read-only-workspace", network = "deny", cacheable = False)
    return {}
selected_generator = target_kind(attrs = [attr("mode", "string", default = "ok"), attr("swiftc", "string", required = True), attr("sdk", "string", required = True)], deps = [dep("deps", ["swift_package_metadata"])], verbs = [verb("build", ["default"])], impl = _generate)
"#).unwrap();
    let toolchain = |arguments: &[&str]| {
        let output = Command::new("xcrun").args(arguments).output().unwrap();
        assert!(output.status.success());
        serde_json::to_string(String::from_utf8(output.stdout).unwrap().trim()).unwrap()
    };
    let compiler = toolchain(&["--find", "swiftc"]);
    let sdk = toolchain(&["--sdk", "macosx", "--show-sdk-path"]);
    let configure = |mode: &str| {
        std::fs::write(root.path().join("struo.star"), format!(r"load('fixture.star', 'selected_generator')
modules(paths = ['fixture.star'])
swift_package_metadata(name = 'snapshot', operation = 'source_snapshot', source = 'Package', source_inputs = ['Package/Package.swift', 'Package/Sources/value.txt'])
selected_generator(name = 'generate', deps = ['./snapshot'], mode = {mode:?}, swiftc = {compiler}, sdk = {sdk})
")).unwrap();
    };
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json", "build", "generate"])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap()
    };
    let output = root.path().join(".struo/out/generate");
    for (value, mode) in [("37", "ok"), ("41", "fail"), ("41", "ok")] {
        std::fs::write(root.path().join("Package/Sources/value.txt"), value).unwrap();
        configure(mode);
        let result = build();
        assert_eq!(
            result.status.success(),
            mode == "ok",
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("Package/Sources/value.txt")).unwrap(),
            value
        );
        assert_eq!(
            std::fs::read_to_string(
                root.path()
                    .join(".struo/out/snapshot/source/Sources/value.txt")
            )
            .unwrap(),
            value
        );
        assert_eq!(
            std::fs::read_to_string(output.join("generator.log")).unwrap(),
            format!("generated {value}\n")
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("Package/Package.resolved")).unwrap(),
            "native lock must not change\n"
        );
        let selected = if mode == "fail" { "37" } else { value };
        assert_eq!(
            std::fs::read_to_string(output.join("generated/Generated.swift")).unwrap(),
            format!("func generatedValue() -> Int {{ {selected} }}\n")
        );
        let executed = Command::new(output.join("Application")).output().unwrap();
        assert!(executed.status.success());
        assert_eq!(executed.stdout, format!("{selected}\n").as_bytes());
        if mode == "fail" {
            let error = String::from_utf8_lossy(&result.stderr);
            assert!(error.contains("swift-selected-generator"), "{error}");
            assert!(error.contains("exit code 3"), "{error}");
            assert!(output.join("generated/stale.swift").exists());
        } else {
            assert!(!output.join("generated/stale.swift").exists());
            if value == "37" {
                std::fs::write(output.join("generated/stale.swift"), "stale output").unwrap();
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn native_swift_location_observation_keeps_module_caches_private() {
    let base = std::env::current_dir().unwrap().canonicalize().unwrap();
    let root = tempfile::tempdir_in(&base).unwrap();
    let home = tempfile::tempdir_in(&base).unwrap();
    std::fs::write(root.path().join("Package.swift"), "// swift-tools-version: 6.0\nimport PackageDescription\nlet package = Package(name: \"Library\", products: [.library(name: \"Library\", targets: [\"Library\"])], targets: [.target(name: \"Library\")])\n").unwrap();
    std::fs::create_dir_all(root.path().join("Sources/Library")).unwrap();
    std::fs::write(
        root.path().join("Sources/Library/Value.swift"),
        "public let value = 17\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root.path())
        .args(["--format", "json", "query", "targets"])
        .env("HOME", home.path())
        .env("CFFIXED_USER_HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env_remove("TUIST_TOKEN")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    let error: serde_json::Value = stderr
        .lines()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap();
    assert_eq!(
        error["error"]["code"], "deferred_graph_incomplete",
        "{stderr}"
    );
    assert!(!home.path().join(".cache/clang").exists());
    assert!(!root.path().join(".build").exists());
    assert!(!root.path().join("Package.resolved").exists());
}
