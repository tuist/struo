#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use base64::{engine::general_purpose::STANDARD, Engine as _};

#[allow(dead_code)]
#[path = "support/tuist_execution.rs"]
mod remote_cache;

// Each package is the hash of its uncompressed NAR and the archive itself.
const TOOL: (&str, &str) = (
    "1m5ib7hsia8hk7kd43wfdc2si1lc620kvdrz3f48mx5mvryh0fnm",
    "/Td6WFoAAATm1rRGAgAhARAAAACocI6G4AFnAJ5dAAaANh/vps6/droaek8r6qRTEnNz/ErWDLf8PtHjb0av8+paSAJZFUgdU/Hs2lBAiPfcQeopVCY0hn67+nKpmDQ8I9Y6RZh6KVt3Wpr1GpyLqrRNip0ga/sBIl8QH/2DqVDZptqHRRd0oZ2hF4vq1Z9M01cKJxJQeMM+2aJRO3c9pOAf9381fnL91PcmV6yirVfXMNidZXQQU6PFT94gAAAAMEh0ZmOvyh4AAboB6AIAAMdwK1WxxGf7AgAAAAAEWVo=",
);
const ESCAPING_LINK: (&str, &str) = (
    "0aj6cq8k3gswydqxal0qxlpmfkbfzsp2xhfgcgwlr6jbakij9wr6",
    "/Td6WFoAAATm1rRGAgAhARAAAACocI6G4AEnAHNdAAaANh/vps6/droaek8r6qRTEnNz/ErWDLf8PtHjb0av8+paSAJZFUgdU/Hs2lBAiPfcQeopVCY0hn67+nKpmDQ8I9Y6RZh6KVt3Wpr1GpyMFMLLq18aq+EfuWSn+m4VFj6mfPeej5VrYC6yVFbcccy1AAAAAJIzZ5Eaoc1UAAGPAagCAADkvoiascRn+wIAAAAABFla",
);
const CONSUMER: &str = r#"
def _use(ctx):
    env = {}
    roots = _artifact_tool_inputs(ctx, {"TEST_TOOL": "package"}, env)
    out = declare_output("result")
    run_action(argv = [roots[0] + "/tool", ctx["attr"]["marker"]], env = env, inputs = roots, outputs = [out], stdout = out)
    return {"default_output": out}

consumer = target_kind(
    attrs = [attr("marker", "string", required = True)],
    deps = [dep("artifact_tools", ["artifact"])],
    verbs = [verb("build", ["default"])],
    impl = _use,
)
"#;

fn publish(mirror: &Path, (hash, bytes): (&str, &str)) -> PathBuf {
    fs::create_dir_all(mirror.join("nar")).unwrap();
    let archive = mirror.join(format!("nar/{hash}.nar.xz"));
    fs::write(&archive, STANDARD.decode(bytes).unwrap()).unwrap();
    archive
}

fn configure(
    root: &Path,
    mirror: &Path,
    hash: &str,
    marker: &str,
    server: Option<&remote_cache::Server>,
) {
    let cache = server.map_or_default(|server| {
        format!(
            r#"
[infrastructure.cache]
provider = "tuist"

[infrastructure.execution]
provider = "tuist"

[infrastructures.tuist]
kind = "tuist"
url = {:?}
account = "acme"
project = "app"
execution_image = "{}"
"#,
            server.url,
            remote_cache::IMAGE
        )
    });
    let mirror = reqwest::Url::from_directory_path(mirror).unwrap();
    fs::write(
        root.join("struo.toml"),
        format!(
            r#"
[modules]
paths = ["consumer.star"]
{cache}
[[target]]
name = "package"
kind = "system_dependency"
srcs = ["output.narinfo"]

[target.attrs]
binary_caches = ["{mirror}"]

[[target]]
name = "unrelated"
kind = "system_dependency"
srcs = ["nonportable.narinfo"]

[[target]]
name = "report"
kind = "consumer"

[target.attrs]
marker = "{marker}"

[target.dependencies]
artifact_tools = ["./package"]
"#
        ),
    )
    .unwrap();
    // A cache that recompressed the archive leaves its old FileHash behind.
    let narinfo = format!(
        "StorePath: /nix/store/{zeros}-tool\nURL: nar/{hash}.nar.xz\nCompression: xz\nFileHash: sha256:{stale}\nNarHash: sha256:{hash}\nReferences:",
        zeros = "0".repeat(32),
        stale = "0".repeat(52),
    );
    fs::write(root.join("output.narinfo"), format!("{narinfo}\n")).unwrap();
    fs::write(
        root.join("nonportable.narinfo"),
        format!("{narinfo} {}-libc\n", "1".repeat(32)),
    )
    .unwrap();
    fs::write(root.join("consumer.star"), CONSUMER).unwrap();
}

fn build(root: &Path, target: &str, server: Option<&remote_cache::Server>) -> Output {
    let home = tempfile::tempdir().unwrap();
    cli(root, home.path(), &["build", target], server)
}

fn cli(root: &Path, home: &Path, args: &[&str], server: Option<&remote_cache::Server>) -> Output {
    command(root, home, args, server).output().unwrap()
}

fn command(
    root: &Path,
    home: &Path,
    args: &[&str],
    server: Option<&remote_cache::Server>,
) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .arg("-C")
        .arg(root)
        .args(["--format", "json"])
        .args(args)
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("PATH", "/usr/bin:/bin")
        .env("STRUO_CHANGE_TRACKER", "0")
        .env_remove("TUIST_TOKEN");
    if let Some(server) = server {
        command
            .env_remove("STRUO_CACHE_PROVIDER")
            .env("TUIST_TOKEN", "test-token")
            .env("TUIST_CACHE_ENDPOINT", &server.grpc);
    } else {
        command.env("STRUO_CACHE_PROVIDER", "local");
    }
    command
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const CARGO_WORKSPACE: &str = r#"
[[target]]
name = "rust"
kind = "system_dependency"
attrs.package = "rust"
attrs.binary_caches = ["file:///mirror"]

[[target]]
name = "cargo"
kind = "cargo_workspace"
srcs = ["Cargo.toml", "Cargo.lock", "app/Cargo.toml"]
attrs.toolchain = "rust"
attrs.build_script_tools = ["external-helper"]
attrs.bind.app = { MUSL_ROOT = "musl" }

[[target]]
name = "musl"
kind = "system_dependency"
attrs.package = "musl-1.2.5-x86_64-linux"
attrs.binary_caches = ["file:///mirror"]
"#;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unrelated_consumers_skip_the_workspace_compiler() {
    let server = remote_cache::start().await;
    let mirror = tempfile::tempdir().unwrap();
    publish(mirror.path(), TOOL);
    for args in [
        &["build", "report"][..],
        &["build", "--remote", "report"],
        &["build", "--remote", "worker_report"],
        &["build", "cargo_report"],
        &["query", "targets"],
        &["query", "verbs", "report"],
        &["query", "target", "report"],
        &["exec", "--", "/bin/sh", "check.sh"],
    ] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let remote = args.contains(&"--remote").then_some(&server);
        configure(root.path(), mirror.path(), TOOL.0, "mixed", remote);
        fs::OpenOptions::new().append(true).open(root.path().join("consumer.star")).unwrap()
            .write_all(br#"
def _reports(ctx):
    name = "worker_report" if execution_context() else "cargo_report"
    return {"targets": [{"name": name, "kind": "consumer", "attrs": {"marker": "generated"}, "dependencies": {"artifact_tools": ["./package"]}}], "roots": []}

reports = target_kind(resolver = _reports)
"#).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(root.path().join("struo.toml"))
            .unwrap()
            .write_all(
                format!("{CARGO_WORKSPACE}\n[[target]]\nname = 'reports'\nkind = 'reports'\n")
                    .as_bytes(),
            )
            .unwrap();
        fs::write(root.path().join("Cargo.toml"), "[workspace]\nmembers = []").unwrap();
        fs::write(root.path().join("Cargo.lock"), "version = 3").unwrap();
        fs::write(root.path().join("check.sh"), "#!/bin/sh\n# struo tool \"package\"\n# struo output \"report.txt\"\n\"$PACKAGE_ROOT/tool\" mixed > report.txt\n").unwrap();
        let run = || tokio::task::block_in_place(|| cli(root.path(), home.path(), args, remote));
        let output = run();
        assert!(output.status.success(), "{args:?}: {output:?}");
        if args[0] == "exec" {
            let report = root.path().join("report.txt");
            fs::remove_file(&report).unwrap();
            let output = run();
            assert!(output.status.success(), "{output:?}");
            assert_eq!(fs::read_to_string(report).unwrap(), "graph tool: mixed\n");
        }
        assert!(!home
            .path()
            .join("cache/struo/toolchains/environments")
            .exists());
    }
    assert_eq!(server.service.state.lock().await.executed.len(), 2);
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn declared_compiler_rejects_unsupported_pins_before_discovery() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("struo.toml"), CARGO_WORKSPACE).unwrap();
    for (pin, message) in [
        ("channel = '1.83.0'", "1.82.0"),
        ("channel = '1.82.0'\ncomponents = ['clippy']", "components"),
    ] {
        fs::write(
            root.path().join("rust-toolchain.toml"),
            format!("[toolchain]\n{pin}"),
        )
        .unwrap();
        let output = build(root.path(), "cargo_app_bin_app", None);
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "{error}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn toolchain_declared_in_a_nested_package_is_found_before_discovery() {
    type Case<'a> = (
        &'a str,
        Vec<(&'a str, String)>,
        &'a str,
        Option<&'a str>,
        Result<&'a str, &'a str>,
    );
    let nested = |reference: &str| {
        CARGO_WORKSPACE.replace(
            "toolchain = \"rust\"",
            &format!("toolchain = \"{reference}\""),
        )
    };
    let undeclared = "[[target]]\nname = 'host'\nkind = 'cargo_workspace'\nsrcs = ['Cargo.toml']\n";
    // Each case: root struo.toml, extra package manifests, rust-toolchain.toml
    // channel, target (None builds everything), and the expected outcome.
    let cases: [Case; 6] = [
        (
            "",
            vec![("native", nested("./rust"))],
            "1.83.0",
            Some("native/cargo_app_bin_app"),
            Ok("1.82.0"),
        ),
        (
            "",
            vec![("native", nested("./rsut"))],
            "1.83.0",
            Some("native/cargo_app_bin_app"),
            Ok("native/rust"),
        ),
        (
            "",
            vec![("native", nested("../../rust"))],
            "1.83.0",
            Some("native/cargo_app_bin_app"),
            Ok("leaves the project root"),
        ),
        // Two packages pinning the same distribution share one mount.
        (
            "",
            vec![("a", nested("./rust")), ("b", nested("./rust"))],
            "1.82.0",
            Some("a/cargo_app_bin_app"),
            Err("required_tool_not_found"),
        ),
        // The mounted compiler would replace the host one for `host` too.
        (
            undeclared,
            vec![("native", nested("./rust"))],
            "1.82.0",
            None,
            Ok("mixes Rust targets"),
        ),
        // A targeted build leaves `host` out. These two pass the toolchain
        // checks and fail later, fetching from the absent mirror.
        (
            undeclared,
            vec![("native", nested("./rust"))],
            "1.82.0",
            Some("native/cargo_app_bin_app"),
            Err("required_tool_not_found"),
        ),
    ];
    for (root_manifest, packages, channel, target, expected) in cases {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("struo.toml"), root_manifest).unwrap();
        fs::write(root.path().join("Cargo.toml"), "[workspace]\nmembers = []").unwrap();
        fs::write(
            root.path().join("rust-toolchain.toml"),
            format!("[toolchain]\nchannel = '{channel}'"),
        )
        .unwrap();
        for (package, manifest) in &packages {
            fs::create_dir(root.path().join(package)).unwrap();
            fs::write(root.path().join(package).join("struo.toml"), manifest).unwrap();
        }
        let home = tempfile::tempdir().unwrap();
        let output = cli(
            root.path(),
            home.path(),
            &["build", target.unwrap_or("")][..target.map_or(1, |_| 2)],
            None,
        );
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        match expected {
            Ok(message) => {
                assert!(error.contains(message), "{target:?} {message}: {error}");
                let envelope: serde_json::Value =
                    serde_json::from_str(error.lines().last().unwrap()).unwrap();
                let diagnostic = &envelope["error"]["diagnostics"][0];
                if message != "1.82.0" {
                    assert_eq!(diagnostic["code"], "required_tool_not_found", "{error}");
                    assert!(
                        diagnostic["target"].as_str().unwrap().ends_with("cargo"),
                        "{error}"
                    );
                }
            }
            Err(message) => assert!(!error.contains(message), "{target:?}: {error}"),
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
#[ignore = "needs Bubblewrap and STRUO_TEST_BINARY_CACHE pointing to a local mirror with Rust and musl"]
fn cargo_builds_without_host_tools_and_restores_the_compiler_offline() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = root.path();
    fs::create_dir_all(project.join("app/src")).unwrap();
    for (path, text) in [
        ("struo.toml", CARGO_WORKSPACE),
        ("mise.toml", "[tools]\nrust = '1.83.0'\n"),
        (
            "app/build.rs",
            r#"fn main() {
            let root = std::path::PathBuf::from(std::env::var_os("MUSL_ROOT").unwrap());
            assert!(root.join("lib/libc.a").is_file());
            let version = std::process::Command::new(std::env::var_os("RUSTC").unwrap()).arg("--version").output().unwrap();
            assert!(version.stdout.starts_with(b"rustc 1.82.0"), "{version:?}");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
            std::fs::write(out.join("probe.c"), "\n#include <stdio.h>\nint main(void) { puts(\"compiled\"); return 0; }\n").unwrap();
            let built = std::process::Command::new(std::env::var_os("CC").unwrap()).arg(out.join("probe.c")).arg("-o").arg(out.join("probe")).output().unwrap();
            assert!(built.status.success(), "{built:?}");
            assert_eq!(std::process::Command::new(out.join("probe")).output().unwrap().stdout, b"compiled\n");
            let helper = std::process::Command::new("external-helper").output().unwrap();
            assert!(helper.status.success());
            println!("cargo:rustc-env=HELPER={}", String::from_utf8(helper.stdout).unwrap());
        }"#,
        ),
        ("rust-toolchain.toml", "[toolchain]\nchannel = '1.82.0'"),
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['app']\nresolver = '2'",
        ),
        (
            "app/Cargo.toml",
            "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'",
        ),
        (
            "Cargo.lock",
            "version = 3\n[[package]]\nname = 'app'\nversion = '0.1.0'",
        ),
    ] {
        fs::write(project.join(path), text).unwrap();
    }
    let helper = home.path().join("helper");
    for message in ["cold build", "offline rebuild", "changed helper"] {
        fs::write(&helper, format!("#!/bin/sh\nprintf '{message}'\n")).unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();
        let mut cmd = Command::new("/usr/bin/bwrap");
        cmd.args([
            "--tmpfs",
            "/",
            "--tmpfs",
            "/tmp",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--unshare-net",
        ]);
        cmd.arg("--ro-bind")
            .arg(&helper)
            .arg("/usr/bin/external-helper");
        for path in ["/usr/lib", "/lib64", "/bin/sh", "/usr/bin/bwrap", "/etc"] {
            cmd.args(["--ro-bind", path, path]);
        }
        if message == "cold build" {
            cmd.arg("--ro-bind")
                .arg(std::env::var_os("STRUO_TEST_BINARY_CACHE").unwrap())
                .arg("/mirror");
        } else if message == "offline rebuild" {
            fs::remove_dir_all(home.path().join(".cache/struo/toolchains/environments")).unwrap();
            fs::remove_dir_all(project.join(".struo")).unwrap();
        }
        if message != "changed helper" {
            fs::write(
                project.join("app/src/main.rs"),
                format!("// {message}\nfn main() {{ println!(\"{{}}\", env!(\"HELPER\")); }}"),
            )
            .unwrap();
        }
        let output = hermetic_struo(cmd, project, home.path(), &["run", "cargo_app_bin_app"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let log = project.join(".struo/out/cargo_app_bin_app/run/stdout.log");
        assert_eq!(fs::read_to_string(log).unwrap().trim(), message);
    }
}

/// Run `struo` inside `cmd`, a Bubblewrap sandbox that has no host compiler,
/// with the project at `/project` and the home directory at `/home/test`.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn hermetic_struo(mut cmd: Command, project: &Path, home: &Path, args: &[&str]) -> Output {
    cmd.args(["--symlink", "usr/lib", "/lib", "--bind"])
        .arg(project)
        .args(["/project", "--bind"])
        .arg(home)
        .args([
            "/home/test",
            "--ro-bind",
            env!("CARGO_BIN_EXE_struo"),
            "/usr/bin/struo",
            "--clearenv",
            "--setenv",
            "PATH",
            "/usr/bin:/bin",
            "--setenv",
            "HOME",
            "/home/test",
            "--setenv",
            "STRUO_CHANGE_TRACKER",
            "0",
            "--chdir",
            "/project",
            "--",
            "struo",
        ])
        .args(args)
        .output()
        .unwrap()
}

/// A Bubblewrap sandbox with the system libraries, a shell, and the local
/// binary-cache mirror at `/mirror`, but no compiler.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn mirror_sandbox() -> Command {
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.args([
        "--tmpfs",
        "/",
        "--tmpfs",
        "/tmp",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--unshare-net",
    ]);
    for path in ["/usr/lib", "/lib64", "/bin/sh", "/usr/bin/bwrap", "/etc"] {
        cmd.args(["--ro-bind", path, path]);
    }
    cmd.arg("--ro-bind")
        .arg(std::env::var_os("STRUO_TEST_BINARY_CACHE").unwrap())
        .arg("/mirror");
    cmd
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn the_toolchain_never_hides_a_host_store_or_trusts_inherited_mounts() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = root.path();
    fs::write(project.join("struo.toml"), CARGO_WORKSPACE).unwrap();
    fs::write(
        project.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = '1.82.0'",
    )
    .unwrap();
    fs::write(project.join("Cargo.toml"), "[workspace]\nmembers = []").unwrap();
    // A host that already has a Nix store, such as NixOS.
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.args([
        "--tmpfs",
        "/",
        "--tmpfs",
        "/tmp",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--dir",
        "/nix/store",
    ]);
    for path in ["/usr/lib", "/lib64", "/bin/sh", "/usr/bin/bwrap", "/etc"] {
        cmd.args(["--ro-bind", path, path]);
    }
    let output = hermetic_struo(
        cmd,
        project,
        home.path(),
        &["--format", "json", "build", "cargo_app_bin_app"],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains("required_tool_not_found") && stderr.contains("would hide /nix/store"),
        "{stderr}"
    );
    // Variables that claim a mount the process never entered are ignored, so
    // the workspace still refuses to resolve without its toolchain.
    let mut claimed = command(project, home.path(), &["query", "targets"], None);
    for (name, value) in [
        ("STRUO_BOOTSTRAP_ENVIRONMENT", "forged"),
        ("STRUO_BOOTSTRAP_PATH", "/usr/bin"),
        ("STRUO_BOOTSTRAP_TOOL", "rust"),
    ] {
        claimed.env(name, value);
    }
    let output = claimed.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("requires its declared toolchain"),
        "{output:?}"
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
#[ignore = "needs Bubblewrap and STRUO_TEST_BINARY_CACHE pointing to a local mirror with Rust and musl"]
fn a_target_that_reaches_both_toolchains_is_rejected() {
    // `bundle` depends on a workspace with a toolchain and one without. The
    // outer process cannot load the toolchain workspace's targets before the
    // mount, so only the relaunched process sees the whole closure.
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = root.path();
    let member = "[workspace]\nmembers = ['app']\nresolver = '2'";
    let package = "[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'";
    let lock = "version = 3\n[[package]]\nname = 'app'\nversion = '0.1.0'";
    for dir in ["native", "host"] {
        fs::create_dir_all(project.join(dir).join("app/src")).unwrap();
        fs::create_dir_all(project.join(dir).join("app/tests")).unwrap();
        for (path, text) in [
            ("Cargo.toml", member),
            ("app/Cargo.toml", package),
            ("Cargo.lock", lock),
            ("app/src/main.rs", "fn main() {}"),
            ("app/tests/smoke.rs", "#[test]\nfn smoke() {}"),
            (
                "app/build.rs",
                r#"fn main() { assert!(std::path::Path::new(&std::env::var("MUSL_ROOT").unwrap()).exists()); }"#,
            ),
        ] {
            fs::write(project.join(dir).join(path), text).unwrap();
        }
    }
    // Both workspaces bind the same system dependency, which never makes
    // the one without a toolchain part of a build that selects only the other.
    let seed = "[[target]]\nname = 'cargo'\nkind = 'cargo_workspace'\nsrcs = ['Cargo.toml', 'Cargo.lock']\nattrs.resolver_inputs = ['Cargo.toml', 'Cargo.lock', '**/Cargo.toml']\nattrs.bind.app = { MUSL_ROOT = 'musl' }\n";
    fs::write(
        project.join("native/struo.toml"),
        format!("{seed}attrs.toolchain = './rust'\n\n[[target]]\nname = 'rust'\nkind = 'system_dependency'\nattrs.package = 'rust-1.82.0'\nattrs.binary_caches = ['file:///mirror']\n"),
    )
    .unwrap();
    fs::write(project.join("host/struo.toml"), seed).unwrap();
    fs::write(
        project.join("bundle.star"),
        "bundle = target_kind(deps = [dep('deps', [])], verbs = [verb('build', ['default'])])\n",
    )
    .unwrap();
    fs::write(
        project.join("struo.toml"),
        "[modules]\npaths = ['bundle.star']\n\n[[target]]\nname = 'bundle'\nkind = 'bundle'\ndeps = ['native/cargo_app_bin_app', 'host/cargo_app_bin_app']\n\n[[target]]\nname = 'musl'\nkind = 'system_dependency'\nattrs.package = 'musl-1.2.5-x86_64-linux'\nattrs.binary_caches = ['file:///mirror']\n",
    )
    .unwrap();
    // The test target comes from the same seed as the binary, so a build that
    // selects only it still needs the toolchain.
    for (command, target, rejected) in [
        ("build", "bundle", true),
        ("build", "native/cargo_app_bin_app", false),
        ("test", "native/cargo_app_test_smoke", false),
    ] {
        let output = hermetic_struo(mirror_sandbox(), project, home.path(), &[command, target]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if rejected {
            assert!(!output.status.success(), "{target}: {stderr}");
            assert!(
                stderr.contains("mixes Rust targets") && stderr.contains("host/cargo"),
                "{target}: {stderr}"
            );
        } else {
            assert!(output.status.success(), "{target}: {stderr}");
        }
    }
}

#[test]
fn named_system_dependencies_are_discoverable_and_reject_conflicting_pins() {
    let root = tempfile::tempdir().unwrap();
    let schema = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root.path())
        .args(["query", "schema", "system_dependency"])
        .output()
        .unwrap();
    assert!(schema.status.success(), "{schema:?}");
    let schema = String::from_utf8(schema.stdout).unwrap();
    assert!(schema.contains("publicsuffix-list-2024-10-25"));
    let manifest = root.path().join("struo.toml");
    fs::write(
        &manifest,
        r#"[[target]]
name = "lib"
kind = "system_dependency"
attrs.package = "musl-1.2.5-x86_64-linux"
srcs = ["missing.narinfo"]
"#,
    )
    .unwrap();
    let output = build(root.path(), "lib", None);
    assert!(!output.status.success());
    assert!(
        format!("{output:?}").contains("system_dependency_conflict"),
        "{output:?}"
    );
    fs::write(
        manifest,
        "[[target]]\nname = 'lib'\nkind = 'system_dependency'\nattrs.package = 'not-listed'\n",
    )
    .unwrap();
    let output = build(root.path(), "lib", None);
    assert!(!output.status.success());
    assert!(
        format!("{output:?}").contains("musl-1.2.5-x86_64-linux"),
        "{output:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unpinned_script_and_tool_follow_the_advertised_image() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    publish(mirror.path(), TOOL);
    fs::write(
        root.path().join("use.sh"),
        "#!/bin/sh\n# struo tool \"ROOT=package\"\n\"$ROOT/tool\" unpinned\n",
    )
    .unwrap();
    for image in [remote_cache::IMAGE, "sha-next"] {
        let server = remote_cache::start_with_image(image).await;
        configure(root.path(), mirror.path(), TOOL.0, "unused", Some(&server));
        let manifest = root.path().join("struo.toml");
        let text = fs::read_to_string(&manifest).unwrap();
        fs::write(
            manifest,
            text.replace(&format!("execution_image = {:?}", remote_cache::IMAGE), ""),
        )
        .unwrap();
        for _ in 0..2 {
            let output = tokio::task::block_in_place(|| {
                cli(
                    root.path(),
                    home.path(),
                    &["exec", "--remote", "--", "/bin/sh", "use.sh"],
                    Some(&server),
                )
            });
            assert!(output.status.success(), "{output:?}");
            assert_eq!(output.stdout, b"graph tool: unpinned\n");
        }
        let state = server.service.state.lock().await;
        assert_eq!(state.executed.len(), 1);
        assert!(state.platforms[0].contains(&("tuist-image".into(), image.into())));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_tool_actions_cannot_use_worker_programs() {
    let server = remote_cache::start().await;
    let mirror = tempfile::tempdir().unwrap();
    let archive = publish(mirror.path(), TOOL);
    for marker in ["cold", "restored"] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        configure(root.path(), mirror.path(), TOOL.0, marker, Some(&server));
        let probe = r#"#!/bin/sh
# struo tool "TEST_TOOL=package"
if command -v cat || test -r /bin/cat || /bin/cat /dev/null 2>/dev/null; then exit 42; fi
"$TEST_TOOL/tool" "$1"
"#;
        fs::write(root.path().join("probe.sh"), probe).unwrap();
        fs::write(
            root.path().join("consumer.star"),
            CONSUMER
                .replace("roots[0] + \"/tool\"", "\"sh\", \"probe.sh\"")
                .replace("inputs = roots", "inputs = roots + [\"probe.sh\"]"),
        )
        .unwrap();
        let run = |args: &[&str]| {
            tokio::task::block_in_place(|| {
                let result = cli(root.path(), home.path(), args, Some(&server));
                assert!(result.status.success(), "{args:?}: {result:?}");
                result
            })
        };
        for header in ["", "# struo uncached\n"] {
            fs::write(
                root.path().join("use.sh"),
                probe.replace("if command", &format!("{header}if command")),
            )
            .unwrap();
            let result = run(&["exec", "--remote", "--", "/bin/sh", "use.sh", marker]);
            assert_eq!(result.stdout, format!("graph tool: {marker}\n").as_bytes());
        }
        let result = run(&["build", "--remote", "report"]);
        let record: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join(record["outputs"][0].as_str().unwrap())).unwrap(),
            format!("graph tool: {marker}\n")
        );
        if marker == "cold" {
            fs::remove_file(&archive).unwrap();
        }
    }
    assert_eq!(server.service.state.lock().await.executed.len(), 6);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_starlark_consumers_respect_cacheability() {
    let server = remote_cache::start().await;
    let mirror = tempfile::tempdir().unwrap();
    publish(mirror.path(), TOOL);
    for marker in ["cached", "fresh"] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        configure(root.path(), mirror.path(), TOOL.0, marker, Some(&server));
        if marker == "fresh" {
            fs::write(
                root.path().join("consumer.star"),
                CONSUMER.replace("run_action(", "run_action(cacheable = False, "),
            )
            .unwrap();
        }
        for _ in 0..2 {
            let output = tokio::task::block_in_place(|| {
                cli(
                    root.path(),
                    home.path(),
                    &["build", "--remote", "report"],
                    Some(&server),
                )
            });
            assert!(output.status.success(), "{output:?}");
        }
    }
    let state = server.service.state.lock().await;
    let policies = state
        .execution_policies
        .iter()
        .map(|(args, skip, fresh)| (args.last().unwrap().as_str(), *skip, *fresh))
        .collect::<Vec<_>>();
    assert_eq!(
        policies,
        [
            ("cached", false, false),
            ("fresh", true, true),
            ("fresh", true, true)
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn locked_nix_tool_runs_from_shared_cache_in_a_clean_workspace() {
    let server = remote_cache::start().await;
    let mirror = tempfile::tempdir().unwrap();
    let archive = publish(mirror.path(), TOOL);
    // Remote placement selects a distinct output configuration; warm that
    // package action before taking the mirror away for both configurations.
    for marker in ["remote-cold", "remote-restored"] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        configure(root.path(), mirror.path(), TOOL.0, marker, Some(&server));
        let output = tokio::task::block_in_place(|| {
            cli(
                root.path(),
                home.path(),
                &["build", "--remote", "report"],
                Some(&server),
            )
        });
        assert!(output.status.success(), "{output:?}");
        let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let path = record["outputs"][0]
            .as_str()
            .unwrap_or_else(|| panic!("{record}"));
        assert_eq!(
            fs::read_to_string(root.path().join(path)).unwrap(),
            format!("graph tool: {marker}\n")
        );
        if marker == "remote-cold" {
            fs::remove_file(&archive).unwrap();
        }
    }
    let state = server.service.state.lock().await;
    assert_eq!(state.executed.len(), 2, "{:?}", state.executed);
    assert_eq!(state.executed[1].last().unwrap(), "remote-restored");
    drop(state);

    publish(mirror.path(), TOOL);
    for marker in ["cold", "clean-worker"] {
        let root = tempfile::tempdir().unwrap();
        configure(root.path(), mirror.path(), TOOL.0, marker, Some(&server));
        let output = tokio::task::block_in_place(|| build(root.path(), "report", Some(&server)));
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            fs::read_to_string(root.path().join(".struo/out/report/result")).unwrap(),
            format!("graph tool: {marker}\n")
        );
        if marker == "cold" {
            fs::remove_file(&archive).unwrap();
            let output = build(root.path(), "unrelated", Some(&server));
            assert!(!output.status.success());
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("nix_closure_incomplete"),
                "{output:?}"
            );
        }
    }
    let control = tempfile::tempdir().unwrap();
    configure(control.path(), mirror.path(), TOOL.0, "no-cache", None);
    assert!(!build(control.path(), "report", None).status.success());
}

#[allow(clippy::too_many_lines)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn frozen_derivation_runs_remotely_once_and_restores_for_a_new_consumer() {
    let server = remote_cache::start().await;
    let worker = tempfile::tempdir().unwrap();
    let (realizer, inputs, drv, out) = if let Some(fixture) =
        std::env::var_os("STRUO_NIX_SOURCE_FIXTURE")
    {
        let fixture = PathBuf::from(fixture);
        let paths = fs::read_to_string(fixture.join("paths")).unwrap();
        let (drv, out) = paths.trim_end().split_once('\n').unwrap();
        (
            fixture.join("worker"),
            fs::read(fixture.join("inputs.export")).unwrap(),
            drv.to_owned(),
            out.to_owned(),
        )
    } else {
        let realizer = worker.path().join("realizer");
        fs::write(&realizer, "#!/bin/sh\nset -eu\ntest \"$2\" = /nix/store/00000000000000000000000000000000-tool.drv\ntest \"$3\" = /nix/store/11111111111111111111111111111111-tool\ntest \"$4\" = x86_64-linux\necho 'building package' >&2\ncat \"$1\"\n").unwrap();
        fs::set_permissions(&realizer, fs::Permissions::from_mode(0o755)).unwrap();
        (
            realizer,
            STANDARD.decode(TOOL.1).unwrap(),
            "/nix/store/00000000000000000000000000000000-tool.drv".into(),
            "/nix/store/11111111111111111111111111111111-tool".into(),
        )
    };
    for marker in ["source-built", "cached-source"] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        configure(root.path(), worker.path(), TOOL.0, marker, Some(&server));
        let manifest = root.path().join("struo.toml");
        let text = fs::read_to_string(&manifest).unwrap();
        fs::write(
            &manifest,
            text.replace(
                "[infrastructures.tuist]",
                &format!(
                    r#"
[infrastructure.execution.properties.nix]
schema_version = 1
system = "x86_64-linux"
environment = {:?}
realizer = {:?}

[infrastructures.tuist]
"#,
                    remote_cache::IMAGE,
                    realizer.to_str().unwrap()
                ),
            )
            .replace("srcs = [\"output.narinfo\"]", "srcs = [\"inputs.export\"]")
            .replace(
                &format!(
                    "binary_caches = [\"{}\"]",
                    reqwest::Url::from_directory_path(worker.path()).unwrap()
                ),
                &format!("derivation = {drv:?}\nstore_output = {out:?}\nsystem = \"x86_64-linux\""),
            ),
        )
        .unwrap();
        fs::write(root.path().join("inputs.export"), &inputs).unwrap();
        if marker == "source-built" {
            let local = cli(root.path(), home.path(), &["build", "package"], None);
            assert!(!local.status.success());
            assert!(
                String::from_utf8_lossy(&local.stderr).contains("nix_executor_required"),
                "{local:?}"
            );
            fs::write(root.path().join("generate.sh"), "#!/bin/sh\n# struo remote \"tuist\"\n# struo tool \"ROOT=package\"\n# struo output \"generated.txt\"\n\"$ROOT/tool\" generator > generated.txt\n").unwrap();
            fs::write(
                root.path().join("local.sh"),
                "#!/bin/sh\n# struo needs \"generate.sh\"\ncat generated.txt\n",
            )
            .unwrap();
            let output = tokio::task::block_in_place(|| {
                cli(
                    root.path(),
                    home.path(),
                    &["exec", "--", "/bin/sh", "local.sh"],
                    Some(&server),
                )
            });
            assert!(output.status.success(), "{output:?}");
            assert_eq!(output.stdout, b"graph tool: generator\n");
        }
        for (mode, header) in [
            ("cached", ""),
            ("uncached", "# struo uncached\n"),
            ("uncached", "# struo uncached\n"),
        ] {
            fs::write(
                root.path().join("use-tool.sh"),
                format!("#!/bin/sh\n# struo tool \"TEST_TOOL=package\"\n{header}# struo output \"script.txt\"\n\"$TEST_TOOL/tool\" {mode}-{marker} > script.txt\n"),
            )
            .unwrap();
            let result = tokio::task::block_in_place(|| {
                cli(
                    root.path(),
                    home.path(),
                    &["exec", "--remote", "--", "/bin/sh", "use-tool.sh"],
                    Some(&server),
                )
            });
            assert!(result.status.success(), "{result:?}");
            assert_eq!(
                fs::read_to_string(root.path().join("script.txt")).unwrap(),
                format!("graph tool: {mode}-{marker}\n")
            );
            fs::remove_file(root.path().join("script.txt")).unwrap();
        }
        let result = tokio::task::block_in_place(|| {
            cli(
                root.path(),
                home.path(),
                &["build", "--remote", "report"],
                Some(&server),
            )
        });
        assert!(result.status.success(), "{result:?}");
        let record: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        let path = record["outputs"][0].as_str().unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join(path)).unwrap(),
            format!("graph tool: {marker}\n")
        );
    }
    let state = server.service.state.lock().await;
    let policies = state
        .execution_policies
        .iter()
        .filter(|(argv, _, _)| argv.iter().any(|arg| arg == "use-tool.sh"))
        .map(|(_, skip, fresh)| (*skip, *fresh))
        .collect::<Vec<_>>();
    assert_eq!(
        policies,
        [(false, false), (true, true), (true, true)].repeat(2)
    );
    assert_eq!(
        state
            .executed
            .iter()
            .filter(|args| args.ends_with(&[
                realizer.to_str().unwrap().to_owned(),
                "inputs.export".into(),
                drv.clone(),
                out.clone(),
                "x86_64-linux".into()
            ]))
            .count(),
        1,
        "{:?}",
        state.executed
    );
}

#[allow(clippy::too_many_lines)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn frozen_closure_builds_missing_prerequisites_in_order_and_reuses_them() {
    let server = remote_cache::start().await;
    let worker = tempfile::tempdir().unwrap();
    let (realizer, seed, lock, paths) = if let Some(fixture) =
        std::env::var_os("STRUO_NIX_CLOSURE_FIXTURE")
    {
        let fixture = PathBuf::from(fixture);
        (
            fixture.join("worker"),
            fs::read(fixture.join("seed.export")).unwrap(),
            fs::read_to_string(fixture.join("graph.json")).unwrap(),
            fs::read_to_string(fixture.join("paths")).unwrap(),
        )
    } else {
        let realizer = worker.path().join("realizer");
        let leaf = "/nix/store/00000000000000000000000000000000-leaf.drv";
        let middle = "/nix/store/11111111111111111111111111111111-middle.drv";
        let root = "/nix/store/22222222222222222222222222222222-root.drv";
        let output = "/nix/store/33333333333333333333333333333333-root";
        fs::write(
                &realizer,
                format!(r#"#!/bin/sh
set -eu
test "$4" = x86_64-linux
echo "building $2" >&2
case "$2" in
  {leaf}) test "$5" = --export; test "$#" = 5; echo leaf ;;
  {middle}) test "$5" = --export; test "$#" = 6; test "$(cat "$6")" = leaf; echo middle ;;
  {root}) test "$3" = {output}; test "$5" = --portable; test "$#" = 6; test "$(cat "$6")" = middle; cat "$1" ;;
  *) exit 2 ;;
esac
"#),
            ).unwrap();
        fs::set_permissions(&realizer, fs::Permissions::from_mode(0o755)).unwrap();
        let lock = serde_json::json!({"version": 1, "derivations": {
            leaf: {"system": "x86_64-linux", "inputs": []},
            middle: {"system": "x86_64-linux", "inputs": [leaf]},
            root: {"system": "x86_64-linux", "inputs": [middle]},
            "/nix/store/44444444444444444444444444444444-unused.drv": {"system": "unused"},
        }});
        (
            realizer,
            STANDARD.decode(TOOL.1).unwrap(),
            lock.to_string(),
            format!("{leaf}\n{middle}\n{root}\n{output}\n"),
        )
    };
    let paths = paths.lines().collect::<Vec<_>>();
    let [leaf, middle, drv, out] = paths.as_slice() else {
        panic!("expected leaf, middle, root derivation, and output paths");
    };
    for marker in ["closure-cold", "closure-restored"] {
        let root = tempfile::tempdir().unwrap();
        configure(root.path(), worker.path(), TOOL.0, marker, Some(&server));
        let manifest = root.path().join("struo.toml");
        let text = fs::read_to_string(&manifest).unwrap();
        let (before, package) = text.split_once("[[target]]\nname = \"package\"").unwrap();
        let (_, after) = package
            .split_once("[[target]]\nname = \"unrelated\"")
            .unwrap();
        fs::write(
            &manifest,
            format!(
                r#"
{before}
[infrastructure.execution.properties.nix]
schema_version = 2
system = "x86_64-linux"
environment = {:?}
realizer = {:?}

[[target]]
name = "package"
kind = "nix_closure"
srcs = ["graph.json"]

[target.attrs]
seed_export = "seed.export"
derivation = {drv:?}
store_output = {out:?}
system = "x86_64-linux"

[[target]]
name = "unrelated"{after}
"#,
                remote_cache::IMAGE,
                realizer.to_str().unwrap()
            ),
        )
        .unwrap();
        fs::write(root.path().join("seed.export"), &seed).unwrap();
        fs::write(root.path().join("graph.json"), &lock).unwrap();
        let home = tempfile::tempdir().unwrap();
        let result = tokio::task::block_in_place(|| {
            cli(
                root.path(),
                home.path(),
                &["build", "--remote", "report"],
                Some(&server),
            )
        });
        assert!(result.status.success(), "{result:?}");
        let record: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join(record["outputs"][0].as_str().unwrap())).unwrap(),
            format!("graph tool: {marker}\n")
        );
    }
    let state = server.service.state.lock().await;
    let built = state
        .executed
        .iter()
        .filter_map(|argv| {
            let start = argv
                .iter()
                .position(|arg| arg == realizer.to_str().unwrap())?;
            Some(argv[start + 2].as_str())
        })
        .collect::<Vec<_>>();
    assert_eq!(built, [*leaf, *middle, *drv]);
}

#[test]
fn query_and_exec_reject_the_same_invalid_bindings() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    for header in [
        "tool \"tools/\"",
        "tool \"a/my-tool\"\n# struo tool \"b/my.tool\"",
        "tool \"musl\"\n# struo env \"MUSL_ROOT\"",
        "tool \"musl\"\n# struo tool \"MUSL_ROOT=other\"",
        "tool \"1X=p\"",
        "tool \"X=./\"",
        "tool \"PATH=p\"",
        "tool \"X=p\"\n# struo tool \"X=q\"",
        "tool \"X=p\"\n# struo env \"X\"",
        "env \"X\"\n# struo tool \"X=p\"",
    ] {
        fs::write(
            root.path().join("use.sh"),
            format!("#!/bin/sh\n# struo {header}\n"),
        )
        .unwrap();
        let query = cli(
            root.path(),
            home.path(),
            &["query", "script", "use.sh"],
            None,
        );
        let record: serde_json::Value = serde_json::from_slice(&query.stdout).unwrap();
        assert_eq!(record["valid"], false, "{record}");
        assert_eq!(record["diagnostics"][0]["code"], "invalid_script_contract");
        let exec = cli(
            root.path(),
            home.path(),
            &["exec", "--", "/bin/sh", "use.sh"],
            None,
        );
        assert!(!exec.status.success());
        assert!(
            String::from_utf8_lossy(&exec.stderr)
                .contains(record["diagnostics"][0]["message"].as_str().unwrap()),
            "{exec:?}"
        );
    }
}

#[test]
fn tool_names_cannot_shadow_declared_env_even_when_unset() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("use.sh"),
        "#!/bin/sh\n# struo env \"GEN_ROOT\"\n# struo tool \"GEN_ROOT=package\"\n",
    )
    .unwrap();
    for inherited in [false, true] {
        let mut cmd = command(
            root.path(),
            home.path(),
            &["exec", "--", "/bin/sh", "use.sh"],
            None,
        );
        cmd.env_remove("GEN_ROOT");
        if inherited {
            cmd.env("GEN_ROOT", "existing");
        }
        let result = cmd.output().unwrap();
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr)
                .contains("tool binding cannot replace `GEN_ROOT`"),
            "{result:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn isolated_runtime_contract_is_checked_locally_and_remotely() {
    let server = remote_cache::start().await;
    let mirror = tempfile::tempdir().unwrap();
    publish(mirror.path(), TOOL);
    for remote in [None, Some(&server)] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        configure(root.path(), mirror.path(), TOOL.0, "bad-helper", remote);
        let run = |cmd: &str, args: &[&str]| {
            let mut argv = vec![cmd];
            if remote.is_some() {
                argv.push("--remote");
            }
            argv.extend_from_slice(args);
            tokio::task::block_in_place(|| cli(root.path(), home.path(), &argv, remote))
        };
        for runtime in ["/usr/bin/python3", "/usr/bin/node"] {
            fs::write(
                root.path().join("script"),
                format!("#!{runtime}\n# struo tool \"GEN=package\"\n"),
            )
            .unwrap();
            let result = run("exec", &["--", runtime, "script"]);
            assert!(!result.status.success());
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("packaged interpreter"),
                "{result:?}"
            );
        }
        let stale = r#"    env["STRUO_TOOL_SANDBOX_V3"] = _json_encode({"/bin/sh": "stale"})
    out ="#;
        fs::write(
            root.path().join("consumer.star"),
            CONSUMER.replace("    out =", stale),
        )
        .unwrap();
        let result = run("build", &["report"]);
        assert!(!result.status.success(), "{result:?}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("tool runtime digest mismatch"),
            "{result:?}"
        );
    }
}

#[test]
fn isolated_graph_action_keeps_its_entrypoint_with_unrelated_mise_tools() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    publish(mirror.path(), TOOL);
    configure(root.path(), mirror.path(), TOOL.0, "mixed", None);
    fs::write(root.path().join("mise.toml"), "[tools]\npython = '3.12'\n").unwrap();
    fs::write(
        root.path().join("consumer.star"),
        CONSUMER.replace(
            "consumer = target_kind(",
            "consumer = target_kind(\n    tools = [tool(\"sh\")],",
        ),
    )
    .unwrap();
    let mise = home
        .path()
        .join("data/struo/tools/mise")
        .join(struo_core::MANAGED_MISE_VERSION)
        .join("mise");
    fs::create_dir_all(mise.parent().unwrap()).unwrap();
    fs::write(
        &mise,
        "#!/bin/sh\ncase $1 in which) printf /bin/sh;; exec) exit 97;; esac\n",
    )
    .unwrap();
    fs::set_permissions(mise, fs::Permissions::from_mode(0o755)).unwrap();
    let result = cli(root.path(), home.path(), &["build", "report"], None);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        fs::read_to_string(root.path().join(".struo/out/report/result")).unwrap(),
        "graph tool: mixed\n"
    );
}

#[test]
fn bound_bare_interpreters_never_consult_workspace_mise() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    publish(mirror.path(), TOOL);
    configure(root.path(), mirror.path(), TOOL.0, "unused", None);
    fs::write(root.path().join("mise.toml"), "[tools]\npython = '3.12'\n").unwrap();
    let mise = mirror.path().join("mise");
    let invoked = mirror.path().join("invoked");
    fs::write(
        &mise,
        format!("#!/bin/sh\n: > '{}'\nexit 17\n", invoked.display()),
    )
    .unwrap();
    fs::set_permissions(&mise, fs::Permissions::from_mode(0o755)).unwrap();
    let managed = home
        .path()
        .join("data/struo/tools/mise")
        .join(struo_core::MANAGED_MISE_VERSION)
        .join("mise");
    fs::create_dir_all(managed.parent().unwrap()).unwrap();
    fs::copy(&mise, managed).unwrap();
    for runtime in ["sh", "bash", "python3"] {
        fs::write(
            root.path().join("script"),
            format!("#!/usr/bin/env {runtime}\n# struo tool \"GEN=package\"\n\"$GEN/tool\" bare\n"),
        )
        .unwrap();
        let result = command(
            root.path(),
            home.path(),
            &["exec", "--", runtime, "script"],
            None,
        )
        .env("PATH", format!("{}:/usr/bin:/bin", mirror.path().display()))
        .output()
        .unwrap();
        assert!(!invoked.exists(), "{runtime}: {result:?}");
        if runtime == "python3" {
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("packaged interpreter"),
                "{result:?}"
            );
        } else {
            assert!(result.status.success(), "{result:?}");
            assert_eq!(result.stdout, b"graph tool: bare\n");
        }
    }
}

#[test]
fn replacing_an_absolute_entry_program_invalidates_the_bound_action() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    publish(mirror.path(), TOOL);
    configure(root.path(), mirror.path(), TOOL.0, "entry", None);
    let entry = mirror.path().join("entry");
    fs::write(
        root.path().join("consumer.star"),
        CONSUMER.replace("roots[0] + \"/tool\"", &format!("{entry:?}")),
    )
    .unwrap();
    for (version, cache) in [("one", "miss"), ("one", "hit"), ("two", "miss")] {
        fs::write(&entry, format!("#!/bin/sh\necho {version}\n")).unwrap();
        fs::set_permissions(&entry, fs::Permissions::from_mode(0o755)).unwrap();
        let result = cli(root.path(), home.path(), &["build", "report"], None);
        assert!(result.status.success(), "{result:?}");
        let record: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(record["cache"], cache);
        assert_eq!(
            fs::read_to_string(root.path().join(".struo/out/report/result"))
                .unwrap()
                .trim(),
            version
        );
    }
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn bound_tools_exclude_host_programs_by_name_and_absolute_path() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    publish(mirror.path(), TOOL);
    configure(root.path(), mirror.path(), TOOL.0, "probe", None);
    let host = mirror.path().join("tool");
    fs::write(
        root.path().join("probe.sh"),
        format!(
            r#"#!/bin/sh
# struo tool "TEST_TOOL=package"
"$TEST_TOOL/tool" declared || exit 1
if command -v tool || command -v gcc || '{}' 2>/dev/null || test -r '{}' || test -r /usr/lib/git-core/git; then exit 2; fi
exit 0
"#,
            host.display(),
            host.display()
        ),
    )
    .unwrap();
    fs::write(
        root.path().join("consumer.star"),
        CONSUMER
            .replace(
                "roots[0] + \"/tool\", ctx[\"attr\"][\"marker\"]",
                "\"sh\", \"probe.sh\"",
            )
            .replace("inputs = roots", "inputs = roots + [\"probe.sh\"]"),
    )
    .unwrap();
    for version in ["A", "B", "fresh"] {
        fs::write(&host, format!("#!/bin/sh\necho {version}\n")).unwrap();
        fs::set_permissions(&host, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Command::new(&host).output().unwrap().status.success());
        if version == "fresh" {
            fs::remove_dir_all(root.path().join(".struo")).unwrap();
            fs::remove_dir_all(home.path()).unwrap();
            fs::create_dir(home.path()).unwrap();
        }
        let run = |args: &[&str]| {
            let result = command(root.path(), home.path(), args, None)
                .env("PATH", format!("{}:/usr/bin:/bin", mirror.path().display()))
                .output()
                .unwrap();
            assert!(result.status.success(), "{args:?}: {result:?}");
            result
        };
        for mode in ["off", "inputs", "copied-inputs"] {
            let result = run(&["exec", "--sandbox", mode, "--", "/bin/sh", "probe.sh", mode]);
            assert_eq!(result.stdout, b"graph tool: declared\n");
            let record: serde_json::Value = serde_json::from_slice(&result.stderr).unwrap();
            assert_eq!(record["cache"], if version == "B" { "hit" } else { "miss" });
        }
        let result = run(&["build", "report"]);
        let record: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(record["cache"], if version == "B" { "hit" } else { "miss" });
        assert_eq!(
            fs::read(root.path().join(".struo/out/report/result")).unwrap(),
            b"graph tool: declared\n"
        );
        let script = fs::read_to_string(root.path().join("probe.sh")).unwrap();
        fs::write(
            root.path().join("fresh.sh"),
            script.replace("#!/bin/sh", "#!/usr/bin/env sh\n# struo uncached"),
        )
        .unwrap();
        let result = run(&["exec", "--", "sh", "fresh.sh"]);
        assert_eq!(result.stdout, b"graph tool: declared\n");
        let record: serde_json::Value = serde_json::from_slice(&result.stderr).unwrap();
        assert_eq!(record["cache"], "bypass");
    }
}

#[test]
fn scripts_restore_the_same_tool_with_or_without_script_result_caching() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    let archive = publish(mirror.path(), TOOL);
    configure(root.path(), mirror.path(), TOOL.0, "unused", None);
    fs::create_dir(root.path().join("scripts")).unwrap();
    for (script, header) in [("cached", ""), ("fresh", "# struo uncached\n")] {
        fs::write(
            root.path().join(format!("scripts/{script}.sh")),
            format!("#!/bin/sh\n# struo tool \"package\"\n{header}# struo output \"{script}.txt\"\n\"$PACKAGE_ROOT/tool\" {script} > {script}.txt\n"),
        ).unwrap();
    }
    for (script, cache) in [
        ("cached", "miss"),
        ("cached", "hit"),
        ("fresh", "bypass"),
        ("fresh", "bypass"),
    ] {
        let script_path = format!("scripts/{script}.sh");
        let output = cli(
            root.path(),
            home.path(),
            &["exec", "--", "/bin/sh", &script_path],
            None,
        );
        assert!(output.status.success(), "{output:?}");
        let trailer: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(trailer["cache"], cache, "{output:?}");
        let evidence = cli(
            root.path(),
            home.path(),
            &[
                "query",
                "evidence",
                trailer["action_digest"].as_str().unwrap(),
                "--limit",
                "1",
            ],
            None,
        );
        let records: serde_json::Value = serde_json::from_slice(&evidence.stdout).unwrap();
        assert_eq!(records[0]["cache"], cache, "{records}");
        let result = root.path().join(format!("scripts/{script}.txt"));
        assert_eq!(
            fs::read_to_string(&result).unwrap(),
            format!("graph tool: {script}\n")
        );
        fs::remove_file(result).unwrap();
        fs::remove_dir_all(root.path().join(".struo/out/package")).unwrap();
        if cache == "miss" {
            fs::remove_file(&archive).unwrap();
        }
    }
}

#[allow(clippy::too_many_lines)]
#[test]
fn activated_trigger_restores_its_selected_targets_package() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    let archive = publish(mirror.path(), TOOL);
    configure(root.path(), mirror.path(), TOOL.0, "event", None);
    fs::OpenOptions::new()
        .append(true)
        .open(root.path().join("struo.toml"))
        .unwrap()
        .write_all(
            br#"
[[trigger]]
id = "report-main"
on = { event = "vcs.ref_changed", refs = ["refs/heads/main"] }
[[trigger.invoke]]
target = "report"
verb = "build"
configuration = { os = "linux", arch = "x86_64", tokens = [] }
"#,
        )
        .unwrap();
    fs::write(root.path().join(".gitignore"), ".struo/\n").unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(root.path())
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout)
            .unwrap()
            .trim_end()
            .to_owned()
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-qm",
        "initial",
    ]);
    let revision = git(&["rev-parse", "HEAD"]);
    let result = cli(
        root.path(),
        home.path(),
        &["edit", "activate-triggers", "--revision", &revision],
        None,
    );
    assert!(result.status.success(), "{result:?}");
    let event = mirror.path().join("event.json");
    for marker in ["event", "next-event"] {
        let revision = if marker == "event" {
            revision.clone()
        } else {
            let path = root.path().join("struo.toml");
            let manifest = fs::read_to_string(&path)
                .unwrap()
                .replace("marker = \"event\"", "marker = \"next-event\"");
            fs::write(path, manifest).unwrap();
            git(&["add", "struo.toml"]);
            git(&[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "change report",
            ]);
            git(&["rev-parse", "HEAD"])
        };
        fs::write(&event, serde_json::json!({"event":"vcs.ref_changed", "ref":"refs/heads/main", "revision":revision}).to_string()).unwrap();
        let run = cli(
            root.path(),
            home.path(),
            &[
                "run",
                "--trigger",
                "report-main",
                "--event",
                event.to_str().unwrap(),
            ],
            None,
        );
        assert!(run.status.success(), "{run:?}");
        let record: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
        assert_eq!(record["status"], "passed", "{record}");
        let path = record["outcomes"][0]["result"]["outputs"][0]
            .as_str()
            .unwrap_or_else(|| panic!("{record}"));
        assert_eq!(
            fs::read_to_string(root.path().join(path)).unwrap(),
            format!("graph tool: {marker}\n")
        );
        if marker == "event" {
            fs::remove_file(&archive).unwrap();
            fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
        }
    }
}

#[allow(clippy::too_many_lines)]
#[test]
fn only_the_bound_cargo_workspace_package_needs_the_tool() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    configure(root.path(), mirror.path(), TOOL.0, "unused", None);
    fs::OpenOptions::new()
        .append(true)
        .open(root.path().join("struo.toml"))
        .unwrap()
        .write_all(
            br#"
[[target]]
name = "cargo"
kind = "cargo_workspace"
srcs = ["Cargo.toml", "Cargo.lock"]
[target.attrs]
resolver_inputs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml"]
build_script_tools = ["basename"]
bind.codegen = { CODEGEN_ROOT = "package" }
"#,
        )
        .unwrap();
    for (path, content) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"codegen\", \"sibling\", \"native\"]\nresolver = \"2\"\n",
        ),
        ("native/Cargo.toml", "[package]\nname = \"native\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlinks = \"test-lib\"\n"),
        ("native/src/lib.rs", ""),
        ("native/build.rs", r#"fn main() { assert!(std::env::var_os("CODEGEN_ROOT").is_none()); println!("cargo::metadata=include-dir=bound/include"); }"#),
        (
            "codegen/Cargo.toml",
            "[package]\nname = \"codegen\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nnative = { path = \"../native\" }\n",
        ),
        (
            "sibling/Cargo.toml",
            "[package]\nname = \"sibling\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "codegen/build.rs",
            r#"
fn main() {
    assert_eq!(std::env::var("DEP_TEST_LIB_INCLUDE_DIR").unwrap(), "bound/include");
    let basename = std::process::Command::new("basename").arg("a/b").output().unwrap();
    assert_eq!(basename.stdout, b"b\n");
    assert!(std::process::Command::new("/bin/ls").output().is_err());
    let compiler = std::process::Command::new(std::env::var_os("RUSTC").unwrap()).arg("--version").output().unwrap();
    assert!(compiler.status.success(), "{compiler:?}");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("probe.c"), "\n#include <stdio.h>\nint main(void) { puts(\"compiled\"); return 0; }\n").unwrap();
    let built = std::process::Command::new(std::env::var_os("CC").unwrap()).arg(out.join("probe.c")).arg("-o").arg(out.join("probe")).output().unwrap();
    assert!(built.status.success(), "{built:?}");
    assert_eq!(std::process::Command::new(out.join("probe")).output().unwrap().stdout, b"compiled\n");
    let tool = std::path::PathBuf::from(std::env::var_os("CODEGEN_ROOT").unwrap()).join("tool");
    let result = std::process::Command::new(tool).arg("cargo").output().unwrap();
    assert!(result.status.success());
    println!("cargo:rustc-env=GENERATED={}", String::from_utf8(result.stdout).unwrap().trim());
}
"#,
        ),
        (
            "codegen/src/main.rs",
            "fn main() { println!(\"{}\", env!(\"GENERATED\")); }",
        ),
        (
            "sibling/src/main.rs",
            "fn main() { assert!(option_env!(\"CODEGEN_ROOT\").is_none()); }",
        ),
    ] {
        let path = root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let lock = Command::new(env!("CARGO"))
        .current_dir(root.path())
        .args(["generate-lockfile", "--offline"])
        .output()
        .unwrap();
    assert!(lock.status.success(), "{lock:?}");
    let run = |target| {
        let target = format!("cargo_{target}_bin_{target}");
        command(root.path(), home.path(), &["run", &target], None)
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("CARGO", env!("CARGO"))
            .output()
            .unwrap()
    };
    let sibling = run("sibling");
    assert!(sibling.status.success(), "{sibling:?}");
    let archive = publish(mirror.path(), TOOL);
    let stdout = || {
        fs::read_to_string(
            root.path()
                .join(".struo/out/cargo_codegen_bin_codegen/run/stdout.log"),
        )
        .unwrap()
    };
    let result = run("codegen");
    assert!(result.status.success(), "{result:?}");
    assert_eq!(stdout(), "graph tool: cargo\n");
    fs::remove_file(archive).unwrap();
    fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
    let path = root.path().join("codegen/build.rs");
    let source = fs::read_to_string(&path)
        .unwrap()
        .replace("\"cargo\"", "\"restored\"");
    fs::write(path, source).unwrap();
    let result = run("codegen");
    assert!(result.status.success(), "{result:?}");
    assert_eq!(stdout(), "graph tool: restored\n");
}

#[test]
#[cfg(target_os = "macos")]
fn xcode_phase_uses_the_package_as_a_build_input() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    let archive = publish(mirror.path(), TOOL);
    configure(root.path(), mirror.path(), TOOL.0, "unused", None);
    fs::OpenOptions::new()
        .append(true)
        .open(root.path().join("struo.toml"))
        .unwrap()
        .write_all(
            br#"
[[target]]
name = "xcode"
kind = "xcode_workspace"
srcs = ["Generated.xcodeproj/project.pbxproj", "Hello.swift"]
[target.attrs]
project = "Generated.xcodeproj"
bind.Generated."Generate greeting" = { CODEGEN_ROOT = "package" }
"#,
        )
        .unwrap();
    if std::env::var_os("STRUO_TOOLCHAIN_GUARD").is_some() {
        let version = Command::new("xcodebuild").arg("-version").output().unwrap();
        assert!(version.status.success(), "{version:?}");
        let version = String::from_utf8(version.stdout).unwrap();
        let mut lines = version.lines();
        let release = lines.next().unwrap().strip_prefix("Xcode ").unwrap();
        let build = lines
            .next()
            .unwrap()
            .strip_prefix("Build version ")
            .unwrap();
        let mut manifest = fs::OpenOptions::new()
            .append(true)
            .open(root.path().join("struo.toml"))
            .unwrap();
        writeln!(
            manifest,
            r#"
[toolchains.selected]
family = "xcode"
select = {{ version = "{release}", build = "{build}" }}
platforms = ["macos-arm64"]
components = ["macosx"]
facts = "toolchains/xcode.facts.json"
"#
        )
        .unwrap();
        let refresh = cli(
            root.path(),
            home.path(),
            &["edit", "refresh-toolchain-facts", "selected"],
            None,
        );
        assert!(refresh.status.success(), "{refresh:?}");
    }
    let project = include_str!("../../struo-frontend/prelude/examples/xcode-generated-source-e2e/Generated.xcodeproj/project.pbxproj")
        .replace(" packageReferences = (SHARED_PACKAGE);", "")
        .replace(" packageProductDependencies = (SHARED_PRODUCT);", "")
        .replace(r#"echo 'public let generatedGreeting = \"generated\"'"#, r#"printf 'public let generatedGreeting = \"%s\"\n' \"$(\"$CODEGEN_ROOT/tool\" MARKER)\""#)
        .replace("outputPaths =", "inputPaths = (Hello.swift); outputPaths =");
    fs::create_dir(root.path().join("Generated.xcodeproj")).unwrap();
    fs::write(
        root.path().join("Hello.swift"),
        "public func greeting() -> String { generatedGreeting }\n",
    )
    .unwrap();
    for marker in ["cold", "restored"] {
        fs::write(
            root.path().join("Generated.xcodeproj/project.pbxproj"),
            project.replace("MARKER", marker),
        )
        .unwrap();
        let result = cli(root.path(), home.path(), &["build", "Generated"], None);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            fs::read_to_string(root.path().join(".struo/out/Generated/Generated.swift")).unwrap(),
            format!("public let generatedGreeting = \"graph tool: {marker}\"\n")
        );
        if marker == "cold" {
            fs::remove_file(&archive).unwrap();
            fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
        }
    }
}

#[test]
fn a_correctly_pinned_nar_cannot_publish_a_link_outside_its_root() {
    let root = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    publish(mirror.path(), ESCAPING_LINK);
    configure(root.path(), mirror.path(), ESCAPING_LINK.0, "invalid", None);
    let output = build(root.path(), "package", None);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("outside the destination"),
        "{output:?}"
    );
    assert!(!root.path().join(".struo/out/package/root").exists());
}

/// One NAR field: its length, its bytes, and zero padding to eight bytes.
#[cfg(target_os = "linux")]
fn nar_fields(fields: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in fields {
        out.extend((field.len() as u64).to_le_bytes());
        out.extend(field.as_bytes());
        out.resize(out.len().next_multiple_of(8), 0);
    }
    out
}

/// Serve a package whose directory holds `entries` as zstd, and return the
/// `.narinfo` that describes it.
#[cfg(target_os = "linux")]
fn publish_member(
    mirror: &Path,
    name: &str,
    entries: &[(&str, &[&str])],
    references: &str,
) -> String {
    use sha2::Digest as _;
    let mut nar = nar_fields(&["nix-archive-1", "(", "type", "directory"]);
    for (entry, node) in entries {
        nar.extend(nar_fields(&[
            "entry", "(", "name", entry, "node", "(", "type",
        ]));
        nar.extend(nar_fields(node));
        nar.extend(nar_fields(&[")", ")"]));
    }
    nar.extend(nar_fields(&[")"]));
    let digest = sha2::Sha256::digest(&nar);
    let hash = (0..52)
        .rev()
        .map(|group| {
            let bit = group * 5;
            let byte = |index: usize| u16::from(digest.get(index).copied().unwrap_or_default());
            let window = byte(bit / 8) | byte(bit / 8 + 1) << 8;
            char::from(b"0123456789abcdfghijklmnpqrsvwxyz"[usize::from(window >> (bit % 8) & 31)])
        })
        .collect::<String>();
    fs::create_dir_all(mirror.join("nar")).unwrap();
    fs::write(
        mirror.join(format!("nar/{hash}.nar.zst")),
        zstd::encode_all(nar.as_slice(), 3).unwrap(),
    )
    .unwrap();
    // A cache omits References when there are none.
    let references = if references.is_empty() {
        String::new()
    } else {
        format!("References: {references}\n")
    };
    format!("StorePath: /nix/store/{name}\nURL: nar/{hash}.nar.zst\nCompression: zstd\nNarHash: sha256:{hash}\n{references}")
}

#[cfg(target_os = "linux")]
const GENERATOR: &str = "11111111111111111111111111111111-generator";
#[cfg(target_os = "linux")]
const RUNTIME: &str = "22222222222222222222222222222222-runtime";

/// A project with a generator that names its runtime by absolute path, both in
/// a program and through a link.
#[cfg(target_os = "linux")]
fn configure_closure(
    root: &Path,
    mirror: &Path,
    marker: &str,
    server: Option<&remote_cache::Server>,
) {
    configure(root, mirror, TOOL.0, marker, server);
    fs::create_dir_all(root.join("closure")).unwrap();
    let program = format!("#!/bin/sh\n. /nix/store/{RUNTIME}/greeting\nread -r linked < /nix/store/{GENERATOR}/linked\nprintf '%s %s %s\\n' \"$greeting\" \"$linked\" \"$1\"\n");
    let link = format!("/nix/store/{RUNTIME}/note");
    for (name, narinfo) in [
        (
            GENERATOR,
            publish_member(
                mirror,
                GENERATOR,
                &[
                    ("linked", &["symlink", "target", &link]),
                    ("tool", &["regular", "executable", "", "contents", &program]),
                ],
                &format!("{GENERATOR} {RUNTIME}"),
            ),
        ),
        (
            RUNTIME,
            publish_member(
                mirror,
                RUNTIME,
                &[
                    ("greeting", &["regular", "contents", "greeting=hello\n"]),
                    ("note", &["regular", "contents", "linked\n"]),
                ],
                "",
            ),
        ),
    ] {
        fs::write(
            root.join(format!("closure/{}.narinfo", &name[..32])),
            narinfo,
        )
        .unwrap();
    }
    let manifest = root.join("struo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(
        manifest,
        text.replace(
            "srcs = [\"output.narinfo\"]",
            "srcs = [\"closure/*.narinfo\"]",
        ),
    )
    .unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_package_runs_with_everything_it_references() {
    let server = remote_cache::start().await;
    for remote in [None, Some(&server)] {
        let mirror = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        for marker in ["cold", "restored"] {
            let root = tempfile::tempdir().unwrap();
            configure_closure(root.path(), mirror.path(), marker, remote);
            if marker == "restored" {
                fs::remove_dir_all(mirror.path().join("nar")).unwrap();
            }
            let run = |args: &[&str]| {
                let mut args = args.to_vec();
                if remote.is_some() {
                    args.insert(1, "--remote");
                }
                let output =
                    tokio::task::block_in_place(|| cli(root.path(), home.path(), &args, remote));
                assert!(output.status.success(), "{args:?}: {output:?}");
                output
            };
            let result = run(&["build", "report"]);
            let record: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(
                fs::read_to_string(root.path().join(record["outputs"][0].as_str().unwrap()))
                    .unwrap(),
                format!("hello linked {marker}\n")
            );
            fs::write(
                root.path().join("use.sh"),
                format!("#!/bin/sh\n# struo tool \"GEN=package\"\n\"$GEN/tool\" {marker}\n"),
            )
            .unwrap();
            let output = run(&["exec", "--", "/bin/sh", "use.sh"]);
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                format!("hello linked {marker}\n")
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn an_incomplete_or_ambiguous_package_names_what_to_add() {
    let root = tempfile::tempdir().unwrap();
    let mirror = tempfile::tempdir().unwrap();
    configure_closure(root.path(), mirror.path(), "unused", None);
    let runtime = root
        .path()
        .join(format!("closure/{}.narinfo", &RUNTIME[..32]));
    let described = fs::read_to_string(&runtime).unwrap();
    fs::remove_file(&runtime).unwrap();
    let output = build(root.path(), "package", None);
    let error = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        error.contains("nix_closure_incomplete") && error.contains(RUNTIME),
        "{error}"
    );

    fs::write(&runtime, &described).unwrap();
    let other = "33333333333333333333333333333333-other";
    fs::write(
        root.path().join("closure/other.narinfo"),
        described.replace(RUNTIME, other),
    )
    .unwrap();
    let output = build(root.path(), "package", None);
    let error = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        error.contains("nix_closure_root") && error.contains(other) && error.contains(GENERATOR),
        "{error}"
    );

    let manifest = root.path().join("struo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        text.replace(
            "[target.attrs]\nbinary_caches",
            &format!("[target.attrs]\nstore_output = \"/nix/store/{GENERATOR}\"\nbinary_caches"),
        ),
    )
    .unwrap();
    let output = build(root.path(), "report", None);
    assert!(output.status.success(), "{output:?}");
}
