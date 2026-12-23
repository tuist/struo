use super::git_sources::{commit, git};
use super::*;

fn invoke(root: &std::path::Path, home: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root)
        .args(["--format", "json", "--cpu-limit", "2"])
        .args(args)
        .env("CARGO", home.join("native-cargo-must-not-run"))
        .env("CARGO_HOME", home.join("cargo"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap()
}

fn package(files: &mut BTreeMap<String, Vec<u8>>, name: &str, version: &str, compat: bool) {
    let (archive, checksum) = package_archive(
        name,
        &format!(
            "[package]\nname='{name}'\nversion='{version}'\nedition='2021'\n[features]\n{}",
            if compat { "compat=[]\n" } else { "" }
        ),
        "pub fn value() -> u8 { 42 }\n",
    );
    files.insert(format!("/crates/{name}/{version}/download"), archive);
    let path = match name.len() {
        1 => format!("1/{name}"),
        2 => format!("2/{name}"),
        3 => format!("3/{}/{name}", &name[..1]),
        _ => format!("{}/{}/{name}", &name[..2], &name[2..4]),
    };
    files.entry(format!("/index/{path}")).or_default().extend_from_slice(
        format!("{}\n", serde_json::json!({"name":name,"vers":version,"deps":[],"cksum":checksum,"features":if compat { serde_json::json!({"compat":[]}) } else { serde_json::json!({}) },"yanked":false})).as_bytes(),
    );
}

#[test]
fn cargo_resolves_a_sparse_index_larger_than_the_normalization_budget() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (archive, checksum) = package_archive(
        "leaf",
        "[package]\nname='leaf'\nversion='1.0.0'\nedition='2021'\n[features]\napi=[]\n",
        "#[cfg(feature = \"api\")] pub fn value() -> u8 { 42 }\n",
    );
    let mut index = Vec::new();
    let features = (0..16)
        .map(|n| (format!("BrowserApiFeature{n:02}"), vec!["ApiBase"]))
        .chain([("ApiBase".to_owned(), vec![])])
        .collect::<BTreeMap<_, _>>();
    let future_field = "x".repeat(530 * 1024);
    for patch in 0..44 {
        let entry = serde_json::json!({
            "name": "leaf", "vers": format!("0.1.{patch}"), "deps": [],
            "cksum": "a".repeat(64), "features": features,
            "future_field": if patch < 4 { &future_field } else { "" },
        });
        writeln!(index, "{entry}").unwrap();
    }
    let current = serde_json::json!({"name": "leaf", "vers": "1.0.0", "deps": [], "cksum": checksum, "features": {"api": []}});
    writeln!(index, "{current}").unwrap();
    let registry = Registry::new(BTreeMap::from([
        ("/index/le/af/leaf".to_owned(), index),
        ("/crates/leaf/1.0.0/download".to_owned(), archive),
    ]));
    write_file(
        root.path(),
        ".cargo/config.toml",
        &format!(
            "[registries.fixture]\nindex='sparse+{}/index/'\n",
            registry.url
        ),
    );
    write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nleaf={version='1',features=['api'],registry='fixture'}\n");
    write_file(
        root.path(),
        "src/lib.rs",
        "pub fn value() -> u8 { leaf::value() }\n",
    );
    success(&invoke(root.path(), home.path(), &["build"]));
    assert!(registry
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|path| path == "/crates/leaf/1.0.0/download"));
}

#[test]
#[allow(clippy::too_many_lines)]
fn cargo_lock_matching_distinguishes_identical_packages_from_different_sources() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut files = BTreeMap::new();
    package(&mut files, "added", "1.0.0", false);
    let a = Registry::new(files.clone());
    package(&mut files, "common", "1.9.0", false);
    package(&mut files, "common", "1.2.0", true);
    let b = Registry::new(files);
    write_file(
        root.path(),
        ".cargo/config.toml",
        &format!(
            "[registries.a]\nindex='sparse+{}/index/'\n[registries.b]\nindex='sparse+{}/index/'\n",
            a.url, b.url
        ),
    );
    let manifest = "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nold={package='added',version='1',registry='a'}\ncommon={version='=1.9.0',registry='b'}\n";
    write_file(root.path(), "Cargo.toml", manifest);
    write_file(root.path(), "src/lib.rs", "");
    let native = || {
        let output = Command::new("cargo")
            .current_dir(root.path())
            .arg("fetch")
            .env("CARGO_HOME", home.path().join("native"))
            .env("CARGO_TERM_COLOR", "never")
            .output()
            .unwrap();
        println!(
            "$ CARGO_HOME={}/native cargo fetch (cwd={})\nstatus: {}\nstdout: {}\nstderr: {}",
            home.path().display(),
            root.path().display(),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };
    success(&native());
    let previous = std::fs::read(root.path().join("Cargo.lock")).unwrap();
    write_file(
        root.path(),
        "Cargo.toml",
        &format!(
            "{}new={{package='added',version='1',registry='b'}}\n",
            manifest.replace("version='=1.9.0'", "version='1',features=['compat']")
        ),
    );
    let native_rejected = native();
    assert!(!native_rejected.status.success());
    assert!(String::from_utf8_lossy(&native_rejected.stderr).contains("locked to 1.9.0"));
    assert!(String::from_utf8_lossy(&native_rejected.stderr).contains("compat"));
    write_file(
        root.path(),
        "struo.star",
        r#"cargo_lockfile(
    name = "lock",
    srcs = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml"],
)
"#,
    );
    let rejected = invoke(root.path(), home.path(), &["build", "lock"]);
    println!(
        "$ struo --format json build lock\nstatus: {}\nstdout: {}\nstderr: {}",
        rejected.status,
        String::from_utf8_lossy(&rejected.stdout),
        String::from_utf8_lossy(&rejected.stderr)
    );
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("common"));
    assert_eq!(
        std::fs::read(root.path().join("Cargo.lock")).unwrap(),
        previous
    );
    let changed = std::fs::read_to_string(root.path().join("Cargo.toml"))
        .unwrap()
        .replace(",features=['compat']", "");
    write_file(root.path(), "Cargo.toml", &changed);
    success(&native());
    let expected: toml::Value =
        toml::from_str(&std::fs::read_to_string(root.path().join("Cargo.lock")).unwrap()).unwrap();
    let selected = |lock: &toml::Value| {
        lock["package"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"].as_str() == Some("common"))
            .unwrap()["version"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(selected(&expected), "1.9.0");
    std::fs::write(root.path().join("Cargo.lock"), &previous).unwrap();
    success(&invoke(root.path(), home.path(), &["build", "lock"]));
    let proposed: toml::Value = toml::from_str(
        &std::fs::read_to_string(root.path().join(".struo/out/lock_proposal/Cargo.lock")).unwrap(),
    )
    .unwrap();
    assert_eq!(selected(&proposed), selected(&expected));
    let sources = |lock: &toml::Value| {
        let mut sources = lock["package"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"].as_str() == Some("added"))
            .map(|p| p["source"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        sources.sort_unstable();
        sources
    };
    assert_eq!(sources(&proposed).len(), 2);
    assert_ne!(sources(&proposed)[0], sources(&proposed)[1]);
    assert_eq!(sources(&proposed), sources(&expected));
    assert_eq!(
        std::fs::read(root.path().join("Cargo.lock")).unwrap(),
        previous
    );
}

#[test]
fn cargo_workspace_metadata_refresh_reobserves_an_unchanged_origin() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let registry = Registry::new(BTreeMap::new());
    write_file(root.path(), "Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nlate={version='1',registry='internal'}\n");
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{}\", late::value()); }",
    );
    write_file(
        root.path(),
        ".cargo/config.toml",
        &format!(
            "[registries.internal]\nindex='sparse+{}/index/'\n",
            registry.url
        ),
    );
    let seed = "cargo_workspace(name = 'cargo', srcs = ['Cargo.toml', '.cargo/config.toml'])\n";
    write_file(root.path(), "struo.star", seed);
    let missing = invoke(root.path(), home.path(), &["build", "cargo_app_bin_app"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("late"));
    let observations = registry.requests.lock().unwrap().len();
    assert!(registry
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|p| p == "/index/la/te/late"));
    package(&mut registry.files.lock().unwrap(), "late", "1.0.0", false);
    let retained = invoke(root.path(), home.path(), &["build", "cargo_app_bin_app"]);
    assert!(!retained.status.success());
    assert_eq!(registry.requests.lock().unwrap().len(), observations);
    write_file(
        root.path(),
        "struo.star",
        &seed.replace(
            "name = 'cargo'",
            "name = 'cargo', metadata_refresh = 'fresh-v2'",
        ),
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
    assert_eq!(output.stdout, b"42\n");
    assert!(!root.path().join("Cargo.lock").exists());
    let fresh = registry.requests.lock().unwrap().len();
    assert!(fresh > observations);
    success(&invoke(
        root.path(),
        home.path(),
        &["build", "cargo_app_bin_app"],
    ));
    assert_eq!(registry.requests.lock().unwrap().len(), fresh);
    for invalid in ["42", "''", "'   '"] {
        write_file(
            root.path(),
            "struo.star",
            &seed.replace(
                "name = 'cargo'",
                &format!("name = 'cargo', metadata_refresh = {invalid}"),
            ),
        );
        let rejected = invoke(root.path(), home.path(), &["build", "cargo_app_bin_app"]);
        assert!(!rejected.status.success(), "accepted {invalid}");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains("metadata_refresh"),
            "{}",
            String::from_utf8_lossy(&rejected.stderr)
        );
        assert_eq!(registry.requests.lock().unwrap().len(), fresh);
    }
}

#[test]
fn cargo_workspace_metadata_refresh_reobserves_a_moving_git_branch() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let repository = tempfile::tempdir().unwrap();
    write_file(
        repository.path(),
        "Cargo.toml",
        "[package]\nname='fast'\nversion='1.0.0'\nedition='2021'\n",
    );
    write_file(
        repository.path(),
        "src/lib.rs",
        "pub fn value() -> u8 { 41 }\n",
    );
    let original = commit(repository.path());
    git(repository.path(), &["branch", "-M", "main"]);
    write_file(root.path(), "Cargo.toml", &format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={{git='file://{}',branch='main'}}\n", repository.path().display()));
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{}\", fast::value()); }\n",
    );
    let seed = "cargo_workspace(name = 'cargo', srcs = ['Cargo.toml'])\n";
    write_file(root.path(), "struo.star", seed);
    for (step, expected) in [b"41\n", b"41\n", b"42\n", b"42\n"].into_iter().enumerate() {
        match step {
            1 => {
                write_file(
                    repository.path(),
                    "src/lib.rs",
                    "pub fn value() -> u8 { 42 }\n",
                );
                assert_ne!(commit(repository.path()), original);
            }
            2 => write_file(
                root.path(),
                "struo.star",
                &seed.replace(
                    "name = 'cargo'",
                    "name = 'cargo', metadata_refresh = 'fresh-v2'",
                ),
            ),
            3 => std::fs::remove_dir_all(repository.path()).unwrap(),
            _ => {}
        }
        success(&invoke(
            root.path(),
            home.path(),
            &["build", "cargo_app_bin_app"],
        ));
        let output = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(output.stdout, expected, "step={step}");
        assert!(!root.path().join("Cargo.lock").exists());
    }
}

#[test]
fn cargo_deferred_configuration_changes_rebuild_retained_dependencies() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let repository = tempfile::tempdir().unwrap();
    write_file(
        repository.path(),
        "Cargo.toml",
        "[package]\nname='fast'\nversion='1.0.0'\nedition='2021'\n",
    );
    write_file(
        repository.path(),
        "src/lib.rs",
        "pub fn value() -> (&'static str, bool) { (env!(\"GRAPH_CONFIG_VALUE\"), cfg!(first)) }\n",
    );
    let revision = commit(repository.path());
    write_file(root.path(), "Cargo.toml", &format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast={{git='file://{}',rev='{revision}'}}\n", repository.path().display()));
    write_file(
        root.path(),
        "src/main.rs",
        "fn main() { println!(\"{:?}\", fast::value()); }\n",
    );
    for (value, flag, expected) in [
        ("one", "first", b"(\"one\", true)\n".as_slice()),
        ("two", "second", b"(\"two\", false)\n".as_slice()),
    ] {
        write_file(root.path(), ".cargo/config.toml", &format!("[build]\nrustflags=['--cfg','seed']\n[target.'cfg(seed)']\nrustflags=['--cfg','seed','--cfg','{flag}']\n[env]\nGRAPH_CONFIG_VALUE='{value}'\n"));
        success(&invoke(
            root.path(),
            home.path(),
            &["build", "cargo_app_bin_app"],
        ));
        let output = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(output.stdout, expected);
        success(&invoke(
            root.path(),
            home.path(),
            &["query", "target", "cargo_app_bin_app"],
        ));
        if repository.path().exists() {
            std::fs::remove_dir_all(repository.path()).unwrap();
        }
    }
    let response = home.path().join("flags.rsp");
    std::fs::write(&response, "--cfg\nseed\n").unwrap();
    let opaque = format!("['@{}']", response.display());
    for (initial, selected) in [
        (opaque.as_str(), "['--cfg','first']"),
        ("['--cfg','seed']", opaque.as_str()),
    ] {
        write_file(root.path(), ".cargo/config.toml", &format!("[build]\nrustflags={initial}\n[target.'cfg(seed)']\nrustflags={selected}\n[env]\nGRAPH_CONFIG_VALUE='opaque'\n"));
        let rejected = invoke(root.path(), home.path(), &["build", "cargo_app_bin_app"]);
        assert!(!rejected.status.success(), "cached an opaque cfg probe");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains("cargo.rustflags_response_file"),
            "{}",
            String::from_utf8_lossy(&rejected.stderr)
        );
    }
    assert!(!root.path().join("Cargo.lock").exists());
}

// Shaped like tokio-rs/tracing: member `lib` reaches the registry procedural
// macro `derive` through `wrap`, and the member procedural macro `attrs`
// reaches `lib` through its development dependencies. `derive` enables `full`
// on `base`, which `attrs` links without it. Only the archive says `derive` is
// a procedural macro, so every lowering must agree with the plan on which
// packages compile again for tests.
#[test]
fn cargo_registry_procedural_macros_keep_development_variants_consistent() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut files = BTreeMap::new();
    let mut publish = |name: &str,
                       manifest: &str,
                       source: &str,
                       deps: serde_json::Value,
                       features: serde_json::Value| {
        let (archive, checksum) = package_archive(name, manifest, source);
        files.insert(format!("/crates/{name}/1.0.0/download"), archive);
        files.insert(
            format!("/index/{}/{}/{name}", &name[..2], &name[2..4]),
            format!("{}\n", serde_json::json!({"name":name,"vers":"1.0.0","deps":deps,"cksum":checksum,"features":features,"yanked":false})).into_bytes(),
        );
    };
    publish(
        "base",
        "[package]\nname='base'\nversion='1.0.0'\nedition='2021'\n[features]\nfull=[]\n",
        "pub fn value() -> u8 { 42 }\n",
        serde_json::json!([]),
        serde_json::json!({"full": []}),
    );
    publish(
        "derive",
        "[package]\nname='derive'\nversion='1.0.0'\nedition='2021'\n[lib]\nproc-macro=true\n[dependencies]\nbase={version='1',features=['full']}\n",
        "extern crate proc_macro;\n#[proc_macro]\npub fn noop(_: proc_macro::TokenStream) -> proc_macro::TokenStream { let _ = base::value(); proc_macro::TokenStream::new() }\n",
        serde_json::json!([{"name":"base","req":"^1","features":["full"],"default_features":true,"optional":false,"target":null,"kind":"normal","registry":null}]),
        serde_json::json!({}),
    );
    publish(
        "wrap",
        "[package]\nname='wrap'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nderive='1'\n",
        "pub use derive::noop;\n",
        serde_json::json!([{"name":"derive","req":"^1","features":[],"default_features":true,"optional":false,"target":null,"kind":"normal","registry":null}]),
        serde_json::json!({}),
    );
    let registry = Registry::new(files);
    write_file(
        root.path(),
        ".cargo/config.toml",
        &format!(
            "[source.crates-io]\nreplace-with='fixture'\n[source.fixture]\nregistry='sparse+{}/index/'\n",
            registry.url
        ),
    );
    write_file(
        root.path(),
        "Cargo.toml",
        "[workspace]\nmembers=['attrs','lib']\nresolver='2'\n",
    );
    write_file(root.path(), "attrs/Cargo.toml", "[package]\nname='attrs'\nversion='1.0.0'\nedition='2021'\n[lib]\nproc-macro=true\n[dependencies]\nbase='1'\n[dev-dependencies]\nlib={path='../lib'}\n");
    write_file(
        root.path(),
        "attrs/src/lib.rs",
        "extern crate proc_macro;\n#[proc_macro_attribute]\npub fn mark(_: proc_macro::TokenStream, item: proc_macro::TokenStream) -> proc_macro::TokenStream { let _ = base::value(); item }\n",
    );
    write_file(
        root.path(),
        "lib/Cargo.toml",
        "[package]\nname='lib'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nwrap='1'\n",
    );
    write_file(root.path(), "lib/src/lib.rs", "wrap::noop!();\n");
    success(&invoke(root.path(), home.path(), &["build", "cargo"]));
    success(&invoke(
        root.path(),
        home.path(),
        &["build", "cargo_attrs_unit_tests"],
    ));
}
