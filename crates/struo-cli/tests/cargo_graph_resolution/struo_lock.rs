use super::*;
use serde_json::{json, Value};
use std::fmt::Write;

/// A registry in which `value()` of every crate returns its own version, so a
/// build shows which one it compiled.
fn publish(
    files: &mut BTreeMap<String, Vec<u8>>,
    name: &str,
    version: &str,
    deps: &[(&str, &str)],
) {
    let mut requirements = String::new();
    for (name, requirement) in deps {
        writeln!(requirements, "{name}='{requirement}'").unwrap();
    }
    let (archive, checksum) = package_archive(
        name,
        &format!("[package]\nname='{name}'\nversion='{version}'\nedition='2021'\n[dependencies]\n{requirements}"),
        &format!("pub const VERSION: &str = \"{version}\";\n"),
    );
    files.insert(format!("/crates/{name}/{version}/download"), archive);
    let deps = deps
        .iter()
        .map(|(name, requirement)| json!({"name": name, "req": requirement, "features": [], "optional": false, "default_features": true, "target": null, "kind": "normal"}))
        .collect::<Vec<_>>();
    files
        .entry(format!("/index/{}/{}/{name}", &name[..2], &name[2..4]))
        .or_default()
        .extend_from_slice(
            format!("{}\n", json!({"name": name, "vers": version, "deps": deps, "cksum": checksum, "features": {}, "yanked": false})).as_bytes(),
        );
}

struct Fixture {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
    registry: Registry,
}

impl Fixture {
    fn new(files: BTreeMap<String, Vec<u8>>) -> Self {
        let fixture = Self {
            root: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
            registry: Registry::new(files),
        };
        fixture.write(
            ".cargo/config.toml",
            &format!("[source.crates-io]\nreplace-with='local'\n[source.local]\nregistry='sparse+{}/index/'\n", fixture.registry.url),
        );
        fixture
    }

    fn write(&self, path: &str, value: &str) {
        write_file(self.root.path(), path, value);
    }

    fn manifest(&self, dependencies: &str) {
        self.write(
            "Cargo.toml",
            &format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\n{dependencies}"),
        );
    }

    fn publish(&self, name: &str, version: &str, deps: &[(&str, &str)]) {
        publish(
            &mut self.registry.files.lock().unwrap(),
            name,
            version,
            deps,
        );
    }

    fn checksum(&self, name: &str, version: &str) -> String {
        let files = self.registry.files.lock().unwrap();
        hex::encode(Sha256::digest(
            &files[&format!("/crates/{name}/{version}/download")],
        ))
    }

    fn invoke(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(self.root.path())
            .args(["--format", "json", "--cpu-limit", "2"])
            .args(args)
            .env("CARGO", self.home.path().join("native-cargo-must-not-run"))
            .env("CARGO_HOME", self.home.path().join("cargo"))
            .env("XDG_CACHE_HOME", self.home.path().join("cache"))
            .env("XDG_STATE_HOME", self.home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap()
    }

    fn lock(&self, args: &[&str]) -> Value {
        let output = self.invoke(&[&["lock"], args].concat());
        success(&output);
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// Pinned `name@version` entries and the choices each records.
    fn pins(&self, directory: &str) -> BTreeMap<String, Vec<String>> {
        let mut pins = BTreeMap::new();
        for entry in std::fs::read_dir(self.root.path().join(directory)).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            for (version, entry) in text.parse::<toml::Table>().unwrap() {
                let uses = entry.get("uses").and_then(toml::Value::as_array);
                let uses = uses.into_iter().flatten();
                pins.insert(
                    format!("{name}@{version}"),
                    uses.map(|pin| pin.as_str().unwrap().to_owned()).collect(),
                );
            }
        }
        pins
    }

    fn versions(&self) -> Vec<String> {
        self.pins("struo.lock/crates")
            .into_keys()
            .filter(|name| !name.ends_with("@member"))
            .collect()
    }
}

#[test]
fn struo_lock_imports_native_pins_and_builds_exactly_those() {
    let mut files = BTreeMap::new();
    publish(&mut files, "leaf", "1.0.0", &[]);
    publish(&mut files, "leaf", "1.1.0", &[]);
    publish(&mut files, "leaf", "2.0.0", &[]);
    publish(&mut files, "wide", "1.0.0", &[("leaf", ">=1,<3")]);
    let fixture = Fixture::new(files);
    fixture.manifest("wide='1'\nleaf='2'\n");
    fixture.write(
        "src/main.rs",
        "fn main() { println!(\"{} {}\", wide::VERSION, leaf::VERSION); }\n",
    );
    let entry = |name: &str, version: &str, deps: &str| {
        format!(
            "[[package]]\nname='{name}'\nversion='{version}'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{}'\n{deps}",
            fixture.checksum(name, version)
        )
    };
    // `wide` accepts both pinned versions of `leaf`, and Cargo gave it the
    // older one.
    let native = format!(
        "version=4\n[[package]]\nname='app'\nversion='1.0.0'\ndependencies=['leaf 2.0.0','wide']\n{}{}{}",
        entry("leaf", "1.0.0", ""),
        entry("leaf", "2.0.0", ""),
        entry("wide", "1.0.0", "dependencies=['leaf 1.0.0']\n"),
    );
    fixture.write("Cargo.lock", &native);

    let report = fixture.lock(&[]);
    assert_eq!(report["projects"][0]["path"], "struo.lock/crates");
    assert_eq!(
        fixture.pins("struo.lock/crates"),
        BTreeMap::from([
            ("leaf@1.0.0".to_owned(), vec![]),
            ("leaf@2.0.0".to_owned(), vec![]),
            ("wide@1.0.0".to_owned(), vec!["leaf@1.0.0".to_owned()]),
        ])
    );
    assert_eq!(
        std::fs::read_to_string(fixture.root.path().join("Cargo.lock")).unwrap(),
        native
    );

    // A stale native lockfile has no say once the pins are imported.
    fixture.write("Cargo.lock", "not a lockfile");
    success(&fixture.invoke(&["build"]));
    let compiled = fixture.registry.requests.lock().unwrap().clone();
    assert!(compiled.contains(&"/crates/leaf/1.0.0/download".to_owned()));
    assert!(compiled.contains(&"/crates/leaf/2.0.0/download".to_owned()));
    assert!(!compiled.contains(&"/crates/leaf/1.1.0/download".to_owned()));

    fixture.publish("wide", "1.5.0", &[]);
    let report = fixture.lock(&[]);
    assert_eq!(report["projects"][0]["changed"], false, "{report}");
}

#[test]
fn struo_lock_imports_a_native_lockfile_the_target_does_not_declare() {
    let mut files = BTreeMap::new();
    publish(&mut files, "leaf", "1.0.0", &[]);
    publish(&mut files, "leaf", "1.1.0", &[]);
    let fixture = Fixture::new(files);
    fixture.manifest("leaf='1'\n");
    fixture.write("src/lib.rs", "");
    fixture.write(
        "struo.star",
        r#"cargo_workspace(
    name = "workspace",
    srcs = ["Cargo.toml", ".cargo/config.toml", "src/**/*.rs"],
)
"#,
    );
    fixture.write(
        "Cargo.lock",
        &format!(
            "version=4\n[[package]]\nname='leaf'\nversion='1.0.0'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{}'\n",
            fixture.checksum("leaf", "1.0.0")
        ),
    );
    let report = fixture.lock(&[]);
    assert_eq!(fixture.versions(), ["leaf@1.0.0"], "{report}");
}

#[test]
fn struo_lock_moves_only_the_pins_a_change_needs() {
    let mut files = BTreeMap::new();
    publish(&mut files, "leaf", "1.0.0", &[]);
    publish(&mut files, "other", "1.0.0", &[]);
    let fixture = Fixture::new(files);
    fixture.manifest("leaf='1'\nother='1'\n");
    fixture.write("src/lib.rs", "");
    fixture.lock(&[]);
    assert_eq!(fixture.versions(), ["leaf@1.0.0", "other@1.0.0"]);

    // Newer releases exist now, and an unrelated crate moves none of them in.
    fixture.publish("leaf", "1.1.0", &[]);
    fixture.publish("leaf", "1.2.0", &[]);
    fixture.publish("other", "1.1.0", &[]);
    fixture.publish("extra", "1.0.0", &[]);
    fixture.manifest("leaf='1'\nother='1'\nextra='1'\n");
    let before = fixture.registry.requests.lock().unwrap().len();
    let stale = fixture.invoke(&["build"]);
    assert!(!stale.status.success());
    let message = String::from_utf8_lossy(&stale.stderr).into_owned();
    assert!(
        message.contains("`extra`") && message.contains("struo lock"),
        "{message}"
    );
    assert_eq!(fixture.registry.requests.lock().unwrap().len(), before);

    let written = fixture.pins("struo.lock/crates");
    let check = fixture.invoke(&["lock", "--check"]);
    assert_eq!(check.status.code(), Some(1));
    assert_eq!(fixture.pins("struo.lock/crates"), written);
    fixture.lock(&[]);
    assert_eq!(
        fixture.versions(),
        ["extra@1.0.0", "leaf@1.0.0", "other@1.0.0"]
    );

    // Each package has its own file, and a conflict in one names it.
    let leaf = fixture.root.path().join("struo.lock/crates/leaf.toml");
    let text = std::fs::read_to_string(&leaf).unwrap();
    assert_eq!(
        text,
        format!(
            "[\"1.0.0\"]\nsha256 = \"{}\"\n",
            fixture.checksum("leaf", "1.0.0")
        )
    );
    std::fs::write(
        &leaf,
        format!("<<<<<<< ours\n{text}=======\n>>>>>>> theirs\n"),
    )
    .unwrap();
    for command in ["build", "lock"] {
        let conflicted = fixture.invoke(&[command]);
        assert!(!conflicted.status.success());
        let message = String::from_utf8_lossy(&conflicted.stderr).into_owned();
        assert!(message.contains("struo.lock/crates/leaf.toml"), "{message}");
    }
    std::fs::write(&leaf, text).unwrap();

    // A crate that needs a newer `leaf` moves `leaf` and nothing else.
    fixture.publish("needs", "1.0.0", &[("leaf", "^1.1")]);
    fixture.manifest("leaf='1'\nother='1'\nextra='1'\nneeds='1'\n");
    let report = fixture.lock(&[]);
    assert_eq!(
        report["projects"][0]["changes"],
        json!([
            {"name": "crates/leaf", "from": ["1.0.0"], "to": ["1.2.0"]},
            {"name": "crates/needs", "from": [], "to": ["1.0.0"]},
        ])
    );

    fixture.lock(&["--update", "leaf@1.1.0"]);
    assert_eq!(
        fixture.versions(),
        ["extra@1.0.0", "leaf@1.1.0", "needs@1.0.0", "other@1.0.0"]
    );
    let refused = fixture.invoke(&["lock", "--update", "leaf@1.0.0"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("cannot move to 1.0.0"));
    let unknown = fixture.invoke(&["lock", "--update", "lead"]);
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("`leaf`"));
    fixture.lock(&["--update"]);
    assert_eq!(
        fixture.versions(),
        ["extra@1.0.0", "leaf@1.2.0", "needs@1.0.0", "other@1.1.0"]
    );

    fixture.manifest("");
    fixture.lock(&[]);
    assert!(!fixture.root.path().join("struo.lock").exists());
}

#[test]
fn struo_lock_keeps_nested_projects_in_their_own_directories() {
    let mut files = BTreeMap::new();
    publish(&mut files, "leaf", "1.0.0", &[]);
    let fixture = Fixture::new(files);
    let config = std::fs::read_to_string(fixture.root.path().join(".cargo/config.toml")).unwrap();
    for project in ["one", "nested/two"] {
        fixture.write(
            &format!("{project}/Cargo.toml"),
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nleaf='1'\n",
        );
        fixture.write(&format!("{project}/src/lib.rs"), "");
        fixture.write(&format!("{project}/.cargo/config.toml"), &config);
    }
    fixture.write("struo.star", "workspace(projects = ['one', 'nested/*'])\n");
    let report = fixture.lock(&[]);
    let mut paths = report["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|project| project["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    paths.sort_unstable();
    assert_eq!(
        paths,
        ["struo.lock/crates/nested/two", "struo.lock/crates/one"]
    );
    for path in paths {
        assert_eq!(
            fixture.pins(path).into_keys().collect::<Vec<_>>(),
            ["leaf@1.0.0"]
        );
    }
    std::fs::remove_dir_all(fixture.root.path().join(".struo")).unwrap();
    fixture.publish("leaf", "1.1.0", &[]);
    success(&fixture.invoke(&["build"]));
    assert!(!fixture
        .registry
        .requests
        .lock()
        .unwrap()
        .contains(&"/crates/leaf/1.1.0/download".to_owned()));
}

/// More index files than one batch reads, followed by another round of
/// discovery.
#[test]
fn struo_lock_resolves_hundreds_of_crates_over_several_rounds() {
    let mut files = BTreeMap::new();
    let mut dependencies = String::new();
    for index in 0..260 {
        let name = format!("leaf{index:03}");
        let deps: &[(&str, &str)] = if index == 0 { &[("deep", "1")] } else { &[] };
        publish(&mut files, &name, "1.0.0", deps);
        writeln!(dependencies, "{name}='1'").unwrap();
    }
    publish(&mut files, "deep", "1.0.0", &[]);
    let fixture = Fixture::new(files);
    fixture.manifest(&dependencies);
    fixture.write("src/lib.rs", "");
    let report = fixture.lock(&[]);
    assert_eq!(report["projects"][0]["packages"], 261);
}

/// `middle` needs older releases than the newest ones the manifest accepts,
/// and every crate selected in between has releases to retry.
#[test]
fn struo_lock_settles_a_conflict_without_retrying_unrelated_crates() {
    let mut files = BTreeMap::new();
    let mut dependencies = String::new();
    let exact: &[(&str, &str)] = &[("aleaf", "=1.0.0"), ("zleaf", "=1.0.0")];
    publish(&mut files, "middle", "1.0.0", exact);
    dependencies.push_str("middle='1'\n");
    for name in ["aleaf", "zleaf"] {
        for version in ["1.0.0", "1.1.0", "1.2.0"] {
            publish(&mut files, name, version, &[]);
        }
        writeln!(dependencies, "{name}='1'").unwrap();
    }
    for index in 0..20 {
        for side in ["busy", "nosy"] {
            let name = format!("{side}{index:02}");
            for version in ["1.0.0", "1.1.0", "1.2.0"] {
                publish(&mut files, &name, version, &[]);
            }
            writeln!(dependencies, "{name}='1'").unwrap();
        }
    }
    let fixture = Fixture::new(files);
    fixture.manifest(&dependencies);
    fixture.write("src/lib.rs", "");
    fixture.lock(&[]);
    let (newest, older) = fixture
        .versions()
        .into_iter()
        .partition::<Vec<_>, _>(|pin| pin.ends_with("@1.2.0"));
    assert_eq!(newest.len(), 40);
    assert_eq!(older, ["aleaf@1.0.0", "middle@1.0.0", "zleaf@1.0.0"]);
}

/// Projects in folders named like an ecosystem or like a pin file, next to a
/// root project with pins of its own.
#[test]
fn struo_lock_keeps_projects_apart_from_folders_of_the_same_name() {
    let mut files = BTreeMap::new();
    publish(&mut files, "leaf", "1.0.0", &[]);
    publish(&mut files, "other", "1.0.0", &[]);
    let fixture = Fixture::new(files);
    let config = std::fs::read_to_string(fixture.root.path().join(".cargo/config.toml")).unwrap();
    let project = |path: &str, dependency: &str| {
        fixture.write(
            &format!("{path}Cargo.toml"),
            &format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\n{dependency}\n[workspace]\nexclude=['crates','serde.toml']\n"),
        );
        fixture.write(&format!("{path}src/lib.rs"), "");
        fixture.write(&format!("{path}.cargo/config.toml"), &config);
    };
    let declare = |directories: &[&str]| {
        let mut source = String::from("def app():\n    cargo_workspace(name = 'cargo', srcs = ['Cargo.toml', 'src/**/*.rs'], resolver_inputs = ['Cargo.toml', '.cargo/config.toml'])\n\napp()\n");
        for directory in directories {
            writeln!(source, "directory('{directory}', app)").unwrap();
        }
        fixture.write("struo.star", &source);
    };
    let pinned = || {
        let root = fixture.root.path().join("struo.lock");
        let mut files = walkdir::WalkDir::new(&root)
            .into_iter()
            .map(Result::unwrap)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| {
                let path = entry.path().strip_prefix(&root).unwrap();
                path.to_str().unwrap().replace('\\', "/")
            })
            .collect::<Vec<_>>();
        files.sort();
        files
    };
    project("", "leaf='1'");
    project("crates/", "other='1'");
    project("serde.toml/", "leaf='1'");
    declare(&["crates", "serde.toml"]);
    fixture.lock(&[]);
    let all = [
        "crates/crates/other.toml",
        "crates/leaf.toml",
        "crates/serde.toml/leaf.toml",
    ];
    assert_eq!(pinned(), all);
    fixture.lock(&["--check"]);
    success(&fixture.invoke(&["build"]));

    project("", "");
    fixture.lock(&[]);
    assert_eq!(pinned(), [all[0], all[2]]);
    project("", "leaf='1'");
    fixture.lock(&[]);
    assert_eq!(pinned(), all);

    std::fs::remove_dir_all(fixture.root.path().join("crates")).unwrap();
    declare(&["serde.toml"]);
    fixture.lock(&["--update", "leaf"]);
    assert_eq!(pinned(), all);
    assert_eq!(fixture.invoke(&["lock", "--check"]).status.code(), Some(1));
    assert_eq!(pinned(), all);
    fixture.lock(&[]);
    assert_eq!(pinned(), all[1..]);
    fixture.lock(&["--check"]);
}

/// Targets a manifest declares itself, over one `cargo_dependencies` set.
#[test]
fn struo_lock_pins_a_dependency_set_and_its_consumers_compile_those_versions() {
    let mut files = BTreeMap::new();
    publish(&mut files, "leaf", "1.0.0", &[]);
    publish(&mut files, "wide", "1.0.0", &[("leaf", "1")]);
    publish(&mut files, "checks", "1.0.0", &[]);
    let fixture = Fixture::new(files);
    fixture.manifest("wide='1'\nrenamed={package='leaf',version='1'}\n[dev-dependencies]\nchecks='1'\n[build-dependencies]\nleaf='1'\n");
    fixture.write(
        "src/main.rs",
        "fn main() { println!(\"{} {} {}\", wide::VERSION, renamed::VERSION, env!(\"LEAF\")); }\n#[test]\nfn checks() { assert_eq!(checks::VERSION, \"1.0.0\"); }\n",
    );
    fixture.write(
        "build.rs",
        "fn main() { println!(\"cargo:rustc-env=LEAF={}\", leaf::VERSION); }\n",
    );
    let consumer = |name: &str, kind: &str| {
        format!(
            r"{kind}(name = '{name}', deps = ['dependencies'], srcs = ['src/main.rs', 'build.rs'], crate_name = 'app', crate_root = 'src/main.rs', edition = '2021', cargo_package = 'app', build_script = 'build.rs')
"
        )
    };
    let manifest = |attrs: &str| {
        fixture.write(
            "struo.star",
            &format!(
                "cargo_dependencies(name = 'dependencies', srcs = ['Cargo.toml', '.cargo/config.toml'], {attrs})\n{}{}",
                consumer("app", "rust_binary"),
                consumer("tests", "rust_test"),
            ),
        );
    };
    manifest("");

    // The target does not declare `Cargo.lock`, and its versions still count.
    fixture.publish("leaf", "1.1.0", &[]);
    fixture.write(
        "Cargo.lock",
        &format!(
            "version=4\n[[package]]\nname='leaf'\nversion='1.0.0'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{}'\n",
            fixture.checksum("leaf", "1.0.0")
        ),
    );
    let report = fixture.lock(&[]);
    assert!(report["projects"][0]["notes"][0]
        .as_str()
        .unwrap()
        .contains("Cargo.lock"));
    assert_eq!(
        fixture.versions(),
        ["checks@1.0.0", "leaf@1.0.0", "wide@1.0.0"]
    );

    let run = || {
        success(&fixture.invoke(&["build", "app"]));
        let app = fixture.root.path().join(".struo/out/app/app");
        String::from_utf8(Command::new(app).output().unwrap().stdout).unwrap()
    };
    assert_eq!(run(), "1.0.0 1.0.0 1.0.0\n");
    success(&fixture.invoke(&["test", "tests"]));

    fixture.lock(&["--update", "leaf"]);
    assert_eq!(run(), "1.0.0 1.1.0 1.1.0\n");
    let affected = fixture.invoke(&[
        "query",
        "affected-tests",
        "--changed-path",
        "struo.lock/crates/leaf.toml",
    ]);
    success(&affected);
    let affected = String::from_utf8(affected.stdout).unwrap();
    assert!(affected.contains("\"tests\""), "{affected}");

    fixture.publish("extra", "1.0.0", &[]);
    fixture.manifest("wide='1'\nextra='1'\n");
    let stale = fixture.invoke(&["build", "app"]);
    assert!(!stale.status.success());
    let message = String::from_utf8_lossy(&stale.stderr).into_owned();
    assert!(
        message.contains("`extra`") && message.contains("struo lock"),
        "{message}"
    );

    // A set that keeps its own snapshot has nothing to pin.
    manifest("vendor_dir = 'vendor'");
    let report = fixture.lock(&[]);
    assert_eq!(report["projects"][0]["packages"], 0);
    assert!(report["projects"][0]["notes"][0]
        .as_str()
        .unwrap()
        .contains("vendor_dir"));
}
