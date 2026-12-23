use super::*;
use sha2::{Digest, Sha256};

fn resolve(body: &str) -> Result<serde_json::Value, String> {
    let source = format!(
        "{}\n{}\n{}\n{}\n{}",
        include_str!("../../prelude/common.star"),
        include_str!("../../prelude/go_state.star"),
        include_str!("../../prelude/go_resolution.star"),
        r#"
def state(path, requires = {}, go = "1.22", root = "", replacements = [], excludes = []):
    return {"module": path, "go": go, "root": root,
        "requires": [{"path": name, "version": version} for name, version in requires.items()],
        "replacements": replacements, "excludes": excludes}
def replace(path, version, new, new_version = ""):
    return {"path": path, "version": version, "replacement_path": new, "replacement_version": new_version}
"#,
        body,
    );
    let text = eval_prelude_source_to_repr(source)?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

#[test]
fn go_inventory_tracks_imported_modules_and_effective_replacements() {
    let source = format!(
        "{}\n{}",
        go_prelude_source(),
        r#"
root = _go_state_parse("module app\ngo 1.22\nreplace example.com/local => ./internal/customer-secret/fork\n", "go.mod")
root["root"] = ""
policies = _go_resolution_policies([root], None, {"app": root})
state = {
    "package": "", "module": "app", "workspace_modules": ["app", "sibling"],
    "result": "root-ready", "name": "root", "relative": ".", "test": False,
    "entry": {"ImportPath": "app", "Name": "main"}, "names": {"app": "root"},
    "sources": {
        "app": {"path": "app", "version": "", "local": "."},
        "sibling": {"path": "sibling", "version": "", "local": "sibling"},
        "example.com/public": {"path": "example.com/public", "version": "v1.2.3", "local": ""},
        "example.com/original": {"path": "example.com/replacement", "version": "v2.3.4", "local": ""},
        "example.com/local": _go_resolution_source("example.com/local", "v1.0.0", policies, {"app": root}, None),
        "example.com/unused": {"path": "example.com/unused", "version": "v9.9.9", "local": ""},
        "example.com/versioned": {"path": "example.com/versioned", "version": "v2.0.0", "local": ""},
    },
    "metadata": {
        "cache/download/example.com/public/@v/v1.2.3.ziphash": "h1:public",
        "cache/download/example.com/replacement/@v/v2.3.4.ziphash": "h1:replacement",
        "cache/download/example.com/versioned/@v/v2.0.0.ziphash": "h1:versioned",
    },
    "download_policy": {}, "vendor": "", "modules": [], "graph_files": [],
    "cgo": False, "go": "go", "goos": "linux", "goarch": "amd64", "tags": [], "toolchain": {},
}
records = [{"ImportPath": path, "Module": {"Path": module}} for path, module in [
    ("app", "app"), ("sibling", "sibling"), ("fmt", ""),
    ("example.com/public/a", "example.com/public"), ("example.com/public/b", "example.com/public"),
    ("example.com/original", "example.com/original"), ("example.com/local", "example.com/local"),
]]
records.append({"ImportPath": "example.com/versioned", "Module": {"Path": "example.com/versioned", "Version": "v1.0.0"}})
def inventories():
    normal = _go_package_lower(state, records)[0]["attrs"]["_dependency_inventories"]
    state["download_policy"] = {"GOPRIVATE": "example.com/*"}
    private = _go_package_lower(state, records)[0]["attrs"]["_dependency_inventories"]
    return _json_encode([normal, private])
result = inventories()
"#,
    );
    let text = eval_prelude_source_to_repr(source).unwrap();
    let result: serde_json::Value = serde_json::from_str(&text).unwrap();
    let records = result[0].as_array().unwrap();
    assert_eq!(records.len(), 5);
    assert_eq!(records[0]["resolver_family"], "go.v1");
    assert_eq!(records[1]["name"], "example.com/local");
    assert_eq!(records[1]["version"], "");
    assert_eq!(
        records[1]["source_id"],
        hex::encode(Sha256::digest(
            b"go.source.v1\npath:internal/customer-secret/fork"
        ))
    );
    assert!(!text.contains("customer-secret"));
    assert_eq!(records[2]["name"], "example.com/replacement");
    assert_eq!(records[2]["version"], "v2.3.4");
    assert!(records[2].get("osv_ecosystem").is_none());
    assert_eq!(records[3]["osv_ecosystem"], "Go");
    assert_eq!(records[3]["osv_version"], "v1.2.3");
    assert_eq!(records[4]["name"], "example.com/versioned");
    assert_eq!(records[4]["version"], "v2.0.0");
    assert_eq!(records[4]["osv_version"], "v2.0.0");
    assert!(result[1]
        .as_array()
        .unwrap()
        .iter()
        .all(|record| record.get("osv_ecosystem").is_none()));
}

#[test]
fn go_vendored_inventory_retains_effective_remote_and_unversioned_local_replacements() {
    let source = format!(
        "{}\n{}",
        go_prelude_source(),
        r##"
def workspace_root():
    return "/workspace"
vendor_text = "# example.com/old v1.0.0 => example.com/new v1.8.1\n## explicit\nexample.com/old/sub\n# example.com/local v1.0.0 => ./local\n## explicit\nexample.com/local\n"
def host_file_read(path):
    return vendor_text
root = _go_state_parse("module example.com/app\ngo 1.22\nrequire example.com/old v1.0.0\nrequire example.com/local v1.0.0\nreplace example.com/old => example.com/new v1.8.1\nreplace example.com/local => ./local\n", "go.mod")
root["root"] = ""
state = _go_package_state({
    "roots": [root], "workspace": None, "summaries": {}, "checksums": [], "package": "",
    "go": "go", "toolchain": {}, "download_policy": {}, "result": "root-ready",
    "packages": {"vendor": "vendor", "vendor_manifest": "vendor/modules.txt", "vendor_modules": _go_vendor_modules(vendor_text),
        "inventory": [], "runtime_reads": {}, "cgo_includes": {}, "cgo": False, "goos": "linux", "goarch": "amd64"},
}, {"selected": {"example.com/app": "", "example.com/old": "v1.0.0", "example.com/local": "v1.0.0"}})
state.update({"entry": {"ImportPath": "example.com/app", "Name": "main"}, "name": "app", "names": {"example.com/app": "app"}, "relative": ".", "test": False, "modules": []})
records = [{"ImportPath": path, "Module": {"Path": path}} for path in ["example.com/app", "example.com/local", "example.com/old"]]
result = _json_encode(_go_package_lower(state, records)[0]["attrs"]["_dependency_inventories"])
"##,
    );
    let text = eval_prelude_source_to_repr(source).unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(records.as_array().unwrap().len(), 3);
    assert_eq!(records[1]["name"], "example.com/local");
    assert_eq!(records[1]["version"], "");
    assert_eq!(records[2]["name"], "example.com/new");
    assert_eq!(records[2]["version"], "v1.8.1");
    assert!(records
        .as_array()
        .unwrap()
        .iter()
        .all(|record| record.get("osv_ecosystem").is_none()));
}

#[test]
fn explicit_go_vendor_inventory_preserves_replacements_and_owner_identity() {
    let temp = tempfile::tempdir().unwrap();
    for owner in ["a", "b"] {
        let root = temp.path().join(owner);
        std::fs::create_dir_all(root.join("vendor")).unwrap();
        for path in ["example.com/old/sub", "example.com/local"] {
            let directory = root.join("vendor").join(path);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join("value.go"), "package value\n").unwrap();
        }
        std::fs::write(root.join("go.mod"), "module app\ngo 1.22\nrequire example.com/old v1.0.0\nrequire example.com/local v1.0.0\nreplace example.com/old => example.com/new v1.8.1\nreplace example.com/local => ./local\n").unwrap();
        std::fs::write(
            root.join("go.sum"),
            "example.com/new v1.8.1 h1:replacement\n",
        )
        .unwrap();
        std::fs::write(root.join("vendor/modules.txt"), "# example.com/old v1.0.0 => example.com/new v1.8.1\n## explicit\nexample.com/old/sub\n# example.com/local v1.0.0 => ./local\n## explicit\nexample.com/local\n").unwrap();
    }
    std::fs::write(
        temp.path().join("struo.star"),
        "def deps():\n    go_dependencies(name = \"deps\", srcs = [\"go.mod\", \"go.sum\", \"vendor/modules.txt\"])\n\ndirectory(\"a\", deps)\ndirectory(\"b\", deps)\n",
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(temp.path()).unwrap();
    let diagnostics = struo_frontend::validate_workspace_graph(temp.path(), &graph).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let mut source_ids = Vec::new();
    for owner in ["a", "b"] {
        let targets = graph
            .iter()
            .filter(|target| target.label.package == owner)
            .collect::<Vec<_>>();
        let deps = targets
            .iter()
            .find(|target| target.kind == "go_dependencies")
            .unwrap();
        let coverage = serde_json::to_value(&deps.attrs["_dependency_inventory"]).unwrap();
        assert_eq!(coverage["resolver_family"], "go.v1");
        let modules = targets
            .iter()
            .filter(|target| target.kind == "go_module")
            .collect::<Vec<_>>();
        assert_eq!(modules.len(), 2);
        for module in modules {
            assert!(deps.deps.contains(&module.label.id));
            let inventory = serde_json::to_value(&module.attrs["_dependency_inventory"]).unwrap();
            assert!(inventory.get("osv_ecosystem").is_none());
            if module.attrs["module_path"].as_str() == Some("example.com/old") {
                assert_eq!(inventory["name"], "example.com/new");
                assert_eq!(inventory["version"], "v1.8.1");
                source_ids.push(inventory["source_id"].clone());
            } else {
                assert_eq!(inventory["name"], "example.com/local");
                assert_eq!(inventory["version"], "");
            }
        }
    }
    assert_eq!(source_ids.len(), 2);
    assert_ne!(source_ids[0], source_ids[1]);
}

#[test]
fn go_vendored_package_closure_keeps_transitive_module_edges_without_reprobing() {
    let source = format!(
        "{}\n{}",
        go_prelude_source(),
        r#"
def _go_native_load_errors(records):
    return []
def _go_package_lower(state, records):
    return state["modules"]
state = {
    "vendor": "vendor", "modules": ["example.com/direct"], "round": 1,
    "sources": {"example.com/direct": {"version": "v1.0.0"}, "example.com/indirect": {"version": "v1.1.0"}},
    "selected": {"example.com/direct": "v1.0.0", "example.com/indirect": "v1.1.0"},
    "module_names": {"example.com/direct": "direct", "example.com/indirect": "indirect"},
    "result": "root-ready", "name": "root", "package": "", "relative": ".", "test": False,
    "entry": {"Name": "main"}, "inventory": [], "go": "", "cgo": False,
    "toolchain": {}, "graph_files": [], "sum_files": [], "work": "",
}
records = [{"Imports": ["example.com/indirect/sub"], "Module": {"Path": "example.com/direct", "Version": "v1.0.0"}}]
result = _json_encode(_go_package_round(state, records))
"#
    );
    let text = eval_prelude_source_to_repr(source).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&text).unwrap(),
        serde_json::json!({"targets": ["example.com/direct", "example.com/indirect"]})
    );
}

#[test]
fn go_resolution_keeps_superseded_requirements_and_prunes_unloaded_nodes() {
    let result = resolve(
        r#"
roots = [state("app", {"a": "v1.0.0", "b": "v1.0.0"})]
summaries = {
    "a@v1.0.0": state("a", {"c": "v1.9.0"}, go = "1.16"),
    "a@v1.1.0": state("a"),
    "b@v1.0.0": state("b", {"a": "v1.1.0", "unused": "v1.0.0"}),
    "c@v1.9.0": state("c", go = "1.16"),
}
result = _json_encode(_go_resolve_versions(roots, summaries))
"#,
    )
    .unwrap();
    assert_eq!(
        result["selected"],
        serde_json::json!({"app":"", "a":"v1.1.0", "b":"v1.0.0", "c":"v1.9.0", "unused":"v1.0.0"})
    );
    assert_eq!(
        result["loaded"],
        serde_json::json!(["a@v1.0.0", "b@v1.0.0", "c@v1.9.0"])
    );
    assert_eq!(result["settled"], true);
}

#[test]
fn go_resolution_requests_missing_metadata_without_publishing_settled_choices() {
    let result = resolve(
        r#"
result = _json_encode(_go_resolve_versions([state("app", {"a":"v1.0.0", "b":"v1.2.0"})], {}))
"#,
    )
    .unwrap();
    assert_eq!(result["settled"], false);
    assert_eq!(result["requests"].as_object().unwrap().len(), 2);
    assert_eq!(result["requests"]["b@v1.2.0"]["version"], "v1.2.0");
}

#[test]
fn go_resolution_workspace_loads_upgraded_versions_and_honors_overrides() {
    let result = resolve(r#"
left = state("left", {"a":"v1.0.0"}, root = "left", replacements = [replace("a", "", "../wrong")])
right = state("right", {"a":"v1.2.0"}, root = "right", replacements = [replace("a", "", "../also-wrong")])
work = {"go":"1.22", "root":"", "replacements":[replace("a", "v1.0.0", "./old"), replace("a", "", "./current")]}
summaries = {"local:old":state("ignored", {"c":"v1.7.0"}), "local:current":state("ignored", {"c":"v1.8.0"}), "c@v1.7.0":state("c"), "c@v1.8.0":state("c")}
result = _json_encode(_go_resolve_versions([left, right], summaries, work))
"#).unwrap();
    assert_eq!(result["selected"]["a"], "v1.2.0");
    assert_eq!(result["selected"]["c"], "v1.8.0");
    assert_eq!(result["sources"]["a@v1.0.0"]["local"], "old");
    assert_eq!(result["sources"]["a@v1.2.0"]["local"], "current");
    assert_eq!(result["settled"], true);
}

#[test]
fn go_resolution_version_order_covers_numeric_prereleases_and_pseudo_versions() {
    let result = resolve(
        r#"
result = _json_encode([
    _go_version_greater("v1.10.0", "v1.9.99"),
    _go_version_greater("v2.0.0-rc.10", "v2.0.0-rc.2"),
    _go_version_greater("v2.0.0", "v2.0.0-rc.99"),
    _go_version_greater("v0.0.0-20260102000000-aaaaaaaaaaaa", "v0.0.0-20260101000000-ffffffffffff"),
    _go_version_greater("v1.2.3+incompatible", "v1.2.3"),
    _go_version_greater("v1.2.3-alpha", "v1.2.3-alpha.1"),
])
"#,
    )
    .unwrap();
    assert_eq!(
        result,
        serde_json::json!([true, true, true, true, false, false])
    );
}

#[test]
fn go_resolution_same_remote_replacement_agrees_across_member_directories() {
    let result = resolve(r#"
left = state("left", {"a":"v1.0.0"}, root = "left", replacements = [replace("a", "", "mirror", "v1.5.0")])
right = state("right", {"a":"v1.0.0"}, root = "right", replacements = [replace("a", "", "mirror", "v1.5.0")])
result = _json_encode(_go_resolve_versions([left, right], {"mirror@v1.5.0":state("mirror")}, {"go":"1.22", "replacements":[]}))
"#).unwrap();
    assert_eq!(result["settled"], true);
    assert_eq!(result["selected"]["a"], "v1.0.0");
}

#[test]
fn go_resolution_exclusions_apply_to_dependency_edges_not_dependency_local_policy() {
    let result = resolve(r#"
roots = [state("app", {"a":"v1.0.0", "b":"v1.0.0"}, excludes = [{"path":"c", "version":"v1.9.0"}])]
summaries = {"a@v1.0.0":state("a", {"c":"v1.9.0"}), "b@v1.0.0":state("b", {"c":"v1.4.0"}, excludes = [{"path":"c", "version":"v1.4.0"}])}
result = _json_encode(_go_resolve_versions(roots, summaries))
"#).unwrap();
    assert_eq!(result["selected"]["c"], "v1.4.0");
    assert_eq!(result["settled"], true);
}

#[test]
fn go_resolution_normalizes_local_policy_and_checks_unused_conflicts() {
    let result = resolve(r#"
left = state("left", {"a":"v1.0.0"}, root = "left", replacements = [replace("a", "", "../shared")])
right = state("right", {"a":"v1.0.0"}, root = "right", replacements = [replace("a", "", "../shared")])
result = _json_encode(_go_resolve_versions([left, right], {}, {"go":"1.22", "replacements":[]}))
"#).unwrap();
    assert!(result["requests"].get("local:shared").is_some());
    let error = resolve(
        r#"
left = state("left", replacements = [replace("a", "", "mirror", "v1.0.0")])
right = state("right", replacements = [replace("a", "", "mirror", "v1.1.0")])
result = _json_encode(_go_resolve_versions([left, right], {}, {"replacements":[]}))
"#,
    )
    .unwrap_err();
    assert!(
        error.contains("Conflicting Go workspace replacements"),
        "{error}"
    );
}

#[test]
fn go_resolution_keeps_main_module_sources_and_rejects_workspace_main_override() {
    let result = resolve(
        r#"
app = state("app", root = "app", replacements = [replace("app", "", "../wrong")])
result = _json_encode(_go_resolve_versions([app], {}, {"go":"1.22", "replacements":[]}))
"#,
    )
    .unwrap();
    assert_eq!(result["sources"]["app@"]["local"], "app");
    let error = resolve(r#"
result = _json_encode(_go_resolve_versions([state("app")], {}, {"replacements":[replace("app", "", "./wrong")]}))
"#).unwrap_err();
    assert!(error.contains("workspace main module"), "{error}");
}

#[test]
fn go_resolution_budgets_unique_loads_at_exact_boundary() {
    let result = resolve(
        r#"
requirements = {"dep" + str(i):"v1.0.0" for i in range(100)}
summaries = {path + "@v1.0.0":state(path, requirements, go = "1.16") for path in requirements}
graph = _go_resolve_versions([state("app", requirements, go = "1.16")], summaries, limit = 100)
result = _json_encode([graph["settled"], len(graph["loaded"])])
"#,
    )
    .unwrap();
    assert_eq!(result, serde_json::json!([true, 100]));
    let error = resolve(r#"
result = _json_encode(_go_resolve_versions([state("app", {"a":"v1.0.0", "b":"v1.0.0"})], {}, limit = 1))
"#).unwrap_err();
    assert!(error.contains("work limit"), "{error}");
}

#[test]
fn go_resolution_validates_strict_language_requirements_before_settling() {
    let error = resolve(r#"
result = _json_encode(_go_resolve_versions([state("app", {"a":"v1.0.0"}, go = "1.22")], {"a@v1.0.0":state("a", go = "1.99.0")}))
"#).unwrap_err();
    assert!(error.contains("Go language version"), "{error}");
}

#[test]
fn go_resolution_orders_language_prereleases_before_patch_zero() {
    let result = resolve(r#"
result = _json_encode(_go_resolve_versions([state("app", {"a":"v1.0.0"}, go = "1.27.0")], {"a@v1.0.0":state("a", go = "1.27rc1")}))
"#).unwrap();
    assert_eq!(result["settled"], true);
    let result = resolve(r#"
result = _json_encode([_go_language_key("1.27") < _go_language_key("1.27beta1"), _go_language_key("1.27beta2") < _go_language_key("1.27rc1"), _go_language_key("1.27rc1") < _go_language_key("1.27.0")])
"#).unwrap();
    assert_eq!(result, serde_json::json!([true, true, true]));
}

#[test]
fn go_resolution_main_modules_override_versioned_cycle_requirements() {
    let result = resolve(r#"
result = _json_encode(_go_resolve_versions([state("app", {"a":"v1.0.0"}, go = "1.16")], {"a@v1.0.0":state("a", {"app":"v1.9.0"}, go = "1.16")}))
"#).unwrap();
    assert_eq!(result["settled"], true);
    assert_eq!(result["selected"]["app"], "");
}

#[test]
#[allow(clippy::too_many_lines)]
fn go_owned_packages_match_native_constraints_imports_and_embeds() {
    use serde_json::{json, Value};
    use std::process::Command;

    let root = TempDir::new().unwrap();
    let write = |path: &str, text: &str| {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    for (path, text) in [
        ("go.mod", "module example.test/main\ngo 1.23\nrequire example.test/dep v1.0.0\nreplace example.test/dep => ./replacement\n"),
        ("main.go", "package mainpkg\nimport (_ \"embed\"; _ \"example.test/dep\")\n//go:embed assets\nvar Assets string\n"),
        ("main_test.go", "package mainpkg_test\nimport (_ \"example.test/main\"; _ \"example.test/main/testonly\"; \"testing\")\nfunc TestExternal(t *testing.T) {}\n"),
        ("testonly/value.go", "package testonly\nconst Value = 2\n"),
        ("platform_linux_amd64.go", "package mainpkg\nconst Platform = 1\n"),
        ("platform_windows_arm64.go", "package mainpkg\nconst Platform = 2\n"),
        ("feature.go", "//go:build arm64.v8.0\n\npackage mainpkg\nconst Feature = 1\n"),
        ("tag.go", "//go:build special\n\npackage mainpkg\nimport _ \"example.test/main/tagonly\"\n"),
        ("tagonly/value.go", "package tagonly\nconst Value = 3\n"),
        ("cgo.go", "package mainpkg\n/*\n#cgo CFLAGS: -DVALUE=7\n#cgo CPPFLAGS: -DCPP=9\n#cgo linux,amd64 LDFLAGS: -lm\n*/\nimport \"C\"\n"),
        ("ignored.go", "//go:build ignore\n\ninvalid even as an import header\n"),
        ("assets/value.txt", "value"),
        ("assets/.hidden", "hidden"),
        ("assets/vendor/value.txt", "embedded vendor-named directory"),
        ("assets/nested/go.mod", "module example.test/nested\ngo 1.23\n"),
        ("assets/nested/value.txt", "not embedded across module boundary"),
        ("replacement/go.mod", "module example.test/dep\ngo 1.23\n"),
        ("replacement/dep.go", "package dep\nimport _ \"example.test/main/tagonly\"\n"),
        ("testdata/not_package.go", "invalid"),
        ("_ignored/bad.go", "invalid"),
    ] {
        write(path, text);
    }
    let helper = include_str!("../../prelude/go_packages.star")
        .split("r'''")
        .nth(1)
        .unwrap()
        .split("'''")
        .next()
        .unwrap();
    let build_dir = TempDir::new().unwrap();
    std::fs::write(build_dir.path().join("main.go"), helper).unwrap();
    let binary = build_dir.path().join("scanner");
    let built = Command::new("go")
        .args(["build", "-o"])
        .arg(&binary)
        .arg(build_dir.path().join("main.go"))
        .env("GO111MODULE", "off")
        .env("GOWORK", "off")
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    let goroot = Command::new("go").args(["env", "GOROOT"]).output().unwrap();
    let goroot = String::from_utf8(goroot.stdout).unwrap().trim().to_owned();
    let decode = |data: &[u8]| {
        serde_json::Deserializer::from_slice(data)
            .into_iter::<Value>()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
    };
    for (goos, goarch, cgo, tags) in [
        ("linux", "amd64", false, vec![]),
        ("windows", "arm64", false, vec!["special"]),
        ("linux", "amd64", true, vec!["special"]),
    ] {
        let config = json!({"Modules": [
            {"Path": "example.test/main", "Dir": root.path(), "Main": true},
            {"Path": "example.test/dep", "Version": "v1.0.0", "Dir": root.path().join("replacement")}
        ], "Module": "example.test/main", "Pattern": ".", "Tests": true,
        "GOOS": goos, "GOARCH": goarch, "Cgo": cgo, "Tags": tags, "GOROOT": goroot});
        write("config.json", &config.to_string());
        let owned = Command::new(&binary)
            .arg(root.path().join("config.json"))
            .output()
            .unwrap();
        assert!(owned.status.success(), "{owned:?}");
        let owned = decode(&owned.stdout);
        let native = Command::new("go")
            .args(["list", "-e", "-deps", "-test", "-json", "-tags"])
            .arg(tags.join(","))
            .arg(".")
            .current_dir(root.path())
            .env("GOOS", goos)
            .env("GOARCH", goarch)
            .env("CGO_ENABLED", if cgo { "1" } else { "0" })
            .env("GOWORK", "off")
            .output()
            .unwrap();
        assert!(native.status.success(), "{native:?}");
        let native = decode(&native.stdout)
            .into_iter()
            .filter(|record| {
                record["Module"].is_object()
                    && record["ForTest"].is_null()
                    && record["ImportPath"]
                        .as_str()
                        .unwrap()
                        .strip_suffix(".test")
                        .is_none()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            owned.len(),
            native.len(),
            "package closure for {goos}/{goarch}"
        );
        for actual in &owned {
            let expected = native
                .iter()
                .find(|value| value["ImportPath"] == actual["ImportPath"])
                .unwrap();
            for field in [
                "Name",
                "GoFiles",
                "CgoFiles",
                "TestGoFiles",
                "XTestGoFiles",
                "TestImports",
                "XTestImports",
                "EmbedFiles",
                "TestEmbedFiles",
                "XTestEmbedFiles",
                "CgoCFLAGS",
                "CgoCPPFLAGS",
                "CgoLDFLAGS",
                "IgnoredGoFiles",
            ] {
                let empty = json!([]);
                let a = if actual[field].is_null() {
                    &empty
                } else {
                    &actual[field]
                };
                let e = if expected[field].is_null() {
                    &empty
                } else {
                    &expected[field]
                };
                assert_eq!(a, e, "{goos}/{goarch} {} {field}", actual["ImportPath"]);
            }
            let imports = |value: &Value| {
                value["Imports"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|path| {
                        path.as_str()
                            .filter(|path| path.starts_with("example.test/"))
                    })
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            };
            assert_eq!(imports(actual), imports(expected));
            assert_eq!(actual["Module"]["Path"], expected["Module"]["Path"]);
            assert_eq!(
                actual["Module"]["Version"].as_str().unwrap_or(""),
                expected["Module"]["Version"].as_str().unwrap_or("")
            );
        }
        write("broken.go", "package wrong\n");
        let broken = Command::new(&binary)
            .arg(root.path().join("config.json"))
            .output()
            .unwrap();
        assert!(broken.status.success(), "{broken:?}");
        assert!(decode(&broken.stdout)
            .iter()
            .any(|record| record["Error"]["Err"]
                .as_str()
                .unwrap_or("")
                .contains("found packages")));
        std::fs::remove_file(root.path().join("broken.go")).unwrap();
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("value.txt", root.path().join("assets/link.txt")).unwrap();
        let owned = Command::new(&binary)
            .arg(root.path().join("config.json"))
            .output()
            .unwrap();
        assert!(owned.status.success(), "{owned:?}");
        let main = decode(&owned.stdout)
            .into_iter()
            .find(|record| record["ImportPath"] == "example.test/main")
            .unwrap();
        assert_eq!(
            main["EmbedFiles"],
            json!(["assets/value.txt", "assets/vendor/value.txt"])
        );
        for (pattern, diagnostic) in [
            ("assets/nested/value.txt", "go_embed_module_boundary"),
            ("assets/link.txt", "go_embed_unsupported"),
        ] {
            write(
                "main.go",
                &format!(
                    "package mainpkg\nimport _ \"embed\"\n//go:embed {pattern}\nvar Value string\n"
                ),
            );
            let owned = Command::new(&binary)
                .arg(root.path().join("config.json"))
                .output()
                .unwrap();
            assert!(!owned.status.success());
            assert!(
                String::from_utf8_lossy(&owned.stderr).contains(diagnostic),
                "{owned:?}"
            );
            let native = Command::new("go")
                .args(["list", "-json", "."])
                .current_dir(root.path())
                .env("GOWORK", "off")
                .output()
                .unwrap();
            assert!(!native.status.success(), "{native:?}");
        }
        write(
            "main.go",
            "package mainpkg\nimport _ \"embed\"\n//go:embed assets/value.txt\nvar Value string\n",
        );
        write("actual.txt", "real payload");
        std::fs::remove_file(root.path().join("assets/value.txt")).unwrap();
        std::os::unix::fs::symlink("../actual.txt", root.path().join("assets/value.txt")).unwrap();
        let owned = Command::new(&binary)
            .arg(root.path().join("config.json"))
            .output()
            .unwrap();
        assert!(!owned.status.success());
        assert!(String::from_utf8_lossy(&owned.stderr).contains("go_embed_unsupported"));
        let native = Command::new("go")
            .args(["list", "-json", "."])
            .current_dir(root.path())
            .env("GOWORK", "off")
            .output()
            .unwrap();
        assert!(!native.status.success());
        assert!(String::from_utf8_lossy(&native.stderr).contains("cannot embed irregular file"));
    }
}

#[test]
fn go_exact_metadata_does_not_promote_unpinned_archive_checksums() {
    let source = format!(
        "{}\n{}",
        go_prelude_source(),
        r#"
def _go_graph_round(args):
    return args["checksums"]
manifest_sum = "h1:" + "A" * 43 + "="
archive_sum = "h1:" + "B" * 42 + "A="
response = {"Path": "example.test/dep", "Version": "v1.0.0", "Sum": archive_sum, "GoModSum": manifest_sum}
args = {"source_guards": {}, "summaries": {}, "pending": {"metadata": "example.test/dep@v1.0.0"}, "checksums": ["example.test/dep v1.0.0/go.mod " + manifest_sum]}
ctx = {"args": args, "inputs": {"metadata": [{"files": {"module.mod": "module example.test/dep\ngo 1.23\n", "module.json": _json_encode(response)}}]}}
result = _json_encode(go_resolve_graph(ctx))
"#
    );
    let output = eval_prelude_source_to_repr(source).unwrap();
    let checksums: Vec<String> = serde_json::from_str(&output).unwrap();
    assert_eq!(checksums.len(), 1);
    assert!(checksums[0].contains(" v1.0.0/go.mod "));
}

#[test]
fn go_metadata_proxy_order_and_private_prefixes_do_not_leak_to_public_routes() {
    let source = format!(
        "{}\n{}",
        go_prelude_source(),
        r#"
policy = {"GOPROXY": "https://first,https://second|file:///last", "GONOPROXY": "*.private.test/team,example.test/[a-c]pp"}
result = _json_encode([
    _go_metadata_routes("public.test/module", policy),
    _go_metadata_routes("one.private.test/team/sub", policy),
    _go_metadata_routes("example.test/app/sub", policy),
    _go_metadata_private("one.private.test/other", policy["GONOPROXY"]),
    _go_metadata_private("example.test/dpp", policy["GONOPROXY"]),
    _go_metadata_private("example.test/bpp", "example.test/[^a]pp"),
    _go_metadata_private("example.test/app", "example.test/[^a]pp"),
    _go_metadata_private("one.private.test/team/sub", "*.private.test"),
    _go_metadata_private("example.test/team", "example.test/te?m"),
    _go_metadata_private("example.test/team/sub", "example.test/*/other"),
])
"#
    );
    let output = eval_prelude_source_to_repr(source).unwrap();
    let values: serde_json::Value = serde_json::from_str(&output).unwrap();
    let direct = serde_json::json!([{"proxy":"direct", "any_error":false}]);
    assert_eq!(
        values,
        serde_json::json!([
            [{"proxy":"https://first", "any_error":false}, {"proxy":"https://second", "any_error":true}, {"proxy":"file:///last", "any_error":false}],
            direct, direct, false, false, true, false, true, true, false
        ])
    );
}
