#![cfg(unix)]

#[path = "support/javascript_packages.rs"]
mod javascript_packages;

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

fn write(root: &Path, file: &str, contents: &str) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn fixture(script: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "package.json",
        r#"{"name":"app","packageManager":"npm@11.0.0"}"#,
    );
    write(
        root.path(),
        "struo.toml",
        "[[target]]\nname = 'dependencies'\nkind = 'javascript_dependencies'\n",
    );
    write(
        root.path(),
        "node_modules/parent/package.json",
        r#"{"name":"parent","version":"1.0.0","dependencies":{"leaf":"1.0.0"},"scripts":{"postinstall":"node build.cjs"}}"#,
    );
    write(root.path(), "node_modules/parent/build.cjs", script);
    write(
        root.path(),
        "node_modules/leaf/package.json",
        r#"{"name":"leaf","version":"1.0.0","main":"index.js","scripts":{"preinstall":"node -e \"require('fs').writeFileSync('built', 'pre/')\"","install":"node -e \"require('fs').appendFileSync('built', 'install/')\"","postinstall":"node -e \"require('fs').appendFileSync('built', 'post')\""}}"#,
    );
    write(
        root.path(),
        "node_modules/leaf/index.js",
        "module.exports = 41\n",
    );
    javascript_packages::seal_npm_tree(root.path());
    root
}

fn build(root: &Path, home: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(root)
        .args(["--memory-limit", "1GiB", "build", "node_modules"])
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap()
}

fn success(output: &std::process::Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn no_hook_packages_reuse_and_restore_exact_content() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "package.json",
        r#"{"name":"app","packageManager":"npm@11.0.0"}"#,
    );
    write(
        root.path(),
        "struo.toml",
        "[[target]]\nname = 'dependencies'\nkind = 'javascript_dependencies'\n",
    );
    let run = || {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args(["--memory-limit", "1GiB", "-vv", "build", "node_modules"])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stderr).unwrap()
    };
    let product = root
        .path()
        .join(".struo/out/node_modules/root/node_modules/plain/index.js");
    for content in ["module.exports = 17\n", "module.exports = 29\n"] {
        write(
            root.path(),
            "node_modules/plain/package.json",
            r#"{"name":"plain","version":"1.0.0"}"#,
        );
        write(root.path(), "node_modules/plain/index.js", content);
        javascript_packages::seal_npm_tree(root.path());
        let cold = run();
        assert!(cold.contains(":lifecycle cache=\"miss\""), "{cold}");
        assert_eq!(std::fs::read_to_string(&product).unwrap(), content);
        for restore in [false, true] {
            if restore {
                std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
            }
            let warm = run();
            assert!(warm.contains(":lifecycle cache=\"hit\""), "{warm}");
            assert!(
                !warm.contains("completed uncached declared graph action"),
                "{warm}"
            );
            assert_eq!(std::fs::read_to_string(&product).unwrap(), content);
        }
    }
}

#[test]
fn warm_materialization_never_skips_transitive_hooks() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let external = home.path().join("external-input");
    write(
        root.path(),
        "package.json",
        r#"{"name":"app","packageManager":"npm@11.0.0"}"#,
    );
    write(
        root.path(),
        "struo.toml",
        "[[target]]\nname = 'dependencies'\nkind = 'javascript_dependencies'\n",
    );
    write(
        root.path(),
        "node_modules/parent/package.json",
        r#"{"name":"parent","version":"1.0.0","dependencies":{"leaf":"1.0.0"}}"#,
    );
    write(
        root.path(),
        "node_modules/leaf/package.json",
        &serde_json::json!({
            "name":"leaf", "version":"1.0.0",
            "scripts":{"postinstall":"node build.cjs"}, "hasInstallScript":true
        })
        .to_string(),
    );
    write(
        root.path(),
        "node_modules/leaf/build.cjs",
        &format!(
            "const fs=require('fs'); fs.writeFileSync('generated', fs.readFileSync({}));",
            serde_json::to_string(&external).unwrap()
        ),
    );
    javascript_packages::seal_npm_tree(root.path());
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.path().join("package.json")).unwrap())
            .unwrap();
    manifest["dependencies"]
        .as_object_mut()
        .unwrap()
        .remove("leaf");
    write(root.path(), "package.json", &manifest.to_string());
    let mut lock: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.path().join("package-lock.json")).unwrap(),
    )
    .unwrap();
    lock["packages"][""] = manifest;
    lock["packages"]["node_modules/parent"]["hasInstallScript"] = true.into();
    write(root.path(), "package-lock.json", &lock.to_string());
    let product = root
        .path()
        .join(".struo/out/node_modules/root/node_modules/leaf/generated");
    for (index, content) in ["first", "second", "restored"].iter().enumerate() {
        std::fs::write(&external, content).unwrap();
        if index == 2 {
            std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
        }
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args(["--memory-limit", "1GiB", "-vv", "build", "node_modules"])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        success(&output);
        let log = String::from_utf8_lossy(&output.stderr);
        assert_eq!(log.matches(":lifecycle cache=\"miss\"").count(), 1, "{log}");
        assert_eq!(std::fs::read_to_string(&product).unwrap(), *content);
    }
}

#[test]
fn unsupported_workspace_entrypoints_fail_before_publishing_a_layout() {
    for (member, hook, manager) in [
        ("", "node-gyp-directory", "pnpm"),
        ("", "preprepare", "npm"),
        ("", "postprepare", "npm"),
        ("", "node-gyp", "npm"),
        ("packages/lib", "node-gyp", "npm"),
        ("", "preprepare", "pnpm"),
        ("", "postprepare", "pnpm"),
        ("", "pnpm:devPreinstall", "pnpm"),
        ("", "preprepare", "bun"),
        ("", "postprepare", "bun"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let mut manifest =
            serde_json::json!({"name":"app","private":true,"packageManager":"npm@11.0.0"});
        if manager == "pnpm" {
            manifest["packageManager"] = "pnpm@10.34.9".into();
        } else if manager == "bun" {
            manifest["packageManager"] = "bun@1.3.9".into();
        }
        let mut packages = serde_json::json!({});
        let mut local = serde_json::json!({"name":"lib","version":"1.0.0"});
        if !hook.starts_with("node-gyp") {
            manifest["scripts"] = serde_json::json!({hook:"node -e \"require('fs').writeFileSync('hook-ran','yes')\""});
        }
        if !member.is_empty() {
            manifest["workspaces"] = serde_json::json!(["packages/*"]);
            manifest["dependencies"] = serde_json::json!({"lib":"1.0.0"});
            write(root.path(), "packages/lib/package.json", &local.to_string());
            packages[member] = local.take();
            packages["node_modules/lib"] = serde_json::json!({"resolved":member,"link":true});
        }
        packages[""] = manifest.clone();
        write(root.path(), "package.json", &manifest.to_string());
        write(
            root.path(),
            "package-lock.json",
            &serde_json::json!({"lockfileVersion":3,"packages":packages}).to_string(),
        );
        write(
            root.path(),
            "struo.toml",
            "[[target]]\nname = 'dependencies'\nkind = 'javascript_dependencies'\n",
        );
        if manager == "pnpm" {
            std::fs::remove_file(root.path().join("package-lock.json")).unwrap();
            write(
                root.path(),
                "pnpm-lock.yaml",
                "lockfileVersion: '9.0'\nimporters:\n  .: {}\npackages: {}\nsnapshots: {}\n",
            );
        } else if manager == "bun" {
            std::fs::remove_file(root.path().join("package-lock.json")).unwrap();
            write(
                root.path(),
                "bun.lock",
                &serde_json::json!({"lockfileVersion":1,"workspaces":{"":manifest},"packages":{}})
                    .to_string(),
            );
        }
        if hook.starts_with("node-gyp") {
            success(&build(root.path(), home.path()));
            std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
            if hook == "node-gyp-directory" {
                std::fs::create_dir(root.path().join("binding.gyp")).unwrap();
            } else {
                write(
                    root.path(),
                    &format!(
                        "{member}{}binding.gyp",
                        if member.is_empty() { "" } else { "/" }
                    ),
                    "{}",
                );
            }
        }
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args([
                "--memory-limit",
                "1GiB",
                "--format",
                "json",
                "build",
                "node_modules",
            ])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "silently skipped {member}/{hook}");
        let diagnostic: serde_json::Value = serde_json::from_str(stderr.lines().last().unwrap())
            .unwrap_or_else(|error| panic!("{error}: {stderr}"));
        assert_eq!(
            diagnostic["error"]["code"],
            if hook.starts_with("node-gyp") {
                "javascript.implicit_node_gyp"
            } else {
                "javascript.lifecycle_scripts"
            }
        );
        assert_eq!(
            diagnostic["error"]["diagnostics"][0]["attribute"],
            "lockfile"
        );
        assert!(!diagnostic["error"]["diagnostics"][0]["repairs"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(
            stderr.contains(if member.is_empty() {
                "package.json"
            } else {
                "packages/lib/package.json"
            }),
            "{stderr}"
        );
        assert!(!root.path().join("hook-ran").exists());
        assert!(!root.path().join(".struo/out/node_modules/root").exists());
        if hook == "node-gyp" {
            let file = if member.is_empty() {
                "package.json"
            } else {
                "packages/lib/package.json"
            };
            let mut manifest: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(root.path().join(file)).unwrap())
                    .unwrap();
            manifest["gypfile"] = false.into();
            write(root.path(), file, &manifest.to_string());
            success(&build(root.path(), home.path()));
        }
    }
}

#[test]
fn npm_ignore_scripts_is_enforced_and_invalidates_cached_authorization() {
    let root = fixture("require('fs').writeFileSync('generated', String(require('leaf') + 1))");
    let home = tempfile::tempdir().unwrap();
    let generated = root
        .path()
        .join(".struo/out/node_modules/root/node_modules/parent/generated");
    write(root.path(), ".npmrc", "ignore-scripts=true\n");
    success(&build(root.path(), home.path()));
    assert!(
        !generated.exists(),
        "explicitly disabled dependency script ran"
    );
    write(root.path(), ".npmrc", "ignore-scripts=false\n");
    success(&build(root.path(), home.path()));
    assert_eq!(std::fs::read_to_string(&generated).unwrap(), "42");
    write(root.path(), ".npmrc", "ignore-scripts=true\n");
    success(&build(root.path(), home.path()));
    assert!(
        !generated.exists(),
        "replayed outputs from a differently authorized build"
    );
}

#[test]
fn bun_explicit_trust_never_overrides_script_suppression() {
    let root = fixture("require('fs').writeFileSync('generated', String(require('leaf') + 1))");
    let home = tempfile::tempdir().unwrap();
    let lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.path().join("package-lock.json")).unwrap())
            .unwrap();
    let mut manifest = lock["packages"][""].clone();
    manifest["packageManager"] = "bun@1.3.9".into();
    manifest["trustedDependencies"] = serde_json::json!(["parent", "leaf"]);
    write(root.path(), "package.json", &manifest.to_string());
    let mut packages = serde_json::Map::new();
    for name in ["parent", "leaf"] {
        let entry = &lock["packages"][format!("node_modules/{name}")];
        packages.insert(name.into(), serde_json::json!([format!("{name}@1.0.0"), entry["resolved"], {"dependencies":entry["dependencies"].as_object().cloned().unwrap_or_default()}, entry["integrity"]]));
    }
    write(
        root.path(),
        "bun.lock",
        &serde_json::json!({"lockfileVersion":1,"workspaces":{"":manifest},"packages":packages})
            .to_string(),
    );
    std::fs::remove_file(root.path().join("package-lock.json")).unwrap();
    let generated = root
        .path()
        .join(".struo/out/node_modules/root/node_modules/parent/generated");
    for disabled in [true, false, true] {
        write(
            root.path(),
            "bunfig.toml",
            &format!("[install]\nignoreScripts = {disabled}\n"),
        );
        success(&build(root.path(), home.path()));
        assert_eq!(
            generated.exists(),
            !disabled,
            "Bun trust overrode ignoreScripts={disabled}"
        );
        if !disabled {
            assert_eq!(std::fs::read_to_string(&generated).unwrap(), "42");
        }
    }
}

#[test]
fn dependency_lifecycle_reads_workspace_peer_sources() {
    let root = fixture(
        "require('fs').writeFileSync('generated', String(require('local-api') + require('leaf')))",
    );
    let home = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "packages/local-api/package.json",
        r#"{"name":"local-api","version":"1.0.0","main":"index.js"}"#,
    );
    write(
        root.path(),
        "packages/local-api/index.js",
        "module.exports = 7\n",
    );
    let manifest_path = root.path().join("package.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["workspaces"] = serde_json::json!(["packages/*"]);
    manifest["dependencies"]["local-api"] = "1.0.0".into();
    std::fs::write(&manifest_path, manifest.to_string()).unwrap();
    let lock_path = root.path().join("package-lock.json");
    let mut lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&lock_path).unwrap()).unwrap();
    lock["packages"][""] = manifest;
    lock["packages"]["node_modules/parent"]["peerDependencies"] =
        serde_json::json!({"local-api":"*"});
    lock["packages"]["node_modules/local-api"] =
        serde_json::json!({"resolved":"packages/local-api","link":true});
    lock["packages"]["packages/local-api"] =
        serde_json::json!({"name":"local-api","version":"1.0.0"});
    std::fs::write(lock_path, lock.to_string()).unwrap();
    success(&build(root.path(), home.path()));
    let generated = root
        .path()
        .join(".struo/out/node_modules/root/node_modules/parent/generated");
    assert_eq!(std::fs::read_to_string(&generated).unwrap(), "48");
    write(
        root.path(),
        "packages/local-api/index.js",
        "module.exports = 19\n",
    );
    success(&build(root.path(), home.path()));
    assert_eq!(std::fs::read_to_string(generated).unwrap(), "60");
}

#[test]
fn lifecycle_rejects_export_links_that_escape_the_package() {
    for script in [
        "const fs=require('fs'),path=require('path'); fs.symlinkSync(path.relative(process.cwd(), require.resolve('leaf')), 'generated')",
        "const fs=require('fs'); fs.symlinkSync('.', 'pivot'); fs.symlinkSync('pivot/pivot/pivot/../../../node_modules+leaf/node_modules/leaf/index.js', 'generated'); if(!fs.readFileSync('generated','utf8').includes('41')) throw Error('fixture link must resolve before relocation')",
    ] {
        let root = fixture(script);
        let home = tempfile::tempdir().unwrap();
        let output = build(root.path(), home.path());
        assert!(!output.status.success(), "exported a link tied to the temporary dependency layout");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Lifecycle output link escapes package"), "{}", String::from_utf8_lossy(&output.stderr));
    }
}

#[test]
fn lifecycle_confines_writes_and_preserves_internal_links() {
    let protected = tempfile::tempdir().unwrap();
    let sentinel = protected.path().join("sentinel");
    std::fs::write(&sentinel, "source").unwrap();
    let script = format!(
        "const fs=require('fs'),path=require('path'); try {{ fs.writeFileSync({}, 'changed') }} catch {{}}; fs.writeFileSync('generated', 'built'); fs.symlinkSync('generated', 'internal-link'); const staging=path.join(process.env.TMPDIR,'packages'); const hash=require('crypto').createHash('sha256').update('node_modules/parent').digest('hex').slice(0,24); fs.mkdirSync(path.join(staging,hash),{{recursive:true}}); fs.mkdirSync(path.join(staging,'other'),{{recursive:true}}); fs.writeFileSync(path.join(staging,'other/file'),'injected'); fs.symlinkSync('../other/file',path.join(staging,hash,'escape'))",
        serde_json::to_string(&sentinel).unwrap()
    );
    let root = fixture(&script);
    let home = tempfile::tempdir().unwrap();
    let output = build(root.path(), home.path());
    assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "source");
    let error = String::from_utf8_lossy(&output.stderr);
    let generated = root
        .path()
        .join(".struo/out/node_modules/root/node_modules/parent");
    if cfg!(target_os = "linux") && error.contains("Landlock") {
        assert!(!output.status.success(), "{error}");
        assert!(!generated.exists());
    } else {
        success(&output);
        assert_eq!(
            std::fs::read_to_string(generated.join("internal-link")).unwrap(),
            "built"
        );
        assert_eq!(
            std::fs::read_link(generated.join("internal-link")).unwrap(),
            Path::new("generated")
        );
        assert!(!generated.join("escape").exists());
        assert!(!walkdir::WalkDir::new(root.path().join(".struo/out"))
            .into_iter()
            .map(Result::unwrap)
            .any(|entry| entry.path().ends_with("packages/other")));
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Authorization transitions must share cached outputs to detect stale approval replay."
)]
fn pnpm_approvals_order_dependency_builds_and_ignore_scripts_overrides_them() {
    let root = fixture("const fs=require('fs'); fs.writeFileSync('generated', fs.readFileSync(require.resolve('leaf/built'), 'utf8')); fs.symlinkSync('generated', 'internal-link')");
    let home = tempfile::tempdir().unwrap();
    let lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.path().join("package-lock.json")).unwrap())
            .unwrap();
    let mut manifest = lock["packages"][""].clone();
    manifest["packageManager"] = "pnpm@10.34.9".into();
    write(root.path(), "package.json", &manifest.to_string());
    let mut pnpm = "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      leaf: {specifier: 1.0.0, version: 1.0.0}\n      parent: {specifier: 1.0.0, version: 1.0.0}\npackages:\n".to_owned();
    for name in ["leaf", "parent"] {
        let entry = &lock["packages"][format!("node_modules/{name}")];
        writeln!(
            pnpm,
            "  {name}@1.0.0:\n    resolution: {{integrity: {}, tarball: {}}}",
            serde_json::to_string(&entry["integrity"]).unwrap(),
            serde_json::to_string(&entry["resolved"]).unwrap()
        )
        .unwrap();
    }
    pnpm.push_str(
        "snapshots:\n  leaf@1.0.0: {}\n  parent@1.0.0:\n    dependencies: {leaf: 1.0.0}\n",
    );
    write(root.path(), "pnpm-lock.yaml", &pnpm);
    std::fs::remove_file(root.path().join("package-lock.json")).unwrap();
    write(
        root.path(),
        "pnpm-workspace.yaml",
        "onlyBuiltDependencies: ['parent']\n",
    );
    let denied = build(root.path(), home.path());
    assert!(
        !denied.status.success(),
        "parent consumed an unapproved generated leaf output"
    );
    assert!(
        String::from_utf8_lossy(&denied.stderr).contains("leaf/built"),
        "{}",
        String::from_utf8_lossy(&denied.stderr)
    );
    write(
        root.path(),
        "pnpm-workspace.yaml",
        "onlyBuiltDependencies: ['parent', 'leaf@1.0.0']\n",
    );
    success(&build(root.path(), home.path()));
    let generated = root
        .path()
        .join(".struo/out/node_modules/root/node_modules/parent/internal-link");
    assert_eq!(
        std::fs::read_to_string(&generated).unwrap(),
        "pre/install/post"
    );
    for entry in walkdir::WalkDir::new(root.path().join(".struo/out"))
        .min_depth(1)
        .max_depth(1)
    {
        let entry = entry.unwrap();
        if entry.file_name().to_str().unwrap().starts_with("js.")
            && !entry.file_name().to_str().unwrap().starts_with("js.build.")
        {
            assert!(
                !entry.path().join("package/built").exists(),
                "mutated immutable fetched sources"
            );
        }
    }
    write(root.path(), ".npmrc", "ignore-scripts=true\n");
    success(&build(root.path(), home.path()));
    assert!(
        !generated.exists(),
        "pnpm explicit approval overrode ignore-scripts"
    );
    write(
        root.path(),
        ".npmrc",
        "ignore-scripts=false\nignore-dep-scripts=true\n",
    );
    success(&build(root.path(), home.path()));
    assert!(
        !generated.exists(),
        "pnpm approval overrode dependency-script suppression"
    );
    write(root.path(), ".npmrc", "only-built-dependencies[]=leaf\n");
    let unsupported = build(root.path(), home.path());
    assert!(
        !unsupported.status.success(),
        "silently ignored native INI build approvals"
    );
    assert!(
        String::from_utf8_lossy(&unsupported.stderr)
            .contains("pnpm lifecycle approvals in .npmrc are not implemented"),
        "{}",
        String::from_utf8_lossy(&unsupported.stderr)
    );
    write(root.path(), ".npmrc", "ignore-scripts=false\n");
    write(
        root.path(),
        "pnpm-workspace.yaml",
        "neverBuiltDependencies: []\n",
    );
    success(&build(root.path(), home.path()));
    assert_eq!(
        std::fs::read_to_string(&generated).unwrap(),
        "pre/install/post"
    );
    write(root.path(), ".npmrc", "ignore-scripts=true\n");
    success(&build(root.path(), home.path()));
    assert!(
        !generated.exists(),
        "empty denylist bypassed script suppression"
    );
    write(root.path(), ".npmrc", "ignore-scripts=false\n");
    write(
        root.path(),
        "pnpm-workspace.yaml",
        "neverBuiltDependencies: ['parent']\n",
    );
    success(&build(root.path(), home.path()));
    assert!(!generated.exists(), "a denied parent hook ran");
    write(
        root.path(),
        "pnpm-workspace.yaml",
        "neverBuiltDependencies: null\n",
    );
    success(&build(root.path(), home.path()));
    assert!(
        !generated.exists(),
        "null denylist must not approve all hooks"
    );
    manifest["packageManager"] = "pnpm@10.0.0".into();
    write(root.path(), "package.json", &manifest.to_string());
    write(
        root.path(),
        "pnpm-workspace.yaml",
        "neverBuiltDependencies: []\n",
    );
    let older_workspace = build(root.path(), home.path());
    assert!(
        !older_workspace.status.success(),
        "old pnpm workspace policy approved dependency hooks"
    );
    assert!(String::from_utf8_lossy(&older_workspace.stderr)
        .contains("Workspace denylist policy requires pnpm 10.34.9"));
    manifest["pnpm"] = serde_json::json!({"neverBuiltDependencies":[]});
    write(root.path(), "package.json", &manifest.to_string());
    write(root.path(), "pnpm-workspace.yaml", "packages: ['.']\n");
    success(&build(root.path(), home.path()));
    assert_eq!(
        std::fs::read_to_string(&generated).unwrap(),
        "pre/install/post"
    );
    manifest["packageManager"] = "pnpm@10.34.9".into();
    manifest.as_object_mut().unwrap().remove("pnpm");
    write(root.path(), "package.json", &manifest.to_string());
    for invalid in ["'parent'", "[false]"] {
        write(
            root.path(),
            "pnpm-workspace.yaml",
            &format!("neverBuiltDependencies: {invalid}\n"),
        );
        let output = build(root.path(), home.path());
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr)
            .contains("pnpm neverBuiltDependencies must be a list of package names"));
    }
    for setting in ["ignoreScripts", "ignoreDepScripts"] {
        for disabled in [true, false] {
            write(
                root.path(),
                ".npmrc",
                &format!(
                    "ignore-scripts={}\nignore-dep-scripts={}\n",
                    setting == "ignoreScripts" && !disabled,
                    setting == "ignoreDepScripts" && !disabled
                ),
            );
            write(
                root.path(),
                "pnpm-workspace.yaml",
                &format!("onlyBuiltDependencies: ['parent', 'leaf']\n{setting}: {disabled}\n"),
            );
            success(&build(root.path(), home.path()));
            assert_eq!(
                generated.exists(),
                !disabled,
                "workspace {setting}={disabled} must override its INI setting"
            );
        }
    }
    write(
        root.path(),
        "pnpm-workspace.yaml",
        "ignoreScripts: 'false'\n",
    );
    let invalid = build(root.path(), home.path());
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr)
        .contains("pnpm workspace script suppression settings must be Boolean"));
    manifest["packageManager"] = "pnpm@9.15.9".into();
    write(root.path(), "package.json", &manifest.to_string());
    write(root.path(), "pnpm-workspace.yaml", "ignoreScripts: true\n");
    let unsupported = build(root.path(), home.path());
    assert!(!unsupported.status.success());
    assert!(String::from_utf8_lossy(&unsupported.stderr)
        .contains("Workspace script suppression requires pnpm 10"));
    manifest["packageManager"] = "pnpm@10.0.0".into();
    manifest["pnpm"] = serde_json::json!({"onlyBuiltDependencies":["parent", "leaf"]});
    write(root.path(), "package.json", &manifest.to_string());
    write(root.path(), ".npmrc", "ignore-scripts=true\n");
    write(root.path(), "pnpm-workspace.yaml", "ignoreScripts: false\n");
    let older_ten = build(root.path(), home.path());
    assert!(
        !older_ten.status.success(),
        "workspace false bypassed native pnpm 10.0.0 INI suppression"
    );
    assert!(String::from_utf8_lossy(&older_ten.stderr)
        .contains("Workspace script suppression requires pnpm 10.34.9"));
    manifest["packageManager"] = "pnpm@10.34.9".into();
    write(root.path(), "package.json", &manifest.to_string());
    write(root.path(), ".npmrc", "ignore-scripts=false\n");
    write(
        root.path(),
        "pnpm-workspace.yaml",
        "onlyBuiltDependencies: ['parent', 'leaf@1.0.0']\n",
    );
    std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
    success(&build(root.path(), home.path()));
    assert_eq!(
        std::fs::read_to_string(generated).unwrap(),
        "pre/install/post"
    );
}

#[test]
fn cyclic_lifecycle_exports_after_all_component_hooks_finish() {
    let root = fixture("const fs=require('fs'); const leaf=require.resolve('leaf/built'); fs.writeFileSync('generated',fs.readFileSync(leaf)); fs.appendFileSync(leaf,'/parent')");
    let home = tempfile::tempdir().unwrap();
    let package = tempfile::tempdir().unwrap();
    let lock_path = root.path().join("package-lock.json");
    let mut lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&lock_path).unwrap()).unwrap();
    let leaf = &mut lock["packages"]["node_modules/leaf"];
    leaf["dependencies"] = serde_json::json!({"parent":"1.0.0"});
    let mut manifest = leaf.as_object().unwrap().clone();
    manifest.remove("resolved");
    manifest.remove("integrity");
    write(
        package.path(),
        "package.json",
        &serde_json::Value::Object(manifest).to_string(),
    );
    write(package.path(), "index.js", "module.exports = 41\n");
    let integrity = javascript_packages::archive(
        package.path(),
        &root.path().join("archives/cyclic-leaf.tgz"),
    );
    leaf["resolved"] = "file:archives/cyclic-leaf.tgz".into();
    leaf["integrity"] = integrity.into();
    std::fs::write(lock_path, lock.to_string()).unwrap();
    success(&build(root.path(), home.path()));
    let modules = root
        .path()
        .join(".struo/out/node_modules/root/node_modules");
    assert_eq!(
        std::fs::read_to_string(modules.join("parent/generated")).unwrap(),
        "pre/install/post"
    );
    assert_eq!(
        std::fs::read_to_string(modules.join("leaf/built")).unwrap(),
        "pre/install/post/parent"
    );

    let mut manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(package.path().join("package.json")).unwrap(),
    )
    .unwrap();
    manifest["scripts"] =
        serde_json::json!({"install":"node -e \"console.log('UNMODELLED_SCRIPT_RAN')\""});
    write(package.path(), "package.json", &manifest.to_string());
    lock["packages"]["node_modules/leaf"]["integrity"] = javascript_packages::archive(
        package.path(),
        &root.path().join("archives/cyclic-leaf.tgz"),
    )
    .into();
    let native = tempfile::tempdir().unwrap();
    write(
        native.path(),
        "package.json",
        r#"{"name":"parent","version":"1.0.0","dependencies":{"leaf":"1.0.0"}}"#,
    );
    write(native.path(), "binding.gyp", "{}");
    let parent = &mut lock["packages"]["node_modules/parent"];
    parent.as_object_mut().unwrap().remove("scripts");
    parent["resolved"] = "file:archives/native-parent.tgz".into();
    parent["integrity"] = javascript_packages::archive(
        native.path(),
        &root.path().join("archives/native-parent.tgz"),
    )
    .into();
    write(root.path(), "package-lock.json", &lock.to_string());
    let output = build(root.path(), home.path());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "implicit native build was silently skipped"
    );
    let diagnostic = stderr
        .lines()
        .filter_map(|line| line.split_once("struo.diagnostic.v1 "))
        .find_map(|(_, json)| serde_json::from_str::<serde_json::Value>(json).ok())
        .unwrap_or_else(|| panic!("missing structured native-build diagnostic: {stderr}"));
    assert_eq!(diagnostic["code"], "javascript.implicit_node_gyp");
    assert_eq!(diagnostic["attribute"], "deps");
    assert!(diagnostic["target"].as_str().unwrap().contains("js.build."));
    assert!(!diagnostic["repairs"].as_array().unwrap().is_empty());
    assert!(
        !stderr.contains("UNMODELLED_SCRIPT_RAN"),
        "ran an earlier component hook before rejecting implicit native execution: {stderr}"
    );
    write(root.path(), ".npmrc", "ignore-scripts=true\n");
    let suppressed = build(root.path(), home.path());
    assert!(!String::from_utf8_lossy(&suppressed.stdout).contains("UNMODELLED_SCRIPT_RAN"));
    success(&suppressed);
    write(root.path(), ".npmrc", "ignore-scripts=false\n");
    write(
        native.path(),
        "package.json",
        r#"{"name":"parent","version":"1.0.0","dependencies":{"leaf":"1.0.0"},"gypfile":false}"#,
    );
    lock["packages"]["node_modules/parent"]["integrity"] = javascript_packages::archive(
        native.path(),
        &root.path().join("archives/native-parent.tgz"),
    )
    .into();
    write(root.path(), "package-lock.json", &lock.to_string());
    success(&build(root.path(), home.path()));
}
