#![cfg(unix)]

#[path = "support/javascript_packages.rs"]
mod javascript_packages;

use std::fmt::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use sha2::Digest as _;

fn write_package(root: &std::path::Path, name: &str, version: &str, files: &[(&str, &str)]) {
    let directory = root.join("node_modules").join(name);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("package.json"),
        serde_json::json!({"name":name,"version":version}).to_string(),
    )
    .unwrap();
    for (path, contents) in files {
        let path = directory.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "The fixture seals native archives before encoding the selected manager's lockfile."
)]
fn seal_tree(root: &std::path::Path, manager: &str, members: &[&str]) {
    let mut yarn = "__metadata:\n  version: 8\n".to_owned();
    if manager == "yarn" {
        std::fs::create_dir_all(root.join(".yarn/cache")).unwrap();
        let mut directories = std::fs::read_dir(root.join("node_modules"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        directories.sort();
        for directory in directories {
            let package: serde_json::Value =
                serde_json::from_slice(&std::fs::read(directory.join("package.json")).unwrap())
                    .unwrap();
            let name = package["name"].as_str().unwrap();
            let version = package["version"].as_str().unwrap();
            let mut files = walkdir::WalkDir::new(&directory)
                .into_iter()
                .map(Result::unwrap)
                .filter(|entry| entry.file_type().is_file())
                .map(walkdir::DirEntry::into_path)
                .collect::<Vec<_>>();
            files.sort();
            for file in &files {
                std::fs::File::open(file)
                    .unwrap()
                    .set_times(std::fs::FileTimes::new().set_modified(
                        std::time::UNIX_EPOCH + std::time::Duration::from_hours(87648),
                    ))
                    .unwrap();
            }
            let archive = root.join(".yarn/cache/package.zip");
            let output = Command::new("zip")
                .args(["-X", "-q"])
                .arg(&archive)
                .args(files.iter().map(|path| path.strip_prefix(root).unwrap()))
                .current_dir(root)
                .env("TZ", "UTC")
                .output()
                .expect("zip required for pinned Yarn cache fixtures");
            assert!(output.status.success(), "{output:?}");
            let checksum = hex::encode(sha2::Sha512::digest(std::fs::read(&archive).unwrap()));
            std::fs::rename(
                &archive,
                root.join(format!(
                    ".yarn/cache/{name}-npm-{version}-fixture-{}.zip",
                    &checksum[..10]
                )),
            )
            .unwrap();
            writeln!(yarn, "\"{name}@npm:{version}\":\n  version: {version:?}\n  resolution: \"{name}@npm:{version}\"\n  checksum: {checksum}").unwrap();
        }
    }
    javascript_packages::seal_npm_tree(root);
    let mut lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("package-lock.json")).unwrap()).unwrap();
    for member in members {
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join(member).join("package.json")).unwrap())
                .unwrap();
        lock["packages"][member] = manifest.clone();
        lock["packages"][format!("node_modules/{}", manifest["name"].as_str().unwrap())] =
            serde_json::json!({"resolved":member,"link":true});
    }
    if manager == "npm" {
        std::fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        return;
    }
    let packages = lock["packages"].as_object().unwrap();
    if manager == "yarn" {
        let name = packages[""]["name"].as_str().unwrap_or("root");
        let dependencies = packages[""]["dependencies"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, version)| (name.clone(), format!("npm:{}", version.as_str().unwrap())))
            .collect::<std::collections::BTreeMap<_, _>>();
        writeln!(yarn, "\"{name}@workspace:.\":\n  version: 0.0.0-use.local\n  resolution: \"{name}@workspace:.\"\n  dependencies: {}", serde_json::to_string(&dependencies).unwrap()).unwrap();
        std::fs::write(root.join("yarn.lock"), yarn).unwrap();
    } else {
        let mut pnpm = serde_json::json!({"lockfileVersion":"9.0","importers":{},"packages":{},"snapshots":{}});
        for (path, package) in packages {
            if path.starts_with("node_modules/") && package["link"] != true {
                let key = format!(
                    "{}@{}",
                    package["name"].as_str().unwrap(),
                    package["version"].as_str().unwrap()
                );
                pnpm["packages"][&key] = serde_json::json!({"resolution":{"tarball":package["resolved"],"integrity":package["integrity"]}});
                pnpm["snapshots"][&key] = serde_json::json!({});
            } else if !path.starts_with("node_modules/") {
                let mut deps = serde_json::Map::new();
                for (name, version) in package["dependencies"].as_object().into_iter().flatten() {
                    deps.insert(
                        name.clone(),
                        serde_json::json!({"specifier":version,"version":version}),
                    );
                }
                pnpm["importers"][if path.is_empty() { "." } else { path }] =
                    serde_json::json!({"dependencies":deps});
            }
        }
        std::fs::write(root.join("pnpm-lock.yaml"), pnpm.to_string()).unwrap();
    }
    std::fs::remove_file(root.join("package-lock.json")).unwrap();
}

#[test]
fn builds_bob_library_with_build_and_prepare_scripts() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::create_dir(root.join("implementation")).unwrap();
    std::fs::write(
        root.join("implementation/entry.js"),
        "module.exports = 42\n",
    )
    .unwrap();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"@example/geometry","version":"1.0.0","scripts":{"build":"bob build","prepare":"bob build"},"react-native-builder-bob":{"source":"implementation","output":"dist"}}"#,
    )
    .unwrap();
    write_package(
        root,
        "react-native-builder-bob",
        "0.18.3",
        &[
            (
                "package.json",
                r#"{"name":"react-native-builder-bob","version":"0.18.3","bin":{"bob":"cli.js"}}"#,
            ),
            (
                "cli.js",
                "#!/usr/bin/env node\nif (process.env.npm_lifecycle_event !== 'build') throw new Error('expected build');\nconst fs = require('fs'); const bob = require(process.cwd() + '/package.json')['react-native-builder-bob']; fs.mkdirSync(bob.output); fs.copyFileSync(bob.source + '/entry.js', bob.output + '/index.js');\n",
            ),
        ],
    );
    seal_tree(root, "npm", &[]);

    let run = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root)
            .args(["--format", "json", "build", "react-native"])
            .env("XDG_CACHE_HOME", root.join(".cache"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap()
    };
    let output = run();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        std::fs::read_to_string(root.join(".struo/out/library/project/dist/index.js")).unwrap(),
        "module.exports = 42\n"
    );

    let path = root.join("package.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["scripts"]["prebuild"] = "node generate.js".into();
    std::fs::write(&path, manifest.to_string()).unwrap();
    let output = run();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("javascript.lifecycle_scripts"),
        "{output:?}"
    );

    manifest["scripts"]
        .as_object_mut()
        .unwrap()
        .remove("prebuild");
    manifest.as_object_mut().unwrap().remove("dependencies");
    manifest["packageManager"] = "pnpm@10.0.0".into();
    std::fs::write(&path, manifest.to_string()).unwrap();
    std::fs::remove_file(root.join("package-lock.json")).unwrap();
    std::fs::write(root.join("pnpm-workspace.yaml"), "ignoreScripts: true\n").unwrap();
    std::fs::create_dir(root.join("member")).unwrap();
    std::fs::write(
        root.join("member/package.json"),
        r#"{"name":"member","version":"1.0.0"}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("pnpm-lock.yaml"),
        "lockfileVersion: '9.0'\nimporters:\n  .: {}\n  member: {}\n",
    )
    .unwrap();
    let output = run();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("javascript.lifecycle_scripts"),
        "{output:?}"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Discovery, execution and affected selection are checked against the same workspace fixture."
)]
fn discovers_bob_expo_and_jest_and_ignores_unrelated_test_changes() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    for (path, contents) in [
        (
            "package.json",
            r#"{"name":"library","version":"1.0.0","main":"lib/index.js","packageManager":"npm@11.0.0","workspaces":["example","docs"],"scripts":{"prepack":"bob build","test":"jest"},"jest":{"setupFiles":["<rootDir>/jest/setup.js"]},"react-native-builder-bob":{"source":"src","output":"lib"}}"#,
        ),
        (
            "example/package.json",
            r#"{"name":"example","dependencies":{"expo":"58.0.0","library":"1.0.0"}}"#,
        ),
        (
            "example/app.json",
            r#"{"expo":{"name":"Example","slug":"example"}}"#,
        ),
        ("example/utils/example.js", "\n"),
        ("example/components/Button.js", "module.exports = 7\n"),
        ("example/.env.local", "EXPO_TOKEN=sentinel\n"),
        ("example/.npmrc", "_authToken=sentinel\n"),
        (
            "docs/package.json",
            r#"{"name":"docs","scripts":{"build":"node build.js"}}"#,
        ),
        (
            "fixtures/standalone/package.json",
            r#"{"name":"unowned-app","dependencies":{"expo":"58.0.0"}}"#,
        ),
        (
            "fixtures/standalone/app.json",
            r#"{"expo":{"name":"Not a workspace","slug":"standalone"}}"#,
        ),
        ("src/library.js", "module.exports = 35\n"),
        ("src/lib/math.ts", "\n"),
        ("lib/cached.test.js", "\n"),
        ("src/__tests__/library.test.js", "\n"),
        ("tests/regression.test.js", "\n"),
        ("features/login/__tests__/login.js", "\n"),
        ("features/login/__tests__/__snapshots__/login.js.snap", "\n"),
        ("jest/setup.js", "\n"),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    write_package(
        root,
        "react-native-builder-bob",
        "0.40.0",
        &[
            (
                "package.json",
                r#"{"name":"react-native-builder-bob","version":"0.40.0","bin":{"bob":"cli.js"}}"#,
            ),
            (
                "cli.js",
                "#!/usr/bin/env node\nconst fs = require('fs'); fs.mkdirSync('lib'); fs.copyFileSync('src/library.js', 'lib/index.js');\n",
            ),
        ],
    );
    write_package(
        root,
        "expo",
        "58.0.0",
        &[
            (
                "package.json",
                r#"{"name":"expo","version":"58.0.0","bin":{"expo":"cli.js"}}"#,
            ),
            (
                "cli.js",
                r"#!/usr/bin/env node
const fs = require('node:fs');
if (['.env.local', '.npmrc', 'linked/.env.local'].some(p => fs.existsSync(p))) throw new Error('staged local credentials');
if (!process.argv.includes('--no-bytecode')) throw new Error('Expo export must disable nondeterministic bytecode');
fs.mkdirSync('dist');
const load = require('node:module').createRequire(require('path').resolve('package.json'));
fs.writeFileSync('dist/result', String(load('library') + load('./components/Button.js')));
",
            ),
        ],
    );
    seal_tree(root, "npm", &["example", "docs"]);
    let lock_path = root.join("package-lock.json");
    let mut lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&lock_path).unwrap()).unwrap();
    lock["packages"]["node_modules/library"] = serde_json::json!({"resolved":"","link":true});
    std::fs::write(lock_path, lock.to_string()).unwrap();
    std::fs::File::create(root.join("fixtures/standalone/app.config.js"))
        .unwrap()
        .set_len(17 * 1024 * 1024)
        .unwrap();
    std::fs::write(root.join("fixtures/.env.local"), "EXPO_TOKEN=sentinel\n").unwrap();
    std::os::unix::fs::symlink("../fixtures", root.join("example/linked")).unwrap();
    let query = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args(["--format", "json", "query"])
            .args(args)
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let graph = query(&["targets"]);
    let targets = graph.as_array().unwrap();
    for id in [
        "react-native",
        "react-native-dependencies",
        "library",
        "expo-example",
        "jest",
    ] {
        assert!(targets.iter().any(|target| target["id"] == id), "{graph}");
    }
    let discovered = |targets: &[serde_json::Value]| {
        targets
            .iter()
            .filter(|target| {
                !matches!(
                    target["kind"].as_str().unwrap(),
                    "javascript_package" | "javascript_node_modules" | "javascript_package_build"
                )
            })
            .count()
    };
    assert_eq!(discovered(targets), 5, "{graph}");
    assert_eq!(
        targets
            .iter()
            .filter(|target| target["kind"] == "javascript_node_modules")
            .count(),
        3,
        "{graph}"
    );
    assert!(
        targets
            .iter()
            .any(|target| target["id"] == "react-native-dependencies"
                && target["kind"] == "javascript_dependencies"),
        "{graph}"
    );
    for path in [
        "src/library.js",
        "src/lib/math.ts",
        "src/__tests__/library.test.js",
        "tests/regression.test.js",
        "features/login/__tests__/login.js",
        "features/login/__tests__/__snapshots__/login.js.snap",
        "jest/setup.js",
        "package-lock.json",
    ] {
        let tests = query(&["affected-tests", "--changed-path", path]);
        assert_eq!(tests.as_array().unwrap().len(), 1, "{path}: {tests}");
        assert_eq!(tests[0]["id"], "jest");
    }
    for path in [
        "README.md",
        "lib/cached.test.js",
        "docs/package.json",
        "example/utils/example.js",
        "fixtures/standalone/app.json",
    ] {
        assert_eq!(
            query(&["affected-tests", "--changed-path", path]),
            serde_json::json!([]),
            "{path}"
        );
    }

    let home = tempfile::tempdir().unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(root)
        .args(["--memory-limit", "1GiB", "build", "expo-example"])
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".struo/out/expo-example/project/example/dist/result"))
            .unwrap(),
        "42"
    );

    let dummy_token = "fake-token-that-must-not-be-exported";
    for (path, setting) in [(".npmrc", "_authToken="), (".yarnrc.yml", "npmAuthToken: ")] {
        std::fs::write(root.join(path), format!("{setting}{dummy_token}\n")).unwrap();
    }
    query(&["graph-repro"]);
    for config in [".npmrc", ".yarnrc.yml"] {
        let exported =
            std::fs::read_to_string(root.join(".struo/graph-repro/workspace").join(config))
                .unwrap_or_default();
        assert!(
            !exported.contains(dummy_token),
            "exported a registry credential from {config}"
        );
    }

    std::fs::remove_file(root.join("package-lock.json")).unwrap();
    std::fs::remove_file(root.join(".npmrc")).unwrap();
    std::fs::remove_file(root.join(".yarnrc.yml")).unwrap();
    std::fs::remove_file(root.join("fixtures/standalone/app.config.js")).unwrap();
    std::fs::write(
        root.join("pnpm-workspace.yaml"),
        "packages: ['example', 'fixtures/*', '!fixtures/standalone']\n",
    )
    .unwrap();
    std::fs::write(root.join("package.json"), r#"{"name":"library","version":"1.0.0","packageManager":"pnpm@10.0.0","scripts":{"prepack":"bob build"},"react-native-builder-bob":{"source":"src","output":"lib"}}"#).unwrap();
    std::fs::write(
        root.join("example/package.json"),
        r#"{"name":"example","dependencies":{"expo":"58.0.0"}}"#,
    )
    .unwrap();
    write_package(root, "expo", "58.0.0", &[]);
    seal_tree(root, "pnpm", &["example"]);
    let pnpm_graph = query(&["targets"]);
    assert!(
        pnpm_graph
            .as_array()
            .unwrap()
            .iter()
            .any(|target| target["id"] == "expo-example"),
        "{pnpm_graph}"
    );
    assert_eq!(
        discovered(pnpm_graph.as_array().unwrap()),
        4,
        "{pnpm_graph}"
    );
    assert_eq!(
        pnpm_graph
            .as_array()
            .unwrap()
            .iter()
            .filter(|target| target["kind"] == "javascript_node_modules")
            .count(),
        2,
        "{pnpm_graph}"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "The credential change must follow successful discovery and cache priming in the same workspace."
)]
fn discovered_nested_yarn_graph_rejects_credentials_before_cache_replay() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let valid = "# Set npmAuthToken only in your user config.\n# npmAuthToken: \"\"\nnodeLinker: node-modules\nyarnPath: yarn.cjs\n";
    for (path, contents) in [
        (".yarnrc.yml", "npmAuthToken: root-config-sentinel\n"),
        (
            "packages/ui/package.json",
            r#"{"name":"ui","packageManager":"yarn@4.9.1","scripts":{"prepack":"bob build"},"react-native-builder-bob":{"source":"src","output":"lib"}}"#,
        ),
        ("packages/ui/.yarnrc.yml", valid),
        ("packages/ui/yarn.lock", "__metadata:\n  version: 8\n"),
        (
            "packages/ui/yarn.cjs",
            r"#!/usr/bin/env node
const fs = require('node:fs');
fs.writeFileSync('native-manager-invoked', 'unexpected');
throw new Error('graph acquisition must not execute the native manager');
",
        ),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    write_package(
        &root.join("packages/ui"),
        "dep",
        "1.0.0",
        &[("index.js", "module.exports = 42;")],
    );
    seal_tree(&root.join("packages/ui"), "yarn", &[]);
    std::fs::set_permissions(
        root.join("packages/ui/yarn.cjs"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let home = tempfile::tempdir().unwrap();
    let install = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root)
            .args([
                "--memory-limit",
                "1GiB",
                "build",
                "packages/ui/react-native-dependencies",
            ])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap()
    };
    let output = install();
    assert!(output.status.success(), "{output:?}");
    let layout = root.join(".struo/out/packages/ui/node_modules/root");
    assert!(layout.join("node_modules/dep/index.js").is_file());
    assert!(!root.join("packages/ui/native-manager-invoked").exists());
    let staged = layout.join(".yarnrc.yml");
    assert!(!staged.exists());
    assert_eq!(
        std::fs::read_to_string(root.join("packages/ui/.yarnrc.yml")).unwrap(),
        valid
    );
    std::fs::remove_dir_all(root.join(".struo/out")).unwrap();
    let config = root.join("packages/ui/.yarnrc.yml");
    let reject = || {
        let output = install();
        assert!(!output.status.success(), "{output:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("must not contain authentication tokens"),
            "{error}"
        );
        assert!(!staged.exists());
    };
    std::fs::write(
        &config,
        "yarnPath: yarn.cjs\nnpmScopes:\n  sample:\n    \"npmAuth\\u0054oken\": package-config-sentinel\n",
    )
    .unwrap();
    reject();
    std::fs::write(
        &config,
        "# npmAuthToken: commented-sentinel\nyarnPath: yarn.cjs\n",
    )
    .unwrap();
    reject();
    std::fs::write(
        &config,
        "# httpsProxy: https://user:commented-sentinel@example.net\nyarnPath: yarn.cjs\n",
    )
    .unwrap();
    reject();
    let proxy = "nodeLinker: node-modules\nyarnPath: yarn.cjs\nnetworkSettings:\n  example.net:\n    httpsProxy: http://user:proxy-sentinel@example.net:8080\n";
    std::fs::write(&config, proxy).unwrap();
    reject();
    std::fs::write(
        &config,
        "yarnPath: yarn.cjs\nnpmAuthToken: rewritten-config-sentinel\n",
    )
    .unwrap();
    reject();
    assert!(std::fs::read_to_string(&config)
        .unwrap()
        .contains("rewritten-config-sentinel"));
    std::fs::write(&config, valid).unwrap();
    std::fs::write(
        root.join("packages/ui/struo.toml"),
        "[[target]]\nname = 'react-native-dependencies'\nkind = 'javascript_dependencies'\n[target.attrs]\nresolver_inputs = ['package.json', 'yarn.lock', '.yarnrc.yml']\npackage_manager_files = ['.yarnrc.yml']\npackage_manager_executable = 'packages/ui/yarn.cjs'\n",
    )
    .unwrap();
    let output = install();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && error.contains("native-install attributes"),
        "{error}"
    );
    assert!(!staged.exists());
    std::fs::write(
        root.join("packages/ui/struo.toml"),
        "[[target]]\nname = 'react-native-dependencies'\nkind = 'javascript_dependencies'\n[target.attrs]\nresolver_inputs = ['package.json', 'yarn.lock', '.yarnrc.yml']\n",
    )
    .unwrap();
    std::fs::write(&config, proxy).unwrap();
    reject();
}

#[test]
fn dependency_lifecycle_reexecutes_without_a_hermetic_runtime() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("package.json"), "{}\n").unwrap();
    for (name, version) in [("react-native", "0.86.0"), ("hermes-compiler", "0.14.0")] {
        let directory = workspace.path().join("node_modules").join(name);
        std::fs::create_dir_all(&directory).unwrap();
        let mut manifest = serde_json::json!({"name":name,"version":version});
        if name == "react-native" {
            manifest["scripts"] = serde_json::json!({"postinstall":"node build.cjs"});
            std::fs::write(directory.join("build.cjs"), "const fs = require('fs'); fs.mkdirSync('generated', {recursive:true}); fs.writeFileSync('generated/token.txt', require('crypto').randomUUID());\n").unwrap();
        }
        std::fs::write(directory.join("package.json"), manifest.to_string()).unwrap();
    }
    javascript_packages::seal_npm_tree(workspace.path());
    std::fs::write(
        workspace.path().join("struo.toml"),
        "[[target]]\nname = 'Dependencies'\nkind = 'react_native_dependencies'\n[target.attrs]\nresolver_inputs = ['package.json', 'package-lock.json']\n",
    )
    .unwrap();
    let generated = workspace
        .path()
        .join(".struo/out/Dependencies.js.node_modules/root/node_modules/react-native/generated/token.txt");
    let mut tokens = std::collections::BTreeSet::new();
    for delete_outputs in [false, false, true] {
        if delete_outputs {
            std::fs::remove_dir_all(workspace.path().join(".struo/out")).unwrap();
        }
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(workspace.path())
            .args(["--memory-limit", "1GiB", "build", "Dependencies"])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_DATA_HOME", home.path().join("data"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let token = std::fs::read_to_string(&generated)
            .expect("lifecycle-generated file must be present in the final layout");
        assert!(
            tokens.insert(token),
            "unconfined lifecycle output was replayed"
        );
    }
}

fn write_workspace_build_fixture(workspace: &tempfile::TempDir, node: &str) {
    std::fs::create_dir_all(workspace.path().join("packages/local")).unwrap();
    std::fs::create_dir_all(workspace.path().join("example")).unwrap();
    for (path, contents) in [
        ("package.json", r#"{"workspaces":["example","packages/*"]}"#),
        (
            "packages/local/package.json",
            r#"{"name":"local","version":"1.0.0","main":"index.js"}"#,
        ),
        (
            "example/package.json",
            r#"{"name":"example","scripts":{"build":"node build.js"},"dependencies":{"local":"1.0.0","private":"2.0.0"}}"#,
        ),
        (
            "packages/local/index.js",
            "module.exports = require('fs').readFileSync(__dirname + '/source.txt', 'utf8');",
        ),
        (
            "example/build.js",
            r"const fs = require('fs');
const value = require('local') + ':' + require('private') + ':' + process.env.BUILD_SUFFIX;
fs.mkdirSync('dist', {recursive:true});
fs.writeFileSync('dist/result', value);
",
        ),
        ("packages/local/source.txt", "first"),
    ] {
        std::fs::write(workspace.path().join(path), contents).unwrap();
    }
    write_package(workspace.path(), "react-native", "0.86.0", &[]);
    write_package(workspace.path(), "hermes-compiler", "0.14.0", &[]);
    write_package(
        workspace.path(),
        "private",
        "1.0.0",
        &[("index.js", "module.exports = 'root'")],
    );
    write_package(
        &workspace.path().join("example"),
        "private",
        "2.0.0",
        &[("index.js", "module.exports = 'nested'")],
    );
    let integrity = javascript_packages::archive(
        &workspace.path().join("example/node_modules/private"),
        &workspace.path().join("archives/private-2.tgz"),
    );
    seal_tree(workspace.path(), "npm", &["example", "packages/local"]);
    let lock_path = workspace.path().join("package-lock.json");
    let mut lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&lock_path).unwrap()).unwrap();
    lock["packages"]["example/node_modules/private"] = serde_json::json!({"version":"2.0.0","resolved":"file:archives/private-2.tgz","integrity":integrity});
    std::fs::write(lock_path, lock.to_string()).unwrap();
    std::fs::remove_dir_all(workspace.path().join("example/node_modules")).unwrap();
    std::fs::write(
        workspace.path().join("struo.toml"),
            r#"
[[target]]
name = "Dependencies"
kind = "react_native_dependencies"
srcs = ["package.json", "example/package.json", "packages/local/package.json", "packages/local/index.js"]
[target.attrs]
resolver_inputs = ["package.json", "package-lock.json"]
member = "example"
"#,
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("example/struo.toml"),
        format!(
            r#"
[[target]]
name = "Library"
kind = "javascript_build"
srcs = ["../packages/local/source.txt", "build.js"]
deps = ["../Dependencies"]
[target.attrs]
script = "build"
package_dir = "example"
outputs = ["example/dist"]
node = {node:?}
env = {{ BUILD_SUFFIX = "explicit" }}
"#,
        ),
    )
    .unwrap();
}

#[test]
fn workspace_build_uses_private_sources_and_restores_products() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let node = Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    assert!(node.status.success());
    let node = String::from_utf8(node.stdout).unwrap().trim().to_string();
    write_workspace_build_fixture(&workspace, &node);
    let validation = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(workspace.path())
        .args(["query", "validate-workspace"])
        .output()
        .unwrap();
    assert!(validation.status.success(), "{validation:?}");
    let product = workspace
        .path()
        .join(".struo/out/example/Library/project/example/dist/result");
    for (source, delete_outputs) in [("first", false), ("second", false), ("second", true)] {
        std::fs::write(workspace.path().join("packages/local/source.txt"), source).unwrap();
        if delete_outputs {
            std::fs::remove_dir_all(workspace.path().join(".struo/out")).unwrap();
        }
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(workspace.path())
            .args(["--memory-limit", "1GiB", "-vv", "build", "example/Library"])
            .env("NO_COLOR", "1")
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(&product).unwrap(),
            format!("{source}:nested:explicit")
        );
        assert!(!workspace.path().join("example/dist").exists());
        if delete_outputs {
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(
                    "identifier=Dependencies.js.example.node_modules:layout cache=\"hit\""
                ),
                "{output:?}"
            );
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains("identifier=example/Library:javascript-build cache=\"hit\""),
                "{output:?}"
            );
        }
        assert!(!workspace
            .path()
            .join(".struo/out/Dependencies.js.example.node_modules/root/packages/local/source.txt")
            .exists());
    }
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn workspace_root_target_installs_sibling_workspace_packages() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    copy_dir(
        std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/react_native_workspace"
        )),
        workspace.path(),
    );
    let manifest = workspace.path().join("struo.toml");
    let mut contents = std::fs::read_to_string(&manifest).unwrap();
    contents.push_str("\n[[target]]\nname = 'Probe'\nkind = 'javascript_build'\ndeps = ['Dependencies']\nsrcs = ['apps/mobile/build.js']\n[target.attrs]\nscript = 'build'\npackage_dir = 'apps/mobile'\noutputs = ['apps/mobile/dist']\n");
    std::fs::write(manifest, contents).unwrap();
    let package = workspace.path().join("apps/mobile/package.json");
    let mut contents: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&package).unwrap()).unwrap();
    contents["scripts"] = serde_json::json!({"build":"node build.js"});
    std::fs::write(package, contents.to_string()).unwrap();
    std::fs::write(workspace.path().join("apps/mobile/build.js"), "const fs = require('fs'); fs.mkdirSync('dist'); fs.writeFileSync('dist/result', require('@acme/theme') + ':' + require('react-native/package.json').version);\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(workspace.path())
        .args(["--memory-limit", "1GiB", "build", "Probe"])
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(
            workspace
                .path()
                .join(".struo/out/Probe/project/apps/mobile/dist/result")
        )
        .unwrap(),
        "blue:0.86.0"
    );
}

// `npm run` and `pnpm run` only run package.json scripts, so a package binary
// such as `expo` runs through the manager's exec command instead.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Each manager runs the same binary-discovery fixture and observable product assertions."
)]
fn javascript_build_runs_package_binaries_through_the_package_manager() {
    let node = Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    assert!(node.status.success());
    let node = String::from_utf8(node.stdout).unwrap().trim().to_string();
    for (manager, lockfile, expected) in [
        (
            "npm",
            "package-lock.json",
            "exec --no -- tool export --out dist",
        ),
        // pnpm must not reinstall the staged tree before running the binary.
        (
            "pnpm",
            "pnpm-lock.yaml",
            "--ignore-workspace exec tool export --out dist falsefalse",
        ),
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let executable = workspace.path().join(manager);
        std::fs::write(
            &executable,
            "#!/bin/sh\ncase \"$1 $2\" in --version*|'--ignore-workspace --version') echo 10.0.0 ;; exec*|'--ignore-workspace exec'*) exec node node_modules/tool/cli.js \"$@\" ;; *) exit 99 ;; esac\n",
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(workspace.path().join("package.json"), "{}\n").unwrap();
        write_package(workspace.path(), "react-native", "0.86.0", &[]);
        write_package(workspace.path(), "hermes-compiler", "0.14.0", &[]);
        write_package(
            workspace.path(),
            "tool",
            "1.0.0",
            &[
                (
                    "package.json",
                    r#"{"name":"tool","version":"1.0.0","bin":{"tool":"cli.js"}}"#,
                ),
                (
                    "cli.js",
                    "const fs = require('fs'); fs.mkdirSync('dist'); fs.writeFileSync('dist/argv', process.argv.slice(2).join(' ') + ' ' + (process.env.pnpm_config_verify_deps_before_run || '') + (process.env.npm_config_verify_deps_before_run || ''));\n",
                ),
            ],
        );
        seal_tree(workspace.path(), manager, &[]);
        std::fs::write(
            workspace.path().join("struo.toml"),
            format!(
                r#"
[[target]]
name = "Dependencies"
kind = "react_native_dependencies"
[target.attrs]
lockfile = "{lockfile}"
resolver_inputs = ["package.json", "{lockfile}"]

[[target]]
name = "Export"
kind = "javascript_build"
deps = ["./Dependencies"]
[target.attrs]
command = "tool"
args = ["export", "--out", "dist"]
outputs = ["dist"]
node = {node:?}
"#,
            ),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(workspace.path())
            .args(["--memory-limit", "1GiB", "build", "Export"])
            .env(
                "PATH",
                std::env::join_paths(
                    std::iter::once(workspace.path().to_owned())
                        .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
                )
                .unwrap(),
            )
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{manager}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(workspace.path().join(".struo/out/Export/project/dist/argv"))
                .unwrap()
                .trim(),
            expected,
            "{manager}"
        );
    }
}

#[test]
fn pnpm_install_leaves_out_its_checkout_specific_state() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("package.json"), "{}\n").unwrap();
    write_package(workspace.path(), "react-native", "0.86.0", &[]);
    write_package(workspace.path(), "hermes-compiler", "0.14.0", &[]);
    write_package(
        workspace.path(),
        "dep",
        "1.0.0",
        &[("index.js", "module.exports = 'ok'")],
    );
    seal_tree(workspace.path(), "pnpm", &[]);
    std::fs::create_dir_all(workspace.path().join("node_modules")).unwrap();
    for state in [".modules.yaml", ".pnpm-workspace-state-v1.json"] {
        std::fs::write(
            workspace.path().join("node_modules").join(state),
            workspace.path().to_string_lossy().as_bytes(),
        )
        .unwrap();
    }
    std::fs::write(
        workspace.path().join("struo.toml"),
        "[[target]]\nname = 'Dependencies'\nkind = 'react_native_dependencies'\n[target.attrs]\nlockfile = 'pnpm-lock.yaml'\nresolver_inputs = ['package.json', 'pnpm-lock.yaml']\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(workspace.path())
        .args(["--memory-limit", "1GiB", "build", "Dependencies"])
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let node_modules = workspace
        .path()
        .join(".struo/out/Dependencies.js.node_modules/root/node_modules");
    assert!(node_modules.join("dep/index.js").is_file());
    let mut entries = std::fs::read_dir(&node_modules)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    entries.sort();
    assert_eq!(entries, [".pnpm", "dep", "hermes-compiler", "react-native"]);
    for entry in walkdir::WalkDir::new(&node_modules) {
        let entry = entry.unwrap();
        assert!(!matches!(
            entry.file_name().to_str().unwrap(),
            ".modules.yaml" | ".pnpm-workspace-state-v1.json"
        ));
    }
}

#[test]
#[ignore = "requires JS_TEST_BERRY_YARN pointing to the real Yarn 4 CLI JavaScript file"]
fn native_berry_runs_a_pinned_binary_without_native_installation() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join(".yarn/releases")).unwrap();
    std::fs::copy(
        std::env::var("JS_TEST_BERRY_YARN").unwrap(),
        root.path().join(".yarn/releases/yarn.cjs"),
    )
    .unwrap();
    std::fs::write(
        root.path().join("package.json"),
        r#"{"name":"app","packageManager":"yarn@4.19.0","scripts":{"build":"fixture-tool"}}"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join(".yarnrc.yml"),
        "nodeLinker: node-modules\nyarnPath: .yarn/releases/yarn.cjs\nenableGlobalCache: false\n",
    )
    .unwrap();
    write_package(root.path(), "tool", "1.0.0", &[("cli.cjs", "#!/usr/bin/env node\nconst fs=require('fs');fs.mkdirSync('dist',{recursive:true});fs.writeFileSync('dist/result','native Berry binary')\n")]);
    std::fs::write(
        root.path().join("node_modules/tool/package.json"),
        r#"{"name":"tool","version":"1.0.0","bin":{"fixture-tool":"cli.cjs"}}"#,
    )
    .unwrap();
    seal_tree(root.path(), "yarn", &[]);
    let lock_path = root.path().join("yarn.lock");
    let lock = std::fs::read_to_string(&lock_path).unwrap().replace("  version: 8\n", "  version: 10\n").replace("  resolution: \"tool@npm:1.0.0\"\n", "  resolution: \"tool@npm:1.0.0\"\n  languageName: node\n  linkType: hard\n  bin: {fixture-tool: cli.cjs}\n").replace("  resolution: \"app@workspace:.\"\n", "  resolution: \"app@workspace:.\"\n  languageName: unknown\n  linkType: soft\n");
    std::fs::write(lock_path, lock).unwrap();
    std::fs::write(root.path().join("struo.toml"), "[[target]]\nname='dependencies'\nkind='javascript_dependencies'\n[[target]]\nname='compile'\nkind='javascript_build'\ndeps=['node_modules']\nsrcs=['yarn.lock','.yarnrc.yml']\n[target.attrs]\nscript='build'\noutputs=['dist']\n").unwrap();
    for linker in ["node-modules", "pnpm"] {
        std::fs::write(root.path().join(".yarnrc.yml"), format!("nodeLinker: {linker}\nyarnPath: .yarn/releases/yarn.cjs\nenableGlobalCache: false\n")).unwrap();
        for _ in 0..2 {
            let output = Command::new(env!("CARGO_BIN_EXE_struo"))
                .arg("-C")
                .arg(root.path())
                .args(["--memory-limit", "1GiB", "build", "compile"])
                .env("HOME", home.path())
                .env("XDG_CACHE_HOME", home.path().join("cache"))
                .env("STRUO_CACHE_PROVIDER", "local")
                .env("STRUO_CHANGE_TRACKER", "0")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                std::fs::read_to_string(root.path().join(".struo/out/compile/project/dist/result"))
                    .unwrap(),
                "native Berry binary"
            );
        }
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Portable-key and mutation controls share the same staged launcher and cache history."
)]
fn vendored_yarn_runs_from_each_staged_tree_with_portable_keys() {
    let root = tempfile::tempdir().unwrap();
    let mut keys = Vec::new();
    for checkout in ["short", "long/path/checkout"] {
        let workspace = root.path().join(checkout);
        let cache = workspace.join(".cache");
        std::fs::create_dir_all(workspace.join(".yarn/releases")).unwrap();
        std::fs::create_dir_all(workspace.join("example")).unwrap();
        let launcher = workspace.join(".yarn/releases/yarn.cjs");
        std::fs::write(
            &launcher,
            r"#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const [command, , tag = 'cold'] = process.argv.slice(2);
if (command === '--version') console.log('4.9.1');
else {
    if (command === 'install') throw new Error('graph acquisition must not invoke Yarn install');
    if (process.env.YARN_NODE_LINKER !== 'node-modules') throw new Error('wrong Yarn linker');
    const dir = 'dist';
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(`${dir}/launcher`, `${path.relative(process.cwd(), __filename)}:${tag}`);
    const root = path.dirname(process.cwd());
    const state = process.env.YARN_INSTALL_STATE_PATH || path.join(root, '.yarn/install-state.gz');
    if (fs.existsSync(state)) throw new Error(`stale project state: ${state}`);
    fs.mkdirSync(path.dirname(state), { recursive: true });
    fs.writeFileSync(state, root);
    if (require(require('path').join(root, 'node_modules/react-native/package.json')).version !== '0.86.0') throw new Error('missing locked dependency');
}
",
        )
        .unwrap();
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(workspace.join(".yarn/install-state.gz"), checkout).unwrap();
        std::fs::write(
            workspace.join("package.json"),
            r#"{"packageManager":"yarn@4.9.1"}"#,
        )
        .unwrap();
        std::fs::write(workspace.join("example/package.json"), "{}").unwrap();
        std::fs::write(
            workspace.join(".yarnrc.yml"),
            "nodeLinker: node-modules\nyarnPath: .yarn/releases/yarn.cjs\n",
        )
        .unwrap();
        write_package(&workspace, "react-native", "0.86.0", &[]);
        write_package(&workspace, "hermes-compiler", "0.14.0", &[]);
        seal_tree(&workspace, "yarn", &[]);
        let manifest = r#"
[[target]]
name = "Dependencies"
kind = "react_native_dependencies"
srcs = ["package.json", "example/package.json", ".yarn/install-state.gz"]
[target.attrs]
resolver_inputs = ["package.json", "yarn.lock", ".yarnrc.yml"]

[[target]]
name = "Library"
kind = "javascript_build"
srcs = [".yarn/install-state.gz"]
deps = ["./Dependencies"]
[target.attrs]
script = "build"
package_dir = "example"
outputs = ["example/dist"]
"#;
        let config = workspace.join("struo.toml");
        std::fs::write(&config, manifest).unwrap();
        let run = || {
            Command::new(env!("CARGO_BIN_EXE_struo"))
                .arg("-C")
                .arg(&workspace)
                .args(["--memory-limit", "1GiB", "-vv", "build", "Library"])
                .env("NO_COLOR", "1")
                .env_remove("RUST_LOG")
                .env("HOME", &cache)
                .env("XDG_CACHE_HOME", cache.join("cache"))
                .env("XDG_CONFIG_HOME", cache.join("config"))
                .env("XDG_STATE_HOME", cache.join("state"))
                .env("STRUO_CACHE_PROVIDER", "local")
                .env("STRUO_CHANGE_TRACKER", "0")
                .output()
                .unwrap()
        };
        let output = run();
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{log}");
        let out = workspace.join(".struo/out");
        let installed =
            out.join("Dependencies.js.node_modules/root/node_modules/react-native/package.json");
        let built = out.join("Library/project/example/dist/launcher");
        assert!(!out
            .join("Dependencies.js.node_modules/root/.yarn/install-state.gz")
            .exists());
        assert!(!out.join("Library/project/.yarn/install-state.gz").exists());
        let linker_state =
            std::fs::read_to_string(out.join("Library/project/node_modules/.yarn-state.yml"))
                .unwrap();
        assert!(linker_state.contains("react-native@npm:0.86.0"));
        assert!(
            !linker_state.contains(workspace.to_str().unwrap()),
            "generated linker state embeds its checkout"
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&std::fs::read(&installed).unwrap())
                .unwrap()["version"],
            "0.86.0"
        );
        assert_eq!(
            std::fs::read_to_string(&built).unwrap(),
            "../.yarn/releases/yarn.cjs:cold"
        );
        keys.push(
            [
                "Dependencies.js.node_modules:layout",
                "Library:stage-dependencies",
                "Library:javascript-build",
            ]
            .map(|id| {
                log.lines()
                    .find(|line| {
                        line.contains(&format!("identifier={id} cache="))
                            && line.contains("completed cacheable declared graph action")
                    })
                    .unwrap()
                    .split_once("action_digest=")
                    .unwrap()
                    .1
                    .to_owned()
            }),
        );
        if checkout == "short" {
            std::fs::remove_dir_all(out).unwrap();
            std::fs::write(
                &config,
                manifest.replace(
                    "script = \"build\"",
                    "script = \"build\"\nargs = [\"replay\"]",
                ),
            )
            .unwrap();
            let output = run();
            let log = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{log}");
            assert!(
                log.contains("identifier=Dependencies.js.node_modules:layout cache=\"hit\""),
                "{log}"
            );
            assert!(
                log.contains("identifier=Library:javascript-build cache=\"miss\""),
                "{log}"
            );
            assert_eq!(
                std::fs::read_to_string(&built).unwrap(),
                "../.yarn/releases/yarn.cjs:replay"
            );

            std::fs::copy(&launcher, workspace.join("yarn.cjs")).unwrap();
            std::fs::write(
                workspace.join(".yarnrc.yml"),
                "nodeLinker: node-modules\nyarnPath: ./yarn.cjs\n",
            )
            .unwrap();
            std::fs::write(
                &config,
                manifest.replace(
                    "srcs = [\".yarn/install-state.gz\"]",
                    "srcs = [\"yarn.cjs\"]",
                ),
            )
            .unwrap();
            let output = run();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(std::fs::read_to_string(&built).unwrap(), "../yarn.cjs:cold");

            std::fs::write(
                workspace.join(".yarnrc.yml"),
                "nodeLinker: node-modules\nyarnPath: .yarn/releases/yarn.cjs\n",
            )
            .unwrap();
            std::fs::write(
                &config,
                manifest.replace("outputs = [\"example/dist\"]", "outputs = [\".yarn\"]"),
            )
            .unwrap();
            let output = run();
            let log = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success()
                    && log.contains("overlaps the staged package manager executable"),
                "{log}"
            );

            std::os::unix::fs::symlink("yarn.cjs", launcher.with_file_name("link.cjs")).unwrap();
            std::fs::create_dir_all(workspace.join("tools")).unwrap();
            let external = root.path().join("external-release");
            std::fs::create_dir_all(&external).unwrap();
            std::fs::copy(&launcher, external.join("yarn.cjs")).unwrap();
            std::os::unix::fs::symlink(&external, workspace.join(".yarn/external-release"))
                .unwrap();
            for (path, error) in [
                (".yarn/releases/link.cjs", "must be a regular file"),
                ("tools/../.yarn/releases/yarn.cjs", "cannot contain `..`"),
                (launcher.to_str().unwrap(), "must be a relative path"),
                (".yarn/external-release/yarn.cjs", "must be a regular file"),
            ] {
                std::fs::write(
                    workspace.join(".yarnrc.yml"),
                    format!("nodeLinker: node-modules\nyarnPath: {path}\n"),
                )
                .unwrap();
                std::fs::write(&config, manifest).unwrap();
                let output = run();
                let log = String::from_utf8_lossy(&output.stderr);
                assert!(!output.status.success() && log.contains(error), "{log}");
            }
        }
    }
    assert_eq!(keys[0], keys[1]);
}
