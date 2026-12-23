#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};

const MODULE: &str = r#"
def _rewrite(graph):
    for target in graph.get("targets") or []:
        if target["attrs"]["operation"] in ["tools", "manifest"] and graph.get("deferred") and graph["deferred"][0]["args"].get("fixture_evaluation"):
            target["kind"] = "fixture_manifest"
            target["attrs"] = {"operation": target["attrs"]["operation"]}
    for deferred in graph.get("deferred") or []:
        deferred["implementation"] = "fixture_round"
    return graph

def fixture_round(ctx):
    return _rewrite(swift_package_resolution_round(ctx))

def _seed(ctx):
    state = json_decode(ctx["attr"]["state"])
    return {"roots": ["./selection"], "deferred": [defer_graph(key = "seed", after = [], implementation = "fixture_round", promises = {"selection": "swift_package_metadata"}, args = state)]}

def _manifest(ctx):
    if ctx["attr"]["operation"] == "tools":
        write_path(declare_output("tools-version.txt"), "6.4.0")
    else:
        write_path(declare_output("manifest.json"), _json_encode({"name": "Logging", "toolsVersion": {"_version": "6.4.0"}, "dependencies": [], "targets": [], "products": []}))
    return {}

fixture_manifest = target_kind(attrs = [attr("operation", "string", required = True)], deps = [dep("deps", ["swift_package_metadata"])], providers = ["swift_package_metadata"], verbs = [verb("build", ["default"])], impl = _manifest)
registry_project = target_kind(attrs = [attr("state", "string", required = True)], verbs = [verb("build", ["default"])], resolver = _seed)
"#;

#[test]
fn registry_graph_negotiates_paginates_verifies_extracts_and_replays_offline() {
    check_registry_graph(false, false);
}

#[cfg(target_os = "macos")]
#[test]
fn registry_graph_evaluates_acquired_manifest_without_native_resolution() {
    check_registry_graph(true, false);
}

#[cfg(target_os = "macos")]
#[test]
fn registered_registry_package_compiles_and_replays_without_native_resolution() {
    check_registry_graph(true, true);
}

#[allow(clippy::too_many_lines)]
fn check_registry_graph(native: bool, registered: bool) {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let archive_path = root.path().join("package.zip");
    let generated = Command::new("python3")
        .args(["-c", "import sys,zipfile\nwith zipfile.ZipFile(sys.argv[1], 'w') as z:\n z.writestr('package/Package.swift', '// swift-tools-version: 6.4\\nimport PackageDescription\\nlet package = Package(name: \"Logging\", products: [.library(name: \"Logging\", targets: [\"Logging\"])], targets: [.target(name: \"Logging\")])\\n')\n z.writestr('package/Sources/Logging/value.swift', 'public let value = 23\\n')", archive_path.to_str().unwrap()])
        .output().unwrap();
    assert!(generated.status.success());
    let archive = std::fs::read(archive_path).unwrap();
    let checksum = hex::encode(Sha256::digest(&archive));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let (endpoint, requests, stop) = (endpoint.clone(), requests.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let (mut stream, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                    .unwrap();
                let mut buffer = [0; 8192];
                let size = stream.read(&mut buffer).unwrap();
                let request = String::from_utf8_lossy(&buffer[..size]).to_lowercase();
                let path = request.split_whitespace().nth(1).unwrap().to_string();
                requests.lock().unwrap().push(path.clone());
                let (body, kind, links) = match path.as_str() {
                    "/vendor/logging" => (br#"{"releases":{"1.0.0":{}}}"#.to_vec(), "json", format!("Link: <{endpoint}/vendor/logging?page=2>; rel=\"next\"\r\nLink: <{endpoint}/vendor/logging>; rel=\"canonical\"\r\n")),
                    "/vendor/logging?page=2" => (br#"{"releases":{"2.0.0":{}}}"#.to_vec(), "json", String::new()),
                    "/vendor/logging/2.0.0" => (serde_json::to_vec(&serde_json::json!({"id":"vendor.logging", "version":"2.0.0", "resources":[{"name":"source-archive", "type":"application/zip", "checksum":checksum}]})).unwrap(), "json", String::new()),
                    "/vendor/logging/2.0.0.zip" => (archive.clone(), "zip", String::new()),
                    _ => panic!("unexpected registry request: {path}"),
                };
                let valid_accept = request.contains(&format!(
                    "accept: application/vnd.swift.registry.v1+{kind}\r\n"
                ));
                let status = if valid_accept { 200 } else { 406 };
                write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Type: application/{kind}\r\nContent-Version: 1\r\n{links}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                stream.write_all(&body).unwrap();
            }
        })
    };
    std::fs::write(root.path().join("fixture.star"), MODULE).unwrap();
    if registered {
        std::fs::create_dir_all(root.path().join(".swiftpm/configuration")).unwrap();
        std::fs::write(
            root.path().join(".swiftpm/configuration/registries.json"),
            serde_json::to_vec(
                &serde_json::json!({"version":1,"registries":{"[default]":{"url":endpoint}}}),
            )
            .unwrap(),
        )
        .unwrap();
        std::fs::write(root.path().join("Package.swift"), "// swift-tools-version: 6.4\nimport PackageDescription\nlet package = Package(name: \"Application\", dependencies: [.package(id: \"vendor.logging\", from: \"2.0.0\")], targets: [.executableTarget(name: \"App\", dependencies: [.product(name: \"Logging\", package: \"vendor.logging\")])])\n").unwrap();
        std::fs::create_dir_all(root.path().join("Sources/App")).unwrap();
        std::fs::write(
            root.path().join("Sources/App/main.swift"),
            "import Logging\nprint(value)\n",
        )
        .unwrap();
        std::fs::write(root.path().join("swift-evaluator"), "#!/bin/sh\ncase \" $* \" in\n*' dump-package '*|*' tools-version '*|*' -e '*) exec /usr/bin/swift \"$@\" ;;\n*) echo 'native solving forbidden' >&2; exit 91 ;;\nesac\n").unwrap();
        std::fs::set_permissions(
            root.path().join("swift-evaluator"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    let configure = |cache_only: bool| {
        if registered {
            std::fs::write(root.path().join("struo.star"), format!(r"swift_package_workspace(name = 'swift_package', srcs = ['Package.swift', 'Sources/**/*.swift'], resolver_inputs = ['Package.swift', 'Sources/**/*.swift'], swift = {}, dependency_cache_only = {})
", serde_json::to_string(root.path().join("swift-evaluator").to_str().unwrap()).unwrap(), if cache_only { "True" } else { "False" })).unwrap();
            return;
        }
        let state = serde_json::json!({
            "roots":[{"identity":"vendor.logging", "requirement":{"kind":"registry", "range":["1.0.0", "3.0.0"]}}],
            "selection_name":"selection", "tools_version":"6.4.0", "current_tools_version":"6.4.2",
            "trust_identity":"registry-fixture", "refresh_identity":"initial", "cache_only":cache_only,
            "swift":if native { "/usr/bin/swift" } else { "/must-not-run-native-resolution" }, "toolchain_identity":"fixture-manifest-v1",
            "fixture_evaluation":!native,
            "registry_configuration":{"registries":{"[default]":{"url":endpoint}}, "authentication":{}}
        });
        std::fs::write(root.path().join("struo.star"), format!("load('fixture.star', 'registry_project')\nmodules(paths = ['fixture.star'])\nregistry_project(name = 'app', state = {})\n", serde_json::to_string(&state.to_string()).unwrap())).unwrap();
    };
    let build = |home: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args([
                "--format",
                "json",
                "build",
                if registered {
                    "swift_package"
                } else {
                    "selection"
                },
            ])
            .env("HOME", home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap()
    };
    configure(false);
    let cold = build(home.path());
    stop.store(true, Ordering::SeqCst);
    worker.join().unwrap();
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    assert_eq!(
        *requests.lock().unwrap(),
        [
            "/vendor/logging",
            "/vendor/logging?page=2",
            "/vendor/logging/2.0.0",
            "/vendor/logging/2.0.0.zip"
        ]
    );
    if registered {
        let executable = walkdir::WalkDir::new(root.path().join(".struo/out"))
            .into_iter()
            .filter_map(Result::ok)
            .find(|entry| entry.file_type().is_file() && entry.file_name() == "App")
            .expect("compiled registry consumer");
        let output = Command::new(executable.path()).output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"23\n");
    }
    let selection_path = walkdir::WalkDir::new(root.path().join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_name() == "selection.json")
        .unwrap()
        .into_path();
    let first = std::fs::read(&selection_path).unwrap();
    let selection: serde_json::Value = serde_json::from_slice(&first).unwrap();
    let pin = selection["pins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["identity"] == "vendor.logging")
        .unwrap();
    assert_eq!(pin["version"], "2.0.0");
    let source = selection["sources"]
        .as_object()
        .unwrap()
        .values()
        .find(|source| !source["local"].as_bool().unwrap_or(false))
        .unwrap()["path"]
        .as_str()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.path().join(source).join("Sources/Logging/value.swift"))
            .unwrap(),
        "public let value = 23\n"
    );
    let lock: serde_json::Value =
        serde_json::from_str(selection["lock"]["contents"].as_str().unwrap()).unwrap();
    assert_eq!(lock["pins"][0]["kind"], "registry");
    assert_eq!(
        lock["pins"][0]["state"],
        serde_json::json!({"version":"2.0.0"})
    );
    assert!(!root.path().join("Package.resolved").exists());
    std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
    configure(true);
    let replay = build(home.path());
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert_eq!(std::fs::read(selection_path).unwrap(), first);
    if registered {
        for args in [
            vec!["query", "targets"],
            vec!["query", "affected-tests", "--changed-path", "Package.swift"],
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_struo"))
                .current_dir(root.path())
                .args(args)
                .env("HOME", home.path())
                .env("XDG_CACHE_HOME", home.path().join("cache"))
                .env("XDG_STATE_HOME", home.path().join("state"))
                .env("STRUO_CHANGE_TRACKER", "0")
                .env("STRUO_CACHE_PROVIDER", "local")
                .output()
                .unwrap();
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
        }
    }
    let empty_home = tempfile::tempdir().unwrap();
    std::fs::remove_dir_all(root.path().join(".struo")).unwrap();
    assert!(
        !build(empty_home.path()).status.success(),
        "cold cache-only registry resolution succeeded"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn native_configuration_uses_foundation_context_and_rejects_aliases() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let selected = root.join("selected-home");
    let poison = root.join("analysis-home");
    for (home, endpoint) in [
        (&selected, "https://selected.invalid"),
        (&poison, "https://wrong.invalid"),
    ] {
        for suffix in [
            "Library/org.swift.swiftpm/configuration",
            ".swiftpm/configuration",
            "xdg/swiftpm/configuration",
        ] {
            let config = home.join(suffix);
            std::fs::create_dir_all(&config).unwrap();
            std::fs::write(
                config.join("registries.json"),
                serde_json::json!({"version": 1, "registries": {"[default]": {"url": endpoint}}})
                    .to_string(),
            )
            .unwrap();
        }
    }
    std::fs::write(root.join("fixture.star"), r#"
def _capture(ctx):
    selected = workspace_root() + "/selected-home"
    context = _swiftpm_native_context("/usr/bin/swift", {"HOME": selected + "/unrelated", "CFFIXED_USER_HOME": selected, "XDG_CONFIG_HOME": selected + "/xdg"})
    config = _swiftpm_registry_configuration_at(workspace_root(), context)
    return {"roots": ["./capture"], "targets": [{"name": "capture", "kind": "configuration_capture", "attrs": {"contents": _json_encode({"home": context["locations"]["home"], "endpoint": _swiftpm_registry_endpoint(config, "vendor.logging"), "publication": config["publication_authority"], "guard_count": len(config["guards"])})}}]}

def _write(ctx):
    write_path(declare_output("configuration.json"), ctx["attr"]["contents"])
    return {}

configuration_capture = target_kind(attrs = [attr("contents", "string", required = True)], verbs = [verb("build", ["default"])], impl = _write)
configuration_project = target_kind(verbs = [verb("build", ["default"])], resolver = _capture)
"#).unwrap();
    std::fs::write(
        root.join("struo.star"),
        r#"load("fixture.star", "configuration_project")

modules(
    paths = ["fixture.star"],
)

configuration_project(
    name = "project",
)
"#,
    )
    .unwrap();
    let build = |mirror: Option<&std::path::Path>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .current_dir(&root)
            .args(["--format", "json", "build", "project"])
            .env("HOME", &poison)
            .env("XDG_CONFIG_HOME", poison.join("xdg"))
            .env("XDG_CACHE_HOME", poison.join("cache"))
            .env("XDG_STATE_HOME", poison.join("state"))
            .env_remove("SWIFTPM_MIRROR_CONFIG")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local");
        if let Some(mirror) = mirror {
            command.env("SWIFTPM_MIRROR_CONFIG", mirror);
        }
        command.output().unwrap()
    };
    let first = build(None);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let path = walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_name() == "configuration.json")
        .unwrap()
        .into_path();
    let captured: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(captured["home"], selected.to_str().unwrap());
    assert_eq!(
        captured["endpoint"],
        "https://selected.invalid/vendor/logging"
    );
    assert_eq!(captured["publication"], false);
    assert!(captured["guard_count"].as_u64().unwrap() >= 8);
    let missing = root.join("missing/mirrors.json");
    assert!(build(Some(&missing)).status.success());
    let malformed = root.join("missing/../mirrors.json");
    assert!(
        !build(Some(&malformed)).status.success(),
        "missing ancestor bypassed lexical path validation"
    );
    let library = selected.join("Library");
    let relocated = selected.join("relocated-library");
    std::fs::rename(&library, &relocated).unwrap();
    std::os::unix::fs::symlink(&relocated, &library).unwrap();
    let aliased = build(None);
    assert!(
        !aliased.status.success(),
        "native configuration alias was accepted"
    );
    assert!(
        String::from_utf8_lossy(&aliased.stderr).contains("aliases are unsupported"),
        "{}",
        String::from_utf8_lossy(&aliased.stderr)
    );
}

#[cfg(target_os = "macos")]
#[test]
fn dependency_manifest_rejects_its_own_native_mirror_configuration() {
    check_dependency_manifest_mirrors(false);
}

#[cfg(target_os = "macos")]
#[test]
fn nested_dependency_manifest_checks_the_evaluated_workspace_relative_root() {
    check_dependency_manifest_mirrors(true);
}

#[cfg(target_os = "macos")]
fn check_dependency_manifest_mirrors(nested: bool) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let home = root.join("home");
    let dependency = root.join("dependency");
    std::fs::create_dir_all(dependency.join(".swiftpm/configuration")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(dependency.join("Package.swift"), "// swift-tools-version: 6.4\nimport PackageDescription\nlet package = Package(name: \"Dependency\")\n").unwrap();
    std::fs::write(dependency.join(".swiftpm/configuration/mirrors.json"), r#"{"version":1,"object":[{"original":"https://original.invalid/source.git","mirror":"https://replacement.invalid/other.git"}]}"#).unwrap();
    let owner = if nested {
        root.join("packages/A")
    } else {
        root.clone()
    };
    std::fs::create_dir_all(&owner).unwrap();
    let source = if nested {
        "dependency"
    } else {
        dependency.to_str().unwrap()
    };
    let target = format!(
        r"swift_package_metadata(name = 'manifest', operation = 'manifest', source = {}, swift = '/usr/bin/swift', toolchain_identity = 'fixture', environment = {{'HOME': {home}, 'CFFIXED_USER_HOME': {home}}})",
        serde_json::to_string(source).unwrap(),
        home = serde_json::to_string(home.to_str().unwrap()).unwrap()
    );
    let manifest = if nested {
        format!("directory('packages/A', lambda: {target})\n")
    } else {
        format!("{target}\n")
    };
    std::fs::write(root.join("struo.star"), manifest).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(&root)
        .args([
            "--format",
            "json",
            "build",
            if nested {
                "packages/A/manifest"
            } else {
                "manifest"
            },
        ])
        .env("HOME", &home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env_remove("SWIFTPM_MIRROR_CONFIG")
        .env_remove("XDG_CONFIG_HOME")
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "dependency mirror rewriting was accepted"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("mirrors require graph-owned mapping"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
