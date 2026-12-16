use super::*;
use serde_json::json;

#[test]
fn cargo_manifest_disabled_readme_produces_an_empty_compiler_environment_value() {
    let answer = eval_prelude_source_to_repr(format!(
        r#"{}
document = toml_decode("[package]\nname='fixture'\nversion='1.0.0'\nreadme=false\nlicense-file='COPYING'\nbuild=false\n")
package = _cargo_manifest_package(document, "fixture")
env = _cargo_rustc_env(package, {{}}, "fixture")
targets = _cargo_manifest_targets(package, document, ["src/lib.rs", "build.rs"])
result = repr((env["CARGO_PKG_README"], env["CARGO_PKG_LICENSE_FILE"], [target["kind"] for target in targets]))
"#,
        all_prelude_source()
    ))
    .unwrap();
    assert_eq!(answer, r#"("", "COPYING", [["lib"]])"#);
}

#[test]
fn cargo_manifest_normalizes_explicit_discovered_and_inherited_metadata_paths() {
    let fixture = r#"
def paths(raw, files = [], shared = {}, workspace_files = []):
    document = {"package": dict(raw, name = "fixture", version = "1.0.0")}
    package = _cargo_manifest_package(document, "root/crates/fixture", workspace = {"workspace": {"package": shared}}, workspace_root = "root", files = files, workspace_files = workspace_files)
    env = _cargo_rustc_env(package, {}, "root/crates/fixture")
    return (env["CARGO_PKG_README"], env["CARGO_PKG_LICENSE_FILE"], env["CARGO_PKG_DESCRIPTION"])

result = repr([
    paths({"readme": True}, ["README.txt"]),
    paths({}, ["README", "README.txt"]),
    paths({}),
    paths({"readme": "docs/INTRO.md"}, ["README.md"]),
    paths({"readme": {"workspace": True}, "license-file": {"workspace": True}, "description": {"workspace": True}}, ["README.md"], {"license-file": "COPYING", "description": "shared"}, ["README"]),
])
"#;
    let answer =
        eval_prelude_source_to_repr(format!("{}\n{fixture}", all_prelude_source())).unwrap();
    assert_eq!(
        answer,
        r#"[("README.md", "", ""), ("README.txt", "", ""), ("", "", ""), ("docs/INTRO.md", "", ""), ("../../README", "../../COPYING", "shared")]"#
    );
}

#[test]
fn cargo_manifest_rejects_inheriting_a_disabled_or_missing_workspace_readme() {
    let prelude = all_prelude_source();
    for (shared, files) in [
        (r#"{"readme": False}"#, r#"["README.txt"]"#),
        (r#"{"readme": False}"#, "[]"),
        ("{}", "[]"),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            r#"{prelude}
document = {{"package": {{"name": "fixture", "readme": {{"workspace": True}}}}}}
result = repr(_cargo_manifest_package(document, "root/member", workspace = {{"workspace": {{"package": {shared}}}}}, workspace_root = "root", files = ["README.md"], workspace_files = {files}))
"#
        ))
        .unwrap_err();
        assert!(
            error.contains("workspace.package has no inherited field `readme`"),
            "{error}"
        );
    }
}

#[test]
fn cargo_manifest_relativizes_normalized_inherited_metadata_paths() {
    let answer = eval_prelude_source_to_repr(format!(
        r#"{}
result = repr([
    _cargo_manifest_inherited_path("/w/crates/p", "/w", "/w/COPYING"),
    _cargo_manifest_inherited_path("/w/crates/p", "/w", "crates/p/README.md"),
    _cargo_manifest_inherited_path("/w/crates/p", "/w", "missing/../README.md"),
    _cargo_manifest_inherited_path("/w", "/w", "docs\\README.md"),
    _cargo_manifest_inherited_path("/w", "/w", "../../README.md"),
])
"#,
        all_prelude_source()
    ))
    .unwrap();
    assert_eq!(
        answer,
        r#"["../../COPYING", "README.md", "../../README.md", "docs\\README.md", "../README.md"]"#
    );
}

#[test]
fn cargo_manifest_keeps_windows_metadata_path_prefixes() {
    let answer = eval_prelude_source_to_repr(format!(
        r#"{}
result = repr([
    _cargo_manifest_inherited_path("C:/w/p", "C:/w", "D:/x/../COPYING", windows = True),
    _cargo_manifest_inherited_path("C:/w/p", "C:/w", "/COPYING", windows = True),
    _cargo_manifest_inherited_path("//host/share/w", "//host/share/w", "//host/other/x/../COPYING", windows = True),
    _cargo_manifest_inherited_path("//host/share/w", "//host/share/w", "../../README.md", windows = True),
    _cargo_manifest_inherited_path("C:/w/p", "C:/w", "c:/w/COPYING", windows = True),
    _cargo_manifest_inherited_path("C:/w/p", "C:/w", "d:/x/../COPYING", windows = True),
    _cargo_manifest_inherited_path(r"\\?\C:\w\p", r"\\?\C:\w", r"\\?\c:\w\COPYING", windows = True),
    _cargo_manifest_inherited_path(r"\\?\C:\w\p", r"\\?\C:\w", r"\\?\D:\x\..\COPYING", windows = True),
    _cargo_manifest_inherited_path(r"\\?\UNC\host\share\w\p", r"\\?\UNC\host\share\w", r"\\?\UNC\host\share\w\COPYING", windows = True),
    _cargo_manifest_inherited_path(r"\\?\UNC\host\share\w\p", r"\\?\UNC\host\share\w", r"\\?\UNC\host\Share\w\COPYING", windows = True),
])
"#,
        all_prelude_source()
    ))
    .unwrap();
    assert_eq!(
        answer,
        r#"["D:\\COPYING", "..\\..\\COPYING", "\\\\host\\other\\COPYING", "..\\README.md", "..\\COPYING", "d:\\COPYING", "..\\COPYING", "\\\\?\\D:\\COPYING", "..\\COPYING", "\\\\?\\UNC\\host\\Share\\w\\COPYING"]"#
    );
}

#[test]
fn cargo_manifest_windows_inheritance_reaches_rustc_environment() {
    let fixture = r#"
def host_os():
    return "windows"

document = {"package": {"name": "fixture", "readme": {"workspace": True}, "license-file": {"workspace": True}}}
workspace = {"workspace": {"package": {"readme": r"c:\w\docs\README.md", "license-file": r"d:\x\..\COPYING"}}}
package = _cargo_manifest_package(document, r"C:\w\p", workspace = workspace, workspace_root = r"C:\w")
env = _cargo_rustc_env(package, {}, "fixture")
result = repr([env["CARGO_PKG_README"], env["CARGO_PKG_LICENSE_FILE"]])
"#;
    let answer =
        eval_prelude_source_to_repr(format!("{}\n{fixture}", all_prelude_source())).unwrap();
    assert_eq!(answer, r#"["..\\docs\\README.md", "d:\\COPYING"]"#);
}

fn assert_dependency_contract(
    actual: &serde_json::Value,
    expected: &serde_json::Value,
    root: &Path,
) {
    let root = root.canonicalize().unwrap();
    let project = |package: &serde_json::Value| {
        let mut deps = package["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|dep| {
                let path = dep["path"].as_str().map(|path| {
                    root.join(path)
                        .canonicalize()
                        .unwrap()
                        .strip_prefix(&root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned()
                });
                let mut features = dep["features"].as_array().unwrap().clone();
                features.sort_by_key(serde_json::Value::to_string);
                (
                    dep["name"].clone(),
                    dep["rename"].clone(),
                    dep["kind"].clone(),
                    dep["target"].clone(),
                    dep["uses_default_features"].clone(),
                    dep["optional"].clone(),
                    json!(features),
                    path,
                    dep["source"].clone(),
                    dep["registry"].clone(),
                    semver::VersionReq::parse(dep["req"].as_str().unwrap())
                        .unwrap()
                        .to_string(),
                )
            })
            .collect::<Vec<_>>();
        deps.sort_by_key(|dep| format!("{dep:?}"));
        deps
    };
    assert_eq!(project(actual), project(expected));
}

#[test]
#[allow(clippy::too_many_lines)]
fn cargo_manifest_inherits_workspace_dependencies_with_native_edition_semantics() {
    for edition in ["2021", "2024"] {
        let root = TempDir::new().unwrap();
        for path in ["apps/app/src", "support/local/src"] {
            std::fs::create_dir_all(root.path().join(path)).unwrap();
            std::fs::write(root.path().join(path).join("lib.rs"), "").unwrap();
        }
        let workspace = format!(
            r#"
[workspace]
members = ["apps/app", "support/local"]
resolver = "2"
[workspace.package]
version = "3.4.5"
edition = "{edition}"
rust-version = "1.85"
[workspace.dependencies]
renamed = {{ package = "library", path = "support/local", features = ["base"] }}
remote = {{ package = "remote-lib", git = "https://example.invalid/repository", branch = "feature/a+b" }}
private = {{ package = "private-lib", version = "~0.4.2", registry = "private" }}
"#
        );
        let manifest = r#"
[package]
name = "consumer"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
[dependencies]
renamed = { workspace = true, optional = true, default-features = false, features = ["extra"] }
remote.workspace = true
private.workspace = true
local_registry = { package = "library", path = "../../support/local", version = "3", registry = "private" }
git_registry = { git = "https://example.invalid/other", version = "1", registry = "private" }
same = { package = "same", version = "1", optional = true }
hidden = { version = "2", optional = true }
[build-dependencies]
renamed = { workspace = true, default-features = false, features = ["build"] }
[target.'cfg(unix)'.dev-dependencies]
renamed = { workspace = true, features = ["test"] }
[features]
default = ["renamed"]
explicit = ["dep:hidden"]
weak = ["same?/extra"]
"#;
        std::fs::write(root.path().join("Cargo.toml"), &workspace).unwrap();
        std::fs::create_dir_all(root.path().join(".cargo")).unwrap();
        std::fs::write(
            root.path().join(".cargo/config.toml"),
            "[registries.private]\nindex = 'sparse+https://example.invalid/index/'\n",
        )
        .unwrap();
        std::fs::write(root.path().join("apps/app/Cargo.toml"), manifest).unwrap();
        std::fs::write(
            root.path().join("support/local/Cargo.toml"),
            "[package]\nname = 'library'\nversion = '3.4.5'\nedition = '2021'\n[features]\nbase = []\nextra = []\nbuild = []\ntest = []\n",
        ).unwrap();
        let output = Command::new("cargo")
            .args([
                "metadata",
                "--offline",
                "--no-deps",
                "--format-version",
                "1",
            ])
            .current_dir(root.path())
            .env("CARGO_HOME", root.path().join("cargo-home"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let mut expected = metadata["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "consumer")
            .unwrap()
            .clone();
        for dependency in expected["dependencies"].as_array_mut().unwrap() {
            let Some(source) = dependency["source"]
                .as_str()
                .filter(|s| s.starts_with("git+"))
            else {
                continue;
            };
            if let Some((base, query)) = source.split_once('?') {
                let (key, value) = query.split_once('=').unwrap();
                let encoded = url::form_urlencoded::Serializer::new(String::new())
                    .append_pair(key, value)
                    .finish();
                dependency["source"] = json!(format!("{base}?{encoded}"));
            }
        }
        let actual: serde_json::Value = serde_json::from_str(
            &eval_prelude_source_to_repr(format!(
                "{}\nresult = _json_encode(_cargo_manifest_package(toml_decode({manifest:?}), \"apps/app\", workspace = toml_decode({workspace:?}), registries = {{\"private\": \"sparse+https://example.invalid/index/\"}}))\n",
                all_prelude_source(),
            )).unwrap()
        ).unwrap();
        for field in ["name", "version", "edition", "rust_version"] {
            assert_eq!(actual[field], expected[field], "{edition}: {field}");
        }
        assert_dependency_contract(&actual, &expected, root.path());
        assert_eq!(actual["features"], expected["features"], "{edition}");
    }
}

#[test]
fn cargo_manifest_bounds_feature_declarations_and_manifest_paths() {
    for (document, root) in [
        (
            json!({"package": {"name": "app"}, "features": {"large": ["f".repeat(2000)]}}),
            "app".to_owned(),
        ),
        (json!({"package": {"name": "app"}}), "p".repeat(2000)),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\nresult = repr(_cargo_manifest_package(json_decode({:?}), {root:?}, max_work = 100))\n",
            all_prelude_source(), document.to_string(),
        )).unwrap_err();
        assert!(error.contains("work budget"), "{error}");
    }
}

#[test]
fn cargo_manifest_normalization_does_not_mutate_or_alias_feature_declarations() {
    let answer = eval_prelude_source_to_repr(format!(r#"
{}
document = {{"package": {{"name": "app"}}, "dependencies": {{"optional": {{"version": "1", "optional": True, "features": ["base"]}}}}, "features": {{"activate": ["dep:optional"]}}}}
before = repr(document)
first = _cargo_manifest_package(document, "app/../app")
second = _cargo_manifest_package(document, "app/../app")
first["features"]["activate"].append("changed")
first["dependencies"][0]["features"].append("changed")
result = repr((before == repr(document), second["features"], second["dependencies"][0]["features"], second["manifest_path"]))
"#, all_prelude_source())).unwrap();
    assert_eq!(
        answer,
        r#"(True, {"activate": ["dep:optional"]}, ["base"], "app/../app/Cargo.toml")"#
    );
}

#[test]
fn cargo_manifest_validates_inactive_feature_definitions_like_native_cargo() {
    for (dependency, features, valid) in [
        (
            "foo = { version = '1', optional = true }",
            "foo = []",
            false,
        ),
        (
            "foo = { version = '1', optional = true }",
            "foo = ['foo/bar']",
            true,
        ),
        (
            "foo = { version = '1', optional = true }",
            "foo = ['foo?/bar']",
            true,
        ),
        (
            "foo = { version = '1', optional = true }",
            "x = ['dep:foo']",
            true,
        ),
        ("foo = '1'", "x = ['foo?/bar']", false),
        ("foo = '1'", "x = ['dep:foo']", false),
        ("foo = '1'", "x = ['missing']", false),
        ("foo = '1'", "x = ['missing/bar']", false),
        ("foo = '1'", "x = ['foo/bar/baz']", false),
        ("foo = '1'", "x = ['foo/']", true),
        (
            "foo = { version = '1', optional = true }",
            "foo = ['foo?/']",
            true,
        ),
        ("foo = '1'", "'a/b' = []", false),
        ("foo = '1'", "'dep:foo' = []", false),
        ("foo = '1'", "'' = []", false),
        ("foo = '1'", "'bad name' = []", false),
        ("foo = '1'", "'-invalid' = []", false),
        ("foo = '1'", "'foo?' = []", false),
        ("foo = '1'", "'0é_foo+bar.baz-z' = []", true),
        ("foo = '1'", "'e\u{301}' = []", true),
        ("foo = '1'", "'\u{301}e' = []", false),
        (
            "foo = { version = '1', package = 'bar', optional = true }",
            "foo = ['dep:foo']",
            true,
        ),
        (
            "foo = { version = '1', registry = 'private', registry-index = 'sparse+https://example.invalid/index/' }",
            "",
            false,
        ),
    ] {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join("src")).unwrap();
        std::fs::write(root.path().join("src/lib.rs"), "").unwrap();
        let manifest = format!(
            "[package]\nname='app'\nversion='0.1.0'\n[dependencies]\n{dependency}\n[features]\n{features}\n"
        );
        std::fs::write(root.path().join("Cargo.toml"), &manifest).unwrap();
        let native = Command::new("cargo")
            .args([
                "metadata",
                "--offline",
                "--no-deps",
                "--format-version",
                "1",
            ])
            .current_dir(root.path())
            .env("CARGO_HOME", root.path().join("home"))
            .output()
            .unwrap();
        assert_eq!(
            native.status.success(),
            valid,
            "{manifest}\n{}",
            String::from_utf8_lossy(&native.stderr)
        );
        let result = eval_prelude_source_to_repr(format!(
            "{}\nresult = repr(_cargo_manifest_package(toml_decode({}), \"app\"))\n",
            all_prelude_source(),
            serde_json::to_string(&manifest).unwrap()
        ));
        assert_eq!(result.is_ok(), valid, "{manifest}\n{result:?}");
    }
}

#[test]
fn cargo_manifest_legacy_dependency_spellings_follow_native_edition_and_precedence() {
    for edition in ["2021", "2024"] {
        for tables in [
            "[build_dependencies]\nold='1'\n[target.'cfg(unix)'.dev_dependencies]\ntest_dep='2'\n",
            "[build_dependencies]\nignored='1'\n[build-dependencies]\nkept='2'\n",
            "[dependencies]\nfoo={version='1',default_features=false}\n",
        ] {
            let root = TempDir::new().unwrap();
            std::fs::create_dir(root.path().join("src")).unwrap();
            std::fs::write(root.path().join("src/lib.rs"), "").unwrap();
            let manifest =
                format!("[package]\nname='app'\nversion='0.1.0'\nedition='{edition}'\n{tables}");
            std::fs::write(root.path().join("Cargo.toml"), &manifest).unwrap();
            let native = Command::new("cargo")
                .args([
                    "metadata",
                    "--offline",
                    "--no-deps",
                    "--format-version",
                    "1",
                ])
                .current_dir(root.path())
                .env("CARGO_HOME", root.path().join("home"))
                .output()
                .unwrap();
            assert_eq!(
                native.status.success(),
                edition == "2021",
                "{manifest}\n{}",
                String::from_utf8_lossy(&native.stderr)
            );
            let result = eval_prelude_source_to_repr(format!(
                "{}\nresult = _json_encode(_cargo_manifest_package(toml_decode({manifest:?}), \"app\"))\n",
                all_prelude_source()
            ));
            if edition == "2024" {
                assert!(result.is_err(), "{manifest}\n{result:?}");
            } else {
                let actual: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
                let expected: serde_json::Value = serde_json::from_slice(&native.stdout).unwrap();
                let project = |package: &serde_json::Value| {
                    package["dependencies"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|dep| {
                            (
                                dep["name"].clone(),
                                dep["kind"].clone(),
                                dep["target"].clone(),
                                dep["uses_default_features"].clone(),
                            )
                        })
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    project(&actual),
                    project(&expected["packages"][0]),
                    "{manifest}"
                );
            }
        }
    }
}

#[test]
fn cargo_manifest_normalizes_feature_tables_as_large_as_objc2_app_kit() {
    // objc2-app-kit 0.3.2 declares 315 features over 1772 values in 69 KB,
    // each forwarding framework features to a few optional dependencies.
    // Package metadata may hold any TOML value, floats included.
    let answer = eval_prelude_source_to_repr(format!(
        r#"{}
frameworks = ["objc2-foundation", "objc2-core-foundation", "objc2-quartz-core", "objc2-core-graphics"]
dependencies = {{name: {{"version": "0.3.2", "optional": True, "default-features": False}} for name in frameworks}}
features = {{"NSAccessibilityElementProtocolConformance" + str(index): [framework + "?/NSAttributedStringDocumentFormats" + str(index % 50) for framework in frameworks] + ["dep:" + frameworks[index % 4]] for index in range(315)}}
features["default"] = ["std"]
features["std"] = []
document = {{"package": {{"name": "objc2-app-kit", "version": "0.3.2", "edition": "2021", "metadata": {{"docs": {{"rs": {{"ratio": 0.5}}}}}}}}, "dependencies": dependencies, "features": features}}
package = _cargo_manifest_package(document, "objc2-app-kit")
result = repr((len(package["features"]), package["features"]["NSAccessibilityElementProtocolConformance7"]))
"#,
        all_prelude_source()
    ))
    .unwrap();
    assert_eq!(
        answer,
        r#"(317, ["objc2-foundation?/NSAttributedStringDocumentFormats7", "objc2-core-foundation?/NSAttributedStringDocumentFormats7", "objc2-quartz-core?/NSAttributedStringDocumentFormats7", "objc2-core-graphics?/NSAttributedStringDocumentFormats7", "dep:objc2-core-graphics"])"#
    );
}
