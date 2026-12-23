use super::*;

pub(super) fn git(root: &std::path::Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args(arguments)
        .output()
        .unwrap();
    success(&output);
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

pub(super) fn commit(root: &std::path::Path) -> String {
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "fixture",
        ],
    );
    git(root, &["rev-parse", "HEAD"])
}

#[test]
fn cargo_non_sparse_registry_is_a_pinned_graph_source() {
    let root = tempfile::tempdir().unwrap();
    let index = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (archive, checksum) = package_archive(
        "fast",
        "[package]\nname='fast'\nversion='1.0.0'\nedition='2021'\n",
        "pub fn value() -> u32 { 42 }\n",
    );
    let registry = Registry::new(BTreeMap::from([(
        "/crates/fast/1.0.0/download".into(),
        archive,
    )]));
    write_file(
        index.path(),
        "config.json",
        &format!(
            r#"{{"dl":"{}/crates/{{crate}}/{{version}}/download"}}"#,
            registry.url
        ),
    );
    write_file(
        index.path(),
        "fa/st/fast",
        &format!(
            "{}\n",
            serde_json::json!({"name":"fast","vers":"1.0.0","deps":[],"cksum":checksum,"features":{},"yanked":false})
        ),
    );
    commit(index.path());
    write_file(
        root.path(),
        "Cargo.toml",
        "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast='1'\n",
    );
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{}\", fast::value()); }\n",
    );
    write_file(
        root.path(),
        ".cargo/config.toml",
        &format!(
            "[source.crates-io]\nreplace-with='fixture'\n[source.fixture]\nregistry='file://{}'\n",
            index.path().display()
        ),
    );
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json"])
            .args(args)
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("CARGO", "/native-cargo-must-not-run")
            .output()
            .unwrap()
    };
    success(&invoke(&["build", "cargo_app_bin_app"]));
    let binary = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&binary);
    assert_eq!(binary.stdout, b"42\n");
    assert!(registry
        .requests
        .lock()
        .unwrap()
        .iter()
        .all(|path| !path.starts_with("/index/")));
    drop(registry);
    drop(index);
    std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
    success(&invoke(&["build", "cargo_app_bin_app"]));
}

#[test]
fn cargo_git_workspace_packages_keep_native_pins_and_path_siblings() {
    git_workspace_pins("revision");
}

#[test]
fn cargo_git_encoded_branch_retains_native_pin_after_the_branch_advances() {
    git_workspace_pins("branch");
}

#[test]
fn cargo_git_packages_honor_explicit_nonancestor_workspaces() {
    git_workspace_pins("workspace");
}

#[test]
fn cargo_git_unlocked_revision_prefers_a_tag_over_an_ambiguous_branch() {
    git_workspace_pins("ambiguous-revision");
}

#[test]
fn cargo_git_annotated_tag_lock_proposal_matches_native_and_applies_explicitly() {
    git_workspace_pins("publication");
}

#[test]
fn cargo_git_qualified_annotated_revision_lock_matches_native() {
    git_workspace_pins("publication-ref");
}

#[test]
fn cargo_git_historical_expression_lock_matches_native_and_applies_explicitly() {
    git_workspace_pins("publication-history");
}

#[test]
fn cargo_git_unqualified_revision_does_not_fall_back_to_a_branch() {
    let root = tempfile::tempdir().unwrap();
    let repository = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    write_file(
        repository.path(),
        "Cargo.toml",
        "[package]\nname='dep'\nversion='1.0.0'\nedition='2021'\n",
    );
    write_file(
        repository.path(),
        "src/lib.rs",
        "pub fn value() -> u32 { 42 }\n",
    );
    commit(repository.path());
    git(repository.path(), &["branch", "-M", "branch-only"]);
    git(repository.path(), &["branch", "deadbeef"]);
    git(repository.path(), &["tag", "release"]);
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{}\", dep::value()); }\n",
    );
    for (case, expression) in [
        "branch-only",
        "deadbeef",
        "HEAD",
        "branch-only~0",
        "refs/remotes/origin/branch-only",
        "refs/heads/branch-only~0",
        "refs/tags/release^{}",
        "refs/tags/release^{commit}",
    ]
    .into_iter()
    .enumerate()
    {
        let encoded = expression
            .replace('/', "%2F")
            .replace('~', "%7E")
            .replace('^', "%5E")
            .replace('{', "%7B")
            .replace('}', "%7D");
        write_file(root.path(), "Cargo.toml", &format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\ndep={{git='file://{}',rev='{expression}'}}\n", repository.path().display()));
        let native = Command::new("cargo")
            .current_dir(root.path())
            .args(["generate-lockfile"])
            .env("CARGO_HOME", home.path().join(format!("native-{case}")))
            .output()
            .unwrap();
        assert!(!native.status.success());
        let reason = String::from_utf8_lossy(&native.stderr);
        assert!(
            (reason.contains(expression) || reason.contains(&encoded))
                && (reason.contains("revspec")
                    || reason.contains("refspec")
                    || reason.contains("remote ref")),
            "{reason}"
        );
        let actual = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json", "build", "cargo_app_bin_app"])
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("CARGO", "/native-cargo-must-not-run")
            .env("CARGO_HOME", home.path().join("empty"))
            .output()
            .unwrap();
        assert!(
            !actual.status.success(),
            "Struo accepted native-invalid revision {expression}"
        );
        let diagnostic = format!(
            "{}\n{}",
            String::from_utf8_lossy(&actual.stdout),
            String::from_utf8_lossy(&actual.stderr)
        );
        if expression == "deadbeef" {
            assert!(diagnostic.contains("object prefix"), "{diagnostic}");
        } else {
            assert!(
                diagnostic.contains("Cargo Git reference was not advertised")
                    && diagnostic.contains(&encoded),
                "{diagnostic}"
            );
        }
        assert!(!root.path().join("Cargo.lock").exists());
    }
}

#[allow(clippy::too_many_lines)]
fn git_workspace_pins(mode: &str) {
    let publication = mode.starts_with("publication");
    let root = tempfile::tempdir().unwrap();
    let repository = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    write_file(
        repository.path(),
        "Cargo.toml",
        "[workspace]\nmembers=['fast','leaf']\nresolver='2'\n[workspace.package]\nedition='2021'\n",
    );
    write_file(
        repository.path(),
        "fast/Cargo.toml",
        "[package]\nname='fast'\nversion='1.0.0'\nedition.workspace=true\n[dependencies]\nleaf={path='../leaf'}\n[features]\nanswer=[]\n",
    );
    write_file(
        repository.path(),
        "fast/src/lib.rs",
        "#[cfg(feature=\"answer\")] pub fn value() -> u32 { leaf::value() }\n",
    );
    write_file(
        repository.path(),
        "leaf/Cargo.toml",
        "[package]\nname='leaf'\nversion='1.0.0'\nedition='2021'\n",
    );
    write_file(
        repository.path(),
        "leaf/src/lib.rs",
        "pub fn value() -> u32 { 42 }\n",
    );
    if mode == "workspace" {
        write_file(
            repository.path(),
            "Cargo.toml",
            "[workspace]\nmembers=['leaf']\nresolver='2'\n",
        );
        write_file(
            repository.path(),
            "support/Cargo.toml",
            "[workspace]\nmembers=['../fast']\nresolver='2'\n[workspace.package]\nedition='2021'\n",
        );
        write_file(
            repository.path(),
            "fast/Cargo.toml",
            "[package]\nname='fast'\nversion='1.0.0'\nworkspace='../support'\nedition.workspace=true\n[dependencies]\nleaf={path='../leaf'}\n[features]\nanswer=[]\n",
        );
    }
    let revision = commit(repository.path());
    let reference = if mode == "branch" {
        git(repository.path(), &["branch", "-M", "feature/answer+42"]);
        "branch='feature/answer+42'".to_owned()
    } else if publication {
        git(
            repository.path(),
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "tag",
                "-a",
                "-m",
                "fixture",
                "release/answer+42",
                &revision,
            ],
        );
        if mode == "publication-history" {
            "rev='release/answer+42^{commit}'".to_owned()
        } else if mode == "publication-ref" {
            "rev='refs/tags/release/answer+42'".to_owned()
        } else {
            "tag='release/answer+42'".to_owned()
        }
    } else if mode == "ambiguous-revision" {
        git(repository.path(), &["tag", "release", &revision]);
        write_file(
            repository.path(),
            "leaf/src/lib.rs",
            "compile_error!(\"selected the branch instead of the tag\");\n",
        );
        commit(repository.path());
        git(repository.path(), &["branch", "release"]);
        "rev='release'".to_owned()
    } else {
        format!("rev='{revision}'")
    };
    write_file(
        root.path(),
        "Cargo.toml",
        &format!(
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={{git='file://{}',{reference},features=['answer']}}\n",
            repository.path().display()
        ),
    );
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{}\", fast::value()); }\n",
    );
    let native = Command::new("cargo")
        .current_dir(root.path())
        .args(["generate-lockfile"])
        .env("CARGO_HOME", home.path().join("native"))
        .output()
        .unwrap();
    success(&native);
    let lock = std::fs::read(root.path().join("Cargo.lock")).unwrap();
    if mode == "ambiguous-revision" || publication {
        let native_lock: toml::Value = toml::from_str(std::str::from_utf8(&lock).unwrap()).unwrap();
        let source = native_lock["package"]
            .as_array()
            .unwrap()
            .iter()
            .find(|package| package["name"].as_str() == Some("fast"))
            .unwrap()["source"]
            .as_str()
            .unwrap();
        assert!(source.ends_with(&format!("#{revision}")), "{source}");
        std::fs::remove_file(root.path().join("Cargo.lock")).unwrap();
    }
    write_file(
        repository.path(),
        "leaf/src/lib.rs",
        "compile_error!(\"uncommitted remote content was read\");\n",
    );
    if mode == "branch" {
        commit(repository.path());
    }
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json"])
            .args(args)
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("CARGO", "/native-cargo-must-not-run")
            .env("CARGO_HOME", home.path().join("empty"))
            .output()
            .unwrap()
    };
    if publication {
        write_file(
            root.path(),
            "struo.star",
            r#"cargo_lockfile(
    name = "lock",
    srcs = ["Cargo.toml"],
)
"#,
        );
        success(&invoke(&["build", "lock"]));
        assert!(!root.path().join("Cargo.lock").exists());
        let proposed =
            std::fs::read(root.path().join(".struo/out/lock_proposal/Cargo.lock")).unwrap();
        assert_eq!(
            toml::from_str::<toml::Value>(std::str::from_utf8(&proposed).unwrap()).unwrap(),
            toml::from_str::<toml::Value>(std::str::from_utf8(&lock).unwrap()).unwrap(),
        );
        success(&invoke(&[
            "edit",
            "sources",
            "--file",
            ".struo/out/lock_proposal/proposal.json",
            "--outputs",
            ".struo/out/lock_proposal",
        ]));
        assert_eq!(
            std::fs::read(root.path().join("Cargo.lock")).unwrap(),
            proposed
        );
        let native = Command::new("cargo")
            .current_dir(root.path())
            .args(["metadata", "--format-version", "1", "--locked", "--offline"])
            .env("CARGO_HOME", home.path().join("native"))
            .output()
            .unwrap();
        success(&native);
        assert_eq!(
            std::fs::read(root.path().join("Cargo.lock")).unwrap(),
            proposed
        );
        return;
    }
    success(&invoke(&["build", "cargo_app_bin_app"]));
    let binary = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&binary);
    assert_eq!(binary.stdout, b"42\n");
    if mode == "ambiguous-revision" {
        assert!(!root.path().join("Cargo.lock").exists());
    } else {
        assert_eq!(std::fs::read(root.path().join("Cargo.lock")).unwrap(), lock);
    }
    drop(repository);
    std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
    success(&invoke(&["build", "cargo_app_bin_app"]));
    let restored = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&restored);
    assert_eq!(restored.stdout, b"42\n");
    if mode == "ambiguous-revision" {
        assert!(!root.path().join("Cargo.lock").exists());
    } else {
        assert_eq!(std::fs::read(root.path().join("Cargo.lock")).unwrap(), lock);
    }
}

#[test]
fn cargo_git_later_repository_reuses_an_already_pinned_source() {
    let root = tempfile::tempdir().unwrap();
    let repositories = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let a = repositories.path().join("a");
    let z = repositories.path().join("z");
    write_file(
        &a,
        "Cargo.toml",
        "[package]\nname='a'\nversion='1.0.0'\nedition='2021'\n",
    );
    write_file(&a, "src/lib.rs", "pub fn value() -> u32 { 42 }\n");
    let pin_a = commit(&a);
    let dependency = format!("a={{git='file://{}',rev='{pin_a}'}}\n", a.display());
    write_file(
        &z,
        "Cargo.toml",
        &format!(
            "[package]\nname='z'\nversion='1.0.0'\nedition='2021'\n[dependencies]\n{dependency}"
        ),
    );
    write_file(&z, "src/lib.rs", "pub fn value() -> u32 { a::value() }\n");
    let pin_z = commit(&z);
    write_file(
        root.path(),
        "Cargo.toml",
        &format!(
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\n{dependency}z={{git='file://{}',rev='{pin_z}'}}\n",
            z.display()
        ),
    );
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { assert_eq!(a::value(), z::value()); println!(\"{}\", z::value()); }\n",
    );
    let native = Command::new("cargo")
        .current_dir(root.path())
        .args(["generate-lockfile"])
        .env("CARGO_HOME", home.path().join("native"))
        .output()
        .unwrap();
    success(&native);
    let lock = std::fs::read(root.path().join("Cargo.lock")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root.path())
        .args(["--format", "json", "build", "cargo_app_bin_app"])
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("CARGO", "/native-cargo-must-not-run")
        .env("CARGO_HOME", home.path().join("empty"))
        .output()
        .unwrap();
    success(&output);
    let binary = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&binary);
    assert_eq!(binary.stdout, b"42\n");
    assert_eq!(std::fs::read(root.path().join("Cargo.lock")).unwrap(), lock);
}
