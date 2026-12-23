use super::*;

fn vendor(root: &std::path::Path, directory: &str, name: &str, version: &str, value: u8) {
    let manifest = format!(
        "[package]\nname='{name}'\nversion='{version}'\nedition='2021'\n[features]\nselected=[]\n"
    );
    let source = format!("#[cfg(feature=\"selected\")] pub fn value() -> u8 {{ {value} }}\n");
    let path = format!("vendor/{directory}");
    write_file(root, &format!("{path}/Cargo.toml"), &manifest);
    write_file(root, &format!("{path}/src/lib.rs"), &source);
    let binary = [0, 255, 13, 10, 128];
    std::fs::write(root.join(format!("{path}/payload.bin")), binary).unwrap();
    write_file(
        root,
        &format!("{path}/.cargo-checksum.json"),
        &serde_json::json!({
            "package": "a".repeat(64),
            "files": {
                "Cargo.toml": hex::encode(Sha256::digest(manifest.as_bytes())),
                "src/lib.rs": hex::encode(Sha256::digest(source.as_bytes())),
                "payload.bin": hex::encode(Sha256::digest(binary)),
            },
        })
        .to_string(),
    );
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nrenamed={package='dep',version='1',features=['selected']}\nunused={version='1',optional=true}\n");
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{}\", renamed::value()); }\n",
    );
    write_file(root.path(), ".cargo/config.toml", "[source.crates-io]\nreplace-with='mirror'\n[source.mirror]\nreplace-with='local'\n[source.local]\ndirectory='vendor'\n");
    write_file(root.path(), "Cargo.lock", &format!("version=4\n[[package]]\nname='app'\nversion='1.0.0'\ndependencies=['dep']\n[[package]]\nname='dep'\nversion='1.2.0'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{}'\n", "a".repeat(64)));
    vendor(root.path(), "arbitrary-directory", "dep", "1.2.0", 17);
    vendor(root.path(), "newer", "dep", "1.9.0", 93);
    vendor(root.path(), "optional", "unused", "1.0.0", 99);
    vendor(root.path(), ".backup", "dep", "1.99.0", 201);
    write_file(
        root.path(),
        "vendor/optional/src/lib.rs",
        "compile_error!(\"disabled optional dependency must not compile\");",
    );
    root
}

fn invoke(root: &std::path::Path, home: &std::path::Path, args: &[&str]) -> Output {
    write_file(
        home,
        "tools/cargo",
        "#!/bin/sh\nprintf invoked > \"$0.invoked\"\nexit 87\n",
    );
    let cargo = home.join("tools/cargo");
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(home.join("tools"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root)
        .args(["--format", "json", "--cpu-limit", "2"])
        .args(args)
        .env("PATH", path)
        .env("CARGO", &cargo)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap();
    assert!(!home.join("tools/cargo.invoked").exists());
    result
}

#[test]
fn directory_source_selects_retained_pins_without_native_resolution_or_lock_writes() {
    let root = fixture();
    let home = tempfile::tempdir().unwrap();
    let lock = std::fs::read(root.path().join("Cargo.lock")).unwrap();
    success(&invoke(
        root.path(),
        home.path(),
        &["build", "cargo_app_bin_app"],
    ));
    let output = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "17\n");
    assert_eq!(std::fs::read(root.path().join("Cargo.lock")).unwrap(), lock);
    let output = invoke(root.path(), home.path(), &["query", "targets"]);
    success(&output);
    let targets: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(targets.to_string().contains("dep-1.2.0"));
    let output = invoke(root.path(), home.path(), &["query", "target", "dep-1.2.0"]);
    success(&output);
    let dep: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        dep["attrs"]["source"],
        "registry+https://github.com/rust-lang/crates.io-index"
    );
    assert!(!targets.to_string().contains("dep-1.9.0"));
    std::fs::write(
        root.path().join("vendor/arbitrary-directory/payload.bin"),
        [255, 0],
    )
    .unwrap();
    let output = invoke(root.path(), home.path(), &["build", "cargo_app_bin_app"]);
    assert!(!output.status.success());
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.contains("checksum") && text.contains("payload.bin"),
        "{text}"
    );
}

#[test]
fn directory_source_unlocked_selection_and_cache_keys_are_checkout_independent() {
    let mut previous = None;
    for _ in 0..2 {
        let root = fixture();
        let home = tempfile::tempdir().unwrap();
        std::fs::remove_file(root.path().join("Cargo.lock")).unwrap();
        let config = root.path().join(".cargo/config.toml");
        let text = std::fs::read_to_string(&config).unwrap();
        std::fs::write(
            config,
            text.replace("directory='vendor'", "directory='./vendor/'"),
        )
        .unwrap();
        let first = invoke(root.path(), home.path(), &["build", "cargo_app_bin_app"]);
        success(&first);
        let second = invoke(root.path(), home.path(), &["build", "cargo_app_bin_app"]);
        success(&second);
        let records = |output: &Output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| {
                    let value: serde_json::Value = serde_json::from_str(line).ok()?;
                    Some((
                        value["target"].as_str()?.to_string(),
                        value["action_digest"].as_str()?.to_string(),
                    ))
                })
                .collect::<BTreeMap<_, _>>()
        };
        let keys = records(&first);
        assert!(!keys.is_empty());
        assert_eq!(keys, records(&second));
        if let Some(previous) = previous {
            assert_eq!(keys, previous);
        }
        previous = Some(keys);
        let output = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(String::from_utf8(output.stdout).unwrap(), "93\n");
        assert!(!root.path().join("Cargo.lock").exists());
    }
}

#[test]
fn directory_source_can_use_the_workspace_root() {
    let root = fixture();
    let home = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(root.path().join("vendor")).unwrap() {
        let entry = entry.unwrap();
        std::fs::rename(entry.path(), root.path().join(entry.file_name())).unwrap();
    }
    write_file(
        root.path(),
        ".cargo/config.toml",
        "[source.crates-io]\nreplace-with='local'\n[source.local]\ndirectory='.'\n",
    );
    success(&invoke(
        root.path(),
        home.path(),
        &["build", "cargo_app_bin_app"],
    ));
    let output = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(output.stdout, b"17\n");
    std::fs::remove_file(root.path().join("Cargo.lock")).unwrap();
    write_file(
        root.path(),
        "struo.star",
        r#"cargo_lockfile(
    name = "lock",
    srcs = ["Cargo.*", ".cargo/config.toml"],
)
"#,
    );
    success(&invoke(root.path(), home.path(), &["build", "lock"]));
    success(&invoke(
        root.path(),
        home.path(),
        &[
            "edit",
            "sources",
            "--file",
            ".struo/out/lock_proposal/proposal.json",
            "--outputs",
            ".struo/out/lock_proposal",
        ],
    ));
    let lock = std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap();
    assert!(lock.contains("version = \"1.9.0\""), "{lock}");
}

#[test]
fn nested_project_directory_sources_stay_relative_to_the_project() {
    for spelling in ["vendor", "./vendor/", ".vendor", "."] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let source = fixture();
        let project = root.path().join("apps/demo");
        std::fs::create_dir_all(project.parent().unwrap()).unwrap();
        std::fs::rename(source.path(), &project).unwrap();
        vendor(root.path(), "wrong-root-candidate", "dep", "1.2.0", 201);
        for directory in [&project, root.path()] {
            if spelling == ".vendor" {
                std::fs::rename(directory.join("vendor"), directory.join(".vendor")).unwrap();
            } else if spelling == "." {
                for entry in std::fs::read_dir(directory.join("vendor")).unwrap() {
                    let entry = entry.unwrap();
                    std::fs::rename(entry.path(), directory.join(entry.file_name())).unwrap();
                }
            }
        }
        write_file(
            root.path(),
            "struo.star",
            r#"def demo():
    cargo_workspace(
        name = "cargo",
        srcs = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml"],
    )

directory("apps/demo", demo)
"#,
        );
        write_file(&project, ".cargo/config.toml", &format!("[source.crates-io]\nreplace-with='local'\n[source.local]\ndirectory='{spelling}'\n"));
        let output = invoke(
            root.path(),
            home.path(),
            &["build", "apps/demo/cargo_app_bin_app"],
        );
        success(&output);
        let output = Command::new(
            root.path()
                .join(".struo/out/apps/demo/cargo_app_bin_app/app"),
        )
        .output()
        .unwrap();
        success(&output);
        assert_eq!(output.stdout, b"17\n", "directory={spelling}");
        std::fs::remove_file(project.join("Cargo.lock")).unwrap();
        let lockfile = if spelling == "./vendor/" {
            "./Cargo.lock"
        } else {
            "Cargo.lock"
        };
        write_file(root.path(), "struo.star", &format!("directory('apps/demo', lambda: cargo_lockfile(name = 'lock', srcs = ['Cargo.*', '.cargo/config.toml'], lockfile = '{lockfile}'))\n"));
        success(&invoke(
            root.path(),
            home.path(),
            &["build", "apps/demo/lock"],
        ));
        success(&invoke(
            root.path(),
            home.path(),
            &[
                "edit",
                "sources",
                "--file",
                ".struo/out/apps/demo/lock_proposal/proposal.json",
                "--outputs",
                ".struo/out/apps/demo/lock_proposal",
            ],
        ));
        let lock = std::fs::read_to_string(project.join("Cargo.lock")).unwrap();
        assert!(lock.contains("version = \"1.9.0\""), "{lock}");
        assert!(!root.path().join("Cargo.lock").exists());
    }
}

#[test]
fn directory_source_rejects_absolute_paths_before_normalizing_them() {
    let root = fixture();
    let home = tempfile::tempdir().unwrap();
    write_file(
        root.path(),
        ".cargo/config.toml",
        "[source.crates-io]\nreplace-with='local'\n[source.local]\ndirectory='/vendor'\n",
    );
    let output = invoke(root.path(), home.path(), &["build", "cargo_app_bin_app"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("confined workspace-relative paths"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn directory_source_rejects_unlisted_and_metadata_symlinks() {
    for name in ["unlisted.txt", ".cargo-checksum.json", "Cargo.toml"] {
        let root = fixture();
        let home = tempfile::tempdir().unwrap();
        let path = root.path().join("vendor/arbitrary-directory").join(name);
        let external = home.path().join("external");
        std::fs::write(&external, std::fs::read(&path).unwrap_or_default()).unwrap();
        if path.exists() {
            std::fs::remove_file(&path).unwrap();
        }
        std::os::unix::fs::symlink(external, path).unwrap();
        let output = invoke(root.path(), home.path(), &["build", "cargo_app_bin_app"]);
        assert!(!output.status.success(), "accepted symlink {name}");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(text.contains("symlink"), "{name}: {text}");
        assert!(!root
            .path()
            .join(".struo/out/cargo_app_bin_app/app")
            .exists());
    }
}

#[test]
fn directory_source_proposals_guard_new_candidates_in_existing_directories() {
    for regular_file in [false, true] {
        let root = fixture();
        let home = tempfile::tempdir().unwrap();
        if regular_file {
            std::fs::write(root.path().join("vendor/empty"), [0, 255, 128]).unwrap();
        } else {
            std::fs::create_dir(root.path().join("vendor/empty")).unwrap();
        }
        write_file(
            root.path(),
            "struo.star",
            r#"cargo_lockfile(
    name = "lock",
    srcs = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml"],
)
"#,
        );
        success(&invoke(root.path(), home.path(), &["build", "lock"]));
        let args = [
            "edit",
            "sources",
            "--file",
            ".struo/out/lock_proposal/proposal.json",
            "--outputs",
            ".struo/out/lock_proposal",
        ];
        success(&invoke(root.path(), home.path(), &args));
        success(&invoke(root.path(), home.path(), &["build", "lock"]));
        let lock = std::fs::read(root.path().join("Cargo.lock")).unwrap();
        if regular_file {
            std::fs::remove_file(root.path().join("vendor/empty")).unwrap();
        }
        write_file(
            root.path(),
            "vendor/empty/Cargo.toml",
            "[package]\nname='dep'\nversion='1.8.0'\n",
        );
        let output = invoke(root.path(), home.path(), &args);
        assert!(!output.status.success());
        assert_eq!(std::fs::read(root.path().join("Cargo.lock")).unwrap(), lock);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            text.contains("vendor/empty")
                || text.contains("transaction paths must name regular files"),
            "{text}"
        );
    }
}

#[test]
fn directory_source_keeps_registry_defaults_distinct_from_path_dependency_origins() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\ninternal={version='1',registry='internal',features=['selected']}\n");
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{}\", internal::value()); }\n",
    );
    write_file(root.path(), ".cargo/config.toml", "[registries.internal]\nindex='sparse+https://internal.invalid/index/'\n[source.internal]\nregistry='sparse+https://internal.invalid/index/'\nreplace-with='private-directory'\n[source.private-directory]\ndirectory='vendor/private'\n[source.crates-io]\nreplace-with='public-directory'\n[source.public-directory]\ndirectory='vendor/public'\n");
    vendor(root.path(), "public/shared", "shared", "1.0.0", 11);
    vendor(root.path(), "private/shared", "shared", "1.0.0", 90);
    vendor(root.path(), "private/helper", "helper", "1.0.0", 23);
    vendor(root.path(), "private/internal", "internal", "1.0.0", 0);
    write_file(root.path(), "vendor/private/internal/Cargo.toml", "[package]\nname='internal'\nversion='1.0.0'\nedition='2021'\n[features]\nselected=[]\n[dependencies]\nshared={version='1',features=['selected']}\nhelper={path='../helper',version='1',features=['selected']}\n");
    write_file(
        root.path(),
        "vendor/private/internal/src/lib.rs",
        "pub fn value() -> u8 { shared::value() + helper::value() }\n",
    );
    write_file(
        root.path(),
        "vendor/private/internal/.cargo-checksum.json",
        &serde_json::json!({"files": {}, "package": "a".repeat(64)}).to_string(),
    );
    success(&invoke(
        root.path(),
        home.path(),
        &["build", "cargo_app_bin_app"],
    ));
    let output = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "34\n");
}
