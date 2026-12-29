use super::*;
use serde_json::json;

#[cfg(unix)]
#[test]
fn cargo_local_discovers_workspace_through_an_alias() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("real");
    let alias = temp.path().join("alias");
    std::fs::create_dir_all(root.join("app/src")).unwrap();
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    std::fs::write(
        root.join("app/Cargo.toml"),
        "[package]\nname='app'\nversion='1.0.0'\n",
    )
    .unwrap();
    std::fs::write(root.join("app/src/lib.rs"), "").unwrap();
    let outside = temp.path().join(r"real\app\dep");
    std::fs::create_dir(&outside).unwrap();
    let outside_manifest = outside.join("Cargo.toml");
    std::fs::write(&outside_manifest, "name='external'").unwrap();
    let outside_manifest = outside_manifest.canonicalize().unwrap();
    let source = format!(
        r#"
{prelude}
ctx = {{"label": {{"id": "app/cargo", "package": "app"}}, "files": {{"dep/Cargo.toml": "name='captured'"}}}}
local = _cargo_local_packages(ctx, "app/Cargo.toml")
result = _json_encode([local["manifest_inputs"], _cargo_workspace_package_env(local["packages"][0])["CARGO_MANIFEST_DIR"], _cargo_owner_relative_path(ctx, local["root"] + "-sibling"), _cargo_local_document(ctx, {outside:?})["name"]])
"#,
        prelude = all_prelude_source(),
        outside = outside_manifest.to_str().unwrap(),
    );
    let answer = with_active_store(store_for(&alias, "app"), || {
        eval_prelude_source_to_repr(source)
    })
    .1
    .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&answer).unwrap(),
        json!([["../app/Cargo.toml"], "app", null, "external"])
    );
}

#[test]
fn cargo_local_discovers_members_and_excluded_dependencies_with_windows_canonical_paths() {
    for (workspace, canonical, exclusion) in [
        ("D:/checkout", r"D:\checkout", "vendor/dep"),
        ("D:/checkout", r"\\?\D:\checkout", "vendor"),
        (
            "//server/share/checkout",
            r"\\server\share\checkout",
            "vendor",
        ),
        (
            "//server/share/checkout",
            r"\\?\UNC\server\share\checkout",
            "vendor/dep",
        ),
        ("D:/checkout.", r"\\?\D:\checkout.", "vendor"),
    ] {
        let owner = "fixtures/complex";
        let root = format!("{workspace}/{owner}");
        let canonical_root = format!("{}/{owner}", canonical.replace('\\', "/"));
        let member = format!("members/{}/leaf", "long-member-".repeat(20));
        let members = if exclusion == "vendor/dep" {
            "'members/*/leaf','vendor/*'".to_owned()
        } else {
            format!("'{member}'")
        };
        let documents = json!({
            format!("{root}/Cargo.toml"): format!("[package]\nname='app'\nversion='1.0.0'\n[workspace]\nmembers=['.',{members}]\ndefault-members=['{member}']\nexclude=['{exclusion}']\n[dependencies]\ndep={{path='vendor/dep'}}\n"),
            format!("{root}/{member}/Cargo.toml"): "[package]\nname='member'\nversion='1.0.0'\nworkspace='../../..'\n[dependencies]\ndep={path='../../../vendor/dep'}\n",
            format!("{root}/vendor/dep/Cargo.toml"): "[package]\nname='dep'\nversion='1.0.0'\n[workspace]\n",
            format!("{root}/src/lib.rs"): "",
            format!("{root}/src/bin/entry.rs"): "",
            format!("{root}/src/bin/nested/main.rs"): "",
        });
        let source = format!(
            r#"
{prelude}
documents = json_decode({documents:?})
def workspace_root():
    return {canonical:?}
def host_os():
    return "windows"
def host_path_canonicalize(path):
    if "/" in path or not path.startswith({canonical:?}) or any([part in [".", ".."] for part in path.split("\\")]):
        fail("Windows host canonicalization must preserve the namespace with native separators and no dot segments")
    path = _cargo_comparison_path(path)
    return {canonical:?} + path[len({workspace:?}):].replace("/", "\\")
def checked_host_path(path):
    if "/" in path or not path.startswith({canonical:?}) or any([part in [".", ".."] for part in path.split("\\")]):
        fail("Windows host I/O must preserve the canonical namespace with native separators and no dot segments: " + path)
    return _cargo_comparison_path(path)
def host_file_read(path):
    return documents[checked_host_path(path)]
def host_file_exists(path):
    return checked_host_path(path) in documents
def host_read_dir(path):
    return ["entry.rs", "nested"] if checked_host_path(path) == {root:?} + "/src/bin" else []
def glob(patterns, exclude = [], workspace_relative = False):
    result = []
    for path in documents:
        relative = path.removeprefix({root:?} + "/")
        if any([_native_entry_point_matches(relative, pattern) for pattern in patterns]) and not any([_native_entry_point_matches(relative, pattern) for pattern in exclude]):
            result.append({owner:?} + "/" + relative)
    return sorted(result)
ctx = {{"label": {{"id": "cargo", "package": {owner:?}}}, "files": {{}}}}
local = _cargo_local_packages(ctx, {manifest:?})
result = _json_encode({{
    "root": local["root"],
    "packages": sorted([p["name"] for p in local["packages"]]),
    "members": sorted([p["name"] for p in local["packages"] if p["workspace_member"]]),
    "defaults": local["default_members"],
    "inputs": local["manifest_inputs"],
    "dependencies": sorted([d["source"] for p in local["packages"] for d in p["dependencies"]]),
    "targets": sorted([t["name"] for p in local["packages"] for t in p["targets"]]),
}})
"#,
            prelude = all_prelude_source(),
            documents = documents.to_string(),
            manifest = format!("{owner}/Cargo.toml"),
        );
        let answer = eval_prelude_source_to_repr(source)
            .unwrap_or_else(|error| panic!("{canonical}: {error}"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&answer).unwrap(),
            json!({
                "root": canonical_root,
                "packages": ["app", "dep", "member"],
                "members": ["app", "member"],
                "defaults": [format!("{canonical_root}/{member}")],
                "inputs": [format!("../../{owner}/Cargo.toml"), format!("../../{owner}/{member}/Cargo.toml"), format!("../../{owner}/vendor/dep/Cargo.toml")],
                "dependencies": [format!("path+{canonical_root}/vendor/dep"), format!("path+{canonical_root}/vendor/dep")],
                "targets": ["app", "entry", "nested"],
            }),
            "{canonical}",
        );
    }
}

#[test]
fn cargo_local_standalone_windows_packages_stop_at_the_filesystem_root() {
    for (canonical, root_manifest) in [
        (r"\\?\D:\checkout", r"\\?\D:\Cargo.toml"),
        (
            r"\\?\UNC\server\share\checkout",
            r"\\?\UNC\server\share\Cargo.toml",
        ),
    ] {
        let answer = eval_prelude_source_to_repr(format!(
            r#"
{prelude}
probes = []
def workspace_root():
    return {canonical:?}
def host_os():
    return "windows"
def host_path_canonicalize(path):
    return path
def host_file_exists(path):
    probes.append(path)
    return False
def host_file_read(path):
    fail("Unexpected manifest read: " + path)
def host_read_dir(path):
    return []
def glob(patterns, exclude = [], workspace_relative = False):
    return []
ctx = {{"label": {{"id": "cargo", "package": ""}}, "files": {{"Cargo.toml": "[package]\nname='standalone'\nversion='1.0.0'\n"}}}}
local = _cargo_local_packages(ctx, "Cargo.toml")
result = _json_encode([local["root"], [p["name"] for p in local["packages"]], {root_manifest:?} in probes])
"#,
            prelude = all_prelude_source(),
        ))
        .unwrap_or_else(|error| panic!("{canonical}: {error}"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&answer).unwrap(),
            json!([canonical.replace('\\', "/"), ["standalone"], true]),
        );
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn cargo_local_independent_workspace_inheritance_matches_native() {
    for (ownership, manifest) in [
        ("own", "Cargo.toml"),
        ("ancestor", "app/Cargo.toml"),
        ("explicit", "app/Cargo.toml"),
    ] {
        let root = TempDir::new().unwrap();
        let owner = if ownership == "own" {
            "dep"
        } else {
            "dependency-workspace"
        };
        let dependency = if ownership == "explicit" {
            "dep"
        } else if ownership == "ancestor" {
            "dependency-workspace/dep"
        } else {
            "dep"
        };
        let workspace = if ownership == "explicit" {
            "workspace='../dependency-workspace'\n"
        } else {
            ""
        };
        let inherited = "[workspace.package]\nversion='2.0.0'\nedition='2021'\n";
        let mut files = vec![
            ("Cargo.toml".to_owned(), "[workspace]\nmembers=['app']\nexclude=['dep','dependency-workspace']\nresolver='2'\n[workspace.package]\nversion='9.0.0'\nedition='2018'\n".to_owned()),
            ("app/Cargo.toml".to_owned(), format!("[package]\nname='app'\nversion.workspace=true\nedition.workspace=true\n[dependencies]\ndep={{path='../{dependency}',version='2'}}\n")),
            ("app/src/lib.rs".to_owned(), "pub fn value() -> u8 { dep::value() }".to_owned()),
            (format!("{dependency}/Cargo.toml"), format!("[package]\nname='dep'\nversion.workspace=true\nedition.workspace=true\n{workspace}")),
            (format!("{dependency}/src/lib.rs"), "pub fn value() -> u8 { 42 }".to_owned()),
            ("struo.star".to_owned(), format!("cargo_workspace(name='cargo', srcs=['**/Cargo.toml','Cargo.lock'], manifest='{manifest}')\n")),
        ];
        if ownership == "own" {
            files[3].1.push_str("[workspace]\n");
            files[3].1.push_str(inherited);
        } else {
            let members = if ownership == "explicit" {
                "../dep"
            } else {
                "dep"
            };
            files.push((
                format!("{owner}/Cargo.toml"),
                format!("[workspace]\nmembers=['{members}']\n{inherited}"),
            ));
        }
        for (path, text) in files {
            let path = root.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let native = Command::new("cargo")
            .args([
                "metadata",
                "--offline",
                "--format-version",
                "1",
                "--manifest-path",
                manifest,
            ])
            .current_dir(root.path())
            .env("CARGO_HOME", root.path().join("home"))
            .output()
            .unwrap();
        assert!(
            native.status.success(),
            "{ownership}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        let native: serde_json::Value = serde_json::from_slice(&native.stdout).unwrap();
        let graph = struo_frontend::load_graph_workspace(root.path())
            .unwrap_or_else(|error| panic!("{ownership}: {error:#}"));
        assert!(
            graph.iter().all(|target| target.diagnostics.is_empty()),
            "{ownership}: {graph:#?}"
        );
        for package in native["packages"].as_array().unwrap() {
            let name =
                struo_frontend::AttrValue::String(package["name"].as_str().unwrap().to_owned());
            let target = graph
                .iter()
                .find(|target| {
                    target.attrs.get("package_name") == Some(&name)
                        || target.attrs.get("cargo_package") == Some(&name)
                })
                .unwrap_or_else(|| panic!("{ownership}: missing {}: {graph:#?}", package["name"]));
            assert_eq!(
                target.attrs.get("edition"),
                Some(&struo_frontend::AttrValue::String(
                    package["edition"].as_str().unwrap().to_owned()
                )),
                "{ownership}: edition"
            );
            let Some(struo_frontend::AttrValue::Map(environment)) = target.attrs.get("rustc_env")
            else {
                panic!("missing package environment: {target:#?}")
            };
            assert_eq!(
                environment.get("CARGO_PKG_VERSION"),
                Some(&struo_frontend::AttrValue::String(
                    package["version"].as_str().unwrap().to_owned()
                )),
                "{ownership}: version"
            );
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn cargo_local_discovery_matches_native_members_defaults_and_layout() {
    let root = TempDir::new().unwrap();
    let manifest = "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\nautolib=false\n[[bin]]\nname='renamed'\npath='./src/main.rs'\n[workspace]\nmembers=['./extra/../extra']\nexclude=['excluded/../excluded']\ndefault-members=['extra/../extra']\n[dependencies]\nleaf={path='leaf'}\nalias={package='excluded',path='excluded'}\n";
    for (path, contents) in [
        ("Cargo.toml", manifest),
        ("src/lib.rs", ""),
        ("src/main.rs", "fn main() {}"),
        ("src/bin/tool/main.rs", "fn main() {}"),
        ("examples/example.rs", "fn main() {}"),
        ("tests/integration.rs", ""),
        (
            "extra/Cargo.toml",
            "[package]\nname='extra'\nversion='1.0.0'\nedition='2021'\n",
        ),
        ("extra/src/lib.rs", ""),
        (
            "leaf/Cargo.toml",
            "[package]\nname='leaf'\nversion='1.0.0'\nedition='2021'\n[lib]\nname='leaf_library'\n",
        ),
        ("leaf/src/lib.rs", ""),
        (
            "excluded/Cargo.toml",
            "[package]\nname='excluded'\nversion='1.0.0'\nedition='2021'\n",
        ),
        ("excluded/src/lib.rs", ""),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let output = Command::new("cargo")
        .args(["metadata", "--offline", "--format-version", "1"])
        .current_dir(root.path())
        .env("CARGO_HOME", root.path().join("home"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let native: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let native_members = |key: &str| {
        let mut names = native[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| {
                native["packages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| p["id"] == *id)
                    .unwrap()["name"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect::<Vec<_>>();
        names.sort();
        names
    };
    let answer: serde_json::Value = serde_json::from_str(&with_active_store(store_for(root.path(), ""), || eval_prelude_source_to_repr(format!(r#"
{prelude}
ctx = {{"label": {{"id": "cargo", "name": "cargo", "package": ""}}, "attr": {{}}, "files": {{"Cargo.toml": {manifest:?}}}}}
rustc, _, triple = _rustc_toolchain("")
metadata = _cargo_local_metadata(ctx, "Cargo.toml", rustc, triple)["metadata"]
names = {{p["id"]: p["name"] for p in metadata["packages"]}}
result = _json_encode({{"members": sorted([names[id] for id in metadata["workspace_members"]]), "defaults": sorted([names[id] for id in metadata["workspace_default_members"]]), "app_dependencies": sorted([d["name"] for n in metadata["resolve"]["nodes"] if names[n["id"]] == "app" for d in n["deps"]]), "app_targets": [{{"name": t["name"], "kind": t["kind"], "test": t["test"]}} for p in metadata["packages"] if p["name"] == "app" for t in p["targets"]]}})
"#, prelude=all_prelude_source()))).1.unwrap()).unwrap();
    assert_eq!(
        answer["members"],
        json!(native_members("workspace_members"))
    );
    assert_eq!(
        answer["defaults"],
        json!(native_members("workspace_default_members"))
    );
    let mut expected = native["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "app")
        .unwrap()["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| json!({"name": t["name"], "kind": t["kind"], "test": t["test"]}))
        .collect::<Vec<_>>();
    expected.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let mut actual = answer["app_targets"].as_array().unwrap().clone();
    actual.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    assert_eq!(actual, expected);
    let app_id = &native["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "app")
        .unwrap()["id"];
    let mut dependencies = native["resolve"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["id"] == *app_id)
        .unwrap()["deps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|dep| dep["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    dependencies.sort_unstable();
    assert_eq!(answer["app_dependencies"], json!(dependencies));
}

#[test]
fn cargo_local_dependency_features_and_inherited_resolver() {
    let root = TempDir::new().unwrap();
    for (path, text) in [
        ("Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition.workspace=true\n[workspace]\nmembers=['member']\nexclude=['dep']\n[workspace.package]\nedition='2021'\n[dependencies]\nmember={package='dep',path='dep',optional=true,features=['normal']}\n[build-dependencies]\nmember={package='dep',path='dep',features=['host']}\n"),
        ("src/lib.rs", ""),
        ("build.rs", "fn main() {}"),
        ("dep/Cargo.toml", "[package]\nname='dep'\nversion='1.0.0'\nedition='2021'\n[features]\nf=[]\nnormal=[]\nhost=[]\n"),
        ("dep/src/lib.rs", ""),
        ("member/Cargo.toml", "[package]\nname='member'\nversion='1.0.0'\n[features]\nf=[]\n"),
        ("member/src/lib.rs", ""),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let native = Command::new("cargo")
        .args([
            "tree",
            "--offline",
            "--workspace",
            "--features",
            "member/f",
            "--format",
            "{p}|{f}",
        ])
        .current_dir(root.path())
        .env("CARGO_HOME", root.path().join("home"))
        .output()
        .unwrap();
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    let tree = String::from_utf8(native.stdout).unwrap();
    assert!(tree.contains("|f,normal"), "{tree}");
    assert!(tree.contains("|f,host"), "{tree}");
    let evaluate = |feature: &str| {
        with_active_store(store_for(root.path(), ""), || eval_prelude_source_to_repr(format!(r#"
{prelude}
ctx = {{"label": {{"id": "cargo", "name": "cargo", "package": ""}}, "attr": {{"features": [{feature:?}]}}, "files": {{}}}}
rustc, _, triple = _rustc_toolchain("")
answer = _cargo_local_metadata(ctx, "Cargo.toml", rustc, triple)
result = _json_encode({{context: {{p["name"]: n["features"] for p in answer[context]["packages"] for n in answer[context]["resolve"]["nodes"] if p["id"] == n["id"]}} for context in ["metadata", "host_metadata"]}})
"#, prelude=all_prelude_source()))).1
    };
    let answer: serde_json::Value = serde_json::from_str(&evaluate("member/f").unwrap()).unwrap();
    assert_eq!(answer["metadata"]["dep"], json!(["f", "normal"]));
    assert_eq!(answer["host_metadata"]["dep"], json!(["f", "host"]));
    assert_eq!(answer["metadata"]["member"], json!(["f"]));
    let native = Command::new("cargo")
        .args([
            "metadata",
            "--offline",
            "--format-version",
            "1",
            "--features",
            "typo",
        ])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(!native.status.success());
    assert!(evaluate("typo").unwrap_err().contains("typo"));
}

#[test]
fn cargo_local_membership_and_ignored_dependency_dev_manifests() {
    for (workspace, owner) in [
        ("", ""),
        ("[workspace]\nexclude=['vendor']\n", ""),
        ("[workspace]\nexclude=['./vendor']\n", ""),
        ("[workspace]\nexclude=['vendor']\n", "project"),
    ] {
        let root = TempDir::new().unwrap();
        let project = root.path().join(owner);
        for (path, text) in [
            ("Cargo.toml", format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\ndep={{path='vendor/dep',features=['f']}}\n{workspace}")),
            ("src/lib.rs", String::new()),
            ("vendor/dep/Cargo.toml", "[package]\nname='dep'\nversion='1.0.0'\n[features]\nf=['missing/f']\n[dev-dependencies]\nmissing={path='../missing'}\n".into()),
            ("vendor/dep/src/lib.rs", String::new()),
        ] {
            let path = project.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let native = Command::new("cargo")
            .args(["metadata", "--offline", "--format-version", "1"])
            .current_dir(&project)
            .env("CARGO_HOME", root.path().join("home"))
            .output()
            .unwrap();
        assert!(
            native.status.success(),
            "{}",
            String::from_utf8_lossy(&native.stderr)
        );
        let native: serde_json::Value = serde_json::from_slice(&native.stdout).unwrap();
        assert_eq!(native["workspace_members"].as_array().unwrap().len(), 1);
        let manifest = if owner.is_empty() {
            "Cargo.toml".to_owned()
        } else {
            format!("{owner}/Cargo.toml")
        };
        let answer = with_active_store(store_for(root.path(), owner), || eval_prelude_source_to_repr(format!(r#"
{prelude}
ctx = {{"label": {{"id": "cargo", "package": {owner:?}}}, "attr": {{}}, "files": {{}}}}
local = _cargo_local_packages(ctx, {manifest:?})
rustc, _, triple = _rustc_toolchain("")
_cargo_local_metadata(ctx, {manifest:?}, rustc, triple)
result = _json_encode({{"members": sorted([p["name"] for p in local["packages"] if p["workspace_member"]]), "packages": sorted([p["name"] for p in local["packages"]])}})
"#, prelude=all_prelude_source()))).1.unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&answer).unwrap(),
            json!({"members": ["app"], "packages": ["app", "dep"]})
        );
    }
}

#[test]
fn cargo_local_missing_literal_members_are_errors() {
    for field in ["members", "default-members"] {
        let root = TempDir::new().unwrap();
        std::fs::write(
            root.path().join("Cargo.toml"),
            format!("[workspace]\n{field}=['missing']\n"),
        )
        .unwrap();
        let native = Command::new("cargo")
            .args(["metadata", "--offline", "--format-version", "1"])
            .current_dir(root.path())
            .output()
            .unwrap();
        assert!(!native.status.success());
        let answer = with_active_store(store_for(root.path(), ""), || {
            eval_prelude_source_to_repr(format!(
                r#"
{prelude}
ctx = {{"label": {{"id": "cargo", "package": ""}}, "files": {{}}}}
result = repr(_cargo_local_packages(ctx, "Cargo.toml"))
"#,
                prelude = all_prelude_source()
            ))
        })
        .1;
        assert!(answer.unwrap_err().contains("missing"));
    }
}

#[test]
fn cargo_local_target_source_claims_match_native_path_equality() {
    let temp = TempDir::new().unwrap();
    #[cfg(unix)]
    let root = temp.path().canonicalize().unwrap();
    #[cfg(not(unix))]
    let root = temp.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
    for path in [
        root.join("src/main.rs").to_str().unwrap(),
        "src/../src/main.rs",
    ] {
        let manifest = format!("[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[[bin]]\nname='renamed'\npath='{path}'\n");
        std::fs::write(root.join("Cargo.toml"), &manifest).unwrap();
        let native = Command::new("cargo")
            .args(["metadata", "--offline", "--format-version", "1"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(native.status.success());
        let native: serde_json::Value = serde_json::from_slice(&native.stdout).unwrap();
        let mut expected = native["packages"][0]["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        expected.sort_unstable();
        let answer = with_active_store(store_for(root.as_ref(), ""), || eval_prelude_source_to_repr(format!(r#"
{prelude}
document = toml_decode({manifest:?})
package = _cargo_manifest_package(document, {root:?})
result = _json_encode(sorted([t["name"] for t in _cargo_manifest_targets(package, document, ["src/main.rs"])]))
"#, prelude=all_prelude_source(), root=root.to_str().unwrap()))).1.unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&answer).unwrap(),
            json!(expected),
            "{path}"
        );
    }
}

#[test]
fn cargo_local_development_features_reach_only_tests() {
    let root = TempDir::new().unwrap();
    for (path, text) in [
        ("Cargo.toml", "[workspace]\nmembers=['a','b']\nexclude=['extra']\nresolver='2'\n"),
        ("a/Cargo.toml", "[package]\nname='a'\nversion='1.0.0'\nedition='2021'\n[features]\nx=['dep:extra']\n[dependencies]\nextra={path='../extra',optional=true}\n"),
        ("a/src/lib.rs", ""),
        ("b/Cargo.toml", "[package]\nname='b'\nversion='1.0.0'\nedition='2021'\n[dependencies]\na={path='../a'}\n[dev-dependencies]\na={path='../a',features=['x']}\n"),
        ("b/src/lib.rs", ""),
        ("b/examples/demo.rs", "fn main() {}"),
        ("extra/Cargo.toml", "[package]\nname='extra'\nversion='1.0.0'\nedition='2021'\n"),
        ("extra/src/lib.rs", ""),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let tree = |edges: &str| {
        let native = Command::new("cargo")
            .args([
                "tree",
                "--offline",
                "--workspace",
                "-e",
                edges,
                "--prefix",
                "none",
                "--format",
                "{p}|{f}",
            ])
            .current_dir(root.path())
            .env("CARGO_HOME", root.path().join("home"))
            .output()
            .unwrap();
        assert!(
            native.status.success(),
            "{}",
            String::from_utf8_lossy(&native.stderr)
        );
        String::from_utf8(native.stdout).unwrap()
    };
    let build = tree("no-dev");
    assert!(!build.contains("extra"), "{build}");
    assert!(tree("all").contains("|x"));
    let answer = with_active_store(store_for(root.path(), ""), || eval_prelude_source_to_repr(format!(r#"
{prelude}
ctx = {{"label": {{"id": "cargo", "name": "cargo", "package": ""}}, "attr": {{}}, "files": {{"Cargo.toml": {manifest:?}}}}}
resolved = _cargo_workspace_resolver(ctx)
result = _json_encode(dict({{t["name"]: [t["attrs"].get("features"), sorted(t.get("deps") or [])] for t in resolved["targets"]}}, roots = sorted(resolved["roots"])))
"#, prelude = all_prelude_source(), manifest = std::fs::read_to_string(root.path().join("Cargo.toml")).unwrap()))).1.unwrap();
    let targets: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(targets["cargo_a"], json!([[], []]));
    assert_eq!(targets["cargo_b"], json!([[], ["./cargo_a"]]));
    assert_eq!(targets["cargo_a-dev"], json!([["x"], ["./extra-1.0.0"]]));
    assert_eq!(targets["cargo_b_unit_tests"][1], json!(["./cargo_a-dev"]));
    assert_eq!(targets["cargo_a_unit_tests"][0], json!(["x"]));
    assert_eq!(
        targets["cargo_b_bin_demo"][1],
        json!(["./cargo_a-dev", "./cargo_b-dev"])
    );
    assert_eq!(targets["roots"], json!(["cargo_a", "cargo_b"]));
}

#[test]
fn cargo_local_selection_scopes_features_to_requested_members() {
    let root = TempDir::new().unwrap();
    for (path, text) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers=['a','b','dev_helper']\nexclude=['shared','ws_only']\nresolver='2'\n",
        ),
        (
            "a/Cargo.toml",
            "[package]\nname='a'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nshared={path='../shared'}\n[build-dependencies]\nshared={path='../shared',features=['build_only']}\n[dev-dependencies]\ndev_helper={path='../dev_helper'}\n",
        ),
        ("a/src/lib.rs", ""),
        ("a/build.rs", "fn main() {}"),
        (
            "b/Cargo.toml",
            "[package]\nname='b'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nshared={path='../shared',features=['ws']}\n",
        ),
        ("b/src/lib.rs", ""),
        (
            "dev_helper/Cargo.toml",
            "[package]\nname='dev_helper'\nversion='1.0.0'\nedition='2021'\n",
        ),
        ("dev_helper/src/lib.rs", ""),
        (
            "shared/Cargo.toml",
            "[package]\nname='shared'\nversion='1.0.0'\nedition='2021'\n[features]\nbuild_only=[]\nws=['dep:ws_only']\n[dependencies]\nws_only={path='../ws_only',optional=true}\n",
        ),
        ("shared/src/lib.rs", ""),
        (
            "ws_only/Cargo.toml",
            "[package]\nname='ws_only'\nversion='1.0.0'\nedition='2021'\n",
        ),
        ("ws_only/src/lib.rs", ""),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    let resolve = |requested: &[&str]| -> serde_json::Value {
        let answer = with_active_store(store_for(root.path(), ""), || {
            eval_prelude_source_to_repr(format!(
                r#"
{prelude}
ctx = {{
    "label": {{"id": "cargo", "name": "cargo", "package": ""}},
    "attr": {{}},
    "files": {{"Cargo.toml": {manifest:?}}},
    "requested_targets": {requested:?},
}}
resolved = _cargo_workspace_resolver(ctx)
result = _json_encode({{t["name"]: sorted(t["attrs"].get("features") or []) for t in resolved["targets"]}})
"#,
                prelude = all_prelude_source(),
                manifest = std::fs::read_to_string(root.path().join("Cargo.toml")).unwrap(),
            ))
        })
        .1
        .unwrap();
        serde_json::from_str(&answer).unwrap()
    };

    // Leaf `a`: `shared` does NOT get `ws` from unselected `b`, `ws_only` is absent,
    // `shared-host` gets `build_only`, and dev-only member `dev_helper` is present for tests.
    let only_a = resolve(&["cargo_a"]);
    assert_eq!(only_a["shared-1.0.0"], json!([]));
    assert_eq!(only_a["shared-1.0.0-host"], json!(["build_only"]));
    assert!(only_a.get("ws_only-1.0.0").is_none(), "{only_a}");
    assert!(only_a.get("cargo_b").is_none(), "{only_a}");
    assert!(only_a.get("cargo_dev_helper").is_some(), "{only_a}");

    // Sibling `b`: `shared` gets `ws` and `ws_only` appears, while `build_only` is absent.
    let only_b = resolve(&["cargo_b"]);
    assert_eq!(only_b["shared-1.0.0"], json!(["ws"]));
    assert!(only_b.get("ws_only-1.0.0").is_some(), "{only_b}");
    assert!(only_b.get("shared-1.0.0-host").is_none(), "{only_b}");
    assert!(only_b.get("cargo_a").is_none(), "{only_b}");

    // Both `a` and `b`: unifies features across both (`shared` gets `ws`, host keeps `build_only`).
    let both = resolve(&["cargo_a", "cargo_b"]);
    assert_eq!(both["shared-1.0.0"], json!(["ws"]));
    assert_eq!(both["shared-1.0.0-host"], json!(["build_only"]));
    assert!(both.get("ws_only-1.0.0").is_some(), "{both}");

    // Empty selection (full workspace, e.g. `struo query`): unifies everything.
    let all = resolve(&[]);
    assert_eq!(all["shared-1.0.0"], json!(["ws"]));
    assert_eq!(all["shared-1.0.0-host"], json!(["build_only"]));
    assert!(all.get("ws_only-1.0.0").is_some(), "{all}");
}

#[test]
fn cargo_local_host_only_workspace_member_links_host_variant_deps() {
    let root = TempDir::new().unwrap();
    for (path, text) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers=['app','macros','macro_support']\nexclude=['shared']\nresolver='2'\n",
        ),
        (
            "app/Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nmacros={path='../macros'}\nshared={path='../shared',features=['target_only']}\n",
        ),
        ("app/src/lib.rs", ""),
        (
            "macros/Cargo.toml",
            "[package]\nname='macros'\nversion='1.0.0'\nedition='2021'\n[lib]\nproc-macro=true\n[dependencies]\nmacro_support={path='../macro_support'}\nshared={path='../shared',features=['host_only']}\n",
        ),
        ("macros/src/lib.rs", ""),
        (
            "macro_support/Cargo.toml",
            "[package]\nname='macro_support'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nshared={path='../shared',features=['host_only']}\n",
        ),
        ("macro_support/src/lib.rs", ""),
        (
            "shared/Cargo.toml",
            "[package]\nname='shared'\nversion='1.0.0'\nedition='2021'\n[features]\ntarget_only=[]\nhost_only=[]\n",
        ),
        ("shared/src/lib.rs", ""),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    let answer = with_active_store(store_for(root.path(), ""), || {
        eval_prelude_source_to_repr(format!(
            r#"
{prelude}
ctx = {{
    "label": {{"id": "cargo", "name": "cargo", "package": ""}},
    "attr": {{}},
    "files": {{"Cargo.toml": {manifest:?}}},
    "requested_targets": ["cargo_app"],
}}
resolved = _cargo_workspace_resolver(ctx)
result = _json_encode({{t["name"]: sorted(t.get("deps") or []) for t in resolved["targets"]}})
"#,
            prelude = all_prelude_source(),
            manifest = std::fs::read_to_string(root.path().join("Cargo.toml")).unwrap(),
        ))
    })
    .1
    .unwrap();
    let deps: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(
        deps["cargo_macro_support"],
        json!(["./shared-1.0.0-host"]),
        "{deps}"
    );
    assert_eq!(
        deps["cargo_macros"],
        json!(["./cargo_macro_support", "./shared-1.0.0-host"]),
        "{deps}"
    );
    assert_eq!(
        deps["cargo_app"],
        json!(["./cargo_macros", "./shared-1.0.0"]),
        "{deps}"
    );
}
