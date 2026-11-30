#![cfg(target_os = "macos")]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

fn swift_package_home() -> tempfile::TempDir {
    // Foundation can report system temporary homes through the /var alias,
    // which the native configuration probe intentionally rejects.
    let executable = std::env::current_exe().unwrap();
    let scratch = executable.parent().unwrap().canonicalize().unwrap();
    tempfile::tempdir_in(scratch).unwrap()
}

fn isolate_swift_package_home<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
    command
        .env("HOME", home)
        .env("CFFIXED_USER_HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env_remove("SWIFTPM_MIRROR_CONFIG")
}

fn struo_command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    isolate_swift_package_home(&mut command, home)
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env_remove("TUIST_TOKEN");
    command
}

fn git(repository: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(repository)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn registered_workspace_reconciles_a_stale_lock_without_native_resolution() {
    check_registered_workspace("remote");
}

#[test]
fn registered_workspace_builds_a_product_without_acquiring_an_unused_lock_pin() {
    check_registered_workspace("none");
}

#[test]
fn registered_workspace_compiles_a_local_dependency_without_native_resolution() {
    check_registered_workspace("local");
}

#[test]
fn registered_nested_workspace_compiles_with_owner_relative_manifest_inputs() {
    check_registered_workspace("nested_local");
}

#[test]
fn registered_xcode_workspace_reconciles_native_package_requirements_without_native_resolution() {
    check_registered_workspace("xcode_remote");
}

#[test]
fn registered_xcode_workspace_discovers_unqualified_local_products_without_native_resolution() {
    check_registered_workspace("xcode_local");
}

#[test]
fn registered_xcode_workspace_compiles_an_explicit_mixed_case_local_package() {
    check_registered_workspace("xcode_local_reference");
}

#[test]
fn registered_xcode_workspace_keeps_explicit_local_product_ownership() {
    check_registered_workspace("xcode_local_unqualified_reference");
}

#[test]
fn registered_xcode_workspace_uses_its_lock_instead_of_the_embedded_project_lock() {
    check_registered_workspace("xcode_workspace");
}

#[test]
fn registered_xcode_workspace_compiles_an_independent_target_while_a_package_manifest_waits() {
    check_registered_workspace("xcode_overlap");
}

fn check_registered_workspace(dependency: &str) {
    let nested = dependency == "nested_local";
    let xcode = dependency.starts_with("xcode_");
    let overlap = dependency == "xcode_overlap";
    let discovery = dependency == "xcode_local";
    let unqualified_reference = dependency == "xcode_local_unqualified_reference";
    let local_reference = dependency == "xcode_local_reference" || unqualified_reference;
    let selected_workspace = dependency == "xcode_workspace";
    let dependency = if nested || discovery || local_reference {
        "local"
    } else if xcode {
        "remote"
    } else {
        dependency
    };
    let remote = dependency == "remote";
    let workspace = tempfile::tempdir().unwrap();
    let home = swift_package_home();
    let origin = tempfile::tempdir().unwrap();
    let repository = origin.path().join("Library");
    std::fs::create_dir_all(repository.join("Sources/Library")).unwrap();
    git(&repository, &["init", "-q"]);
    git(&repository, &["config", "user.name", "Fixture"]);
    git(
        &repository,
        &["config", "user.email", "fixture@example.invalid"],
    );
    std::fs::write(repository.join("Package.swift"), "// swift-tools-version: 6.4\nimport PackageDescription\nlet package = Package(name: \"Library\", products: [.library(name: \"Library\", targets: [\"Library\"])], targets: [.target(name: \"Library\")])\n").unwrap();
    std::fs::write(
        repository.join("Sources/Library/Library.swift"),
        "public let value = 1\n",
    )
    .unwrap();
    std::fs::create_dir_all(
        repository.join("Sources/Library/Model.xcdatamodeld/Model.xcdatamodel"),
    )
    .unwrap();
    std::fs::write(repository.join("Sources/Library/Model.xcdatamodeld/Model.xcdatamodel/contents"), r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><model type="com.apple.IDECoreDataModeler.DataModel" documentVersion="1.0" minimumToolsVersion="Automatic" sourceLanguage="Swift" userDefinedModelVersionIdentifier=""><entity name="Record" representedClassName="Record" syncable="YES" codeGenerationType="class"><attribute name="value" optional="YES" attributeType="String"/></entity></model>"#).unwrap();
    git(&repository, &["add", "."]);
    git(&repository, &["commit", "-qm", "first"]);
    git(&repository, &["tag", "1.0.0"]);
    let old_revision = git(&repository, &["rev-parse", "HEAD"]);
    std::fs::write(
        repository.join("Sources/Library/Library.swift"),
        if remote {
            "public let value = 2\npublic func recordType() -> Any.Type { Record.self }\n"
        } else {
            "public let value = 2\n"
        },
    )
    .unwrap();
    git(&repository, &["commit", "-qam", "second"]);
    git(&repository, &["tag", "2.0.0"]);
    let revision = git(&repository, &["rev-parse", "HEAD"]);
    let package = workspace.path().join(if nested { "App" } else { "" });
    let root = package.as_path();
    if nested {
        std::fs::write(workspace.path().join("struo.toml"), "").unwrap();
    }
    std::fs::create_dir_all(root.join("Sources/Root")).unwrap();
    if dependency == "local" {
        let local = root.join("Packages/Library");
        std::fs::create_dir_all(local.join("Sources/Library")).unwrap();
        std::fs::copy(
            repository.join("Package.swift"),
            local.join("Package.swift"),
        )
        .unwrap();
        std::fs::copy(
            repository.join("Sources/Library/Library.swift"),
            local.join("Sources/Library/Library.swift"),
        )
        .unwrap();
    }
    let location = format!("file://{}", repository.display());
    let dependencies = if remote {
        format!(".package(url: {location:?}, exact: \"2.0.0\")")
    } else if dependency == "local" {
        ".package(path: \"Packages/Library\")".to_owned()
    } else {
        String::new()
    };
    let products = if dependency != "none" {
        ".product(name: \"Library\", package: \"library\")"
    } else {
        ""
    };
    std::fs::write(root.join("Package.swift"), format!("// swift-tools-version: 6.4\nimport PackageDescription\nlet package = Package(name: \"Root\", products: [.library(name: \"Root\", targets: [\"Root\"])], dependencies: [{dependencies}], targets: [.target(name: \"Root\", dependencies: [{products}])])\n")).unwrap();
    std::fs::write(
        root.join("Sources/Root/Root.swift"),
        if dependency != "none" {
            "import Library\npublic let result = Library.value\n"
        } else {
            "public let result = 37\n"
        },
    )
    .unwrap();
    let stale = serde_json::json!({"version": 3, "originHash": "stale", "pins": [{"identity": "library", "kind": "localSourceControl", "location": repository, "state": {"version": "1.0.0", "revision": old_revision}}]}).to_string();
    let previous = if selected_workspace {
        serde_json::json!({"version": 3, "originHash": "selected-workspace", "pins": [{"identity": "library", "kind": "localSourceControl", "location": repository, "state": {"version": "2.0.0", "revision": revision}}]}).to_string()
    } else {
        stale.clone()
    };
    let lock = if selected_workspace {
        root.join("Selected.xcworkspace/xcshareddata/swiftpm/Package.resolved")
    } else if xcode {
        root.join("Root.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved")
    } else {
        root.join("Package.resolved")
    };
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, &previous).unwrap();
    if selected_workspace {
        let embedded =
            root.join("Root.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved");
        std::fs::create_dir_all(embedded.parent().unwrap()).unwrap();
        std::fs::write(embedded, &stale).unwrap();
        std::fs::write(
            root.join("Selected.xcworkspace/contents.xcworkspacedata"),
            "<Workspace version=\"1.0\">\n<FileRef location=\"group:Root.xcodeproj\"/>\n</Workspace>\n",
        )
        .unwrap();
    }
    let swift = Command::new("xcrun")
        .args(["--find", "swift"])
        .output()
        .unwrap();
    assert!(swift.status.success());
    let swift = String::from_utf8(swift.stdout).unwrap().trim().to_owned();
    let python = Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .unwrap();
    assert!(python.status.success());
    let python = String::from_utf8(python.stdout).unwrap();
    let wrapper = root.join("manifest-evaluator");
    let gate = if overlap {
        format!("import pathlib, time\nif 'dump-package' in sys.argv:\n for _ in range(1000):\n  if any(pathlib.Path({:?}, '.struo/out').rglob('Fast.swiftmodule')): break\n  time.sleep(.01)\n else: raise RuntimeError('independent Xcode target waited for package selection')\n", root.to_str().unwrap())
    } else {
        String::new()
    };
    std::fs::write(&wrapper, format!("#!{}\nimport os, sys\nif 'resolve' in sys.argv:\n sys.stderr.write('native dependency selection is forbidden\\n')\n sys.exit(86)\n{gate}os.execv({swift:?}, [{swift:?}] + sys.argv[1:])\n", python.trim())).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    if xcode {
        let mut project = serde_json::json!({"rootObject":"PROJECT", "objects": {
            "PROJECT":{"isa":"PBXProject", "mainGroup":"GROUP", "targets":["ROOT"], "buildConfigurationList":"CONFIGS", "packageReferences":["PACKAGE"]},
            "GROUP":{"isa":"PBXGroup", "sourceTree":"<group>", "children":["SOURCE"]},
            "SOURCE":{"isa":"PBXFileReference", "sourceTree":"<group>", "path":"Sources/Root/Root.swift"},
            "BUILD_SOURCE":{"isa":"PBXBuildFile", "fileRef":"SOURCE"},
            "SOURCES":{"isa":"PBXSourcesBuildPhase", "files":["BUILD_SOURCE"]},
            "ROOT":{"isa":"PBXNativeTarget", "name":"Root", "productType":"com.apple.product-type.library.static", "buildConfigurationList":"CONFIGS", "buildPhases":["SOURCES"], "packageProductDependencies":["PRODUCT"]},
            "CONFIGS":{"isa":"XCConfigurationList", "buildConfigurations":["DEBUG"], "defaultConfigurationName":"Debug"},
            "DEBUG":{"isa":"XCBuildConfiguration", "name":"Debug", "buildSettings":{"SDKROOT":"macosx", "MACOSX_DEPLOYMENT_TARGET":"13.0", "PRODUCT_NAME":"$(TARGET_NAME)", "PRODUCT_MODULE_NAME":"Root"}},
            "PACKAGE":{"isa":"XCRemoteSwiftPackageReference", "repositoryURL":location, "requirement":{"kind":"exactVersion", "version":"2.0.0"}},
            "PRODUCT":{"isa":"XCSwiftPackageProductDependency", "package":"PACKAGE", "productName":"Library"}
        }});
        if local_reference {
            project["objects"]["PACKAGE"] = serde_json::json!({"isa":"XCLocalSwiftPackageReference", "relativePath":"Packages/Library"});
        }
        if overlap {
            std::fs::create_dir_all(root.join("Sources/Fast")).unwrap();
            std::fs::write(
                root.join("Sources/Fast/Fast.swift"),
                "public let ready = 31\n",
            )
            .unwrap();
            project["objects"]["PROJECT"]["targets"] = serde_json::json!(["ROOT", "FAST"]);
            project["objects"]["GROUP"]["children"] = serde_json::json!(["SOURCE", "FAST_SOURCE"]);
            project["objects"]["FAST_SOURCE"] = serde_json::json!({"isa":"PBXFileReference", "sourceTree":"<group>", "path":"Sources/Fast/Fast.swift"});
            project["objects"]["FAST_BUILD_SOURCE"] =
                serde_json::json!({"isa":"PBXBuildFile", "fileRef":"FAST_SOURCE"});
            project["objects"]["FAST_SOURCES"] =
                serde_json::json!({"isa":"PBXSourcesBuildPhase", "files":["FAST_BUILD_SOURCE"]});
            project["objects"]["FAST"] = serde_json::json!({"isa":"PBXNativeTarget", "name":"Fast", "productType":"com.apple.product-type.library.static", "buildConfigurationList":"CONFIGS", "buildPhases":["FAST_SOURCES"]});
            project["objects"]["DEBUG"]["buildSettings"]["PRODUCT_MODULE_NAME"] =
                serde_json::json!("$(TARGET_NAME)");
        }
        if unqualified_reference {
            project["objects"]["PRODUCT"]
                .as_object_mut()
                .unwrap()
                .remove("package");
            std::fs::create_dir_all(root.join("Examples/Other")).unwrap();
            std::fs::write(root.join("Examples/Other/Package.swift"), "// swift-tools-version: 6.4\nimport PackageDescription\nlet package = Package(name: \"Other\", products: [.library(name: \"Library\", targets: [\"Other\"])], targets: [.target(name: \"Other\")])\n").unwrap();
            std::fs::create_dir_all(root.join("Examples/Consumer")).unwrap();
            std::fs::write(root.join("Examples/Consumer/Package.swift"), "// swift-tools-version: 6.4\nimport PackageDescription\nlet package = Package(name: \"Consumer\", dependencies: [.package(path: \"../Other\")], targets: [])\n").unwrap();
        }
        std::fs::write(
            root.join("Root.xcodeproj/project.pbxproj"),
            project.to_string(),
        )
        .unwrap();
        if discovery {
            let mut project = project;
            project["objects"]["PROJECT"]["packageReferences"] = serde_json::json!([]);
            project["objects"]["PRODUCT"]
                .as_object_mut()
                .unwrap()
                .remove("package");
            project["objects"]
                .as_object_mut()
                .unwrap()
                .remove("PACKAGE");
            std::fs::write(
                root.join("Root.xcodeproj/project.pbxproj"),
                project.to_string(),
            )
            .unwrap();
            std::fs::create_dir_all(root.join("templates")).unwrap();
            std::fs::write(
                root.join("templates/Package.swift"),
                "not a Swift package {{name}}\n",
            )
            .unwrap();
        }
        std::fs::remove_file(root.join("Package.swift")).unwrap();
    }
    let kind = if xcode {
        "xcode_workspace"
    } else {
        "swift_package_workspace"
    };
    let attrs = if selected_workspace {
        "project = \"Selected.xcworkspace\"\n"
    } else if xcode {
        "project = \"Root.xcodeproj\"\n"
    } else {
        ""
    };
    let sources = if selected_workspace {
        "[\"Sources/**/*.swift\", \"Root.xcodeproj/**/*\", \"Selected.xcworkspace/**/*\"]"
    } else if xcode {
        "[\"Sources/**/*.swift\", \"Root.xcodeproj/**/*\"]"
    } else {
        "[\"Package.swift\", \"Package.resolved\", \"Sources/**/*.swift\"]"
    };
    std::fs::write(root.join("struo.toml"), format!("[[target]]\nname = \"app\"\nkind = {kind:?}\nsrcs = {sources}\n[target.attrs]\n{attrs}swift = {}\n", serde_json::to_string(wrapper.to_str().unwrap()).unwrap())).unwrap();
    if dependency == "none" {
        std::fs::rename(&repository, origin.path().join("unavailable")).unwrap();
    }
    let output = struo_command(home.path())
        .args([
            "-C",
            workspace.path().to_str().unwrap(),
            "--format",
            "json",
            "build",
            if nested { "App/app" } else { "app" },
        ])
        .output()
        .unwrap();
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), previous);
    assert!(
        output.status.success(),
        "registered build must succeed without native dependency selection: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let proposed = walkdir::WalkDir::new(workspace.path().join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name() == "Package.resolved")
        .map(|entry| {
            serde_json::from_slice::<serde_json::Value>(&std::fs::read(entry.path()).unwrap())
                .unwrap()
        })
        .collect::<Vec<_>>();
    if remote {
        assert!(proposed
            .iter()
            .any(|lock| lock["pins"][0]["state"]["version"] == "2.0.0"
                && lock["pins"][0]["state"]["revision"] == revision),
            "expected selected revision {revision}, proposals: {proposed:?}; stdout: {}; stderr: {}",
            String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        if selected_workspace {
            assert!(proposed
                .iter()
                .any(|lock| lock["originHash"] == "selected-workspace"));
            assert_eq!(
                std::fs::read_to_string(root.join(
                    "Root.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved"
                ))
                .unwrap(),
                stale
            );
        }
    } else {
        assert!(proposed.is_empty());
    }
    let modules = walkdir::WalkDir::new(workspace.path().join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .collect::<Vec<_>>();
    assert!(modules.iter().any(|name| name == "Root.swiftmodule"));
    if overlap {
        assert!(modules.iter().any(|name| name == "Fast.swiftmodule"));
    }
    if dependency != "none" {
        assert!(modules.iter().any(|name| name == "Library.swiftmodule"));
    }
    if overlap || (remote && !xcode) {
        for query in [
            vec!["query", "targets"],
            vec!["query", "affected-tests", "--changed-path", "Package.swift"],
        ] {
            let output = struo_command(home.path())
                .args(["-C", workspace.path().to_str().unwrap(), "--format", "json"])
                .args(query)
                .output()
                .unwrap();
            assert!(!output.status.success());
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(error.contains("deferred graph"), "{error}");
        }
        assert_eq!(std::fs::read_to_string(&lock).unwrap(), previous);
    }
}

#[test]
fn independent_registered_workspace_compiles_while_another_manifest_is_waiting() {
    let workspace = tempfile::tempdir().unwrap();
    let home = swift_package_home();
    let scratch = home.path().join("tmp");
    std::fs::create_dir(&scratch).unwrap();
    let root = workspace.path();
    for name in ["Fast", "Slow"] {
        let package = root.join(name);
        std::fs::create_dir_all(package.join(format!("Sources/{name}"))).unwrap();
        std::fs::create_dir_all(package.join("Local/Sources/Library")).unwrap();
        std::fs::write(package.join("Local/Package.swift"), "// swift-tools-version: 6.4\nimport PackageDescription\nlet package = Package(name: \"Library\", products: [.library(name: \"Library\", targets: [\"Library\"])], targets: [.target(name: \"Library\")])\n").unwrap();
        std::fs::write(
            package.join("Local/Sources/Library/value.swift"),
            format!(
                "public let value = {}\n",
                if name == "Fast" { 17 } else { 37 }
            ),
        )
        .unwrap();
        std::fs::write(package.join("Package.swift"), format!("// swift-tools-version: 6.4\nimport PackageDescription\nlet package = Package(name: {name:?}, products: [.library(name: {name:?}, targets: [{name:?}])], dependencies: [.package(path: \"Local\")], targets: [.target(name: {name:?}, dependencies: [.product(name: \"Library\", package: \"local\")])])\n")).unwrap();
        std::fs::write(
            package.join(format!("Sources/{name}/file.swift")),
            "import Library\npublic let value = Library.value\n",
        )
        .unwrap();
    }
    let swift = Command::new("xcrun")
        .args(["--find", "swift"])
        .output()
        .unwrap();
    assert!(swift.status.success());
    let swift = String::from_utf8(swift.stdout).unwrap().trim().to_owned();
    let python = Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .unwrap();
    assert!(python.status.success());
    let python = String::from_utf8(python.stdout).unwrap().trim().to_owned();
    let marker = "swiftpm-component-started";
    let wrapper = root.join("manifest-evaluator");
    std::fs::write(&wrapper, format!(r#"#!{python}
import os, pathlib, sys, time
if 'resolve' in sys.argv:
 raise RuntimeError('native resolution is forbidden')
if 'dump-package' in sys.argv:
 package = pathlib.Path(sys.argv[sys.argv.index('--package-path') + 1]).resolve().name
 if package == 'Slow':
  pathlib.Path(os.environ['TMPDIR'], {marker:?}).touch()
 if package in ['Fast', 'Slow']:
  for _ in range(3000):
   ready = any(pathlib.Path({root:?}, '.struo/out').rglob('Fast.swiftmodule')) if package == 'Slow' else any(pathlib.Path({temporary:?}).glob('*/' + {marker:?}))
   if ready: break
   time.sleep(.01)
  else: raise RuntimeError('independent native workspaces acquired a global readiness barrier')
os.execv({swift:?}, [{swift:?}] + sys.argv[1:])
"#, root = root.to_str().unwrap(), temporary = scratch.to_str().unwrap())).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let targets = ["Fast", "Slow"].map(|name| format!("[[target]]\nname = {name:?}\nkind = \"swift_package_workspace\"\nsrcs = [\"{name}/**/*\"]\n[target.attrs]\npackage_path = {name:?}\nswift = {}\n", serde_json::to_string(wrapper.to_str().unwrap()).unwrap())).join("\n");
    std::fs::create_dir(root.join("modules")).unwrap();
    std::fs::write(
        root.join("modules/aggregate.star"),
        "def _aggregate(ctx):\n    return {}\naggregate = target_kind(deps = [dep(\"deps\", [\"swift_package_workspace\"])], capabilities = [capability(\"build\", [\"default\"])], impl = _aggregate)\n",
    ).unwrap();
    std::fs::write(root.join("struo.toml"), format!("[modules]\npaths = [\"modules/*.star\"]\n{targets}\n[[target]]\nname = \"Both\"\nkind = \"aggregate\"\ndeps = [\"./Fast\", \"./Slow\"]\n")).unwrap();
    let output = struo_command(home.path())
        .args([
            "-C",
            root.to_str().unwrap(),
            "--format",
            "json",
            "build",
            "Both",
        ])
        .env("TMPDIR", scratch)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in ["Fast.swiftmodule", "Slow.swiftmodule"] {
        assert!(
            walkdir::WalkDir::new(root.join(".struo/out"))
                .into_iter()
                .filter_map(Result::ok)
                .any(|entry| entry.file_name() == name),
            "missing {name}"
        );
    }
}

#[test]
fn identical_executable_manifests_can_select_different_dependencies_from_other_source_files() {
    let root = tempfile::tempdir().unwrap();
    let home = swift_package_home();
    let manifest = "// swift-tools-version: 6.4\nimport Foundation\nimport PackageDescription\nlet file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent(\"selection.txt\")\nlet version = (try? String(contentsOf: file, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)) ?? \"1.0.0\"\nlet package = Package(name: \"Root\", dependencies: [.package(url: \"https://example.invalid/library\", exact: Version(stringLiteral: version))])\n";
    let mut versions = Vec::new();
    for complete in [false, true] {
        let package = root.path().join(if complete {
            "complete"
        } else {
            "manifest-only"
        });
        std::fs::create_dir(&package).unwrap();
        std::fs::write(package.join("Package.swift"), manifest).unwrap();
        if complete {
            std::fs::write(package.join("selection.txt"), "2.0.0\n").unwrap();
        }
        let output = isolate_swift_package_home(&mut Command::new("xcrun"), home.path())
            .args([
                "swift",
                "package",
                "--package-path",
                package.to_str().unwrap(),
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
        let info: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        versions
            .push(info["dependencies"][0]["sourceControl"][0]["requirement"]["exact"][0].clone());
        assert!(!package.join("Package.resolved").exists());
    }
    assert_eq!(
        versions,
        [serde_json::json!("1.0.0"), serde_json::json!("2.0.0")]
    );
}
