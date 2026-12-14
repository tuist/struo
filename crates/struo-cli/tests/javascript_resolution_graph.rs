#![cfg(unix)]

#[path = "support/javascript_managers.rs"]
mod javascript_managers;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use base64::Engine as _;
use serde_json::json;
use sha2::Digest as _;

fn archive(name: &str, contents: &str) -> Vec<u8> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gzip);
    for (file, bytes) in [
        (
            "package/package.json",
            format!(r#"{{"name":"{name}","version":"1.0.0","main":"index.js"}}"#),
        ),
        ("package/index.js", contents.to_owned()),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, file, bytes.as_bytes())
            .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn local_build(root: &Path, target: &str) -> std::process::Output {
    let home = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(root)
        .args(["build", target])
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .output()
        .unwrap()
}

const UPDATE: &str = "[[target]]\nname = 'dependencies'\nkind = 'javascript_dependencies'\n[target.attrs]\nlockfile = 'pnpm-lock.yaml'\nresolution = 'update'\nmetadata_generation = 'test-1'\n";

#[test]
fn source_proposal_rejects_changed_selection_inputs_before_publication() {
    for change in [
        "manifest",
        "configuration",
        "new-config",
        "pnpm-hook",
        "workspace",
        "literal-workspace",
        "unchanged",
    ] {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("packages")).unwrap();
        std::fs::write(
            root.path().join("package.json"),
            "{\"workspaces\":[\"packages/*\"]}",
        )
        .unwrap();
        std::fs::write(
            root.path().join("pnpm-workspace.yaml"),
            "packages: ['packages/*']\n",
        )
        .unwrap();
        if change == "literal-workspace" {
            std::fs::create_dir(root.path().join("packages/new")).unwrap();
            std::fs::write(
                root.path().join("pnpm-workspace.yaml"),
                "packages: ['packages/new']\n",
            )
            .unwrap();
        }
        std::fs::write(root.path().join("struo.toml"), UPDATE).unwrap();
        let built = local_build(root.path(), "dependencies");
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        match change {
            "manifest" => std::fs::write(
                root.path().join("package.json"),
                "{\"workspaces\":[\"packages/*\"],\"dependencies\":{}}",
            )
            .unwrap(),
            "configuration" => std::fs::write(
                root.path().join("struo.toml"),
                format!("{UPDATE}\n# changed\n"),
            )
            .unwrap(),
            "new-config" => std::fs::write(
                root.path().join(".npmrc"),
                "registry=https://other.example/\n",
            )
            .unwrap(),
            "pnpm-hook" => std::fs::write(
                root.path().join(".pnpmfile.cjs"),
                "module.exports = {hooks: {readPackage: p => p}};\n",
            )
            .unwrap(),
            "workspace" => {
                std::fs::create_dir(root.path().join("packages/new")).unwrap();
                std::fs::write(
                    root.path().join("packages/new/package.json"),
                    "{\"name\":\"new\"}",
                )
                .unwrap();
            }
            "literal-workspace" => std::fs::write(
                root.path().join("packages/new/package.json"),
                "{\"name\":\"new\"}",
            )
            .unwrap(),
            _ => {}
        }
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args([
                "edit",
                "sources",
                "--file",
                ".struo/out/js.lockfile/source-proposal.json",
                "--outputs",
                ".struo/out/js.lockfile",
            ])
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            change == "unchanged",
            "{change}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            root.path().join("pnpm-lock.yaml").exists(),
            change == "unchanged"
        );
    }
}

#[test]
fn lock_normalization_is_not_a_conflicting_resolution_branch() {
    let originals = ["lockfileVersion: '9'\nsettings: {autoInstallPeers: true}\nimporters: {'.': {}}\npackages: {}\nsnapshots: {}\n", ""];
    for lockfile in ["pnpm-lock.yaml", "locks/pnpm-lock.yaml"] {
        for original in originals {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(root.path().join("package.json"), "{}").unwrap();
            std::fs::create_dir(root.path().join("locks")).unwrap();
            std::fs::write(
                root.path().join("struo.toml"),
                UPDATE.replace("'pnpm-lock.yaml'", &format!("'{lockfile}'")),
            )
            .unwrap();
            std::fs::write(root.path().join(lockfile), original).unwrap();
            let output = local_build(root.path(), "dependencies");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let proposed: serde_json::Value = serde_yaml::from_str(
                &std::fs::read_to_string(root.path().join(".struo/out/js.lockfile/pnpm-lock.yaml"))
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(proposed["settings"]["excludeLinksFromLockfile"], false);
            assert_eq!(
                std::fs::read_to_string(root.path().join(lockfile)).unwrap(),
                original
            );
            let proposal: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(
                    root.path()
                        .join(".struo/out/js.lockfile/source-proposal.json"),
                )
                .unwrap(),
            )
            .unwrap();
            let proposed_bytes =
                std::fs::read(root.path().join(".struo/out/js.lockfile/pnpm-lock.yaml")).unwrap();
            assert_eq!(
                proposal["updates"],
                json!([{
                    "destination": lockfile,
                    "expected": {"kind": "sha256", "digest": hex::encode(sha2::Sha256::digest(original.as_bytes()))},
                    "change": {"kind": "output", "path": "pnpm-lock.yaml", "digest": blake3::hash(&proposed_bytes).to_hex().to_string()}
                }])
            );
        }
    }
}

#[test]
fn source_proposals_reject_uncontained_paths_and_invalid_preimage_digests() {
    for (source, digest, expected) in [
        ("../other/pnpm-lock.yaml", "", "safe relative path"),
        ("/tmp/pnpm-lock.yaml", "", "safe relative path"),
        ("C:\\pnpm-lock.yaml", "", "safe relative path"),
        ("locks\\..\\pnpm-lock.yaml", "", "safe relative path"),
        ("pnpm-lock.yaml", "not-a-sha256", "source_digest"),
    ] {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("struo.toml"), format!(
            "[[target]]\nname = 'proposal'\nkind = 'javascript_lockfile'\n[target.attrs]\ncontent = '{{}}'\nsource = {source:?}\nsource_digest = {digest:?}\n"
        )).unwrap();
        let output = local_build(root.path(), "proposal");
        assert!(
            !output.status.success(),
            "invalid source proposal was accepted: {source}, {digest}"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn distinct_member_paths_do_not_collapse_into_one_layout_promise() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("package.json"), "{}").unwrap();
    std::fs::write(root.path().join("struo.toml"), UPDATE).unwrap();
    std::fs::write(
        root.path().join("pnpm-workspace.yaml"),
        "packages: ['packages/**']\n",
    )
    .unwrap();
    for (path, name) in [("packages/a/b", "nested"), ("packages/a+b", "literal")] {
        std::fs::create_dir_all(root.path().join(path)).unwrap();
        std::fs::write(
            root.path().join(path).join("package.json"),
            json!({"name": name, "version": "1.0.0"}).to_string(),
        )
        .unwrap();
    }
    let output = local_build(root.path(), "dependencies");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let proposed: serde_json::Value = serde_yaml::from_str(
        &std::fs::read_to_string(root.path().join(".struo/out/js.lockfile/pnpm-lock.yaml"))
            .unwrap(),
    )
    .unwrap();
    assert!(proposed["importers"].get("packages/a/b").is_some());
    assert!(proposed["importers"].get("packages/a+b").is_some());
}

#[test]
fn a_linked_members_prepare_script_cannot_be_bypassed_by_building_only_its_consumer() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("package.json"),
        r#"{"dependencies":{"lib":"workspace:*"}}"#,
    )
    .unwrap();
    std::fs::write(root.path().join("struo.toml"), UPDATE).unwrap();
    std::fs::write(
        root.path().join("pnpm-workspace.yaml"),
        "packages: ['packages/*']\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.path().join("packages/lib")).unwrap();
    std::fs::write(root.path().join("packages/lib/package.json"), r#"{"name":"lib","version":"1.0.0","main":"dist/index.js","scripts":{"prepare":"node generate.js"}}"#).unwrap();
    let output = local_build(root.path(), "node_modules");
    assert!(
        !output.status.success(),
        "unprepared linked libraries must not be published"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Workspace lifecycle scripts"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!root.path().join(".struo/out/node_modules/root").exists());
}

#[test]
fn yarn_root_prepublish_is_rejected_instead_of_silently_skipped() {
    for update in [false, true] {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("package.json"),
            r#"{"private":true,"scripts":{"prepublish":"node generate.js"}}"#,
        )
        .unwrap();
        std::fs::write(
            root.path().join("struo.toml"),
            if update {
                UPDATE.replace("pnpm-lock.yaml", "yarn.lock")
            } else {
                "[[target]]\nname = 'dependencies'\nkind = 'javascript_dependencies'\n".to_owned()
            },
        )
        .unwrap();
        if !update {
            std::fs::write(root.path().join("yarn.lock"), "# yarn lockfile v1\n").unwrap();
        }
        let output = local_build(root.path(), "node_modules");
        assert!(
            !output.status.success(),
            "an unexecuted Yarn root lifecycle hook must not be reported as installed"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("Workspace lifecycle scripts"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!root.path().join(".struo/out/node_modules/root").exists());
    }
}

#[test]
fn unlocked_pnpm_resolves_metadata_actions_and_never_mutates_source_locks() {
    resolution_graph(false, "pnpm", false);
}

#[test]
fn yarn_alias_archive_variants_do_not_collide_between_ready_members() {
    alias_archive_variants("yarn");
}

#[test]
fn bun_alias_archive_variants_do_not_collide_between_ready_members() {
    alias_archive_variants("bun");
}

fn alias_archive_variants(manager: &str) {
    let filename = if manager == "bun" {
        "bun.lock"
    } else {
        "yarn.lock"
    };
    for variant in ["url", "integrity", "new-alias", "root"] {
        let root = tempfile::tempdir().unwrap();
        let bytes = archive("real", "module.exports = 42");
        let sha512 = format!(
            "sha512-{}",
            base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(&bytes))
        );
        let sha256 = format!(
            "sha256-{}",
            base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(&bytes))
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let metadata = json!({"name":"real","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{"name":"real","version":"1.0.0","dist":{"tarball":format!("{origin}/new.tgz"),"integrity":sha512}}}}).to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let server = std::thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                            .unwrap();
                        let mut buffer = [0; 8192];
                        let count = stream.read(&mut buffer).unwrap();
                        if count == 0 {
                            continue;
                        }
                        let request = String::from_utf8_lossy(&buffer[..count]);
                        let path = request.split_whitespace().nth(1).unwrap();
                        let body = if path == "/real" {
                            metadata.as_bytes()
                        } else {
                            &bytes
                        };
                        write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .unwrap();
                        stream.write_all(body).unwrap();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(error) => panic!("{error}"),
                }
            }
        });
        std::fs::write(
            root.path().join("package.json"),
            if variant == "root" {
                r#"{"private":true,"workspaces":["packages/*"],"dependencies":{"a":"1","b":"1"}}"#
            } else {
                r#"{"private":true,"workspaces":["packages/*"]}"#
            },
        )
        .unwrap();
        for (member, alias) in [("a", "left"), ("b", "right")] {
            std::fs::create_dir_all(root.path().join(format!("packages/{member}"))).unwrap();
            std::fs::write(
                root.path().join(format!("packages/{member}/package.json")),
                json!({"name":member,"version":"1.0.0","dependencies":{alias:"npm:real@1.0.0"}})
                    .to_string(),
            )
            .unwrap();
        }
        std::fs::write(root.path().join(".npmrc"), format!("registry={origin}/\n")).unwrap();
        std::fs::write(
            root.path().join("struo.toml"),
            UPDATE.replace("pnpm-lock.yaml", filename),
        )
        .unwrap();
        let mut lock = format!("# yarn lockfile v1\n\n\"left@npm:real@1.0.0\":\n  version \"1.0.0\"\n  resolved \"{origin}/old.tgz\"\n  integrity \"{sha512}\"\n");
        if variant != "new-alias" {
            let url = if variant == "url" || variant == "root" {
                "new.tgz"
            } else {
                "old.tgz"
            };
            let integrity = if variant == "integrity" {
                &sha256
            } else {
                &sha512
            };
            writeln!(lock, "\n\"right@npm:real@1.0.0\":\n  version \"1.0.0\"\n  resolved \"{origin}/{url}\"\n  integrity \"{integrity}\"").unwrap();
        }
        if manager == "bun" {
            let mut packages = json!({"a":["a@workspace:packages/a"],"b":["b@workspace:packages/b"],"a/left":["real@1.0.0",format!("{origin}/old.tgz"),{},sha512]});
            if variant != "new-alias" {
                packages["b/right"] = json!([
                    "real@1.0.0",
                    format!(
                        "{origin}/{}",
                        if variant == "url" || variant == "root" {
                            "new.tgz"
                        } else {
                            "old.tgz"
                        }
                    ),
                    {},
                    if variant == "integrity" {
                        &sha256
                    } else {
                        &sha512
                    }
                ]);
            }
            lock =
                json!({"lockfileVersion":2,"configVersion":1,"workspaces":{},"packages":packages})
                    .to_string();
        }
        std::fs::write(root.path().join(filename), &lock).unwrap();
        let output = local_build(root.path(), "dependencies");
        stop.store(true, Ordering::SeqCst);
        server.join().unwrap();
        assert!(
            output.status.success(),
            "{variant}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        for (member, alias) in [("a", "left"), ("b", "right")] {
            let consumer = Command::new("node")
                .args(["-e", "if (require('module').createRequire(process.argv[1])(process.argv[2]) !== 42) process.exit(9)"])
                .arg(root.path().join(format!(".struo/out/packages+{member}.node_modules/root/packages/{member}/package.json")))
                .arg(alias)
                .output()
                .unwrap();
            assert!(
                consumer.status.success(),
                "{}",
                String::from_utf8_lossy(&consumer.stderr)
            );
        }
        assert_eq!(
            std::fs::read_to_string(root.path().join(filename)).unwrap(),
            lock
        );
    }
}

#[test]
fn unlocked_yarn_resolves_and_replays_from_remote_cache_without_source_writes() {
    resolution_graph(false, "yarn", false);
}

#[test]
fn unlocked_npm_resolves_and_replays_from_remote_cache_without_source_writes() {
    resolution_graph(false, "npm", false);
}

#[test]
fn unlocked_bun_resolves_and_replays_from_remote_cache_without_source_writes() {
    resolution_graph(false, "bun", false);
}

#[test]
fn registry_observations_reject_http_cache_without_atomic_creation() {
    resolution_graph(false, "npm", true);
}

#[test]
#[ignore = "requires JS_TEST_BERRY_YARN pointing to Yarn 4.19.0's CLI JS file"]
fn native_berry_accepts_graph_selection_and_restores_without_the_registry() {
    resolution_graph(true, "berry", false);
}

#[test]
#[ignore = "requires native Bun on PATH"]
fn native_bun_accepts_the_graph_selected_lock() {
    resolution_graph(true, "bun", false);
}

#[test]
#[ignore = "requires native npm on PATH"]
fn native_npm_accepts_the_graph_selected_lock() {
    resolution_graph(true, "npm", false);
}

#[test]
#[ignore = "requires native Yarn Classic on PATH"]
fn native_yarn_accepts_the_graph_selected_lock() {
    let version = Command::new("yarn").arg("--version").output().unwrap();
    assert!(
        version.status.success()
            && String::from_utf8_lossy(&version.stdout)
                .trim()
                .starts_with("1."),
        "the native oracle must be Yarn Classic"
    );
    resolution_graph(true, "yarn", false);
}

#[test]
#[ignore = "requires native pnpm on PATH; only validates Struo-selected frozen locks"]
fn native_pnpm_accepts_the_graph_selected_lock() {
    resolution_graph(true, "pnpm", false);
}

fn resolution_graph(native: bool, manager: &str, http_cache: bool) {
    let filename = match manager {
        "yarn" | "berry" => "yarn.lock",
        "npm" => "package-lock.json",
        "bun" => "bun.lock",
        _ => "pnpm-lock.yaml",
    };
    let output_lock = format!(".struo/out/js.lockfile/{filename}");
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let cache_listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let cache_url = format!("http://{}", cache_listener.local_addr().unwrap());
    let cache_server = runtime.spawn(struo_cas::server::serve(
        cache_listener,
        remote.path().to_owned(),
        "test-secret".to_string(),
        64 * 1024 * 1024,
        struo_cas::TransferBudget::default(),
    ));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let registry = format!("http://{}", listener.local_addr().unwrap());
    let mut replies = BTreeMap::new();
    for (name, contents, dependencies) in [
        (
            "real",
            "module.exports = require('child') + 1",
            json!({"child": "^1"}),
        ),
        ("child", "module.exports = 41", json!({})),
    ] {
        let bytes = archive(name, contents);
        let integrity = format!(
            "sha512-{}",
            base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(&bytes))
        );
        replies.insert(format!("/{name}"), json!({
            "name": name, "dist-tags": {"latest": "1.0.0"},
            "versions": {"1.0.0": {"name": name, "version": "1.0.0", "dependencies": dependencies,
                "dist": {"tarball": format!("{registry}/{name}.tgz"), "integrity": integrity}}}
        }).to_string().into_bytes());
        replies.insert(format!("/{name}.tgz"), bytes);
    }
    let optional = archive("native", "module.exports = 'other-platform'");
    replies.insert("/native".to_owned(), json!({
        "name": "native", "dist-tags": {"latest": "1.0.0"},
        "versions": {"1.0.0": {"name": "native", "version": "1.0.0",
            "os": [if std::env::consts::OS == "linux" { "darwin" } else { "linux" }],
            "dist": {"tarball": format!("{registry}/native.tgz"), "integrity": format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(&optional)))}
        }}
    }).to_string().into_bytes());
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = stopped.clone();
    let server = std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                        .unwrap();
                    let mut buffer = [0; 8192];
                    let length = stream.read(&mut buffer).unwrap();
                    let request = String::from_utf8_lossy(&buffer[..length]);
                    let path = request.split_whitespace().nth(1).unwrap();
                    let (status, body) = match replies.get(path) {
                        Some(body) => ("200 OK", body.as_slice()),
                        None => ("404 Not Found", b"not found".as_slice()),
                    };
                    write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .unwrap();
                    stream.write_all(body).unwrap();
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("{error}"),
            }
        }
    });
    std::fs::write(
        root.path().join("package.json"),
        r#"{"name":"root","dependencies":{"alias":"npm:real@^1"},"optionalDependencies":{"native":"1"}}"#,
    )
    .unwrap();
    let mut source_files = vec!["package.json", ".npmrc", "struo.toml"];
    if manager == "npm" || manager == "bun" || manager == "berry" {
        let path = root.path().join("package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        manifest["workspaces"] = json!(["packages/*"]);
        if manager == "berry" {
            manifest
                .as_object_mut()
                .unwrap()
                .remove("optionalDependencies");
            manifest["packageManager"] = json!("yarn@4.19.0");
        }
        if manager == "bun" {
            manifest["dependencies"]["localalias"] = json!("npm:a@*");
        }
        std::fs::write(path, manifest.to_string()).unwrap();
        for (member, dependencies) in [
            ("a", json!({"alias":"npm:real@^1"})),
            ("b", json!({"a":"^1", "child":"^1"})),
        ] {
            std::fs::create_dir_all(root.path().join(format!("packages/{member}"))).unwrap();
            let mut manifest = json!({"name":member,"version":"1.0.0","dependencies":dependencies});
            if manager == "bun" {
                if member == "a" {
                    manifest.as_object_mut().unwrap().remove("version");
                } else {
                    manifest["dependencies"]["a"] = json!("workspace:*");
                }
            }
            std::fs::write(
                root.path().join(format!("packages/{member}/package.json")),
                manifest.to_string(),
            )
            .unwrap();
        }
        source_files.extend(["packages/a/package.json", "packages/b/package.json"]);
    }
    std::fs::write(
        root.path().join(".npmrc"),
        format!("registry={registry}/\n"),
    )
    .unwrap();
    let cache = if http_cache {
        format!("kind = 'http_cache'\nurl = '{cache_url}'\nauth = {{ kind = 'bearer', token_env = 'JS_RESOLUTION_CACHE_TOKEN' }}")
    } else {
        format!(
            "kind = 'object_store'\nurl = 'file://{}'",
            remote.path().display()
        )
    };
    std::fs::write(root.path().join("struo.toml"), format!("[infrastructures.cache]\n{cache}\n[infrastructure.cache]\nprovider = 'cache'\n\n[[target]]\nname = 'dependencies'\nkind = 'javascript_dependencies'\n[target.attrs]\nlockfile = '{filename}'\nresolution = 'update'\nmetadata_generation = 'test-1'\n")).unwrap();
    let managers = javascript_managers::NativeManagerGuard::new();
    if manager == "berry" {
        let yarn = managers.berry_cli();
        let mut manifest = std::fs::OpenOptions::new()
            .append(true)
            .open(root.path().join("struo.toml"))
            .unwrap();
        writeln!(
            manifest,
            "berry_yarn = {}",
            serde_json::to_string(&yarn).unwrap()
        )
        .unwrap();
        std::fs::write(root.path().join(".yarnrc.yml"), format!("nodeLinker: node-modules\nenableGlobalCache: false\ncompressionLevel: 0\nnpmRegistryServer: '{registry}/'\nunsafeHttpWhitelist: ['127.0.0.1']\n")).unwrap();
        source_files.push(".yarnrc.yml");
    }
    {
        let mut manifest = std::fs::OpenOptions::new()
            .append(true)
            .open(root.path().join("struo.toml"))
            .unwrap();
        writeln!(
            manifest,
            "\n[[target]]\nname = 'root_test'\nkind = 'vitest_test'\ndeps = ['node_modules']"
        )
        .unwrap();
        if matches!(manager, "npm" | "bun" | "berry") {
            writeln!(manifest, "\n[[target]]\nname = 'b_test'\nkind = 'vitest_test'\ndeps = ['packages+b.node_modules']").unwrap();
        }
        writeln!(manifest, "\n[[target]]\nname = 'unrelated_lock'\nkind = 'javascript_lockfile'\nsrcs = ['unrelated.txt']\n[target.attrs]\ncontent = '{{}}'").unwrap();
    }
    let selection_files = source_files.clone();
    std::fs::write(root.path().join("unrelated.txt"), "not a dependency input").unwrap();
    source_files.push("unrelated.txt");
    let invoke = |root: &Path, home: &Path, local: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .arg("-C")
            .arg(root)
            .args(["build", "dependencies"])
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    managers.path().display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .env("HOME", home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("JS_RESOLUTION_CACHE_TOKEN", "test-secret")
            .env_remove("STRUO_CACHE_PROVIDER");
        if local {
            command.env("STRUO_CACHE_PROVIDER", "local");
        }
        let output = command.output().unwrap();
        managers.assert_unused();
        output
    };
    let output = invoke(root.path(), home.path(), false);
    if native && manager != "pnpm" && output.status.success() {
        let oracle = tempfile::tempdir().unwrap();
        for file in source_files.iter().filter(|file| **file != "struo.toml") {
            std::fs::create_dir_all(oracle.path().join(file).parent().unwrap()).unwrap();
            std::fs::copy(root.path().join(file), oracle.path().join(file)).unwrap();
        }
        let selected = std::fs::read(root.path().join(&output_lock)).unwrap();
        std::fs::write(oracle.path().join(filename), &selected).unwrap();
        let mut native_command = Command::new(if manager == "berry" { "node" } else { manager });
        if manager == "berry" {
            native_command.arg(std::env::var("JS_TEST_BERRY_YARN").unwrap());
        }
        native_command.current_dir(oracle.path());
        if manager == "berry" {
            native_command.args(["install", "--immutable", "--mode=skip-build"]);
        } else if manager == "yarn" {
            native_command
                .args([
                    "install",
                    "--frozen-lockfile",
                    "--ignore-scripts",
                    "--ignore-optional",
                    "--non-interactive",
                    "--cache-folder",
                ])
                .arg(oracle.path().join("cache"));
        } else if manager == "bun" {
            native_command
                .args([
                    "install",
                    "--frozen-lockfile",
                    "--ignore-scripts",
                    "--omit=optional",
                    "--cache-dir",
                ])
                .arg(oracle.path().join("cache"));
        } else {
            native_command
                .args([
                    "ci",
                    "--ignore-scripts",
                    "--no-audit",
                    "--no-fund",
                    "--omit=optional",
                    "--cache",
                ])
                .arg(oracle.path().join("cache"));
        }
        let accepted = native_command
            .env("HOME", home.path())
            .env("CI", "true")
            .output()
            .unwrap();
        assert!(
            accepted.status.success(),
            "native {manager} oracle: {}\n{}",
            String::from_utf8_lossy(&accepted.stdout),
            String::from_utf8_lossy(&accepted.stderr)
        );
        assert_eq!(
            std::fs::read(oracle.path().join(filename)).unwrap(),
            selected
        );
        let consumer = Command::new("node")
            .current_dir(oracle.path())
            .args(["-e", "if (require('alias') !== 42) process.exit(9)"])
            .output()
            .unwrap();
        assert!(
            consumer.status.success(),
            "{}",
            String::from_utf8_lossy(&consumer.stderr)
        );
        if manager == "bun" {
            let workspace = Command::new("node")
                .current_dir(oracle.path())
                .args(["-e", "const m = require('localalias/package.json'); if (m.name !== 'a' || m.version !== undefined) process.exit(9)"])
                .output()
                .unwrap();
            assert!(
                workspace.status.success(),
                "{}",
                String::from_utf8_lossy(&workspace.stderr)
            );
        }
    }
    stopped.store(true, Ordering::SeqCst);
    server.join().unwrap();
    if http_cache {
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("immutable action results require atomic conditional creation"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!root.path().join(filename).exists());
        cache_server.abort();
        return;
    }
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!root.path().join(filename).exists());
    let lock_text = std::fs::read_to_string(root.path().join(&output_lock)).unwrap();
    let proposal: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            root.path()
                .join(".struo/out/js.lockfile/source-proposal.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        proposal["updates"],
        json!([{
            "destination": filename, "expected": {"kind": "absent"},
            "change": {"kind": "output", "path": filename, "digest": blake3::hash(lock_text.as_bytes()).to_hex().to_string()}
        }])
    );
    for file in &selection_files {
        assert!(proposal["reads"].as_array().unwrap().iter().any(|read| {
            read["path"] == *file
                && read["expected"] == json!({"kind": "sha256", "digest": hex::encode(sha2::Sha256::digest(std::fs::read(root.path().join(file)).unwrap()))})
        }), "missing exact source preimage for {file}: {proposal}");
    }
    let lock: serde_json::Value = if manager == "pnpm" {
        serde_yaml::from_str(&lock_text).unwrap()
    } else if manager == "npm" || manager == "bun" {
        serde_json::from_str(&lock_text).unwrap()
    } else {
        serde_json::Value::Null
    };
    if manager == "pnpm" {
        assert_eq!(
            lock["importers"]["."]["dependencies"]["alias"]["version"],
            "real@1.0.0"
        );
        assert_eq!(
            lock["snapshots"]["real@1.0.0"]["dependencies"]["child"],
            "1.0.0"
        );
        assert_eq!(lock["snapshots"]["native@1.0.0"]["optional"], true);
    } else if manager == "npm" {
        assert_eq!(lock["packages"]["node_modules/alias"]["name"], "real");
        assert_eq!(
            lock["packages"]["node_modules/alias/node_modules/child"]["version"],
            "1.0.0"
        );
    } else if manager == "bun" {
        assert_eq!(lock["packages"]["alias"][0], "real@1.0.0");
        assert_eq!(lock["packages"]["alias/child"][0], "child@1.0.0");
    } else if manager == "berry" {
        let lock: serde_json::Value = serde_yaml::from_str(&lock_text).unwrap();
        assert_eq!(lock["__metadata"]["cacheKey"], "10c0");
        assert_eq!(lock["alias@npm:real@^1"]["version"], "1.0.0");
        assert!(lock["alias@npm:real@^1"]["checksum"]
            .as_str()
            .unwrap()
            .starts_with("10c0/"));
    } else {
        assert!(lock_text.contains("\"alias@npm:real@^1\":"));
        assert!(lock_text.contains("\"child@^1\":"));
        assert!(lock_text.contains("\"version\" \"1.0.0\""));
    }
    assert!(!root
        .path()
        .join(".struo/out/node_modules/root/node_modules/native")
        .exists());
    let node = Command::new("node")
        .arg("-e")
        .arg("if (require(process.argv[1]) !== 42) process.exit(9)")
        .arg(
            root.path()
                .join(".struo/out/node_modules/root/node_modules/alias"),
        )
        .output()
        .unwrap();
    assert!(
        node.status.success(),
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let second = tempfile::tempdir().unwrap();
    let isolated_home = tempfile::tempdir().unwrap();
    for file in &source_files {
        std::fs::create_dir_all(second.path().join(file).parent().unwrap()).unwrap();
        std::fs::copy(root.path().join(file), second.path().join(file)).unwrap();
    }
    let restored = invoke(second.path(), isolated_home.path(), false);
    assert!(
        restored.status.success(),
        "fresh-root remote recovery: {}",
        String::from_utf8_lossy(&restored.stderr)
    );
    assert!(!second.path().join(filename).exists());
    assert_eq!(
        std::fs::read_to_string(second.path().join(&output_lock)).unwrap(),
        lock_text
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            &std::fs::read_to_string(
                second
                    .path()
                    .join(".struo/out/js.lockfile/source-proposal.json")
            )
            .unwrap()
        )
        .unwrap(),
        proposal
    );
    let node = Command::new("node")
        .args(["-e", "if (require(process.argv[1]) !== 42) process.exit(9)"])
        .arg(
            second
                .path()
                .join(".struo/out/node_modules/root/node_modules/alias"),
        )
        .output()
        .unwrap();
    assert!(
        node.status.success(),
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let original = if manager == "npm" || manager == "bun" {
        serde_json::to_string_pretty(&lock).unwrap() + "\n"
    } else {
        format!("# Keep native formatting and comments\n{lock_text}")
    };
    std::fs::write(root.path().join(filename), &original).unwrap();
    let replayed = invoke(root.path(), home.path(), false);
    assert!(
        replayed.status.success(),
        "unchanged native lock replay: {}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join(filename)).unwrap(),
        original
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join(&output_lock)).unwrap(),
        original
    );
    let refreshed: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            root.path()
                .join(".struo/out/js.lockfile/source-proposal.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        refreshed["updates"][0]["expected"],
        json!({"kind": "sha256", "digest": hex::encode(sha2::Sha256::digest(original.as_bytes()))})
    );
    if native && manager == "pnpm" {
        let output = Command::new("pnpm")
            .current_dir(root.path())
            .args([
                "install",
                "--lockfile-only",
                "--frozen-lockfile",
                "--offline",
                "--ignore-scripts",
            ])
            .env("CI", "true")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "native frozen oracle: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let native_lock: serde_json::Value = serde_yaml::from_str(
            &std::fs::read_to_string(root.path().join("pnpm-lock.yaml")).unwrap(),
        )
        .unwrap();
        assert_eq!(native_lock, lock);
    }
    let control = tempfile::tempdir().unwrap();
    let control_home = tempfile::tempdir().unwrap();
    for file in &source_files {
        std::fs::create_dir_all(control.path().join(file).parent().unwrap()).unwrap();
        std::fs::copy(root.path().join(file), control.path().join(file)).unwrap();
    }
    let local_only = invoke(control.path(), control_home.path(), true);
    assert!(
        !local_only.status.success(),
        "offline fresh-root local-only control must fail"
    );
    let detached_outputs = second.path().join(".struo/detached-out");
    std::fs::rename(second.path().join(".struo/out"), &detached_outputs).unwrap();
    let changed_path = if matches!(manager, "npm" | "bun" | "berry") {
        "packages/b/package.json"
    } else {
        "package.json"
    };
    for (args, stale_manifest) in [
        (vec!["query", "targets"], false),
        (
            vec!["query", "affected-tests", "--changed-path", changed_path],
            false,
        ),
        (
            vec!["query", "affected-tests", "--changed-path", "unrelated.txt"],
            false,
        ),
        (vec!["query", "targets"], true),
    ] {
        let original_manifest = std::fs::read(second.path().join("package.json")).unwrap();
        if stale_manifest {
            let mut changed = original_manifest.clone();
            changed.push(b'\n');
            std::fs::write(second.path().join("package.json"), changed).unwrap();
        }
        let queried = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(second.path())
            .args(["--format", "json"])
            .args(&args)
            .env("HOME", isolated_home.path())
            .env("XDG_CACHE_HOME", isolated_home.path().join("cache"))
            .env("XDG_CONFIG_HOME", isolated_home.path().join("config"))
            .env("XDG_DATA_HOME", isolated_home.path().join("data"))
            .env("XDG_STATE_HOME", isolated_home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("JS_RESOLUTION_CACHE_TOKEN", "test-secret")
            .env_remove("STRUO_CACHE_PROVIDER")
            .output()
            .unwrap();
        assert!(
            !second.path().join(".struo/out").exists(),
            "query must not execute or restore actions"
        );
        if stale_manifest {
            std::fs::write(second.path().join("package.json"), original_manifest).unwrap();
            assert!(
                !queried.status.success(),
                "stale original bytes must invalidate replay"
            );
            assert!(String::from_utf8_lossy(&queried.stderr).contains("deferred_graph_incomplete"));
            continue;
        }
        assert!(
            queried.status.success(),
            "{manager} read-only {args:?}: {}",
            String::from_utf8_lossy(&queried.stderr)
        );
        let records: serde_json::Value = serde_json::from_slice(&queried.stdout).unwrap();
        let ids: Vec<_> = records
            .as_array()
            .unwrap()
            .iter()
            .map(|record| record["id"].as_str().unwrap())
            .collect();
        if args[1] == "targets" {
            assert!(ids.contains(&"node_modules"));
        } else {
            let expected = if args.last() == Some(&"unrelated.txt") {
                vec![]
            } else if changed_path.starts_with("packages/") {
                vec!["b_test"]
            } else {
                vec!["root_test"]
            };
            assert_eq!(ids, expected, "{manager} {args:?}");
        }
    }
    for check_only in [true, false] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .arg("-C")
            .arg(second.path())
            .args(["edit", "sources", "--file"])
            .arg(detached_outputs.join("js.lockfile/source-proposal.json"))
            .arg("--outputs")
            .arg(detached_outputs.join("js.lockfile"));
        if check_only {
            command.arg("--check");
        }
        let published = command.output().unwrap();
        assert!(
            published.status.success(),
            "{manager} publication check={check_only}: {}",
            String::from_utf8_lossy(&published.stderr)
        );
        assert_eq!(second.path().join(filename).exists(), !check_only);
    }
    assert_eq!(
        std::fs::read_to_string(second.path().join(filename)).unwrap(),
        lock_text
    );
    assert!(
        !second.path().join(".struo/out").exists(),
        "source publication must not run graph actions"
    );
    cache_server.abort();
}
