#![cfg(unix)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[allow(dead_code)]
#[path = "support/tuist_execution.rs"]
mod remote_cache;

fn succeeds(output: Output) -> String {
    assert!(
        output.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    String::from_utf8(output.stdout).unwrap()
}

fn package(
    origin: &Path,
    zig: &str,
    name: &str,
    manifest: &str,
    source: &str,
) -> (PathBuf, String) {
    let root = origin.join(name);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("build.zig.zon"), manifest).unwrap();
    std::fs::write(root.join("src/root.zig"), source).unwrap();
    let archive = origin.join(format!("{name}.tar.gz"));
    assert!(Command::new("tar")
        .arg("czf")
        .arg(&archive)
        .arg("-C")
        .arg(origin)
        .arg(name)
        .status()
        .unwrap()
        .success());
    let probe = origin.join("probe");
    std::fs::create_dir_all(&probe).unwrap();
    std::fs::write(
        probe.join("build.zig"),
        "pub fn build(_: *@import(\"std\").Build) void {}\n",
    )
    .unwrap();
    let pin = succeeds(
        Command::new(zig)
            .current_dir(&probe)
            .args(["fetch", "--global-cache-dir", ".cache"])
            .arg(&archive)
            .output()
            .unwrap(),
    );
    (archive, pin.trim().to_string())
}

struct Workspace {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
}

impl Workspace {
    fn new(
        zig: &str,
        archive: &Path,
        pin: &str,
        marker: &str,
        server: Option<&remote_cache::Server>,
    ) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("build.zig.zon"),
            format!(
            ".{{ .dependencies = .{{ .mid = .{{ .url = \"file://{}\", .hash = \"{pin}\" }} }} }}",
            archive.display(),
        ),
        )
        .unwrap();
        std::fs::write(root.path().join("test.zig"), format!(
            "const std = @import(\"std\");\ntest \"{marker}\" {{ try std.testing.expectEqual(@as(u32, 8), @import(\"mid\").value); }}\n",
        )).unwrap();
        let mut manifest = format!(
            r#"
[[target]]
name = "dependencies"
kind = "zig_dependencies"
srcs = ["build.zig.zon"]
[target.attrs]
vendor_dir = "zig-pkg"
zig = {zig:?}

[[target]]
name = "tests"
kind = "zig_test"
srcs = ["test.zig"]
deps = ["dependencies"]
[target.attrs]
main = "test.zig"
zig = {zig:?}
strip = true
"#
        );
        if let Some(server) = server {
            write!(manifest, "\n[infrastructure.cache]\nprovider = \"tuist\"\n[infrastructures.tuist]\nkind = \"tuist\"\nurl = {:?}\naccount = \"test\"\nproject = \"zig\"\n", server.url).unwrap();
        }
        std::fs::write(root.path().join("struo.toml"), manifest).unwrap();
        Self {
            root,
            home: tempfile::tempdir().unwrap(),
        }
    }

    fn test(&self, server: Option<&remote_cache::Server>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .arg("-C")
            .arg(self.root.path())
            .args(["--format", "json", "test", "tests"])
            .env("HOME", self.home.path())
            .env("XDG_CACHE_HOME", self.home.path().join("cache"))
            .env("XDG_STATE_HOME", self.home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env_remove("TUIST_TOKEN")
            .env("STRUO_CACHE_PROVIDER", "local");
        if let Some(server) = server {
            command
                .env_remove("STRUO_CACHE_PROVIDER")
                .env("TUIST_TOKEN", "test-token")
                .env("TUIST_CACHE_ENDPOINT", &server.grpc);
        }
        command.output().unwrap()
    }
}

#[test]
#[ignore = "requires Zig 0.16; run with SPEC_ZIG pointing to the compiler"]
#[allow(clippy::too_many_lines)]
fn zig_compiles_a_ready_package_while_its_selected_set_is_still_downloading() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    for same_batch in [false, true] {
        let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
        let origin = tempfile::tempdir().unwrap();
        let (archive, pin) = package(origin.path(), &zig, "slow",
        ".{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{ \"build.zig.zon\", \"src\" } }",
        "pub const value: u32 = 8;\n");
        let workspace = Workspace::new(&zig, &archive, &pin, "same selected set", None);
        let root = workspace.root.path();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let (fast_archive, fast_pin) = package(origin.path(), &zig, "fast",
        ".{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{ \"build.zig.zon\", \"src\" } }",
        "pub const value: u32 = 8;\n");
        let (parent_archive, parent_pin) = package(origin.path(), &zig, "parent",
        &format!(".{{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{{ \"build.zig.zon\", \"src\" }}, .dependencies = .{{ .child = .{{ .url = \"http://{address}/slow.tar.gz\", .hash = \"{pin}\" }} }} }}"),
        "pub const value: u32 = 8;\n");
        let (slow_url, slow_pin) = if same_batch {
            (format!("http://{address}/slow.tar.gz"), &pin)
        } else {
            (format!("file://{}", parent_archive.display()), &parent_pin)
        };
        std::fs::write(
            root.join("build.zig.zon"),
            format!(
                r#".{{ .dependencies = .{{
        .fast = .{{ .url = "file://{}", .hash = "{fast_pin}" }},
        .slow = .{{ .url = "{slow_url}", .hash = "{slow_pin}" }},
    }} }}"#,
                fast_archive.display(),
            ),
        )
        .unwrap();
        let mut config = std::fs::read_to_string(root.join("struo.toml")).unwrap();
        let graph = struo_frontend::load_graph_workspace(root).unwrap();
        let fast = graph
            .iter()
            .find(|target| {
                target.kind == "zig_package"
                    && target.label.name.starts_with("zig-package-fast_x45_")
            })
            .unwrap();
        config = config.replace(
            "deps = [\"dependencies\"]",
            &format!("deps = [{:?}]", fast.label.id),
        );
        config.push_str("\n[[target]]\nname = \"all\"\nkind = \"readiness_group\"\ndeps = [\"tests\", \"dependencies\"]\n");
        std::fs::write(
            root.join("struo.toml"),
            format!("[modules]\npaths = [\"readiness.star\"]\n\n{config}"),
        )
        .unwrap();
        std::fs::write(root.join("readiness.star"), r#"
def _readiness_group(ctx):
    return {}
readiness_group = target_kind(deps = [dep("deps", ["struo_test_info", "zig_dependency_set"])], capabilities = [capability("build", [])], impl = _readiness_group)
"#).unwrap();
        std::fs::write(root.join("test.zig"), "const std = @import(\"std\"); test \"ready\" { try std.testing.expectEqual(@as(u32, 8), @import(\"fast\").value); }\n").unwrap();
        let binary = root.join(".struo/out/tests/tests");
        let body = std::fs::read(archive).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(30);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("slow acquisition never connected: {error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            while !binary.is_file() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            let ready = binary.is_file();
            if ready {
                write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
                stream.write_all(&body).unwrap();
            } else {
                stream
                .write_all(
                    b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            }
            ready
        });
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args(["--format", "json", "build", "all"])
            .env("HOME", workspace.home.path())
            .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
            .env("XDG_STATE_HOME", workspace.home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap();
        assert!(
            server.join().unwrap(),
            "fast compilation waited for its unrelated sibling: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        succeeds(output);
        succeeds(workspace.test(None));
        let replayed = succeeds(
            Command::new(env!("CARGO_BIN_EXE_struo"))
                .arg("-C")
                .arg(root)
                .args(["--format", "json", "query", "targets"])
                .env("HOME", workspace.home.path())
                .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
                .env("XDG_STATE_HOME", workspace.home.path().join("state"))
                .env("STRUO_CHANGE_TRACKER", "0")
                .env("STRUO_CACHE_PROVIDER", "local")
                .output()
                .unwrap(),
        );
        let replayed: serde_json::Value = serde_json::from_str(&replayed).unwrap();
        assert!(replayed
            .as_array()
            .unwrap()
            .iter()
            .any(|target| target["id"] == fast.label.id));
    }
}

#[test]
#[ignore = "requires Zig 0.16; run with SPEC_ZIG pointing to the compiler"]
fn zig_updates_propose_native_pins_without_mutating_sources_or_reusing_stale_metadata() {
    use sha2::{Digest, Sha256};

    let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
    let origin = tempfile::tempdir().unwrap();
    let manifest = ".{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{ \"build.zig.zon\", \"src\" }, .dependencies = .{ .unavailable = .{ .url = \"file:///must-not-fetch-recursive-dependency.tar.gz\", .hash = \"mid-2.0.0-lEwZkIMAAACUuRP9CTJRFwQe0ffcn9pG2HqdaiYApCPE\" } } }";
    let (archive, first_pin) = package(
        origin.path(),
        &zig,
        "mid",
        manifest,
        "pub const value: u32 = 8;\n",
    );
    let workspace = Workspace::new(&zig, &archive, &first_pin, "update", None);
    let root = workspace.root.path();
    let original = std::fs::read_to_string(root.join("build.zig.zon"))
        .unwrap()
        .replace(&format!(", .hash = \"{first_pin}\""), "")
        .replace(".{ .dependencies", "// untouched\r\n.{ .dependencies");
    std::fs::write(root.join("build.zig.zon"), &original).unwrap();
    let mut config = std::fs::read_to_string(root.join("struo.toml")).unwrap();
    write!(config, "\n[[target]]\nname = \"update\"\nkind = \"zig_dependency_update\"\nsrcs = [\"build.zig.zon\"]\n[target.attrs]\nzig = {zig:?}\n\n[[target]]\nname = \"update_mid\"\nkind = \"zig_dependency_update\"\nsrcs = [\"build.zig.zon\"]\n[target.attrs]\npackages = [\"mid\"]\nzig = {zig:?}\n").unwrap();
    std::fs::write(root.join("struo.toml"), config).unwrap();
    let build = || {
        succeeds(
            Command::new(env!("CARGO_BIN_EXE_struo"))
                .arg("-C")
                .arg(root)
                .args(["--format", "json", "build", "update"])
                .env("HOME", workspace.home.path())
                .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
                .env("XDG_STATE_HOME", workspace.home.path().join("state"))
                .env("STRUO_CHANGE_TRACKER", "0")
                .env("STRUO_CACHE_PROVIDER", "local")
                .output()
                .unwrap(),
        )
    };
    build();
    let proposal_root = root.join(".struo/out/update");
    let first = std::fs::read_to_string(proposal_root.join("proposed.zon")).unwrap();
    assert!(first.contains(&first_pin), "{first}");
    build();
    assert_eq!(
        std::fs::read_to_string(proposal_root.join("proposed.zon")).unwrap(),
        first
    );
    let transaction: serde_json::Value =
        serde_json::from_slice(&std::fs::read(proposal_root.join("transaction.json")).unwrap())
            .unwrap();
    assert_eq!(transaction["updates"][0]["destination"], "build.zig.zon");
    assert_eq!(
        transaction["updates"][0]["expected"]["digest"],
        hex::encode(Sha256::digest(original.as_bytes()))
    );
    assert_eq!(transaction["updates"][0]["change"]["path"], "proposed.zon");
    assert_eq!(
        transaction["updates"][0]["change"]["digest"],
        blake3::hash(first.as_bytes()).to_hex().to_string()
    );
    assert_eq!(
        std::fs::read_to_string(root.join("build.zig.zon")).unwrap(),
        original
    );
    assert!(!root.join(".struo/out/tests/tests").exists());
    assert!(!root.join("zig-pkg").exists());

    let (_, second_pin) = package(
        origin.path(),
        &zig,
        "mid",
        manifest,
        "pub const value: u32 = 19;\n",
    );
    assert_ne!(first_pin, second_pin);
    let config = std::fs::read_to_string(root.join("struo.toml")).unwrap();
    std::fs::write(
        root.join("struo.toml"),
        config.replace(
            "vendor_dir = \"zig-pkg\"",
            "vendor_dir = \"third_party/zig\"",
        ),
    )
    .unwrap();
    build();
    let second = std::fs::read_to_string(proposal_root.join("proposed.zon")).unwrap();
    assert!(second.contains(&second_pin), "{second}");
    assert!(!second.contains(&first_pin), "{second}");
    assert_eq!(
        std::fs::read_to_string(root.join("build.zig.zon")).unwrap(),
        original
    );
}

#[test]
#[ignore = "requires Zig 0.16; run with SPEC_ZIG pointing to the compiler"]
fn zig_updates_select_lazy_sources_and_convert_native_locations_in_nested_packages() {
    let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
    let origin = tempfile::tempdir().unwrap();
    let (archive, pin) = package(
        origin.path(),
        &zig,
        "mid",
        ".{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{ \"build.zig.zon\", \"src\" } }",
        "pub const value = 7;\n",
    );
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::create_dir(root.join("app")).unwrap();
    std::fs::write(root.join("struo.toml"), "").unwrap();
    let original = format!(
        r#"// preserve
.{{ .@"\xff" = 1, .dependencies = .{{
    .selected = .{{ .url = "file://{}", .lazy = true }},
    .unselected = .{{ .url = "https://invalid.test/do-not-fetch.tar.gz", .hash = "unselected", .lazy = true }},
    .to_local = .{{ .url = "https://invalid.test/old.tar.gz", .hash = "old", .lazy = true }},
    .to_remote = .{{ .path = "old", .lazy = true }},
    .flag_only = .{{ .url = "file:///does-not-exist.tar.gz", .hash = "existing-pin", .lazy = true }},
    .removed = .{{ .path = "removed" }},
}} }}
"#,
        archive.display()
    );
    std::fs::write(root.join("app/build.zig.zon"), &original).unwrap();
    std::fs::write(
        root.join("app/struo.toml"),
        format!(
            r#"[[target]]
name = "update"
kind = "zig_dependency_update"
srcs = ["build.zig.zon"]
[target.attrs]
zig = {zig:?}
packages = ["selected"]
remove = ["removed"]
[target.attrs.updates.to_local]
path = "new-local"
lazy = false
[target.attrs.updates.flag_only]
lazy = false
[target.attrs.updates.to_remote]
url = "file://{}"
"#,
            archive.display()
        ),
    )
    .unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args(["--format", "json", "build", "app/update"])
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap()
    };
    succeeds(run());
    let proposal = root.join(".struo/out/app/update");
    let proposed = std::fs::read_to_string(proposal.join("proposed.zon")).unwrap();
    assert!(proposed.starts_with("// preserve\n"), "{proposed}");
    assert_eq!(proposed.matches(&pin).count(), 2, "{proposed}");
    assert!(proposed.contains(".unselected = .{ .url = \"https://invalid.test/do-not-fetch.tar.gz\", .hash = \"unselected\", .lazy = true }"), "{proposed}");
    assert!(
        proposed.contains(".path = \"new-local\"") && proposed.contains(".lazy = false"),
        "{proposed}"
    );
    assert!(
        !proposed.contains("old.tar.gz") && !proposed.contains(".removed"),
        "{proposed}"
    );
    assert!(!proposed.contains(".path = \"old\""), "{proposed}");
    assert!(proposed.contains(".flag_only = .{ .url = \"file:///does-not-exist.tar.gz\", .hash = \"existing-pin\", .lazy = false }"), "{proposed}");
    let transaction: serde_json::Value =
        serde_json::from_slice(&std::fs::read(proposal.join("transaction.json")).unwrap()).unwrap();
    assert_eq!(
        transaction["updates"][0]["destination"],
        "app/build.zig.zon"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("app/build.zig.zon")).unwrap(),
        original
    );
    let config = std::fs::read_to_string(root.join("app/struo.toml")).unwrap();
    std::fs::write(
        root.join("app/struo.toml"),
        format!("{config}hash = \"wrong-pin\"\n"),
    )
    .unwrap();
    let rejected = run();
    assert!(!rejected.status.success());
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(error.contains("not the requested `wrong-pin`"), "{error}");
    assert_eq!(
        std::fs::read_to_string(root.join("app/build.zig.zon")).unwrap(),
        original
    );
}

#[test]
#[ignore = "requires Zig 0.16; run with SPEC_ZIG pointing to the compiler"]
#[allow(
    clippy::too_many_lines,
    reason = "Keeps archive races and publication guards in one scenario"
)]
fn zig_updates_accept_native_file_uris_and_bind_the_archive_bytes_probed() {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::PermissionsExt;

    let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
    let origin = tempfile::tempdir().unwrap();
    let (archive, pin) = package(
        origin.path(),
        &zig,
        "mid",
        ".{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{ \"build.zig.zon\", \"src\" } }",
        "pub const value = 7;\n",
    );
    let workspace = Workspace::new(&zig, &archive, &pin, "uris", None);
    let root = workspace.root.path();
    std::fs::create_dir(root.join("vendor")).unwrap();
    let local = root.join("vendor/source package.tar.gz");
    std::fs::copy(&archive, &local).unwrap();
    let expected = hex::encode(Sha256::digest(std::fs::read(&local).unwrap()));
    let wrapper = origin.path().join("zig-wrapper");
    std::fs::write(&wrapper, format!("#!/bin/sh\nif [ \"$1\" = fetch ]; then printf changed > {local:?}; fi\nexec {zig:?} \"$@\"\n")).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = format!(
        "[[target]]\nname = \"update\"\nkind = \"zig_dependency_update\"\nsrcs = [\"build.zig.zon\"]\n[target.attrs]\nzig = {wrapper:?}\n"
    );
    for (package, uri) in [
        ("", "file:vendor/source%20package.tar.gz".to_string()),
        (
            "",
            format!("file:{}/vendor/source%20package.tar.gz", root.display()),
        ),
        (
            "",
            format!("file://{}/vendor/source%20package.tar.gz", root.display()),
        ),
        (
            "",
            format!(
                "file://ignored{}/vendor/source%20package.tar.gz?x=/wrong#x=/wrong",
                root.display()
            ),
        ),
        (
            "app",
            format!("file:{}/vendor/source%20package.tar.gz", root.display()),
        ),
    ] {
        std::fs::copy(&archive, &local).unwrap();
        std::fs::create_dir_all(root.join(package)).unwrap();
        std::fs::write(root.join("struo.toml"), "").unwrap();
        std::fs::write(root.join(package).join("struo.toml"), &config).unwrap();
        let selected = if package.is_empty() {
            "update"
        } else {
            "app/update"
        };
        let manifest = root.join(package).join("build.zig.zon");
        let source = format!(".{{ .dependencies = .{{ .mid = .{{ .url = {uri:?} }} }} }}");
        std::fs::write(&manifest, &source).unwrap();
        succeeds(
            Command::new(env!("CARGO_BIN_EXE_struo"))
                .arg("-C")
                .arg(root)
                .args(["--format", "json", "build", selected])
                .env("HOME", workspace.home.path())
                .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
                .env("XDG_STATE_HOME", workspace.home.path().join("state"))
                .env("STRUO_CHANGE_TRACKER", "0")
                .env("STRUO_CACHE_PROVIDER", "local")
                .output()
                .unwrap(),
        );
        let proposal = root.join(".struo/out").join(selected);
        let proposed = std::fs::read_to_string(proposal.join("proposed.zon")).unwrap();
        assert!(
            proposed.contains(&uri) && proposed.contains(&pin),
            "{proposed}"
        );
        let transaction: serde_json::Value =
            serde_json::from_slice(&std::fs::read(proposal.join("transaction.json")).unwrap())
                .unwrap();
        let archive_read = transaction["reads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|read| read["path"] == "vendor/source package.tar.gz")
            .expect("the workspace archive actually probed");
        assert_eq!(archive_read["expected"]["digest"], expected);
        assert_eq!(std::fs::read(&local).unwrap(), b"changed");
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), source);
        for check in [true, false] {
            let mut publish = Command::new(env!("CARGO_BIN_EXE_struo"));
            publish
                .current_dir(root)
                .args(["--format", "json", "edit", "sources", "--file"])
                .arg(proposal.join("transaction.json"))
                .arg("--outputs")
                .arg(&proposal);
            if check {
                publish.arg("--check");
            }
            assert!(
                !publish.output().unwrap().status.success(),
                "stale archive accepted"
            );
            assert_eq!(std::fs::read_to_string(&manifest).unwrap(), source);
        }
        std::fs::copy(&archive, &local).unwrap();
        succeeds(
            Command::new(env!("CARGO_BIN_EXE_struo"))
                .current_dir(root)
                .args(["--format", "json", "edit", "sources", "--file"])
                .arg(proposal.join("transaction.json"))
                .arg("--outputs")
                .arg(&proposal)
                .arg("--check")
                .output()
                .unwrap(),
        );
    }
}

#[test]
fn zig_updates_reject_ambiguous_file_uris_without_acquisition() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("nested/child")).unwrap();
    std::os::unix::fs::symlink("nested/child", root.join("alias")).unwrap();
    std::fs::write(root.join("archive.tar.gz"), b"different archive").unwrap();
    std::fs::write(root.join("nested/archive.tar.gz"), b"native archive").unwrap();
    std::fs::write(root.join("nested\\archive.tar.gz"), b"backslash archive").unwrap();
    std::fs::write(root.join("struo.toml"), "[[target]]\nname = \"update\"\nkind = \"zig_dependency_update\"\nsrcs = [\"build.zig.zon\"]\n[target.attrs]\nzig = \"/missing-zig-must-not-run\"\n").unwrap();
    for (uri, code) in [
        (
            format!("file://ignored?x={}/archive.tar.gz", root.display()),
            "zig_file_uri_path_required",
        ),
        (
            format!("file://ignored#x={}/archive.tar.gz", root.display()),
            "zig_file_uri_path_required",
        ),
        (
            format!("file:{}/alias/../archive.tar.gz", root.display()),
            "zig_update_url_parent_path",
        ),
        (
            format!("file:{}/alias/%2e%2e/archive.tar.gz", root.display()),
            "zig_update_url_parent_path",
        ),
        (
            format!("file:{}/nested%5Carchive.tar.gz", root.display()),
            "zig_update_url_backslash_path",
        ),
        (
            "file:nested%5carchive.tar.gz".to_string(),
            "zig_update_url_backslash_path",
        ),
        (
            "file:nested\\archive.tar.gz".to_string(),
            "zig_update_url_backslash_path",
        ),
        ("C:/archive.tar.gz".to_string(), "zig_update_url_invalid"),
        ("C:\\archive.tar.gz".to_string(), "zig_update_url_invalid"),
        ("C:archive.tar.gz".to_string(), "zig_update_url_invalid"),
        (
            format!("file:{}", root.display()),
            "zig_update_url_directory",
        ),
    ] {
        std::fs::write(
            root.join("build.zig.zon"),
            format!(".{{ .dependencies = .{{ .source = .{{ .url = {uri:?} }} }} }}"),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args(["--format", "json", "build", "update"])
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(code), "{error}");
    }
    assert!(!root.join(".struo/out/update/proposed.zon").exists());
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "Keeps preimage rejection, publication and recovery in one scenario"
)]
fn zig_updates_without_acquisition_bind_manifest_and_configuration_preimages() {
    use sha2::{Digest, Sha256};

    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("team/app")).unwrap();
    let config = "[[target]]\nname = \"update\"\nkind = \"zig_dependency_update\"\nsrcs = [\"build.zig.zon\"]\n[target.attrs]\nzig = \"/missing-zig-must-not-run\"\n[target.attrs.updates.local]\npath = \"new\"\n";
    let source = ".{ .dependencies = .{ .local = .{ .path = \"old\", .lazy = true } } }\n";
    std::fs::write(root.join("struo.toml"), "").unwrap();
    std::fs::write(root.join("team/app/struo.toml"), config).unwrap();
    std::fs::write(root.join("team/app/build.zig.zon"), source).unwrap();
    succeeds(
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args(["--format", "json", "build", "team/app/update"])
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap(),
    );
    let proposal = root.join(".struo/out/team/app/update");
    let proposed = std::fs::read_to_string(proposal.join("proposed.zon")).unwrap();
    assert_eq!(proposed, source.replace("\"old\"", "\"new\""));
    let transaction: serde_json::Value =
        serde_json::from_slice(&std::fs::read(proposal.join("transaction.json")).unwrap()).unwrap();
    let reads = transaction["reads"]
        .as_array()
        .expect("semantic input read set");
    for (path, bytes) in [
        ("struo.toml", ""),
        ("team/app/struo.toml", config),
        ("team/app/build.zig.zon", source),
    ] {
        let read = reads.iter().find(|read| read["path"] == path).unwrap();
        assert_eq!(read["expected"]["kind"], "sha256");
        assert_eq!(
            read["expected"]["digest"],
            hex::encode(Sha256::digest(bytes.as_bytes()))
        );
    }
    let absence = reads
        .iter()
        .find(|read| read["path"] == "team/struo.toml")
        .unwrap();
    assert_eq!(absence["expected"]["kind"], "absent");
    let retained = std::fs::read(proposal.join("transaction.json")).unwrap();
    std::fs::remove_dir_all(root.join(".struo/out")).unwrap();
    succeeds(
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args(["--format", "json", "build", "team/app/update"])
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap(),
    );
    assert_eq!(
        std::fs::read(proposal.join("transaction.json")).unwrap(),
        retained
    );
    assert_eq!(
        std::fs::read_to_string(root.join("team/app/build.zig.zon")).unwrap(),
        source
    );
    let publish = |check: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .current_dir(root)
            .arg("-C")
            .arg(root)
            .args([
                "--format",
                "json",
                "edit",
                "sources",
                "--file",
                ".struo/out/team/app/update/transaction.json",
                "--outputs",
                ".struo/out/team/app/update",
            ])
            .env("STRUO_CHANGE_TRACKER", "0");
        if check {
            command.arg("--check");
        }
        command.output().unwrap()
    };
    succeeds(publish(true));
    assert_eq!(
        std::fs::read_to_string(root.join("team/app/build.zig.zon")).unwrap(),
        source
    );
    for (path, changed) in [
        (
            "struo.toml",
            "# changed workspace configuration\n".to_string(),
        ),
        (
            "team/struo.toml",
            "# newly introduced ancestor\n".to_string(),
        ),
        (
            "team/app/struo.toml",
            format!("{config}# changed package configuration\n"),
        ),
        (
            "team/app/build.zig.zon",
            format!("{source}// concurrent native edit\n"),
        ),
    ] {
        let path = root.join(path);
        let before = std::fs::read(&path).ok();
        std::fs::write(&path, &changed).unwrap();
        for check in [true, false] {
            let rejected = publish(check);
            assert!(
                !rejected.status.success(),
                "stale proposal accepted: {}",
                path.display()
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
        }
        if let Some(before) = before {
            std::fs::write(&path, before).unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
    }
    let original_proposal = std::fs::read(proposal.join("proposed.zon")).unwrap();
    std::fs::write(proposal.join("proposed.zon"), b"tampered proposal").unwrap();
    assert!(!publish(false).status.success());
    assert_eq!(
        std::fs::read_to_string(root.join("team/app/build.zig.zon")).unwrap(),
        source
    );
    std::fs::write(proposal.join("proposed.zon"), original_proposal).unwrap();
    succeeds(publish(false));
    assert_eq!(
        std::fs::read_to_string(root.join("team/app/build.zig.zon")).unwrap(),
        proposed
    );
    let recovered = succeeds(
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root)
            .args(["--format", "json", "edit", "recover-sources"])
            .output()
            .unwrap(),
    );
    assert!(recovered.contains("false"), "{recovered}");
    std::fs::write(
        root.join("team/app/struo.toml"),
        config.replace(
            "path = \"new\"",
            "url = \"/bare-path-is-not-a-manifest-uri\"",
        ),
    )
    .unwrap();
    let rejected = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(root)
        .args(["--format", "json", "build", "team/app/update"])
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("zig_update_url_invalid"));
}

#[test]
#[ignore = "requires Zig 0.16; run with SPEC_ZIG pointing to the compiler"]
fn zig_local_metadata_inputs_and_transitive_lazy_aliases_preserve_native_modules() {
    let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
    let origin = tempfile::tempdir().unwrap();
    let (archive, pin) = package(origin.path(), &zig, "mid",
        ".{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{ \"build.zig.zon\", \"src\" } }",
        "pub const value: u32 = 8;\n");
    let workspace = Workspace::new(&zig, &archive, &pin, "local", None);
    let root = workspace.root.path();
    std::fs::write(
        root.join("build.zig.zon"),
        ".{ .dependencies = .{ .a = .{ .path = \"a\" }, .b = .{ .path = \"b\" } } }",
    )
    .unwrap();
    for (name, alias, lazy) in [("a", "leaf", ""), ("b", "renamed", ", .lazy = true")] {
        std::fs::create_dir(root.join(name)).unwrap();
        let location = if name == "b" {
            "file:../../../not-consumed.tar.gz".to_string()
        } else {
            format!("file://{}", archive.display())
        };
        std::fs::write(root.join(name).join("build.zig.zon"), format!(".{{ .name = .{name}, .dependencies = .{{ .{alias} = .{{ .url = \"{location}\", .hash = \"{pin}\"{lazy} }}, .unused = .{{ .url = \"file:../../../must-not-fetch.tar.gz\", .hash = \"mid-2.0.0-lEwZkIMAAACUuRP9CTJRFwQe0ffcn9pG2HqdaiYApCPE\", .lazy = true }} }} }}")).unwrap();
        std::fs::write(root.join(name).join("build.zig"), format!("const std = @import(\"std\"); pub fn build(b: *std.Build) void {{ _ = b.addModule(\"{name}\", .{{ .root_source_file = b.path(\"api.zig\") }}); }}\n")).unwrap();
        std::fs::write(
            root.join(name).join("api.zig"),
            format!("pub const value = @import(\"{alias}\").value;\n"),
        )
        .unwrap();
    }
    std::fs::write(root.join("test.zig"), "const std = @import(\"std\"); test \"lazy diamond\" { try std.testing.expectEqual(@as(u32, 8), @import(\"b\").value); }\n").unwrap();
    let mut config = std::fs::read_to_string(root.join("struo.toml")).unwrap();
    write!(config, "\n[[target]]\nname = \"other\"\nkind = \"zig_dependencies\"\nsrcs = [\"build.zig.zon\"]\n[target.attrs]\npackages = [\"a\"]\nzig = {zig:?}\n").unwrap();
    std::fs::write(
        root.join("struo.toml"),
        config.replace(
            "srcs = [\"build.zig.zon\"]",
            "srcs = [\"build.zig.zon\", \"a/build.zig.zon\", \"b/build.zig.zon\"]",
        ),
    )
    .unwrap();
    succeeds(workspace.test(None));
    std::fs::write(root.join("struo.toml"), config).unwrap();
    succeeds(workspace.test(None));
    let mut remote = Vec::new();
    for (name, alias, lazy) in [("a", "leaf", ""), ("b", "renamed", ", .lazy = true")] {
        let location = if name == "b" {
            "file:../../../not-consumed.tar.gz".to_string()
        } else {
            format!("file://{}", archive.display())
        };
        let (source, hash) = package(origin.path(), &zig, name,
            &format!(".{{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{{ \"build.zig.zon\", \"src\" }}, .dependencies = .{{ .{alias} = .{{ .url = \"{location}\", .hash = \"{pin}\"{lazy} }}, .unused = .{{ .url = \"file:../../../must-not-fetch.tar.gz\", .hash = \"mid-2.0.0-lEwZkIMAAACUuRP9CTJRFwQe0ffcn9pG2HqdaiYApCPE\", .lazy = true }} }} }}"),
            &format!("pub const value = @import(\"{alias}\").value;\n"));
        remote.push(format!(
            ".{name} = .{{ .url = \"file://{}\", .hash = \"{hash}\" }}",
            source.display()
        ));
    }
    std::fs::write(
        root.join("build.zig.zon"),
        format!(".{{ .dependencies = .{{ {} }} }}", remote.join(", ")),
    )
    .unwrap();
    succeeds(workspace.test(None));
}

#[test]
#[ignore = "requires Zig 0.16; run with SPEC_ZIG pointing to the compiler"]
fn zig_manual_vendor_selection_excludes_unselected_packages_and_rejects_unknown_aliases() {
    let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("fast/src")).unwrap();
    std::fs::write(root.join("fast/build.zig.zon"), ".{ .name = .fast }").unwrap();
    std::fs::write(
        root.join("fast/src/root.zig"),
        "pub const value: u32 = 8;\n",
    )
    .unwrap();
    std::fs::write(root.join("build.zig.zon"), ".{ .dependencies = .{ .fast = .{ .path = \"fast\" }, .broken = .{ .path = \"missing\" } } }").unwrap();
    std::fs::write(root.join("test.zig"), "const std = @import(\"std\"); test \"selected\" { try std.testing.expectEqual(@as(u32, 8), @import(\"fast\").value); }\n").unwrap();
    let config = format!("[[target]]\nname = \"dependencies\"\nkind = \"zig_dependencies\"\nsrcs = [\"build.zig.zon\"]\n[target.attrs]\nvendor_dir = \"manual\"\npackages = [\"fast\"]\nzig = {zig:?}\n\n[[target]]\nname = \"tests\"\nkind = \"zig_test\"\nsrcs = [\"test.zig\"]\ndeps = [\"dependencies\"]\n[target.attrs]\nmain = \"test.zig\"\nstrip = true\nzig = {zig:?}\n");
    std::fs::write(root.join("struo.toml"), &config).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args(["--format", "json", "test", "tests"])
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap()
    };
    succeeds(run());
    std::fs::create_dir_all(root.join("other/src")).unwrap();
    std::fs::create_dir_all(root.join("shared/src")).unwrap();
    for name in ["fast", "other"] {
        std::fs::write(root.join(name).join("build.zig.zon"), format!(".{{ .name = .{name}, .dependencies = .{{ .shared = .{{ .path = \"../shared\" }} }} }}")).unwrap();
        std::fs::write(
            root.join(name).join("src/root.zig"),
            "pub const value = @import(\"shared\").value;\n",
        )
        .unwrap();
    }
    std::fs::write(root.join("shared/build.zig.zon"), ".{ .name = .shared }").unwrap();
    std::fs::write(
        root.join("shared/src/root.zig"),
        "pub const value: u32 = 8;\n",
    )
    .unwrap();
    std::fs::write(root.join("build.zig.zon"), ".{ .dependencies = .{ .fast = .{ .path = \"fast\" }, .other = .{ .path = \"other\" }, .broken = .{ .path = \"missing\" } } }").unwrap();
    std::fs::write(root.join("struo.toml"), format!("{config}\n[[target]]\nname = \"other_dependencies\"\nkind = \"zig_dependencies\"\nsrcs = [\"build.zig.zon\"]\n[target.attrs]\nvendor_dir = \"manual\"\npackages = [\"other\"]\nzig = {zig:?}\n")).unwrap();
    succeeds(run());
    std::fs::write(
        root.join("struo.toml"),
        config.replace("packages = [\"fast\"]", "packages = [\"typo\"]"),
    )
    .unwrap();
    let unknown = run();
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8_lossy(&unknown.stderr).contains("unknown Zig dependency `typo`"),
        "{}",
        String::from_utf8_lossy(&unknown.stderr)
    );
}

#[test]
#[ignore = "requires Zig 0.16; run with SPEC_ZIG pointing to the compiler"]
fn zig_verified_alias_types_ignore_helper_import_order() {
    let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
    let origin = tempfile::tempdir().unwrap();
    let (archive, pin) = package(origin.path(), &zig, "mid",
        ".{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{ \"build.zig.zon\", \"src\" } }",
        "pub const Token = struct { value: u32 };\n");
    let workspace = Workspace::new(&zig, &archive, &pin, "identity", None);
    let root = workspace.root.path();
    std::fs::write(root.join("build.zig.zon"), format!(".{{ .dependencies = .{{ .a = .{{ .url = \"file://{}\", .hash = \"{pin}\" }}, .b = .{{ .url = \"file://{}\", .hash = \"{pin}\" }} }} }}", archive.display(), archive.display())).unwrap();
    std::fs::write(root.join("test.zig"), "const std = @import(\"std\"); test \"same native package\" { try std.testing.expect(@import(\"a\").Token == @import(\"b\").Token); }\n").unwrap();
    let mut config = std::fs::read_to_string(root.join("struo.toml")).unwrap();
    config = config.replace("[[target]]\nname = \"tests\"", "[target.attrs.package_deps]\na = [\"one\", \"two\"]\nb = [\"two\", \"one\"]\n\n[[target]]\nname = \"tests\"");
    for name in ["one", "two"] {
        std::fs::write(
            root.join(format!("{name}.zig")),
            "pub const value: u32 = 1;\n",
        )
        .unwrap();
        write!(config, "\n[[target]]\nname = \"{name}\"\nkind = \"zig_library\"\nsrcs = [\"{name}.zig\"]\n[target.attrs]\nmain = \"{name}.zig\"\n").unwrap();
    }
    std::fs::write(root.join("struo.toml"), config).unwrap();
    succeeds(workspace.test(None));
}

#[test]
#[ignore = "requires Zig 0.16; run with SPEC_ZIG pointing to the compiler"]
fn resolved_zig_graph_replays_for_queries_and_affected_tests_without_acquisition() {
    let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
    let origin = tempfile::tempdir().unwrap();
    let (archive, pin) = package(
        origin.path(),
        &zig,
        "mid",
        ".{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{ \"build.zig.zon\", \"src\" } }",
        "pub const value: u32 = 8;\n",
    );
    let workspace = Workspace::new(&zig, &archive, &pin, "replay", None);
    let root = workspace.root.path();
    let mut config = std::fs::read_to_string(root.join("struo.toml")).unwrap();
    write!(config, "\n[[target]]\nname = \"control\"\nkind = \"zig_test\"\nsrcs = [\"control.zig\"]\n[target.attrs]\nmain = \"control.zig\"\nzig = {zig:?}\n").unwrap();
    std::fs::write(root.join("struo.toml"), config).unwrap();
    std::fs::write(root.join("control.zig"), "test \"independent\" {}\n").unwrap();
    succeeds(workspace.test(None));
    let query = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args(["--format", "json"])
            .args(args)
            .env("HOME", workspace.home.path())
            .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
            .env("XDG_STATE_HOME", workspace.home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap()
    };
    succeeds(query(&["query", "targets"]));
    let generated_source = walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .map(Result::unwrap)
        .find(|entry| {
            entry
                .path()
                .ends_with(format!("zig-pkg/{pin}/src/root.zig"))
        })
        .unwrap()
        .path()
        .strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    std::fs::remove_dir_all(root.join(".struo/out")).unwrap();
    let targets = succeeds(query(&["query", "targets"]));
    let targets: serde_json::Value = serde_json::from_str(&targets).unwrap();
    assert!(targets
        .as_array()
        .unwrap()
        .iter()
        .any(|target| target["kind"] == "zig_package"));
    let tests = succeeds(query(&["query", "tests"]));
    assert!(
        tests.contains("tests") && tests.contains("control"),
        "{tests}"
    );
    let affected = succeeds(query(&[
        "query",
        "affected-tests",
        "--changed-path",
        "test.zig",
    ]));
    assert!(affected.contains("tests"), "{affected}");
    assert!(!affected.contains("control"), "{affected}");
    let affected = succeeds(query(&[
        "query",
        "affected-tests",
        "--changed-path",
        &generated_source,
    ]));
    assert!(affected.contains("tests"), "{affected}");
    assert!(!affected.contains("control"), "{affected}");
    assert!(
        !root.join(".struo/out").exists(),
        "queries executed acquisition"
    );
    let manifest = std::fs::read_to_string(root.join("build.zig.zon")).unwrap();
    std::fs::write(
        root.join("build.zig.zon"),
        format!("{manifest}\n// native edit\n"),
    )
    .unwrap();
    let stale = query(&["query", "tests"]);
    assert!(!stale.status.success(), "stale resolved graph accepted");
    assert!(!root.join(".struo/out").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Zig 0.16; run with SPEC_ZIG pointing to the compiler"]
async fn recursive_zig_packages_restore_remotely_without_the_origin_in_another_checkout() {
    let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
    let origin = tempfile::tempdir().unwrap();
    let (leaf_archive, leaf_pin) = package(
        origin.path(),
        &zig,
        "leaf",
        ".{ .name = .leaf, .version = \"1.0.0\", .fingerprint = 0xc69f00e75e70192d, .paths = .{ \"build.zig.zon\", \"src\" } }",
        "pub const value: u32 = 7;\n",
    );
    let (archive, pin) = package(
        origin.path(),
        &zig,
        "mid",
        &format!(
            ".{{ .name = .mid, .version = \"2.0.0\", .fingerprint = 0x41aef4ce90194c94, .paths = .{{ \"build.zig.zon\", \"src\" }}, .dependencies = .{{ .leaf = .{{ .url = \"file://{}\", .hash = \"{leaf_pin}\" }} }} }}",
            leaf_archive.display(),
        ),
        "pub const value = @import(\"leaf\").value + 1;\n",
    );
    let server = remote_cache::start().await;
    let first = Workspace::new(&zig, &archive, &pin, "checkout A", Some(&server));
    tokio::task::block_in_place(|| succeeds(first.test(Some(&server))));
    let reads = server.service.state.lock().await.batch_reads.len();
    drop(first);
    drop(origin);
    let second = Workspace::new(&zig, &archive, &pin, "checkout B", Some(&server));
    tokio::task::block_in_place(|| succeeds(second.test(Some(&server))));
    let result = std::fs::read_to_string(
        second
            .root
            .path()
            .join(".struo/out/tests/test/test_results.json"),
    )
    .unwrap();
    let log = std::fs::read_to_string(
        second
            .root
            .path()
            .join(".struo/out/tests/test/zig-test.log"),
    )
    .unwrap();
    assert!(log.contains("checkout B"), "{log}");
    assert!(result.contains("\"status\":\"passed\""), "{result}");
    assert!(server.service.state.lock().await.batch_reads.len() > reads);
    assert!(!second.root.path().join("zig-pkg").exists());
    let control = Workspace::new(&zig, &archive, &pin, "no remote cache", None);
    assert!(!tokio::task::block_in_place(|| control.test(None))
        .status
        .success());
}
