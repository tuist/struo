use super::*;

#[test]
fn cargo_graph_diagnoses_unsupported_dependency_semantics_without_native_selection() {
    for (declarations, config, code) in [
        ("[build-dependencies]\nhelper={path='helper',artifact='bin'}\n", "", "cargo.artifact_dependency"),
        ("[workspace.dependencies]\nhelper={path='helper',artifact=['bin:helper'],lib=true,target='target'}\n[build-dependencies]\nhelper.workspace=true\n", "", "cargo.artifact_dependency"),
        ("", "paths=['helper']\n", "cargo.config_override"),
        ("", "[patch.crates-io]\nhelper={path='helper'}\n", "cargo.config_override"),
        ("[target.'cfg(all())'.dependencies]\nhelper={path='helper'}\n", "paths=[]\n", ""),
    ] {
        for config_path in [".cargo/config", ".cargo/config.toml"] {
            let root = tempfile::tempdir().unwrap();
            let home = tempfile::tempdir().unwrap();
            let tools = tempfile::tempdir().unwrap();
            write_file(root.path(), "Cargo.toml", &format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[workspace]\nresolver='2'\n{declarations}"));
            write_file(root.path(), "src/lib.rs", "");
            write_file(root.path(), config_path, config);
            write_file(root.path(), "helper/Cargo.toml", "[package]\nname='helper'\nversion='2.0.0'\nedition='2021'\n");
            write_file(root.path(), "helper/src/lib.rs", "");
            write_file(root.path(), "helper/src/main.rs", "fn main() {}\n");
            let cargo = tools.path().join("cargo");
            write_file(tools.path(), "cargo", "#!/bin/sh\nprintf invoked > \"$0.invoked\"\nexit 87\n");
            std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
            let path = std::env::join_paths([tools.path().to_path_buf()].into_iter().chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap();
            let output = Command::new(env!("CARGO_BIN_EXE_struo"))
                .current_dir(root.path())
                .args(["--format", "json", "query", "targets"])
                .env("PATH", path)
                .env("CARGO", cargo)
                .env("CARGO_HOME", home.path().join("cargo"))
                .env("XDG_CACHE_HOME", home.path().join("cache"))
                .env("XDG_STATE_HOME", home.path().join("state"))
                .env("STRUO_CHANGE_TRACKER", "0")
                .output().unwrap();
            let diagnostic = format!("{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
            assert!(!tools.path().join("cargo.invoked").exists(), "{diagnostic}");
            if code.is_empty() {
                assert!(output.status.success(), "{diagnostic}");
                assert!(diagnostic.contains("cargo_helper"), "{diagnostic}");
                continue;
            }
            assert_eq!(output.status.code(), Some(2), "{diagnostic}");
            let error = diagnostic.lines().filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok()).find(|value| value["schema"] == "struo.error.v1").unwrap_or_else(|| panic!("{diagnostic}"));
            assert_eq!(error["error"]["code"], code);
            let item = &error["error"]["diagnostics"][0];
            assert_eq!(item["code"], code);
            assert_eq!(item["target"], "cargo");
            assert_eq!(item["attribute"], "manifest");
            assert!(!item["repairs"].as_array().unwrap().is_empty());
        }
    }
}

#[test]
fn cargo_dependencies_rejects_native_selection_without_changing_source_locks() {
    reject_native_selection("cargo_dependencies", "");
}

#[test]
fn cargo_vendored_workspace_rejects_native_selection_without_changing_source_locks() {
    reject_native_selection("cargo_workspace", "");
}

#[test]
fn cargo_vendored_workspace_patch_cannot_escape_to_native_selection() {
    reject_native_selection(
        "cargo_workspace",
        "[patch.crates-io]\ndep={path='replacement'}\n",
    );
}

#[test]
fn cargo_vendored_workspace_replace_cannot_escape_to_native_selection() {
    reject_native_selection(
        "cargo_workspace",
        "[replace]\n'dep:1.0.0'={path='replacement'}\n",
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn cargo_graph_scopes_features_and_archives_to_requested_member() {
    let (ws_only_crate, ws_only_cksum) = package_archive(
        "ws_only",
        "[package]\nname='ws_only'\nversion='1.0.0'\nedition='2021'\n",
        "pub fn marker() -> u32 { 7 }\n",
    );
    let (shared_crate, shared_cksum) = package_archive(
        "shared",
        "[package]\nname='shared'\nversion='1.0.0'\nedition='2021'\n[features]\nws=['dep:ws_only']\n[dependencies]\nws_only={version='1.0.0',optional=true}\n",
        "pub fn has_ws() -> bool { cfg!(feature = \"ws\") }\n#[cfg(feature = \"ws\")] pub fn ws_val() -> u32 { ws_only::marker() }\n",
    );
    let mut files = BTreeMap::new();
    files.insert(
        "/index/ws/_o/ws_only".into(),
        format!(
            "{{\"name\":\"ws_only\",\"vers\":\"1.0.0\",\"deps\":[],\"cksum\":\"{ws_only_cksum}\",\"features\":{{}},\"yanked\":false}}\n"
        )
        .into_bytes(),
    );
    files.insert(
        "/index/sh/ar/shared".into(),
        format!(
            "{{\"name\":\"shared\",\"vers\":\"1.0.0\",\"deps\":[{{\"name\":\"ws_only\",\"req\":\"^1.0.0\",\"features\":[],\"optional\":true,\"default_features\":true,\"target\":null,\"kind\":\"normal\"}}],\"cksum\":\"{shared_cksum}\",\"features\":{{\"ws\":[\"dep:ws_only\"]}},\"yanked\":false}}\n"
        )
        .into_bytes(),
    );
    files.insert("/crates/ws_only/1.0.0/download".into(), ws_only_crate);
    files.insert("/crates/shared/1.0.0/download".into(), shared_crate);
    let registry = Registry::new(files);
    let source = format!("sparse+{}/index/", registry.url);

    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    write_file(
        root.path(),
        "Cargo.toml",
        "[workspace]\nmembers=['app','sibling','dev_helper']\nresolver='2'\n",
    );
    write_file(
        root.path(),
        "Cargo.lock",
        &format!(
            "version = 4\n\n\
             [[package]]\nname = \"app\"\nversion = \"0.1.0\"\ndependencies = [\"dev_helper\", \"shared\"]\n\n\
             [[package]]\nname = \"dev_helper\"\nversion = \"0.1.0\"\n\n\
             [[package]]\nname = \"shared\"\nversion = \"1.0.0\"\nsource = \"{source}\"\nchecksum = \"{shared_cksum}\"\ndependencies = [\"ws_only\"]\n\n\
             [[package]]\nname = \"sibling\"\nversion = \"0.1.0\"\ndependencies = [\"shared\"]\n\n\
             [[package]]\nname = \"ws_only\"\nversion = \"1.0.0\"\nsource = \"{source}\"\nchecksum = \"{ws_only_cksum}\"\n"
        ),
    );
    write_file(
        root.path(),
        ".cargo/config.toml",
        &format!(
            "[source.crates-io]\nreplace-with = 'fixture'\n[source.fixture]\nregistry = '{source}'\n"
        ),
    );
    write_file(
        root.path(),
        "app/Cargo.toml",
        "[package]\nname='app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nshared='1.0.0'\n[dev-dependencies]\ndev_helper={path='../dev_helper'}\n",
    );
    // `app` compiles a const assertion that `ws` is NOT enabled when building `app` alone,
    // and its test uses `dev_helper` (a dev-only workspace member).
    write_file(
        root.path(),
        "app/src/lib.rs",
        "pub fn ok() -> bool { !shared::has_ws() }\n\
         #[cfg(test)]\nmod tests {\n    #[test]\n    fn leaf_has_no_sibling_ws_and_uses_dev_helper() {\n        assert!(super::ok());\n        assert_eq!(dev_helper::answer(), 42);\n    }\n}\n",
    );
    write_file(
        root.path(),
        "sibling/Cargo.toml",
        "[package]\nname='sibling'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nshared={version='1.0.0',features=['ws']}\n",
    );
    write_file(
        root.path(),
        "sibling/src/lib.rs",
        "pub fn check() -> u32 { assert!(shared::has_ws()); shared::ws_val() }\n",
    );
    write_file(
        root.path(),
        "dev_helper/Cargo.toml",
        "[package]\nname='dev_helper'\nversion='0.1.0'\nedition='2021'\n",
    );
    write_file(
        root.path(),
        "dev_helper/src/lib.rs",
        "pub fn answer() -> u32 { 42 }\n",
    );
    write_file(
        root.path(),
        "struo.star",
        "local_execution_state(enabled = False)\ncargo_workspace(name = 'cargo', srcs = ['Cargo.toml', 'Cargo.lock', '.cargo/config.toml', 'app/Cargo.toml', 'sibling/Cargo.toml', 'dev_helper/Cargo.toml'])\n",
    );

    let run_struo = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(args)
            .env("CARGO_HOME", home.path().join("cargo"))
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap()
    };

    // 1. Building `app` alone must not fetch `ws_only` and must not fail on dev-only `dev_helper`.
    success(&run_struo(&["build", "cargo_app"]));
    let requests = registry.requests.lock().unwrap().clone();
    assert!(
        requests
            .iter()
            .any(|p| p == "/crates/shared/1.0.0/download"),
        "expected shared archive download: {requests:?}"
    );
    assert!(
        !requests
            .iter()
            .any(|p| p == "/crates/ws_only/1.0.0/download"),
        "unselected sibling crate ws_only should not be downloaded: {requests:?}"
    );
    // Target-scoped query for the built member replays its settled selection,
    // while an unselected member still reports deferred_graph_incomplete.
    success(&run_struo(&["query", "target", "cargo_app"]));
    let unselected_query = run_struo(&["--format", "json", "query", "target", "cargo_sibling"]);
    assert!(!unselected_query.status.success());
    assert!(
        String::from_utf8_lossy(&unselected_query.stderr).contains("deferred_graph_incomplete"),
        "{}",
        String::from_utf8_lossy(&unselected_query.stderr)
    );

    // 2. Testing `app` compiles dev-only member `dev_helper` and confirms `shared::has_ws() == false`.
    success(&run_struo(&["test", "cargo_app_unit_tests"]));

    // 3. Building `sibling` fetches `ws_only` and enables `shared/ws`.
    success(&run_struo(&["build", "cargo_sibling"]));
    let requests = registry.requests.lock().unwrap().clone();
    assert!(
        requests
            .iter()
            .any(|p| p == "/crates/ws_only/1.0.0/download"),
        "expected ws_only archive download for sibling: {requests:?}"
    );

    // 4. Full workspace build succeeds cleanly after scoped builds, and a
    // subsequent scoped build does not clobber the full-workspace settled graph.
    success(&run_struo(&["build"]));
    success(&run_struo(&["build", "cargo_app"]));
    success(&run_struo(&["query", "targets"]));
}

fn reject_native_selection(kind: &str, overrides: &str) {
    for locked in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let tools = tempfile::tempdir().unwrap();
        write_file(root.path(), "Cargo.toml", &format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\ndep='1'\n{overrides}"));
        write_file(root.path(), "src/lib.rs", "");
        write_file(
            root.path(),
            "replacement/Cargo.toml",
            "[package]\nname='dep'\nversion='1.0.0'\nedition='2021'\n",
        );
        write_file(root.path(), "replacement/src/lib.rs", "");
        write_file(root.path(), "struo.star", &format!("{kind}(name = 'seed', srcs = ['Cargo.toml', 'Cargo.lock'], vendor_dir = 'vendor')\n"));
        let lock = b"# Retained native bytes\r\nversion = 4\r\n\r\n[[package]]\r\nname = 'app'\r\nversion = '1.0.0'\r\n";
        if locked {
            std::fs::write(root.path().join("Cargo.lock"), lock).unwrap();
        }
        write_file(tools.path(), "cargo", "#!/bin/sh\nprintf invoked >> \"$0.invoked\"\nprintf 'native lock mutation\\n' > Cargo.lock\necho 'native Cargo selection forbidden' >&2\nexit 87\n");
        let cargo = tools.path().join("cargo");
        std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths(
            [tools.path().to_path_buf()]
                .into_iter()
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json", "build", "seed"])
            .env("PATH", path)
            .env("CARGO", &cargo)
            .env("CARGO_HOME", home.path().join("cargo"))
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        let diagnostic = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.status.success(), "{kind}: {diagnostic}");
        assert!(
            !tools.path().join("cargo.invoked").exists(),
            "{kind} invoked native Cargo: {diagnostic}"
        );
        assert!(
            diagnostic.contains("native Cargo dependency selection is disabled")
                && diagnostic.contains("remove vendor_dir")
                && diagnostic.contains("metadata_file")
                && diagnostic.contains("resolver_inputs"),
            "{kind}: {diagnostic}"
        );
        if locked {
            assert_eq!(std::fs::read(root.path().join("Cargo.lock")).unwrap(), lock);
        } else {
            assert!(!root.path().join("Cargo.lock").exists());
        }
    }
}

#[test]
fn query_targets_succeeds_after_non_ci_build_with_registry_dependency() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let source = "registry+https://github.com/rust-lang/crates.io-index";
    let (archive, checksum) = package_archive(
        "leafdep",
        "[package]\nname='leafdep'\nversion='1.0.0'\nedition='2021'\n",
        "pub const VALUE: u32 = 7;\n",
    );
    let entry = serde_json::json!({
        "name": "leafdep",
        "vers": "1.0.0",
        "deps": [],
        "cksum": checksum,
        "features": {},
        "yanked": false,
    });
    let registry = Registry::new(
        [
            (
                "/index/le/af/leafdep".into(),
                format!("{entry}\n").into_bytes(),
            ),
            ("/crates/leafdep/1.0.0/download".into(), archive),
        ]
        .into(),
    );
    write_file(
        root.path(),
        "Cargo.toml",
        "[package]\nname='demo'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nleafdep='1.0.0'\n",
    );
    write_file(
        root.path(),
        "Cargo.lock",
        &format!(
            "version=4\n[[package]]\nname='demo'\nversion='0.1.0'\ndependencies=['leafdep']\n\
             [[package]]\nname='leafdep'\nversion='1.0.0'\nsource='{source}'\nchecksum='{checksum}'\n"
        ),
    );
    write_file(
        root.path(),
        "src/lib.rs",
        "pub fn value() -> u32 { leafdep::VALUE }\n",
    );
    write_file(
        root.path(),
        ".cargo/config.toml",
        &format!("[source.crates-io]\nreplace-with='local'\n[source.local]\nregistry='sparse+{}/index/'\n", registry.url),
    );

    let run_non_ci = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .current_dir(root.path())
            .args(args)
            .env("CARGO_HOME", home.path().join("cargo"))
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0");
        for var in [
            "CI",
            "GITHUB_RUN_ID",
            "CIRCLECI",
            "BITRISE_IO",
            "BUILDKITE",
            "GITLAB_CI",
            "TF_BUILD",
            "TEAMCITY_VERSION",
            "CODEBUILD_BUILD_ID",
            "TRAVIS",
            "APPVEYOR",
            "DRONE",
            "BITBUCKET_BUILD_NUMBER",
            "JENKINS_URL",
            "BUILD_NUMBER",
        ] {
            command.env_remove(var);
        }
        command.output().unwrap()
    };

    // Outside CI, `struo build` enables automatic optional local_execution_state.
    // `struo query targets` must still replay the settled deferred graph.
    success(&run_non_ci(&["build"]));
    let query = run_non_ci(&["query", "targets", "--format", "json"]);
    assert!(
        query.status.success(),
        "query targets failed after non-CI build:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&query.stdout),
        String::from_utf8_lossy(&query.stderr),
    );
    let targets: serde_json::Value = serde_json::from_slice(&query.stdout).unwrap();
    let ids: Vec<&str> = targets
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|target| target["id"].as_str())
        .collect();
    assert!(ids.contains(&"cargo_demo"), "missing cargo_demo in {ids:?}");
    assert!(
        ids.iter().any(|id| id.contains("leafdep")),
        "missing resolved registry target leafdep in {ids:?}"
    );
}
