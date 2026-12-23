#![cfg(unix)]

use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

fn git(path: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(path)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn cli(root: &Path, home: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .arg("-C")
        .arg(root)
        .args(args)
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env_remove("TUIST_TOKEN");
    if home.join("bin").is_dir() {
        let path = std::env::join_paths(
            std::iter::once(home.join("bin"))
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        command.env("PATH", path);
    }
    command.output().unwrap()
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn legacy_dependency_surface_never_delegates_solving_or_building_to_swiftpm() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("bin")).unwrap();
    let marker = root.path().join("native-invoked");
    for tool in ["swift", "swiftc", "xcrun"] {
        let executable = home.path().join("bin").join(tool);
        std::fs::write(
            &executable,
            format!(
                "#!/bin/sh\nprintf invoked > '{}'\nexit 86\n",
                marker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let source = "// swift-tools-version: 6.4\nimport PackageDescription\nlet package = Package(name: \"Root\")\n";
    let resolved = "{\"version\":3,\"pins\":[]}\n";
    std::fs::write(root.path().join("Package.swift"), source).unwrap();
    std::fs::write(root.path().join("Package.resolved"), resolved).unwrap();
    std::fs::write(
        root.path().join("graph.json"),
        serde_json::json!({
            "struo_manifest": source,
            "struo_resolved": resolved,
            "struo_inputs": {"Package.swift": source, "Package.resolved": resolved},
            "identity": "root", "dependencies": []
        })
        .to_string(),
    )
    .unwrap();
    for attributes in [
        "",
        "_lazy_resolution = True",
        "graph_file = 'graph.json'",
        "graph_file = 'graph.json', _lazy_resolution = True",
    ] {
        std::fs::write(root.path().join("struo.star"), format!(r"swift_package_dependencies(name = 'Packages', srcs = ['Package.swift', 'Package.resolved', 'graph.json'], products = ['Root'], allow_network = True, vendor_path = 'Vendor', build_flags = ['resolve'], {attributes})
")).unwrap();
        if attributes.starts_with("graph_file") && !attributes.contains("_lazy_resolution") {
            success(&cli(root.path(), home.path(), &["query", "targets"]));
        }
        let output = cli(
            root.path(),
            home.path(),
            &["--format", "json", "build", "Packages"],
        );
        assert!(!output.status.success(), "legacy native build was accepted");
        let error = String::from_utf8_lossy(&output.stderr);
        let report: serde_json::Value = error
            .lines()
            .find_map(|line| serde_json::from_str(line).ok())
            .unwrap_or_else(|| panic!("missing JSON diagnostic: {error}"));
        let diagnostic = &report["error"]["diagnostics"][0];
        assert_eq!(diagnostic["code"], "swift_package_native_solver_removed");
        assert_eq!(diagnostic["target"], "Packages");
        assert_eq!(diagnostic["attribute"], "kind");
        assert!(diagnostic["repairs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|repair| { repair.as_str().unwrap().contains("swift_package_workspace") }));
        assert!(!marker.exists(), "legacy rejection invoked a native tool");
    }
}

fn manifest(name: &str, dependencies: &str) -> String {
    let references = if dependencies.is_empty() {
        ""
    } else if name == "Root" {
        "\"Library\""
    } else {
        "\"Leaf\""
    };
    format!(
        "// swift-tools-version:5.1\nimport PackageDescription\nlet package = Package(name: {name:?}, products: [.library(name: {name:?}, targets: [{name:?}])], dependencies: [{dependencies}], targets: [.target(name: {name:?}, dependencies: [{references}])])\n"
    )
}

fn configure(root: &Path) {
    std::fs::write(
        root.join("struo.star"),
        r#"swift_package_lock_update(
    name = "lock-update",
    srcs = ["Package.*"],
)
"#,
    )
    .unwrap();
}

#[cfg(target_os = "macos")]
fn native_accepts_candidate(root: &Path, home: &Path, proposed: &str) {
    success(
        &Command::new("swift")
            .current_dir(root)
            .args([
                "package",
                "--disable-sandbox",
                "--force-resolved-versions",
                "resolve",
            ])
            .env("HOME", home)
            .output()
            .unwrap(),
    );
    assert_eq!(
        std::fs::read_to_string(root.join("Package.resolved")).unwrap(),
        proposed
    );
}

#[test]
fn static_native_lock_candidate_captures_declarations_without_publication_authority() {
    check_static_native_lock_candidate("5.1");
}

#[test]
fn modern_static_native_lock_candidate_preserves_native_schema_and_bytes() {
    check_static_native_lock_candidate("6.4");
}

#[allow(clippy::too_many_lines)]
fn check_static_native_lock_candidate(tools: &str) {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let origin = tempfile::tempdir().unwrap();
    let leaf = origin.path().join("Leaf");
    let library = origin.path().join("Library");
    for (repository, name, dependencies) in [
        (&leaf, "Leaf", String::new()),
        (
            &library,
            "Library",
            format!(
                ".package(url: {:?}, .exact(\"1.0.0\"))",
                format!("file://{}", leaf.display())
            ),
        ),
    ] {
        std::fs::create_dir(repository).unwrap();
        git(repository, &["init", "-q"]);
        git(repository, &["config", "user.name", "Fixture"]);
        git(
            repository,
            &["config", "user.email", "fixture@example.invalid"],
        );
        std::fs::write(
            repository.join("Package.swift"),
            manifest(name, &dependencies).replace("version:5.1", &format!("version:{tools}")),
        )
        .unwrap();
        std::fs::create_dir_all(repository.join(format!("Sources/{name}"))).unwrap();
        std::fs::write(
            repository.join(format!("Sources/{name}/Value.swift")),
            "public let value = 1\n",
        )
        .unwrap();
        git(repository, &["add", "."]);
        git(repository, &["commit", "-qm", "fixture"]);
        git(repository, &["tag", "1.0.0"]);
    }
    let source = manifest(
        "Root",
        &format!(
            ".package(url: {:?}, from: \"1.0.0\")",
            format!("file://{}", library.display())
        ),
    )
    .replace("version:5.1", &format!("version:{tools}"));
    configure(root.path());
    std::fs::write(root.path().join("Package.swift"), &source).unwrap();
    std::fs::create_dir_all(root.path().join("Sources/Root")).unwrap();
    std::fs::write(
        root.path().join("Sources/Root/Value.swift"),
        "public let value = 1\n",
    )
    .unwrap();
    std::fs::create_dir(home.path().join("bin")).unwrap();
    let wrapper = home.path().join("bin/git");
    let changed = source.replace("1.0.0", "9.0.0");
    std::fs::write(
        &wrapper,
        format!(
            r"#!/usr/bin/env python3
import os, pathlib, subprocess, sys
marker = pathlib.Path({marker:?})
if 'ls-remote' in sys.argv and not marker.exists():
    marker.write_text('A-B-A')
    manifest = pathlib.Path({manifest:?})
    assert manifest.read_text() == {source:?}
    manifest.write_text({changed:?})
    try:
        result = subprocess.run(['/usr/bin/git'] + sys.argv[1:])
    finally:
        manifest.write_text({source:?})
    sys.exit(result.returncode)
os.execv('/usr/bin/git', ['/usr/bin/git'] + sys.argv[1:])
",
            marker = home.path().join("aba-observed").to_str().unwrap(),
            manifest = root.path().join("Package.swift").to_str().unwrap()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    success(&cli(root.path(), home.path(), &["build", "lock-update"]));
    assert_eq!(
        std::fs::read_to_string(home.path().join("aba-observed")).unwrap(),
        "A-B-A"
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("Package.swift")).unwrap(),
        source
    );
    assert!(!root.path().join("Package.resolved").exists());
    let outputs = root.path().join(".struo/out/lock-update");
    let proposed = std::fs::read_to_string(outputs.join("Package.resolved")).unwrap();
    let lock: serde_json::Value = serde_json::from_str(&proposed).unwrap();
    assert_eq!(lock["version"], if tools == "5.1" { 1 } else { 3 });
    let pins = if tools == "5.1" {
        &lock["object"]["pins"]
    } else {
        &lock["pins"]
    }
    .as_array()
    .unwrap();
    if tools != "5.1" {
        assert_eq!(
            lock["originHash"],
            hex::encode(Sha256::digest(source.as_bytes()))
        );
    }
    assert_eq!(pins.len(), 2);
    assert!(pins.iter().any(|pin| pin[if tools == "5.1" {
        "repositoryURL"
    } else {
        "location"
    }] == library.to_str().unwrap()
        && pin["state"]["revision"] == git(&library, &["rev-parse", "HEAD"])));
    assert!(pins.iter().any(|pin| pin[if tools == "5.1" {
        "repositoryURL"
    } else {
        "location"
    }] == leaf.to_str().unwrap()
        && pin["state"]["revision"] == git(&leaf, &["rev-parse", "HEAD"])));
    let proposal = outputs.join("publication-requirements.json");
    let requirements: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&proposal).unwrap()).unwrap();
    assert_eq!(requirements["status"], "blocked");
    let manifest_guard = requirements["workspace_guards"]["reads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|read| read["path"] == "Package.swift")
        .unwrap();
    assert_eq!(
        manifest_guard["expected"]["digest"],
        hex::encode(Sha256::digest(source.as_bytes()))
    );
    assert!(!outputs.join("transaction.json").exists());
    let arguments = [
        "edit",
        "sources",
        "--file",
        proposal.to_str().unwrap(),
        "--outputs",
        outputs.to_str().unwrap(),
        "--check",
    ];
    assert!(!cli(root.path(), home.path(), &arguments).status.success());
    std::fs::write(
        root.path().join("Package.swift"),
        source.replace("1.0.0", "2.0.0"),
    )
    .unwrap();
    assert_ne!(
        manifest_guard["expected"]["digest"],
        hex::encode(Sha256::digest(
            std::fs::read(root.path().join("Package.swift")).unwrap()
        ))
    );
    std::fs::write(root.path().join("Package.swift"), &source).unwrap();
    assert!(!cli(root.path(), home.path(), &arguments).status.success());
    std::fs::write(
        root.path().join("package@swift-6.swift"),
        "unsupported alternate manifest",
    )
    .unwrap();
    let alternate = cli(root.path(), home.path(), &["build", "lock-update"]);
    assert!(!alternate.status.success());
    assert!(String::from_utf8_lossy(&alternate.stderr).contains("alternate manifests"));
    std::fs::remove_file(root.path().join("package@swift-6.swift")).unwrap();
    let shared = home.path().join(".swiftpm/configuration");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("mirrors.json"), "{}").unwrap();
    let configured = cli(root.path(), home.path(), &["build", "lock-update"]);
    assert!(!configured.status.success());
    assert!(String::from_utf8_lossy(&configured.stderr).contains("shared configuration"));
    std::fs::remove_dir_all(&shared).unwrap();
    assert!(
        !cli(root.path(), home.path(), &arguments[..arguments.len() - 1],)
            .status
            .success()
    );
    assert!(!root.path().join("Package.resolved").exists());
    // Install the candidate only in this fixture to check the native format, not source publication.
    std::fs::write(root.path().join("Package.resolved"), &proposed).unwrap();
    if tools == "6.4" {
        std::fs::write(
            root.path().join("Package.swift"),
            format!("{source}// changed\n"),
        )
        .unwrap();
        success(&cli(root.path(), home.path(), &["build", "lock-update"]));
        assert_eq!(
            std::fs::read_to_string(outputs.join("Package.resolved")).unwrap(),
            proposed
        );
        #[cfg(target_os = "macos")]
        native_accepts_candidate(root.path(), home.path(), &proposed);
        std::fs::write(root.path().join("Package.swift"), &source).unwrap();
    }
    std::fs::write(library.join("Package.swift"), "// swift-tools-version:5.1\nimport Foundation\nimport PackageDescription\nlet package = Package(name: ProcessInfo.processInfo.environment[\"NAME\"] ?? \"Library\")\n").unwrap();
    git(
        &library,
        &["commit", "-qam", "dynamic selected declaration"],
    );
    git(&library, &["tag", "2.0.0"]);
    std::fs::write(
        root.path().join("Package.swift"),
        source.replace("1.0.0", "2.0.0"),
    )
    .unwrap();
    let configuration = std::fs::read_to_string(root.path().join("struo.star")).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        configuration.replace(
            "name = \"lock-update\",",
            "name = \"lock-update\", dependency_refresh_identity = \"second\",",
        ),
    )
    .unwrap();
    let rejected = cli(root.path(), home.path(), &["build", "lock-update"]);
    assert!(
        !rejected.status.success(),
        "selected dynamic dependency supplied proposal constraints"
    );
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("unsupported static Package.swift"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("Package.resolved")).unwrap(),
        proposed
    );
    git(&library, &["tag", "1.0.0@swift-5.1"]);
    std::fs::write(root.path().join("Package.swift"), &source).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        configuration.replace(
            "name = \"lock-update\",",
            "name = \"lock-update\", dependency_refresh_identity = \"third\",",
        ),
    )
    .unwrap();
    let tagged = cli(root.path(), home.path(), &["build", "lock-update"]);
    assert!(!tagged.status.success());
    assert!(String::from_utf8_lossy(&tagged.stderr).contains("toolchain-specific"));
    git(&library, &["tag", "-d", "1.0.0@swift-5.1"]);
    std::fs::write(root.path().join("Package.swift"), &source).unwrap();
    std::fs::write(root.path().join("struo.star"), configuration).unwrap();
    #[cfg(target_os = "macos")]
    native_accepts_candidate(root.path(), home.path(), &proposed);
}

#[test]
fn static_native_publication_rejects_auxiliary_absolute_and_dynamic_reads() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    configure(root.path());
    for declaration in [
        "import Foundation\nimport PackageDescription\nlet package = Package(name: try! String(contentsOfFile: \"selection.txt\"))",
        "import Foundation\nimport PackageDescription\nlet package = Package(name: try! String(contentsOfFile: \"/tmp/selection.txt\"))",
        "import PackageDescription\nlet package = Package(name: ProcessInfo.processInfo.environment[\"NAME\"])",
        "import PackageDescription\nlet package = Package(name: \"Root\", dependencies: [.package(path: \"../Other\")])",
    ] {
        std::fs::write(
            root.path().join("Package.swift"),
            format!("// swift-tools-version:5.1\n{declaration}\n"),
        )
        .unwrap();
        let rejected = cli(root.path(), home.path(), &["build", "lock-update"]);
        assert!(!rejected.status.success(), "accepted {declaration}");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains("unsupported static Package.swift"),
            "{}",
            String::from_utf8_lossy(&rejected.stderr)
        );
        assert!(!root.path().join("Package.resolved").exists());
    }
}

#[test]
fn swift_dependency_helpers_ship_runnable_module_owned_starters() {
    let schemas = struo_frontend::built_in_target_kind_schemas_result().unwrap();
    for (kind, target) in [
        ("swift_package_metadata", "selection"),
        ("swift_package_catalog", "swift_package"),
        ("xcode_package_catalog", "catalog"),
        ("swift_package_lock_update", "lock-update"),
    ] {
        let schema = schemas.iter().find(|schema| schema.kind == kind).unwrap();
        assert!(!schema.examples.is_empty(), "missing starter for {kind}");
        let example = &schema.examples[0];
        if !example.platforms.is_empty()
            && !example
                .platforms
                .iter()
                .any(|platform| platform == std::env::consts::OS)
        {
            continue;
        }
        let bundle = struo_frontend::load_target_kind_example(schema, &example.slug).unwrap();
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        for file in bundle.files {
            let path = root.path().join(&file.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file.decoded_contents().unwrap()).unwrap();
        }
        assert!(struo_frontend::validate_workspace(root.path())
            .unwrap()
            .is_empty());
        success(&cli(root.path(), home.path(), &["build", target]));
        if kind == "xcode_package_catalog" {
            assert!(walkdir::WalkDir::new(root.path().join(".struo/out"))
                .into_iter()
                .filter_map(Result::ok)
                .any(|entry| entry.file_name() == "Hello.swiftmodule"));
        }
    }
}
