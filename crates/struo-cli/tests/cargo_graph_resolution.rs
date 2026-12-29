#![cfg(unix)]

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[path = "cargo_graph_resolution/cargo_cache.rs"]
mod cargo_cache;
#[path = "cargo_graph_resolution/directory_sources.rs"]
mod directory_sources;
#[path = "cargo_graph_resolution/git_history.rs"]
mod git_history;
#[path = "cargo_graph_resolution/git_sources.rs"]
mod git_sources;
#[path = "cargo_graph_resolution/git_submodules.rs"]
mod git_submodules;
#[path = "cargo_graph_resolution/native_selection.rs"]
mod native_selection;
#[path = "cargo_graph_resolution/remote.rs"]
mod remote;
#[path = "cargo_graph_resolution/review_findings.rs"]
mod review_findings;
#[path = "cargo_graph_resolution/struo_lock.rs"]
mod struo_lock;

fn has_compiled_library(directory: &std::path::Path) -> bool {
    std::fs::read_dir(directory).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("libfast") && name.ends_with(".rlib")
        })
    })
}

struct Registry {
    url: String,
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    requests: Arc<Mutex<Vec<String>>>,
    released_after_compile: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Registry {
    fn new(files: BTreeMap<String, Vec<u8>>) -> Self {
        Self::with_held_archive(files, None)
    }

    fn with_held_archive(
        mut files: BTreeMap<String, Vec<u8>>,
        hold: Option<std::path::PathBuf>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        files.insert(
            "/index/config.json".into(),
            format!(r#"{{"dl":"{url}/crates/{{crate}}/{{version}}/download"}}"#).into_bytes(),
        );
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requested = requests.clone();
        let released_after_compile = Arc::new(AtomicBool::new(false));
        let compiled = released_after_compile.clone();
        let files = Arc::new(Mutex::new(files));
        let responses = files.clone();
        let worker = std::thread::spawn(move || {
            let files = responses;
            let mut workers = Vec::new();
            while !stopped.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let files = files.clone();
                        let requested = requested.clone();
                        let stopped = stopped.clone();
                        let hold = hold.clone();
                        let compiled = compiled.clone();
                        workers.push(std::thread::spawn(move || {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                            .unwrap();
                        let mut request = [0; 8192];
                        let count = stream.read(&mut request).unwrap();
                        let request = String::from_utf8_lossy(&request[..count]);
                        let Some(path) = request.split_whitespace().nth(1) else {
                            return;
                        };
                        requested.lock().unwrap().push(path.to_owned());
                        if path == "/crates/slow/1.0.0/download" {
                            if let Some(artifact) = hold {
                                let deadline = std::time::Instant::now()
                                    + std::time::Duration::from_secs(20);
                                while !has_compiled_library(&artifact)
                                    && !stopped.load(Ordering::SeqCst)
                                    && std::time::Instant::now() < deadline
                                {
                                    std::thread::sleep(std::time::Duration::from_millis(10));
                                }
                                compiled.store(has_compiled_library(&artifact), Ordering::SeqCst);
                            }
                        }
                        let files = files.lock().unwrap();
                        let (status, body) = files
                            .get(path)
                            .map_or((404, &b"missing"[..]), |body| (200, body.as_slice()));
                        if write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).is_ok() {
                            let _ = stream.write_all(body);
                        }
                        }));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(error) => panic!("{error}"),
                }
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        Self {
            url,
            files,
            requests,
            released_after_compile,
            stop,
            worker: Some(worker),
        }
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn write_file(root: &std::path::Path, path: &str, value: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value).unwrap();
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn package_archive(name: &str, manifest: &str, source: &str) -> (Vec<u8>, String) {
    package_archive_files(name, manifest, &[("src/lib.rs", source)])
}

fn package_archive_files(name: &str, manifest: &str, files: &[(&str, &str)]) -> (Vec<u8>, String) {
    let root = tempfile::tempdir().unwrap();
    let document: toml::Value = toml::from_str(manifest).unwrap();
    let version = document["package"]["version"].as_str().unwrap();
    let directory = format!("{name}-{version}");
    write_file(root.path(), &format!("{directory}/Cargo.toml"), manifest);
    for (path, contents) in files {
        write_file(root.path(), &format!("{directory}/{path}"), contents);
    }
    let archive = root.path().join("package.crate");
    success(
        &Command::new("tar")
            .current_dir(root.path())
            .args(["-czf"])
            .arg(&archive)
            .arg(directory)
            .output()
            .unwrap(),
    );
    let bytes = std::fs::read(archive).unwrap();
    let checksum = hex::encode(Sha256::digest(&bytes));
    (bytes, checksum)
}

#[test]
fn cargo_resolution_helpers_ship_schema_valid_starters() {
    for kind in [
        "cargo_registry_metadata",
        "cargo_source",
        "cargo_graph_definitions",
        "cargo_compile_unit",
        "cargo_source_set",
        "cargo_lock_output",
        "cargo_lockfile",
    ] {
        let schema = struo_frontend::built_in_target_kind_schema(kind).unwrap();
        assert!(!schema.examples.is_empty(), "{kind} has no starter");
        for example in &schema.examples {
            let bundle = struo_frontend::load_target_kind_example(&schema, &example.slug).unwrap();
            let root = tempfile::tempdir().unwrap();
            for file in bundle.files {
                let path = root.path().join(&file.path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, file.decoded_contents().unwrap()).unwrap();
            }
            let graph = struo_frontend::load_graph_workspace(root.path()).unwrap();
            assert!(
                graph.iter().all(|target| target.diagnostics.is_empty()),
                "{kind}: {graph:?}"
            );
            assert!(
                graph.iter().any(|target| target.kind == kind),
                "{} has no {kind} target",
                example.slug
            );
            let diagnostics = struo_frontend::validate_workspace(root.path()).unwrap();
            assert!(diagnostics.is_empty(), "{kind}: {diagnostics:?}");
        }
    }
}

// macOS starts shells with a soft limit of 256 open files, which a lockfile
// of a few hundred registry crates used to exhaust while their indexes and
// archives were fetched at once.
#[test]
fn registered_cargo_registry_builds_hundreds_of_locked_crates_within_default_file_limits() {
    use std::fmt::Write as _;
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let source = "registry+https://github.com/rust-lang/crates.io-index";
    let mut files = BTreeMap::new();
    let mut lock = "version=4\n[[package]]\nname='app'\nversion='1.0.0'\ndependencies=[".to_owned();
    let mut packages = String::new();
    let mut dependencies = String::new();
    for index in 0..200 {
        let name = format!("leaf{index:03}");
        let (archive, checksum) = package_archive(
            &name,
            &format!("[package]\nname='{name}'\nversion='1.0.0'\nedition='2021'\n"),
            &format!("pub fn value() -> u32 {{ {index} }}\n"),
        );
        let entry = serde_json::json!({"name": name, "vers": "1.0.0", "deps": [], "cksum": checksum, "features": {}, "yanked": false});
        files.insert(
            format!("/index/le/af/{name}"),
            format!("{entry}\n").into_bytes(),
        );
        files.insert(format!("/crates/{name}/1.0.0/download"), archive);
        write!(lock, "'{name}',").unwrap();
        write!(packages, "[[package]]\nname='{name}'\nversion='1.0.0'\nsource='{source}'\nchecksum='{checksum}'\n").unwrap();
        writeln!(dependencies, "{name}='1'").unwrap();
    }
    lock.push_str("]\n");
    let registry = Registry::new(files);
    write_file(root.path(), "Cargo.toml", &format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\n{dependencies}"));
    write_file(root.path(), "Cargo.lock", &format!("{lock}{packages}"));
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{}\", leaf000::value() + leaf199::value()); }\n",
    );
    write_file(
        root.path(),
        ".cargo/config.toml",
        &format!("[source.crates-io]\nreplace-with='fixture'\n[source.fixture]\nregistry='sparse+{}/index/'\n", registry.url),
    );
    let output = Command::new("/bin/sh")
        .current_dir(root.path())
        .args(["-c", "ulimit -Sn 256 && exec \"$0\" \"$@\""])
        .arg(env!("CARGO_BIN_EXE_struo"))
        .args(["--format", "json", "--cpu-limit", "2", "build"])
        .env("CARGO_HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap();
    success(&output);
    let binary = root.path().join(".struo/out/cargo_app_bin_app/app");
    let run = Command::new(&binary).output().unwrap();
    success(&run);
    assert_eq!(run.stdout, b"199\n");
}

#[test]
fn registered_cargo_registry_compiles_without_native_selection() {
    registry_scenario("default");
}

#[test]
fn registered_cargo_registry_preserves_locked_checksum_authority() {
    registry_scenario("checksum");
}

#[test]
fn registered_cargo_registry_preserves_explicit_target_lowering() {
    registry_scenario("target");
}

const ARTIFACT_BUILD_SCRIPT: &str = r#"
fn main() {
    let root = std::path::PathBuf::from(std::env::var_os("ARTIFACT_ROOT").unwrap());
    assert_eq!(std::fs::read_to_string(root.join("proof")).unwrap(), "from graph");
}
"#;

#[test]
fn registered_cargo_workspace_keeps_build_script_artifacts_after_deferred_resolution() {
    registry_scenario("artifact_tool");
}

#[test]
fn registered_cargo_workspace_binds_a_registry_build_script_only() {
    registry_scenario("artifact_tool_registry");
}

#[test]
fn registered_cargo_workspace_rejects_a_binding_outside_the_resolved_graph() {
    registry_scenario("artifact_tool_typo");
}

#[test]
fn registered_cargo_workspace_rejects_binding_an_unbuilt_member_without_a_build_script() {
    registry_scenario("artifact_tool_scriptless");
}

#[test]
fn registered_cargo_registry_ignores_unselectable_historical_dependencies() {
    registry_scenario("historical");
}

#[test]
fn registered_cargo_registry_ignores_unselected_compatible_historical_sources() {
    registry_scenario("historical_available");
}

#[test]
fn registered_cargo_registry_discovers_metadata_when_backtracking() {
    registry_scenario("backtrack");
}

#[test]
fn registered_cargo_registry_ignores_feature_incompatible_candidates() {
    registry_scenario("feature");
}

#[test]
fn registered_cargo_registry_uses_configured_named_registries() {
    registry_scenario("named");
}

#[test]
fn registered_cargo_registry_applies_root_patches_to_registry_dependencies() {
    registry_scenario("patch");
}

#[test]
fn registered_cargo_registry_preserves_nonmember_path_sources() {
    registry_scenario("path");
}

#[test]
fn registered_cargo_registry_preserves_shared_host_type_identity() {
    registry_scenario("host");
}

#[test]
fn registered_cargo_registry_replaces_named_registry_sources() {
    registry_scenario("mirror");
}

#[test]
fn registered_cargo_registry_preserves_distinct_host_features() {
    registry_scenario("host_features");
}

#[test]
fn registered_cargo_workspace_members_preserve_distinct_host_features() {
    registry_scenario("member_host_features");
}

#[test]
fn registered_cargo_registry_ignores_candidates_excluded_by_retained_lock() {
    registry_scenario("locked");
}

#[test]
fn registered_cargo_workspace_consumers_compile_before_unrelated_archives_arrive() {
    registry_scenario("overlap");
}

#[test]
fn registered_cargo_builds_skip_test_only_archives() {
    registry_scenario("dev");
}

#[test]
fn registered_cargo_locked_builds_skip_test_only_archives() {
    registry_scenario("dev_locked");
}

#[test]
fn registered_cargo_registry_does_not_compile_disabled_optional_packages() {
    registry_scenario("unused");
}

#[test]
fn registered_cargo_registry_does_not_compile_inactive_platform_packages() {
    registry_scenario("inactive");
}

#[test]
fn registered_cargo_workspace_replays_after_building_one_consumer() {
    registry_scenario("single");
}

#[test]
fn registered_cargo_workspace_keeps_targets_enabled_by_incoming_features() {
    registry_scenario("unified");
}

#[test]
fn registered_cargo_single_consumer_compiles_before_all_its_archives_arrive() {
    registry_scenario("demand");
}

#[test]
fn registered_cargo_host_graph_compiles_before_all_archives_arrive() {
    registry_scenario("demand_host");
}

#[test]
fn cargo_lockfile_proposes_native_updates_without_fetching_or_writing_sources() {
    registry_scenario("lock");
}

#[test]
fn cargo_lockfile_rejects_virtual_root_patches_before_registry_acquisition() {
    registry_scenario("lock_patch");
}

#[test]
fn cargo_lockfile_rejects_unsupported_source_replacements_before_acquisition() {
    registry_scenario("lock_source");
}

#[test]
fn cargo_lockfile_retained_and_all_update_policies_match_native_cargo() {
    registry_scenario("lock_update");
}

#[test]
fn cargo_lockfile_accepts_lexical_path_components_but_rejects_symlinks() {
    let root = tempfile::tempdir().unwrap();
    write_file(
        root.path(),
        "struo.star",
        r#"cargo_lockfile(
    name = "lock",
    srcs = ["**/Cargo.toml"],
    manifest = "./Cargo.toml",
)
"#,
    );
    write_file(
        root.path(),
        "Cargo.toml",
        "[workspace]\nmembers=['./app/../app','helper']\nresolver='2'\n",
    );
    write_file(root.path(), "app/Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nhelper={path='../helper'}\n");
    write_file(
        root.path(),
        "helper/Cargo.toml",
        "[package]\nname='helper'\nversion='1.0.0'\nedition='2021'\n",
    );
    write_file(
        root.path(),
        "app/src/lib.rs",
        "pub fn answer() -> u32 { helper::answer() }\n",
    );
    write_file(
        root.path(),
        "helper/src/lib.rs",
        "pub fn answer() -> u32 { 42 }\n",
    );
    let home = tempfile::tempdir().unwrap();
    let invoke = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json", "--cpu-limit", "2", "build", "lock"])
            .env("CARGO_HOME", home.path())
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap()
    };
    success(&invoke());
    assert!(!root.path().join("Cargo.lock").exists());
    let proposed =
        std::fs::read_to_string(root.path().join(".struo/out/lock_proposal/Cargo.lock")).unwrap();
    let proposal: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.path().join(".struo/out/lock_proposal/proposal.json")).unwrap(),
    )
    .unwrap();
    assert!(proposal["reads"]
        .as_array()
        .unwrap()
        .iter()
        .any(|read| { read["path"] == "app/Cargo.toml" && read["expected"]["kind"] == "sha256" }));
    let native = Command::new("cargo")
        .current_dir(root.path())
        .args(["generate-lockfile", "--offline"])
        .env("CARGO_HOME", home.path())
        .output()
        .unwrap();
    success(&native);
    let native = std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap();
    assert_eq!(
        toml::from_str::<toml::Value>(&proposed).unwrap(),
        toml::from_str::<toml::Value>(&native).unwrap()
    );
    std::fs::remove_file(root.path().join("Cargo.lock")).unwrap();
    std::os::unix::fs::symlink("helper", root.path().join("alias")).unwrap();
    write_file(root.path(), "app/Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nhelper={path='../alias'}\n");
    let rejected = invoke();
    assert!(!rejected.status.success(), "symlinked source was accepted");
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("symlink"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
}

#[allow(clippy::too_many_lines)]
fn registry_scenario(mode: &str) {
    let root = tempfile::tempdir().unwrap();
    let unused_registry = (mode == "locked" || mode == "historical_available")
        .then(|| Registry::new(BTreeMap::new()));
    let manifest = if mode == "host_features" || mode == "member_host_features" {
        "[package]\nname='fast'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nrenamed={package='leaf',version='1',default-features=false,optional=true}\n[features]\nanswer=[]\nhost-api=['dep:renamed','renamed/answer']\n"
    } else {
        "[package]\nname='fast'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nrenamed={package='leaf',version='1',default-features=false}\n[features]\nanswer=['renamed/answer']\n"
    };
    let source = if mode == "member_host_features" {
        "#[cfg(all(feature=\"host-api\", feature=\"answer\"))] compile_error!(\"external host and target features were merged\");\npub fn value() -> u32 { 42 }\n#[cfg(feature=\"host-api\")] pub fn host_api() { assert_eq!(renamed::value(), 42); }\n"
    } else if mode == "host_features" {
        "pub fn value() -> u32 { 42 }\n#[cfg(feature=\"host-api\")] pub fn host_api() { assert_eq!(renamed::value(), 42); }\n"
    } else {
        "pub struct Token;\n#[cfg(feature=\"answer\")] pub fn value() -> u32 { renamed::value() }\n"
    };
    // A registry build script can receive a bound artifact.
    let (bytes, checksum) = if mode == "artifact_tool_registry" {
        package_archive_files(
            "fast",
            &manifest.replace("edition='2021'", "edition='2021'\nbuild='build.rs'"),
            &[("src/lib.rs", source), ("build.rs", ARTIFACT_BUILD_SCRIPT)],
        )
    } else {
        package_archive("fast", manifest, source)
    };
    let (leaf, leaf_checksum) = package_archive(
        "leaf",
        "[package]\nname='leaf'\nversion='1.0.0'\nedition='2021'\n[features]\nanswer=[]\n",
        if mode == "patch" {
            "compile_error!(\"the registry release replaced by [patch] was compiled\");\n"
        } else {
            "#[cfg(feature=\"answer\")] pub fn value() -> u32 { 42 }\n"
        },
    );
    let features = if mode == "host_features" || mode == "member_host_features" {
        serde_json::json!({"answer":[], "host-api":["dep:renamed","renamed/answer"]})
    } else {
        serde_json::json!({"answer":["renamed/answer"]})
    };
    let entry = serde_json::json!({"name":"fast", "vers":"1.0.0", "deps":[{"name":"renamed","package":"leaf","req":if mode == "backtrack" { "2" } else { "1" },"features":[],"default_features":false,"optional":mode == "host_features" || mode == "member_host_features","target":null,"kind":"normal","registry":null}], "cksum":checksum, "features":features, "yanked":false});
    let rejected_dependencies = if mode == "feature" {
        serde_json::json!([{"name":"unneeded","req":"1","features":[],"default_features":true,"optional":false}])
    } else if let Some(registry) = &unused_registry {
        serde_json::json!([{"name":"unneeded","req":"1","registry":format!("sparse+{}/absent/", registry.url),"features":[],"default_features":true,"optional":false}])
    } else {
        serde_json::json!([])
    };
    let rejected_features = if mode == "locked" || mode == "lock_update" {
        serde_json::json!({"answer":[]})
    } else {
        serde_json::json!({})
    };
    let rejected = serde_json::json!({"name":"fast", "vers":"1.1.0", "deps":rejected_dependencies, "cksum":"f".repeat(64), "features":rejected_features, "yanked":false});
    let leaf_entry = serde_json::json!({"name":"leaf", "vers":"1.0.0", "deps":[], "cksum":leaf_checksum, "features":{"answer":[]}, "yanked":false});
    let historical_archive = (mode == "historical_available" || mode == "backtrack").then(|| {
        package_archive(
            "fast",
            &manifest
                .replace("version='1.0.0'", "version='0.1.0'")
                .replace("package='leaf'", "package='legacy'"),
            source,
        )
    });
    let historical = if mode == "historical_available" || mode == "backtrack" {
        let dependencies = if mode == "historical_available" {
            serde_json::json!([{"name":"unneeded","req":"1","registry":format!("sparse+{}/absent/", unused_registry.as_ref().unwrap().url),"features":[],"default_features":true,"optional":false}])
        } else {
            serde_json::json!([{"name":"renamed","package":"legacy","req":"1","features":["answer"],"default_features":false,"optional":false}])
        };
        let (_, hash) = historical_archive.as_ref().unwrap();
        let features = if mode == "historical_available" {
            serde_json::json!({"answer":[]})
        } else {
            serde_json::json!({"answer":["renamed/answer"]})
        };
        format!(
            "{}\n",
            serde_json::json!({"name":"fast","vers":"0.1.0","deps":dependencies,"cksum":hash,"features":features})
        )
    } else if mode == "historical" {
        format!(
            "{}\n",
            serde_json::json!({"name":"fast","vers":"0.1.0","deps":[{"name":"missing","req":"1","features":[],"default_features":true,"optional":false}],"cksum":"a".repeat(64),"features":{"answer":[]}})
        )
    } else {
        String::new()
    };
    let mut files = BTreeMap::from([
        (
            "/index/fa/st/fast".into(),
            format!("{entry}\n{rejected}\n{historical}").into_bytes(),
        ),
        (
            "/index/le/af/leaf".into(),
            format!("{leaf_entry}\n").into_bytes(),
        ),
        ("/crates/fast/1.0.0/download".into(), bytes),
        ("/crates/leaf/1.0.0/download".into(), leaf),
    ]);
    if mode == "backtrack" {
        let (archive, _) = historical_archive.unwrap();
        files.insert("/crates/fast/0.1.0/download".into(), archive);
        let (archive, hash) = package_archive(
            "legacy",
            "[package]\nname='legacy'\nversion='1.0.0'\nedition='2021'\n[features]\nanswer=[]\n",
            "pub fn value() -> u32 { 42 }\n",
        );
        files.insert("/index/le/ga/legacy".into(), format!("{}\n", serde_json::json!({"name":"legacy","vers":"1.0.0","deps":[],"cksum":hash,"features":{"answer":[]}})).into_bytes());
        files.insert("/crates/legacy/1.0.0/download".into(), archive);
    }
    // An archive a workspace package's libraries must compile without, which
    // the registry withholds until `fast` has compiled.
    let withheld = mode == "overlap" || mode == "demand" || mode == "demand_host";
    // An archive only tests read, which a build must not download.
    let test_only = mode == "dev" || mode == "dev_locked";
    let mut slow_checksum = None;
    if withheld || test_only || mode == "unused" || mode == "inactive" || mode == "single" {
        let (slow, checksum) = package_archive(
            "slow",
            "[package]\nname='slow'\nversion='1.0.0'\nedition='2021'\n",
            if !withheld && !test_only {
                "compile_error!(\"unrequested dependency was compiled\");\n"
            } else {
                "pub fn value() -> u32 { 0 }\n"
            },
        );
        let entry = serde_json::json!({"name":"slow", "vers":"1.0.0", "deps":[], "cksum":checksum, "features":{}, "yanked":false});
        files.insert(
            "/index/sl/ow/slow".into(),
            format!("{entry}\n").into_bytes(),
        );
        files.insert("/crates/slow/1.0.0/download".into(), slow);
        slow_checksum = Some(checksum);
    }
    let registry = Registry::with_held_archive(
        files,
        withheld.then(|| root.path().join(".struo/out/fast-1.0.0")),
    );
    let origin = (mode == "mirror").then(|| Registry::new(BTreeMap::new()));
    let home = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    write_file(
        tools.path(),
        "cargo",
        "#!/bin/sh\necho 'native Cargo selection forbidden' >&2\nexit 87\n",
    );
    std::fs::set_permissions(
        tools.path().join("cargo"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let annotation = if mode == "named" || mode == "mirror" || mode == "lock_source" {
        ",registry='internal'"
    } else {
        ""
    };
    write_file(
        root.path(),
        "Cargo.toml",
        &format!(
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={{version='1',features=['answer']{annotation}}}\n"
        ),
    );
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{}\", fast::value()); }\n",
    );
    if let Some(bound) = match mode {
        "artifact_tool" => Some("app"),
        "artifact_tool_registry" => Some("fast"),
        "artifact_tool_typo" => Some("fsat"),
        "artifact_tool_scriptless" => Some("other"),
        _ => None,
    } {
        // `other` is outside the requested binary's build, so only the
        // resolved graph can show it has no build script.
        let srcs = if mode == "artifact_tool_scriptless" {
            let manifest = std::fs::read_to_string(root.path().join("Cargo.toml")).unwrap();
            write_file(
                root.path(),
                "Cargo.toml",
                &format!("{manifest}[workspace]\nmembers=['other']\n"),
            );
            write_file(
                root.path(),
                "other/Cargo.toml",
                "[package]\nname='other'\nversion='1.0.0'\nedition='2021'\n",
            );
            write_file(root.path(), "other/src/lib.rs", "");
            r#""Cargo.toml", "other/Cargo.toml", ".cargo/config.toml""#
        } else {
            r#""Cargo.toml", ".cargo/config.toml""#
        };
        write_file(
            root.path(),
            "struo.star",
            &format!(
                r#"
load("artifact.star", "support_files")

modules(paths = ["artifact.star"])

cargo_workspace(
    name = "cargo",
    srcs = [{srcs}],
    bind = {{"{bound}": {{"ARTIFACT_ROOT": "support"}}}},
)

support_files(name = "support")
"#
            ),
        );
        write_file(
            root.path(),
            "artifact.star",
            r#"
def _impl(ctx):
    root = declare_output("root")
    write_path(root + "/proof", "from graph")
    return {"label_id": ctx["label"]["id"], "artifact_root": root, "default_output": root}
support_files = target_kind(providers = ["artifact"], verbs = [verb("build", ["default"])], impl = _impl)
"#,
        );
        write_file(
            root.path(),
            "build.rs",
            if mode == "artifact_tool" {
                ARTIFACT_BUILD_SCRIPT
            } else {
                "fn main() { assert!(std::env::var_os(\"ARTIFACT_ROOT\").is_none()); }\n"
            },
        );
    }
    if mode == "historical_available" || mode == "backtrack" {
        write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='>=0.1, <2',features=['answer']}\n");
    }
    if mode == "demand" {
        write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',features=['answer']}\nslow='1'\n");
    }
    if mode == "demand_host" {
        write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',features=['answer']}\nslow='1'\n[build-dependencies]\nleaf={version='1',features=['answer']}\n");
        write_file(
            root.path(),
            "build.rs",
            "fn main() { assert_eq!(leaf::value(), 42); }\n",
        );
    }
    if mode == "overlap" || mode == "single" {
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[workspace]\nmembers=['other']\n[dependencies]\nfast={version='1',features=['answer']}\n",
        );
        write_file(
            root.path(),
            "other/Cargo.toml",
            "[package]\nname='other'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nslow='1'\n",
        );
        write_file(
            root.path(),
            "other/src/lib.rs",
            "pub fn value() -> u32 { slow::value() }\n",
        );
    }
    if mode == "dev" || mode == "dev_locked" {
        write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',features=['answer']}\n[dev-dependencies]\nslow='1'\n[build-dependencies]\nleaf='1'\n");
        // A build-dependency compiles for the host, which leaves no early
        // boundary for `fast`: only its consumer's lowering can define it.
        write_file(root.path(), "build.rs", "fn main() {}\n");
        write_file(
            root.path(),
            "tests/slow.rs",
            "#[test] fn slow() { assert_eq!(slow::value(), 0); }\n",
        );
    }
    if mode == "unified" {
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[workspace]\nmembers=['other']\n[features]\nextra=[]\n[dependencies]\nfast={version='1',features=['answer']}\n[[test]]\nname='enabled'\npath='tests/enabled.rs'\nrequired-features=['extra']\n",
        );
        write_file(
            root.path(),
            "src/lib.rs",
            "pub fn value() -> u32 { fast::value() }\n",
        );
        write_file(
            root.path(),
            "tests/enabled.rs",
            "#[test] fn enabled() { assert_eq!(app::value(), 42); }\n",
        );
        write_file(
            root.path(),
            "other/Cargo.toml",
            "[package]\nname='other'\nversion='1.0.0'\nedition='2021'\n[dependencies]\napp={path='..',features=['extra']}\n",
        );
        write_file(
            root.path(),
            "other/src/lib.rs",
            "pub fn value() -> u32 { app::value() }\n",
        );
    }
    if mode == "unused" {
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',features=['answer']}\nslow={version='1',optional=true}\n",
        );
    }
    if mode == "inactive" {
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',features=['answer']}\n[target.'cfg(target_os = \"none\")'.dependencies]\nslow='1'\n",
        );
        // A mapping for a package this platform does not compile is skipped.
        write_file(
            root.path(),
            "struo.star",
            r#"cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", ".cargo/config.toml"],
    build_script_sources = {"slow@1.0.0": {"../fast/src/lib.rs": "fast@1.0.0/src/lib.rs"}},
)
"#,
        );
    }
    if mode == "path" {
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nhelper={path='helper'}\nfast={version='1',features=['answer']}\n",
        );
        write_file(
            root.path(),
            "helper/Cargo.toml",
            "[package]\nname='helper'\nversion='1.0.0'\nedition='2021'\n",
        );
        write_file(
            root.path(),
            "helper/src/lib.rs",
            "pub fn identity(value: u32) -> u32 { value }\n",
        );
        write_file(
            root.path(),
            "src/main.rs",
            "fn main() { println!(\"{}\", helper::identity(fast::value())); }\n",
        );
    }
    if mode == "host" {
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[workspace]\nmembers=['helper']\n[dependencies]\nfast={version='1',features=['answer']}\n[build-dependencies]\nhelper={path='helper'}\nfast={version='1',features=['answer']}\n",
        );
        write_file(
            root.path(),
            "helper/Cargo.toml",
            "[package]\nname='helper'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',features=['answer']}\n",
        );
        write_file(
            root.path(),
            "helper/src/lib.rs",
            "pub fn consume(_: fast::Token) {}\n",
        );
        write_file(
            root.path(),
            "build.rs",
            "fn main() { helper::consume(fast::Token); }\n",
        );
    }
    if mode == "patch" {
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',features=['answer']}\n[patch.crates-io]\nleaf={path='patched/leaf'}\n",
        );
        write_file(
            root.path(),
            "patched/leaf/Cargo.toml",
            "[package]\nname='leaf'\nversion='1.0.1'\nedition='2021'\n[features]\nanswer=[]\n",
        );
        write_file(
            root.path(),
            "patched/leaf/src/lib.rs",
            "#[cfg(feature=\"answer\")] pub fn value() -> u32 { 42 }\n",
        );
    }
    if mode == "host_features" {
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',features=['answer']}\n[build-dependencies]\nfast={version='1',features=['host-api']}\n",
        );
        write_file(root.path(), "build.rs", "fn main() { fast::host_api(); }\n");
    }
    if mode == "member_host_features" {
        write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[workspace]\nmembers=['helper']\nresolver='2'\n[dependencies]\nfast={version='1',features=['answer']}\nhelper={path='helper',features=['target-api']}\n[build-dependencies]\nhelper={path='helper',features=['host-api']}\n");
        write_file(root.path(), "helper/Cargo.toml", "[package]\nname='helper'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',default-features=false}\n[features]\ntarget-api=['fast/answer']\nhost-api=['fast/host-api']\n");
        write_file(root.path(), "helper/src/lib.rs", "#[cfg(all(feature=\"host-api\", feature=\"target-api\"))] compile_error!(\"host and target features were merged\");\n#[cfg(feature=\"host-api\")] pub fn host_api() { fast::host_api(); }\n#[cfg(feature=\"target-api\")] pub fn target_api() -> u32 { fast::value() }\n");
        write_file(
            root.path(),
            "build.rs",
            "fn main() { helper::host_api(); }\n",
        );
        write_file(root.path(), "src/main.rs", "fn main() { assert_eq!(helper::target_api(), fast::value()); println!(\"{}\", helper::target_api()); }\n");
    }
    let configuration = if mode == "mirror" {
        let origin = &origin.as_ref().unwrap().url;
        format!(
            "[registries.internal]\nindex='sparse+{origin}/index/'\n[source.internal]\nregistry='sparse+{origin}/index/'\nreplace-with='fixture'\n[source.fixture]\nregistry='sparse+{}/index/'\n",
            registry.url
        )
    } else if mode == "named" {
        format!(
            "[registries.internal]\nindex='sparse+{}/index/'\n",
            registry.url
        )
    } else {
        format!(
            "[source.crates-io]\nreplace-with='fixture'\n[source.fixture]\nregistry='sparse+{}/index/'\n",
            registry.url
        )
    };
    write_file(root.path(), ".cargo/config.toml", &configuration);
    if mode == "member_host_features" {
        let native = Command::new("cargo")
            .current_dir(root.path())
            .args(["build", "--bin", "app"])
            .env("CARGO_HOME", home.path().join("native"))
            .env("CARGO_TARGET_DIR", home.path().join("native-target"))
            .output()
            .unwrap();
        success(&native);
        let output = Command::new(home.path().join("native-target/debug/app"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(output.stdout, b"42\n");
        std::fs::remove_file(root.path().join("Cargo.lock")).unwrap();
        let manifest = std::fs::read_to_string(root.path().join("helper/Cargo.toml")).unwrap();
        write_file(
            root.path(),
            "helper/Cargo.toml",
            &format!("{manifest}\n[lib]\ncrate-type=['rlib','cdylib']\n"),
        );
    }
    if mode == "target" {
        let rustc = Command::new("rustc")
            .args(["--version", "--verbose"])
            .output()
            .unwrap();
        success(&rustc);
        let version = String::from_utf8(rustc.stdout).unwrap();
        let host = version
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .unwrap();
        write_file(
            root.path(),
            "struo.star",
            &format!(
                "cargo_workspace(name = 'cargo', srcs = ['Cargo.toml', '.cargo/config.toml'], target = '{host}')\n"
            ),
        );
    }
    let locked = format!(
        "version=4\n[[package]]\nname='app'\nversion='1.0.0'\ndependencies=['fast']\n[[package]]\nname='fast'\nversion='1.0.0'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{}'\ndependencies=['leaf']\n[[package]]\nname='leaf'\nversion='1.0.0'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{leaf_checksum}'\n",
        if mode == "locked" || mode == "lock_update" {
            checksum.clone()
        } else {
            "0".repeat(64)
        }
    );
    if mode == "checksum" || mode == "locked" || mode == "lock_update" {
        write_file(root.path(), "Cargo.lock", &locked);
    }
    let locked = if mode == "dev_locked" {
        let locked = format!(
            "version=4\n[[package]]\nname='app'\nversion='1.0.0'\ndependencies=['fast','leaf','slow']\n[[package]]\nname='fast'\nversion='1.0.0'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{checksum}'\ndependencies=['leaf']\n[[package]]\nname='leaf'\nversion='1.0.0'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{leaf_checksum}'\n[[package]]\nname='slow'\nversion='1.0.0'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{}'\n",
            slow_checksum.as_ref().unwrap()
        );
        write_file(root.path(), "Cargo.lock", &locked);
        locked
    } else {
        locked
    };
    let path = format!(
        "{}:{}",
        tools.path().display(),
        std::env::var("PATH").unwrap()
    );
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json", "--cpu-limit", "2"])
            .args(args)
            .env("PATH", &path)
            .env("CARGO", tools.path().join("cargo"))
            .env("CARGO_HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap()
    };
    if mode == "lock_source" {
        write_file(
            root.path(),
            "struo.star",
            r#"cargo_lockfile(
    name = "lock",
    srcs = ["**/Cargo.toml"],
)
"#,
        );
        for selector in [
            "local-registry='vendor'",
            "git='https://example.invalid/vendor'",
        ] {
            write_file(root.path(), ".cargo/config.toml", &format!("[registries.internal]\nindex='sparse+{0}/index/'\n[source.internal]\nregistry='sparse+{0}/index/'\nreplace-with='vendored'\n[source.vendored]\n{selector}\n", registry.url));
            let rejected = invoke(&["build", "lock"]);
            assert!(
                !rejected.status.success(),
                "ignored source replacement: {selector}"
            );
            assert!(
                String::from_utf8_lossy(&rejected.stderr)
                    .contains("unsupported Cargo source replacement"),
                "{}",
                String::from_utf8_lossy(&rejected.stderr)
            );
            assert!(registry.requests.lock().unwrap().is_empty());
            assert!(!root.path().join("Cargo.lock").exists());
        }
        return;
    }
    if mode == "lock_update" {
        write_file(
            root.path(),
            "struo.star",
            r#"cargo_lockfile(
    name = "lock",
    srcs = ["**/Cargo.toml"],
)
"#,
        );
        success(&invoke(&["build", "lock"]));
        let output = root.path().join(".struo/out/lock_proposal/Cargo.lock");
        assert_eq!(std::fs::read_to_string(&output).unwrap(), locked);
        let native = |args: &[&str]| {
            Command::new("cargo")
                .current_dir(root.path())
                .args(args)
                .env("CARGO_HOME", home.path())
                .output()
                .unwrap()
        };
        success(&native(&["metadata", "--locked", "--format-version", "1"]));
        write_file(
            root.path(),
            "struo.star",
            r#"cargo_lockfile(
    name = "lock",
    srcs = ["**/Cargo.toml"],
    update = "all",
)
"#,
        );
        success(&invoke(&["build", "lock"]));
        assert_eq!(
            std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap(),
            locked
        );
        let proposed = std::fs::read_to_string(output).unwrap();
        let proposed: toml::Value = toml::from_str(&proposed).unwrap();
        assert_eq!(proposed["package"].as_array().unwrap().len(), 2);
        assert_eq!(proposed["package"][1]["version"].as_str(), Some("1.1.0"));
        success(&native(&["update"]));
        let native = std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap();
        assert_eq!(proposed, toml::from_str::<toml::Value>(&native).unwrap());
        return;
    }
    if mode == "lock" || mode == "lock_patch" {
        write_file(
            root.path(),
            "struo.star",
            r#"cargo_lockfile(
    name = "lock",
    srcs = ["**/Cargo.toml"],
)
"#,
        );
        if mode == "lock_patch" {
            write_file(root.path(), "Cargo.toml", "[workspace]\nmembers=['app']\nresolver='2'\n[patch.crates-io]\nfast={path='patched'}\n");
            write_file(
                root.path(),
                "app/Cargo.toml",
                "[package]\nname='app'\nversion='1.0.0'\n[dependencies]\nfast='1'\n",
            );
            write_file(root.path(), "app/src/lib.rs", "pub fn answer() {}\n");
            write_file(
                root.path(),
                "patched/Cargo.toml",
                "[package]\nname='fast'\nversion='1.0.0'\n",
            );
            write_file(root.path(), "patched/src/lib.rs", "pub fn answer() {}\n");
            let rejected = invoke(&["build", "lock"]);
            assert!(!rejected.status.success(), "virtual root patch was ignored");
            assert!(
                String::from_utf8_lossy(&rejected.stderr).contains("patch/replace"),
                "{}",
                String::from_utf8_lossy(&rejected.stderr)
            );
            assert!(registry.requests.lock().unwrap().is_empty());
            return;
        }
        success(&invoke(&["build", "lock"]));
        assert!(!root.path().join("Cargo.lock").exists());
        assert!(registry
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|path| !path.starts_with("/crates/")));
        let output = ".struo/out/lock_proposal";
        let proposal_path = format!("{output}/proposal.json");
        let proposal: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.path().join(&proposal_path)).unwrap())
                .unwrap();
        assert_eq!(proposal["updates"][0]["expected"]["kind"], "absent");
        let lock_text =
            std::fs::read_to_string(root.path().join(output).join("Cargo.lock")).unwrap();
        let lock: toml::Value = toml::from_str(&lock_text).unwrap();
        let packages = lock["package"].as_array().unwrap();
        assert_eq!(packages.len(), 3);
        assert_eq!(packages[1]["name"].as_str(), Some("fast"));
        assert_eq!(packages[1]["checksum"].as_str(), Some(checksum.as_str()));
        assert_eq!(
            packages[2]["checksum"].as_str(),
            Some(leaf_checksum.as_str())
        );
        let apply = || {
            invoke(&[
                "edit",
                "sources",
                "--file",
                &proposal_path,
                "--outputs",
                output,
            ])
        };
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='changed'\nversion='1.0.0'\n",
        );
        let rejected = apply();
        assert!(
            !rejected.status.success(),
            "stale manifest proposal applied"
        );
        assert!(!root.path().join("Cargo.lock").exists());
        write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={version='1',features=['answer']}\n");
        write_file(
            root.path(),
            ".cargo/config",
            "# newly preferred configuration\n",
        );
        assert!(
            !apply().status.success(),
            "new preferred config was ignored"
        );
        std::fs::remove_file(root.path().join(".cargo/config")).unwrap();
        success(&invoke(&[
            "edit",
            "sources",
            "--file",
            &proposal_path,
            "--outputs",
            output,
            "--check",
        ]));
        assert!(!root.path().join("Cargo.lock").exists());
        success(&apply());
        assert_eq!(
            std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap(),
            lock_text
        );
        let native = Command::new("cargo")
            .current_dir(root.path())
            .args(["metadata", "--locked", "--format-version", "1"])
            .env("CARGO_HOME", home.path())
            .output()
            .unwrap();
        success(&native);
        assert_eq!(
            std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap(),
            lock_text,
            "native Cargo rewrote the proposal"
        );
        success(&invoke(&["build", "lock"]));
        assert_eq!(
            std::fs::read_to_string(root.path().join(output).join("Cargo.lock")).unwrap(),
            lock_text
        );
        let retained: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.path().join(&proposal_path)).unwrap())
                .unwrap();
        assert_eq!(retained["updates"][0]["expected"]["kind"], "sha256");
        return;
    }
    if mode == "unused" {
        let cold = invoke(&["query", "target", "cargo_app_bin_app"]);
        assert!(!cold.status.success());
        assert!(String::from_utf8_lossy(&cold.stderr).contains("deferred_graph_incomplete"));
        assert!(
            registry.requests.lock().unwrap().is_empty(),
            "cold read-only query acquired dependencies"
        );
    }
    if let Some(expected) = match mode {
        "artifact_tool_typo" => Some(["`fsat`", "fast"]),
        "artifact_tool_scriptless" => Some(["`other`", "no build script"]),
        _ => None,
    } {
        let rejected = invoke(&["build", "cargo_app_bin_app"]);
        let stderr = String::from_utf8_lossy(&rejected.stderr);
        assert!(!rejected.status.success(), "accepted an invalid binding");
        assert!(
            stderr.contains("cargo.bind") && expected.iter().all(|text| stderr.contains(text)),
            "{stderr}"
        );
        return;
    }
    let built = invoke(&[
        "build",
        if mode == "overlap" || mode == "unified" {
            "cargo"
        } else {
            "cargo_app_bin_app"
        },
    ]);
    if mode == "checksum" {
        assert!(
            !built.status.success(),
            "accepted a replacement archive that disagrees with Cargo.lock"
        );
        assert!(
            String::from_utf8_lossy(&built.stderr).contains("checksum"),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap(),
            locked
        );
        return;
    }
    success(&built);
    if withheld {
        assert!(
            registry.released_after_compile.load(Ordering::SeqCst),
            "fast did not compile while the slow archive was withheld"
        );
    }
    if test_only {
        let slow = |registry: &Registry| {
            registry
                .requests
                .lock()
                .unwrap()
                .iter()
                .any(|path| path == "/crates/slow/1.0.0/download")
        };
        assert!(!slow(&registry), "the build downloaded a test-only archive");
        let query = invoke(&["query", "target", "cargo_app_bin_app"]);
        assert!(!query.status.success());
        assert!(String::from_utf8_lossy(&query.stderr).contains("deferred_graph_incomplete"));
        success(&invoke(&["test", "cargo_app_test_slow"]));
        assert!(slow(&registry), "the test did not acquire its archive");
    }
    let binary = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&binary);
    assert_eq!(String::from_utf8(binary.stdout).unwrap().trim(), "42");
    if let Some(origin) = origin {
        assert!(
            origin.requests.lock().unwrap().is_empty(),
            "contacted a replaced registry origin"
        );
    }
    assert!(
        !registry
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|path| path == "/index/un/ne/unneeded" || path == "/index/mi/ss/missing"),
        "queried dependencies of an unselectable candidate"
    );
    if mode == "patch" {
        assert!(
            !registry
                .requests
                .lock()
                .unwrap()
                .iter()
                .any(|path| path == "/crates/leaf/1.0.0/download"),
            "downloaded the registry release that [patch] replaces"
        );
    }
    if mode == "historical_available" {
        assert!(
            unused_registry
                .as_ref()
                .unwrap()
                .requests
                .lock()
                .unwrap()
                .is_empty(),
            "contacted an unselected historical source"
        );
    }
    if mode == "locked" {
        assert_eq!(
            std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap(),
            locked
        );
        assert!(unused_registry
            .as_ref()
            .unwrap()
            .requests
            .lock()
            .unwrap()
            .is_empty());
    } else if mode == "dev_locked" {
        assert_eq!(
            std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap(),
            locked
        );
    } else {
        assert!(!root.path().join("Cargo.lock").exists());
    }
    drop(registry);
    success(&invoke(&["query", "target", "cargo_app_bin_app"]));
    if mode == "unified" {
        success(&invoke(&["query", "target", "cargo_app_test_enabled"]));
        let affected = invoke(&[
            "query",
            "affected-tests",
            "--changed-path",
            "tests/enabled.rs",
        ]);
        success(&affected);
        let tests: serde_json::Value = serde_json::from_slice(&affected.stdout).unwrap();
        assert!(
            tests
                .as_array()
                .unwrap()
                .iter()
                .any(|test| test["id"] == "cargo_app_test_enabled"),
            "{tests}"
        );
    }
    if mode == "overlap" {
        write_file(
            root.path(),
            "src/main.rs",
            "fn main() { println!(\"{}\", fast::value()); }\n// changed consumer source\n",
        );
    }
    let affected = invoke(&["query", "affected-tests", "--changed-path", "src/main.rs"]);
    if mode == "single" {
        // Building a single member in a multi-member workspace settles only its
        // scoped selection, so workspace-wide affected-tests stays incomplete
        // until the full workspace is built while target-scoped queries and
        // single-member builds replay offline.
        assert!(!affected.status.success());
        assert!(String::from_utf8_lossy(&affected.stderr).contains("deferred_graph_incomplete"));
    } else {
        success(&affected);
        let affected: serde_json::Value = serde_json::from_slice(&affected.stdout).unwrap();
        assert!(
            affected
                .as_array()
                .unwrap()
                .iter()
                .any(|test| test["id"] == "cargo_app_bin_app_unit_tests"),
            "{affected}"
        );
    }
    std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
    success(&invoke(&["build", "cargo_app_bin_app"]));
    let binary = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&binary);
    assert_eq!(String::from_utf8(binary.stdout).unwrap().trim(), "42");
    if mode == "locked" || mode == "dev_locked" {
        assert_eq!(
            std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap(),
            locked
        );
    } else {
        assert!(!root.path().join("Cargo.lock").exists());
    }
}
