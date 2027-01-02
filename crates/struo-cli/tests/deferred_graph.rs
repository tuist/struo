#![cfg(unix)]

use std::process::Command;

const MODULE: &str = r#"
def _resolve(ctx):
    return {
        "targets": [
            {"name": "fast-metadata", "kind": "metadata", "attrs": {"slow": False}},
            {"name": "slow-metadata", "kind": "metadata", "attrs": {"slow": True}},
        ],
        "roots": ["./fast", "./slow"],
        "deferred": [
            defer_graph(key = "fast", after = ["./fast-metadata"], implementation = "expand", promises = {"fast": "compiled"}, args = {"name": "fast"}),
            defer_graph(key = "slow", after = ["./slow-metadata"], implementation = "expand", promises = {"slow": "compiled"}, args = {"name": "slow"}),
        ],
    }

def _metadata(ctx):
    out = declare_output("manifest.txt")
    if ctx["attr"]["slow"]:
        run_action(
            argv = ["/bin/sh", "-c", "i=0; until test -f fast-compiled; do i=$((i+1)); test $i -lt 300 || exit 17; sleep 0.01; done; printf slow > \"$1\"", "sh", out],
            outputs = [out],
            cacheable = False,
        )
    else:
        write_path(out, "fast")
    return {}

def expand(ctx):
    name = ctx["args"]["name"]
    return {"targets": [{"name": name, "kind": "compiled", "deps": ctx["after"], "attrs": {"value": name}}]}

def _compile(ctx):
    out = declare_output("compiled.txt")
    name = ctx["attr"]["value"]
    run_action(
        argv = ["/bin/sh", "-c", "printf '%s' \"$1\" > \"$2\"; touch \"$1-compiled\"", "sh", name, out],
        outputs = [out],
    )
    return {"value": name}

def _root(ctx):
    out = declare_output("result.txt")
    write_path(out, ",".join([dep["value"] for dep in ctx["deps"]]))
    return {}

metadata = target_kind(attrs = [attr("slow", "bool", required = True)], providers = ["metadata"], verbs = [verb("build", ["default"])], impl = _metadata)
compiled = target_kind(attrs = [attr("value", "string", required = True)], deps = [dep("deps", ["metadata"])], providers = ["compiled"], verbs = [verb("build", ["default"])], impl = _compile)
project = target_kind(deps = [dep("deps", ["compiled"])], verbs = [verb("build", ["default"])], resolver = _resolve, impl = _root)
"#;

const CONVERGENCE: &str = r#"
def _seed(ctx):
    return {"roots": ["./shared"], "deferred": [defer_graph(key = "discover", after = [], implementation = "converge", promises = {"shared": "product"}, args = {"round": 0})]}

def converge(ctx):
    if ctx["args"]["round"] == 0:
        return {
            "targets": [
                {"name": "left", "kind": "record", "srcs": ["left.json"], "attrs": {"source": "left.json"}},
                {"name": "right", "kind": "record", "srcs": ["right.json"], "attrs": {"source": "right.json"}},
            ],
            "deferred": [defer_graph(key = "converge", after = ["./right", "./left"], implementation = "converge", promises = {"shared": "product"}, args = {"round": 1}, read = {"./left": ["record.json"], "./right": ["record.json"]})],
        }
    features = {}
    for producer in sorted(ctx["inputs"].keys()):
        for tree in ctx["inputs"][producer]:
            if tree["entries"] != ["record.json"]:
                fail("metadata entries must be output-relative")
            for feature in json_decode(tree["files"]["record.json"]):
                features[feature] = True
    return {"targets": [{"name": "shared", "kind": "product", "deps": ctx["after"], "attrs": {"value": ",".join(sorted(features.keys()))}}]}

def _record(ctx):
    out = declare_output("record.json")
    copy_path(ctx["attr"]["source"], out)
    return {}

def _product(ctx):
    out = declare_output(ctx["verb"] + ".txt")
    write_path(out, ctx["attr"]["value"])
    return {"value": ctx["attr"]["value"]}

def _project(ctx):
    out = declare_output("result.txt")
    write_path(out, ctx["deps"][0]["value"])
    return {}

record = target_kind(attrs = [attr("source", "string", required = True)], providers = ["metadata"], verbs = [verb("build", ["default"])], impl = _record)
product = target_kind(attrs = [attr("value", "string", required = True)], deps = [dep("deps", ["metadata"])], providers = ["product"], verbs = [verb("build", ["default"]), verb("run", ["default"])], impl = _product)
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = _seed, impl = _project)
"#;

struct Workspace {
    root: tempfile::TempDir,
    home: std::rc::Rc<tempfile::TempDir>,
}

impl Workspace {
    fn new(module: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("modules")).unwrap();
        std::fs::write(root.path().join("modules/graph.star"), module).unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            "load('modules/graph.star', 'project')\nmodules(paths = ['modules/*.star'])\nproject(name = 'app')\n",
        ).unwrap();
        std::fs::write(root.path().join("left.json"), "[\"gamma\",\"alpha\"]").unwrap();
        std::fs::write(root.path().join("right.json"), "[\"beta\",\"alpha\"]").unwrap();
        Self {
            root,
            home: std::rc::Rc::new(tempfile::tempdir().unwrap()),
        }
    }

    /// The same sources at another path, with this workspace's caches.
    fn checkout(&self) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("modules")).unwrap();
        for file in [
            "modules/graph.star",
            "struo.star",
            "left.json",
            "right.json",
        ] {
            std::fs::copy(self.root.path().join(file), root.path().join(file)).unwrap();
        }
        Self {
            root,
            home: self.home.clone(),
        }
    }

    fn invoke(&self, args: &[&str]) -> std::process::Output {
        self.invoke_with_tracking(args, false)
    }

    fn invoke_with_tracking(&self, args: &[&str], tracking: bool) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(self.root.path())
            .args(["--format", "json"])
            .args(args)
            .env("HOME", self.home.path())
            .env("XDG_CACHE_HOME", self.home.path().join("cache"))
            .env("XDG_STATE_HOME", self.home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", if tracking { "1" } else { "0" })
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap()
    }

    fn text(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.path().join(path)).unwrap()
    }
}

#[allow(clippy::needless_pass_by_value)]
fn succeeds(output: std::process::Output) {
    assert!(
        output.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

const BUILD_DEMAND: &str = r#"
def _seed(ctx):
    return {
        "roots": ["./selected"],
        "targets": [
            {"name": "meta-a", "kind": "metadata", "attrs": {"gate": False}},
            {"name": "meta-b", "kind": "metadata", "attrs": {"gate": True}},
            {"name": "meta-unused", "kind": "metadata", "attrs": {"gate": False}},
        ],
        "deferred": [
            defer_graph(key = "selected-def", after = ["./meta-a", "./meta-b"], implementation = "define_selected", promises = {"selected": "product", "other": "product"}, build_deps = {"selected": ["./a", "./b"], "other": ["./unused"]}),
            defer_graph(key = "a-def", after = ["./meta-a"], implementation = "define_leaf", promises = {"a": "product"}, args = "a"),
            defer_graph(key = "b-def", after = ["./meta-b"], implementation = "define_leaf", promises = {"b": "product"}, args = "b"),
            defer_graph(key = "unused-def", after = ["./meta-unused"], implementation = "define_leaf", promises = {"unused": "product"}, args = "unused"),
        ],
    }

def define_selected(ctx):
    return {"targets": [{"name": "selected", "kind": "product", "deps": ["./a", "./b"], "attrs": {"value": "selected"}}, {"name": "other", "kind": "product", "deps": ["./unused"], "attrs": {"value": "other"}}]}

def define_leaf(ctx):
    return {"targets": [{"name": ctx["args"], "kind": "product", "attrs": {"value": ctx["args"]}}]}

def _metadata(ctx):
    if ctx["attr"]["gate"]:
        run_action(argv = ["/bin/sh", "-c", "i=0; until test -f a-compiled; do i=$((i+1)); test $i -lt 100 || exit 17; sleep 0.01; done; printf ready"], stdout = declare_output("metadata"), cacheable = False)
    else:
        write_path(declare_output("metadata"), "ready")
    return {}

def _product(ctx):
    value = ctx["attr"].get("value", "app")
    run_action(argv = ["/bin/sh", "-c", "touch \"$1-compiled\"", "sh", value], cacheable = False)
    write_path(declare_output("result"), value + ":" + ",".join([dep["value"] for dep in ctx["deps"]]))
    return {"value": value}

metadata = target_kind(attrs = [attr("gate", "bool", required = True)], verbs = [verb("build", ["default"])], impl = _metadata)
product = target_kind(attrs = [attr("value", "string", required = True)], deps = [dep("deps", ["product"])], providers = ["product"], verbs = [verb("build", ["default"])], impl = _product)
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = _seed, impl = _product)
"#;

#[test]
fn build_demand_runs_selected_children_before_the_consumer_definition_is_ready() {
    for requested in ["app", "selected"] {
        let workspace = Workspace::new(BUILD_DEMAND);
        succeeds(workspace.invoke(&["--cpu-limit", "4", "build", requested]));
        assert_eq!(workspace.text(".struo/out/selected/result"), "selected:a,b");
        assert!(!workspace.root.path().join("unused-compiled").exists());
        assert!(!workspace
            .root
            .path()
            .join(".struo/out/meta-unused")
            .exists());
    }
}

#[test]
fn build_inventory_reports_concrete_uncached_definitions_without_enabling_replay() {
    let module = MODULE
        .replace("printf slow >", "printf run >> uncached-runs; printf slow >")
        .replace(
            "\"deps\": ctx[\"after\"]",
            "\"deps\": ctx[\"after\"] + ctx[\"after\"], \"dependencies\": {\"tools\": ctx[\"after\"]}",
        )
        .replace(
            "deps = [dep(\"deps\", [\"metadata\"])]",
            "deps = [dep(\"deps\", [\"metadata\"]), dep(\"tools\", [\"metadata\"])]",
        );
    let workspace = Workspace::new(&module);
    let output = workspace.invoke(&["--cpu-limit", "2", "build", "app", "--graph-inventory"]);
    succeeds(output.clone());
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        record["graph_inventory"],
        serde_json::json!({
            "complete": true,
            "targets": [
                {"id": "app", "kind": "project", "deps": ["fast", "slow"]},
                {"id": "fast", "kind": "compiled", "deps": ["fast-metadata"]},
                {"id": "fast-metadata", "kind": "metadata", "deps": []},
                {"id": "slow", "kind": "compiled", "deps": ["slow-metadata"]},
                {"id": "slow-metadata", "kind": "metadata", "deps": []}
            ]
        })
    );
    assert!(!workspace
        .root
        .path()
        .join(".struo/deferred-graph.json")
        .exists());
    assert!(!workspace.invoke(&["query", "targets"]).status.success());
    assert_eq!(workspace.text("uncached-runs"), "run");
    let output = workspace.invoke(&["build", "app"]);
    succeeds(output.clone());
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(record.get("graph_inventory").is_none());
    assert_eq!(workspace.text("uncached-runs"), "runrun");
}

#[test]
fn build_inventory_projects_only_requested_sources_and_attributes() {
    let module = MODULE.replace(
        "\"kind\": \"compiled\", \"deps\":",
        "\"kind\": \"compiled\", \"srcs\": [\"right.json\", \"left.json\"], \"deps\":",
    ).replace(
        "\"attrs\": {\"value\": name}",
        "\"attrs\": {\"value\": name, \"options\": [\"second\", \"first\", \"second\"]}",
    ).replace(
        "attrs = [attr(\"value\", \"string\", required = True)]",
        "attrs = [attr(\"value\", \"string\", required = True), attr(\"options\", \"list<string>\")]",
    ).replace(
        "project = target_kind(deps",
        "project = target_kind(attrs = [attr(\"details\", \"any\")], deps",
    );
    let workspace = Workspace::new(&module);
    std::fs::write(
        workspace.root.path().join("struo.star"),
        workspace.text("struo.star").replace(
            "name = 'app'",
            "name = 'app', details = {'count': -7, 'ratio': 1.25, 'items': [True, {'name': 'nested'}]}",
        ),
    ).unwrap();
    let output = workspace.invoke(&[
        "--cpu-limit",
        "2",
        "build",
        "app",
        "--graph-inventory",
        "--graph-inventory-srcs",
        "--graph-inventory-attr",
        "value",
        "--graph-inventory-attr",
        "slow",
        "--graph-inventory-attr",
        "absent",
        "--graph-inventory-attr",
        "options",
        "--graph-inventory-attr",
        "details",
        "--graph-inventory-attr",
        "value",
    ]);
    succeeds(output.clone());
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        record["graph_inventory"],
        serde_json::json!({
            "complete": true,
            "targets": [
                {"id": "app", "kind": "project", "deps": ["fast", "slow"], "srcs": [], "attrs": {"details": {"count": -7, "ratio": 1.25, "items": [true, {"name": "nested"}]}}},
                {"id": "fast", "kind": "compiled", "deps": ["fast-metadata"], "srcs": ["right.json", "left.json"], "attrs": {"value": "fast", "options": ["second", "first", "second"]}},
                {"id": "fast-metadata", "kind": "metadata", "deps": [], "srcs": [], "attrs": {"slow": false}},
                {"id": "slow", "kind": "compiled", "deps": ["slow-metadata"], "srcs": ["right.json", "left.json"], "attrs": {"value": "slow", "options": ["second", "first", "second"]}},
                {"id": "slow-metadata", "kind": "metadata", "deps": [], "srcs": [], "attrs": {"slow": true}}
            ]
        })
    );
    let output = workspace.invoke(&[
        "build",
        "app",
        "--graph-inventory",
        "--graph-inventory-attr",
        "absent",
    ]);
    succeeds(output.clone());
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for target in record["graph_inventory"]["targets"].as_array().unwrap() {
        assert_eq!(target["attrs"], serde_json::json!({}));
        assert!(target.get("srcs").is_none());
    }
    let output = workspace.invoke(&[
        "build",
        "app",
        "--graph-inventory",
        "--graph-inventory-srcs",
    ]);
    succeeds(output.clone());
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for target in record["graph_inventory"]["targets"].as_array().unwrap() {
        assert!(target.get("attrs").is_none());
        let expected = if target["kind"] == "compiled" {
            serde_json::json!(["right.json", "left.json"])
        } else {
            serde_json::json!([])
        };
        assert_eq!(target["srcs"], expected);
    }
}

#[test]
fn build_inventory_rejects_unresolved_unrelated_definitions() {
    let workspace = Workspace::new(BUILD_DEMAND);
    let progress = workspace.root.path().join("progress.jsonl");
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(workspace.root.path())
        .args([
            "--format",
            "json",
            "--cpu-limit",
            "4",
            "build",
            "selected",
            "--graph-inventory",
        ])
        .env("HOME", workspace.home.path())
        .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
        .env("XDG_STATE_HOME", workspace.home.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_PROGRESS", &progress)
        .env_remove("TUIST_TOKEN")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("graph inventory is incomplete"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    let snapshots = std::fs::read_to_string(progress).unwrap();
    let terminal: serde_json::Value =
        serde_json::from_str(snapshots.lines().last().unwrap()).unwrap();
    assert_eq!(terminal["state"], "failed");
    assert!(!workspace.root.path().join("unused-compiled").exists());
}

#[test]
fn build_inventory_remains_available_after_a_cached_build() {
    let module = MODULE.replace("cacheable = False", "cacheable = True");
    let workspace = Workspace::new(&module);
    succeeds(workspace.invoke_with_tracking(&["--cpu-limit", "2", "build", "app"], true));
    let mut prior = None;
    for _ in 0..2 {
        let output = workspace.invoke_with_tracking(&["build", "app", "--graph-inventory"], true);
        succeeds(output.clone());
        let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(record["graph_inventory"]["complete"], true);
        assert_eq!(
            record["graph_inventory"]["targets"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        assert_eq!(record["graph_inventory"]["targets"][0]["id"], "app");
        if let Some(prior) = prior {
            assert_eq!(record["graph_inventory"], prior);
        }
        prior = Some(record["graph_inventory"].clone());
    }
    let changed = module.replacen("\"targets\": [", "\"targets\": [{\"name\": \"z-extra\", \"kind\": \"metadata\", \"attrs\": {\"slow\": False}},", 1);
    std::fs::write(workspace.root.path().join("modules/graph.star"), changed).unwrap();
    let output = workspace.invoke_with_tracking(&["build", "app", "--graph-inventory"], true);
    succeeds(output.clone());
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut expected = prior.unwrap();
    expected["targets"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"id": "z-extra", "kind": "metadata", "deps": []}));
    assert_eq!(record["graph_inventory"], expected);
}

#[test]
fn build_inventory_requires_json_and_an_explicit_target_before_execution() {
    let workspace = Workspace::new(MODULE);
    for args in [
        vec!["--format", "human", "build", "app", "--graph-inventory"],
        vec!["build", "--graph-inventory"],
        vec!["build", "--all", "--graph-inventory"],
        vec!["build", "app", "--graph-inventory", "--verify-reproducible"],
        vec!["build", "app", "--graph-inventory-srcs"],
        vec!["build", "app", "--graph-inventory-attr", "value"],
    ] {
        let output = workspace.invoke(&args);
        assert!(!output.status.success());
        assert!(!workspace.root.path().join("fast-compiled").exists());
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn build_inventory_rejects_invalid_unrelated_targets_without_partial_output() {
    let module = r#"
def _noop(ctx):
    return {}
project = target_kind(deps = [dep("deps", ["project"])], verbs = [verb("build", ["default"])], impl = _noop)
"#;
    let workspace = Workspace::new(module);
    let manifest =
        workspace.text("struo.star") + "\nproject(name = 'unrelated', deps = ['missing'])\n";
    std::fs::write(workspace.root.path().join("struo.star"), manifest).unwrap();
    succeeds(workspace.invoke(&["build", "app"]));
    let output = workspace.invoke(&["build", "app", "--graph-inventory"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("graph inventory is incomplete"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn build_inventory_output_failure_reports_failed_progress() {
    let workspace = Workspace::new(
        "def _noop(ctx):\n    return {}\nproject = target_kind(verbs = [verb(\"build\", [\"default\"])], impl = _noop)\n",
    );
    let progress = workspace.root.path().join("progress.jsonl");
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(workspace.root.path())
        .args(["--format", "json", "build", "app", "--graph-inventory"])
        .env("HOME", workspace.home.path())
        .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
        .env("XDG_STATE_HOME", workspace.home.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_PROGRESS", &progress)
        .env_remove("TUIST_TOKEN")
        .stdout(
            std::fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .unwrap(),
        )
        .output()
        .unwrap();
    assert!(!output.status.success());
    let snapshots = std::fs::read_to_string(progress).unwrap();
    let terminal: serde_json::Value =
        serde_json::from_str(snapshots.lines().last().unwrap()).unwrap();
    assert_eq!(terminal["state"], "failed");
}

#[test]
fn build_demand_children_do_not_become_definition_prerequisites() {
    let module = BUILD_DEMAND
        .replace("\"gate\": True", "\"gate\": False")
        .replace("return {\"targets\": [{\"name\": \"selected\"", "return {\"targets\": [{\"name\": \"ready\", \"kind\": \"marker\"}, {\"name\": \"selected\"")
        .replace("\"deps\": [\"./a\", \"./b\"]", "\"deps\": [\"./a\", \"./b\"], \"dependencies\": {\"definition\": [\"./ready\"]}")
        .replace("deps = [dep(\"deps\", [\"product\"])]", "deps = [dep(\"deps\", [\"product\"]), dep(\"definition\", [\"marker\"])]")
        .replace("    value = ctx[\"attr\"].get(\"value\", \"app\")", r#"    value = ctx["attr"].get("value", "app")
    if value == "a":
        run_action(argv = ["/bin/sh", "-c", "i=0; until test -f definition-ready; do i=$((i+1)); test $i -lt 100 || exit 23; sleep 0.01; done"], cacheable = False)"#)
        + r#"
def _marker(ctx):
    run_action(argv = ["/bin/sh", "-c", "touch definition-ready"], cacheable = False)
    return {}
marker = target_kind(providers = ["marker"], verbs = [verb("build", ["default"])], impl = _marker)
"#;
    let workspace = Workspace::new(&module);
    succeeds(workspace.invoke(&["--cpu-limit", "4", "build", "selected"]));
    assert_eq!(workspace.text(".struo/out/selected/result"), "selected:a,b");
    assert!(workspace.root.path().join("definition-ready").exists());
}

#[test]
fn build_demand_normalizes_local_promise_names_and_nested_references() {
    let module = BUILD_DEMAND.replace(
        "\"selected\": [\"./a\", \"./b\"]",
        "\"./selected\": [\"./b\", \"./a\", \"./a\"]",
    );
    let workspace = Workspace::new(&module);
    std::fs::create_dir(workspace.root.path().join("nested")).unwrap();
    std::fs::write(
        workspace.root.path().join("struo.star"),
        "load('modules/graph.star', 'project')\nmodules(paths = ['modules/*.star'])\ndirectory('nested', lambda: project(name = 'app'))\n",
    )
    .unwrap();
    succeeds(workspace.invoke(&["--cpu-limit", "4", "build", "nested/selected"]));
    assert_eq!(
        workspace.text(".struo/out/nested/selected/result"),
        "selected:a,b"
    );
    assert!(!workspace.root.path().join("unused-compiled").exists());
}

#[test]
fn build_demand_rejects_invalid_commitments_before_running_actions() {
    for (mapping, expected) in [
        ("\"missing\": [\"./a\"]", "is not a typed promise"),
        (
            "\"selected\": [], \"./selected\": []",
            "duplicate normalized build_deps",
        ),
        ("\"selected\": [\"./selected\"]", "cannot depend on itself"),
        (
            "\"selected\": [\"../outside\"]",
            "must not escape the project root",
        ),
    ] {
        let module = BUILD_DEMAND.replace("\"selected\": [\"./a\", \"./b\"]", mapping);
        let workspace = Workspace::new(&module);
        let output = workspace.invoke(&["build", "selected"]);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!workspace.root.path().join("a-compiled").exists());
        assert!(!workspace.root.path().join(".struo/out/meta-a").exists());
    }
}

#[test]
fn fulfilled_promises_cannot_drop_committed_build_dependencies() {
    let module = BUILD_DEMAND
        .replace("\"gate\": True", "\"gate\": False")
        .replace("\"deps\": [\"./a\", \"./b\"]", "\"deps\": [\"./b\"]");
    let workspace = Workspace::new(&module);
    let output = workspace.invoke(&["build", "selected"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("dropped committed build dependency `a`"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn build_demand_commitments_survive_continuations_and_memo_reuse() {
    for retained in [true, false] {
        let continuation = format!(
            r#"def define_selected(ctx):
    if ctx["args"] != True:
        return {{"deferred": [defer_graph(key = "finish-selected", after = [], implementation = "define_selected", promises = {{"selected": "product", "other": "product"}}, args = True, build_deps = {{"selected": {dependencies}, "other": ["./unused"]}})]}}
"#,
            dependencies = if retained {
                "[\"./b\", \"./a\"]"
            } else {
                "[\"./b\"]"
            },
        );
        let workspace =
            Workspace::new(&BUILD_DEMAND.replace("def define_selected(ctx):\n", &continuation));
        for _ in 0..2 {
            let output = workspace.invoke(&["--cpu-limit", "4", "build", "selected"]);
            if retained {
                succeeds(output);
                assert_eq!(workspace.text(".struo/out/selected/result"), "selected:a,b");
                assert!(!workspace.root.path().join("unused-compiled").exists());
            } else {
                assert!(!output.status.success());
                assert!(
                    String::from_utf8_lossy(&output.stderr)
                        .contains("dropped committed build dependency `a`"),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }
}

#[test]
fn selected_promises_share_build_demand_across_independent_continuations() {
    let module = BUILD_DEMAND
        .replace("\"roots\": [\"./selected\"]", "\"roots\": [\"./selected\", \"./second\"]")
        .replace("\"deferred\": [\n", r#""deferred": [
            defer_graph(key = "second-def", after = ["./meta-a"], implementation = "define_second", promises = {"second": "product"}, build_deps = {"second": ["./a"]}),
"#)
        .replace(r#"touch \"$1-compiled\""#, r#"touch \"$1-compiled\"; printf '%s\\n' \"$1\" >> compiled-log"#)
        + r#"
def define_second(ctx):
    if ctx["args"] != True:
        return {"deferred": [defer_graph(key = "second-finish", after = [], implementation = "define_second", promises = {"second": "product"}, args = True, build_deps = {"second": ["./a"]})]}
    return {"targets": [{"name": "second", "kind": "product", "deps": ["./a"], "attrs": {"value": "second"}}]}
"#;
    let workspace = Workspace::new(&module);
    succeeds(workspace.invoke(&["--cpu-limit", "4", "build", "app"]));
    assert_eq!(workspace.text(".struo/out/selected/result"), "selected:a,b");
    assert_eq!(workspace.text(".struo/out/second/result"), "second:a");
    let log = workspace.text("compiled-log");
    assert_eq!(log.lines().filter(|line| *line == "a").count(), 1);
    assert!(!workspace.root.path().join("unused-compiled").exists());
}

#[test]
fn definition_only_discovery_does_not_execute_committed_build_dependencies() {
    let module = r#"
def _seed(ctx):
    return {"attrs": {"_default_test_roots": ["catalog"]}, "targets": [{"name": "compile", "kind": "product"}, {"name": "metadata", "kind": "metadata"}, {"name": "unit", "kind": "suite"}], "deferred": [defer_graph(key = "catalog", after = ["./metadata"], implementation = "discover", promises = {"catalog": "catalog"}, build_deps = {"catalog": ["./compile"]})]}

def discover(ctx):
    return {"targets": [{"name": "catalog", "kind": "catalog", "deps": ["./compile"], "attrs": {"_default_test_roots": ["unit"]}}]}

def _metadata(ctx):
    run_action(argv = ["/bin/sh", "-c", "sleep 0.1; printf ready"], stdout = declare_output("metadata"), cacheable = False)
    return {}

def _compile(ctx):
    run_action(argv = ["/bin/sh", "-c", "touch compiled; exit 19"], cacheable = False)
    return {}

product = target_kind(providers = ["product"], verbs = [verb("build", ["default"])], impl = _compile)
metadata = target_kind(verbs = [verb("build", ["default"])], impl = _metadata)
suite = target_kind(verbs = [verb("test", ["default"])])
catalog = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)], deps = [dep("deps", ["product"])])
project = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)], resolver = _seed)
"#;
    let workspace = Workspace::new(module);
    succeeds(workspace.invoke(&["test"]));
    assert!(!workspace.root.path().join("compiled").exists());
}

#[test]
fn settling_every_definition_does_not_build_the_ones_that_settle_first() {
    // `slow` settles only after its metadata waits, which leaves the settled
    // `fast` ready to compile for all of that time.
    let module = MODULE.replace(
        "until test -f fast-compiled; do i=$((i+1)); test $i -lt 300 || exit 17; sleep 0.01; done;",
        "sleep 1;",
    ) + "\nsuite = target_kind(verbs = [verb(\"test\", [\"default\"])])\n";
    let workspace = Workspace::new(&module);
    let output = workspace.invoke(&["test", "--changed-path", "left.json"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no tests to run"), "{stderr}");
    for name in ["fast", "slow"] {
        assert!(workspace
            .root
            .path()
            .join(format!(".struo/out/{name}-metadata/manifest.txt"))
            .exists());
        assert!(!workspace
            .root
            .path()
            .join(format!("{name}-compiled"))
            .exists());
    }
}

#[test]
fn git_cache_only_reuses_online_graph_acquisition_without_its_origin() {
    let origin = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(origin.path())
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    };
    git(&["init", "--quiet"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.test"]);
    std::fs::write(origin.path().join("data"), "pinned bytes").unwrap();
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "fixture"]);
    let revision = git(&["rev-parse", "HEAD"]);
    let module = format!(
        r#"
def build(ctx):
    git_acquire(url = "file://{origin}", revision = "{revision}", destination = declare_output("source"), submodules = "reject", cache_only = ctx["attr"]["cache_only"])
    return {{}}
project = target_kind(attrs = [attr("cache_only", "bool", required = True)], verbs = [verb("build", ["default"])], impl = build)
"#,
        origin = origin.path().display()
    );
    let workspace = Workspace::new(&module);
    let manifest = workspace
        .text("struo.star")
        .replace("name = 'app'", "name = 'app', cache_only = False");
    let offline = manifest.replace("cache_only = False", "cache_only = True");
    std::fs::write(workspace.root.path().join("struo.star"), &offline).unwrap();
    let cold = workspace.invoke(&["build", "app"]);
    assert!(!cold.status.success());
    assert!(
        String::from_utf8_lossy(&cold.stderr).contains("cache_only"),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    std::fs::write(workspace.root.path().join("struo.star"), &manifest).unwrap();
    succeeds(workspace.invoke(&["build", "app"]));
    origin.close().unwrap();
    std::fs::remove_dir_all(workspace.root.path().join(".struo")).unwrap();
    std::fs::write(workspace.root.path().join("struo.star"), offline).unwrap();
    succeeds(workspace.invoke(&["build", "app"]));
    assert_eq!(workspace.text(".struo/out/app/source/data"), "pinned bytes");
}

#[test]
fn git_reference_metadata_replays_after_the_origin_and_outputs_are_removed() {
    for revision in ["", "git_revision = 'v1.2.3^{commit}',"] {
        let origin = tempfile::tempdir().unwrap();
        for args in [
            vec!["init", "--quiet"],
            vec![
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
                "commit",
                "--allow-empty",
                "--quiet",
                "-m",
                "fixture",
            ],
            vec!["tag", "v1.2.3"],
        ] {
            let output = Command::new("git")
                .arg("-C")
                .arg(origin.path())
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let module = format!(
            r#"
def build(ctx):
    fetch_response(url = "git+file://{origin}", destination = declare_output("refs"),
        trust_identity = "local", refresh_identity = "first", max_bytes = 8192,
        {revision}
        cache_only = ctx["attr"].get("offline", False))
    return {{}}
project = target_kind(attrs = [attr("offline", "bool", default = "false")], verbs = [verb("build", ["default"])], impl = build)
"#,
            origin = origin.path().display()
        );
        let workspace = Workspace::new(&module);
        succeeds(workspace.invoke(&["build", "app"]));
        let body = workspace.text(".struo/out/app/refs/body");
        if revision.is_empty() {
            assert!(body.contains("\trefs/tags/v1.2.3\n"), "{body}");
        } else {
            let expected = Command::new("git")
                .arg("-C")
                .arg(origin.path())
                .args(["rev-parse", "v1.2.3^{commit}"])
                .output()
                .unwrap();
            assert!(expected.status.success());
            assert_eq!(body.as_bytes(), expected.stdout);
        }
        origin.close().unwrap();
        std::fs::remove_dir_all(workspace.root.path().join(".struo")).unwrap();
        let manifest = workspace
            .text("struo.star")
            .replace("name = 'app'", "name = 'app', offline = True");
        std::fs::write(workspace.root.path().join("struo.star"), manifest).unwrap();
        succeeds(workspace.invoke(&["build", "app"]));
        assert_eq!(workspace.text(".struo/out/app/refs/body"), body);
    }
}

#[test]
fn scheduled_action_deadlines_apply_to_cached_and_uncached_commands() {
    for cacheable in [true, false] {
        let module = format!(
            r#"
def build(ctx):
    run_action(argv = ["/bin/sh", "-c", "sleep 0.3; printf late > late"],
        outputs = ["late"], timeout_ms = int(ctx["attr"].get("deadline", "50")), cacheable = {cacheable})
    return {{}}
project = target_kind(attrs = [attr("deadline", "string", default = "50")], verbs = [verb("build", ["default"])], impl = build)
"#,
            cacheable = if cacheable { "True" } else { "False" },
        );
        let workspace = Workspace::new(&module);
        let output = workspace.invoke(&["build", "app"]);
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        let expected = if cacheable {
            "action exceeded its timeout of 50ms"
        } else {
            "declared action timed out after 50ms"
        };
        assert!(stderr.contains(expected), "{stderr}");
        assert!(!workspace.root.path().join("late").exists());
        if cacheable {
            let manifest = workspace.text("struo.star");
            std::fs::write(
                workspace.root.path().join("struo.star"),
                manifest.replace("name = 'app'", "name = 'app', deadline = '1000'"),
            )
            .unwrap();
            succeeds(workspace.invoke(&["build", "app"]));
            assert_eq!(workspace.text("late"), "late");
            std::fs::remove_file(workspace.root.path().join("late")).unwrap();
            std::fs::write(
                workspace.root.path().join("struo.star"),
                manifest.replace("name = 'app'", "name = 'app', deadline = '50'"),
            )
            .unwrap();
            let output = workspace.invoke(&["build", "app"]);
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
            assert!(!workspace.root.path().join("late").exists());
        }
    }
}

#[test]
fn inherited_environment_cannot_bypass_cli_input_sandbox_with_setup() {
    let workspace = Workspace::new(
        r#"
def build(ctx):
    run_action(argv = ["/bin/sh", "-c", "touch executed"], cacheable = False,
        inherit_parent_env = True, create_dirs = ["scratch"])
    return {}
project = target_kind(verbs = [verb("build", ["default"])], impl = build)
"#,
    );
    for sandbox in ["inputs", "copied-inputs"] {
        let output = workspace.invoke(&["build", "app", "--sandbox", sandbox]);
        assert!(
            !output.status.success(),
            "inherited environment accepted under {sandbox}"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("inherit_parent_env"));
        assert!(!workspace.root.path().join("executed").exists());
        assert!(!workspace.root.path().join("scratch").exists());
    }
}

#[test]
fn contract_validation_keeps_argument_files_and_setup_private() {
    let workspace = Workspace::new(
        r#"
def build(ctx):
    args = cmd_args(["private"], use_arg_file = {"path": "scratch/args.rsp"})
    run_action(argv = ["/bin/sh", "-c", "test -d scratch/empty && test ! -e scratch/sentinel && grep -qx private scratch/args.rsp", "sh", args],
        inputs = ["scratch"], clean_paths = ["scratch"], create_dirs = ["scratch/empty"])
    run_action(argv = ["/bin/sh", "-c", "true"])
    return {}
project = target_kind(verbs = [verb("build", ["default"])], impl = build)
"#,
    );
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("args.rsp"), "original").unwrap();
    std::fs::write(source.path().join("sentinel"), "host").unwrap();
    std::os::unix::fs::symlink(source.path(), workspace.root.path().join("scratch")).unwrap();
    for args in [
        vec!["query", "validate-actions", "app", "--action", "1"],
        vec!["query", "validate-actions", "app", "--action", "0"],
    ] {
        let output = workspace.invoke(&args);
        assert_eq!(
            std::fs::read_to_string(source.path().join("args.rsp")).unwrap(),
            "original"
        );
        assert!(!source.path().join("empty").exists());
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
        assert_eq!(report["valid"], true, "{report}");
        assert_eq!(report["actions"][0]["exit_code"], 0, "{report}");
    }
}

#[test]
fn argument_file_overlays_do_not_mutate_host_sources() {
    for sandbox in ["inputs", "copied-inputs"] {
        for (cacheable, intermediate) in [(true, false), (false, false), (false, true)] {
            for linked in [false, true] {
                let module = format!(
                    r#"
def build(ctx):
    out = declare_output("result")
    args = cmd_args(["private"], use_arg_file = {{"path": "scratch/args.rsp"}})
    run_action(argv = ["/bin/sh", "-c", "cat scratch/args.rsp > \"$1\"", "sh", out, args],
        inputs = ["scratch"], outputs = [out], clean_paths = ["scratch"], create_dirs = ["scratch"],
        sandbox = "{sandbox}", cacheable = {cacheable}, intermediate = {intermediate})
    return {{}}
project = target_kind(verbs = [verb("build", ["default"])], impl = build)
"#,
                    cacheable = if cacheable { "True" } else { "False" },
                    intermediate = if intermediate { "True" } else { "False" }
                );
                let workspace = Workspace::new(&module);
                let source = tempfile::tempdir().unwrap();
                if linked {
                    std::os::unix::fs::symlink(
                        source.path(),
                        workspace.root.path().join("scratch"),
                    )
                    .unwrap();
                } else {
                    std::fs::create_dir(workspace.root.path().join("scratch")).unwrap();
                }
                let host = if linked {
                    source.path().join("args.rsp")
                } else {
                    workspace.root.path().join("scratch/args.rsp")
                };
                std::fs::write(&host, "original").unwrap();
                succeeds(workspace.invoke(&["build", "app"]));
                assert_eq!(workspace.text(".struo/out/app/result"), "private\n");
                assert_eq!(std::fs::read_to_string(host).unwrap(), "original");
            }
        }
    }
}

#[test]
fn graph_command_setup_stays_inside_input_sandboxes() {
    for sandbox in ["inputs", "copied-inputs"] {
        for (cacheable, intermediate) in [(true, false), (false, false), (false, true)] {
            let module = format!(
                r#"
def build(ctx):
    out = declare_output("result")
    run_action(argv = ["/bin/sh", "-c", "test -d scratch/empty && test ! -e scratch/sentinel && printf overlay > \"$1\"", "sh", out],
        inputs = ["scratch"], outputs = [out], clean_paths = ["scratch"], create_dirs = ["scratch/empty"],
        sandbox = "{sandbox}", cacheable = {cacheable}, intermediate = {intermediate})
    return {{}}
project = target_kind(verbs = [verb("build", ["default"])], impl = build)
"#,
                cacheable = if cacheable { "True" } else { "False" },
                intermediate = if intermediate { "True" } else { "False" }
            );
            let workspace = Workspace::new(&module);
            std::fs::create_dir(workspace.root.path().join("scratch")).unwrap();
            std::fs::write(workspace.root.path().join("scratch/sentinel"), "host").unwrap();
            succeeds(workspace.invoke(&["build", "app"]));
            assert_eq!(workspace.text(".struo/out/app/result"), "overlay");
            assert_eq!(workspace.text("scratch/sentinel"), "host");
            assert!(!workspace.root.path().join("scratch/empty").exists());
        }
    }
}

#[test]
fn a_promised_consumer_compiles_while_an_unrelated_resolution_is_blocked() {
    let workspace = Workspace::new(MODULE);
    succeeds(workspace.invoke(&["build", "app"]));
    assert!(workspace.root.path().join("fast-compiled").is_file());
    assert!(workspace.root.path().join("slow-compiled").is_file());
    assert_eq!(workspace.text(".struo/out/app/result.txt"), "fast,slow");
}

#[test]
fn a_shared_expansion_releases_ready_consumers_before_its_remaining_producers() {
    let module = MODULE
        .replace(
            r#"defer_graph(key = "fast", after = ["./fast-metadata"], implementation = "expand", promises = {"fast": "compiled"}, args = {"name": "fast"}),"#,
            r#"defer_graph(key = "batch-0", after = ["./fast-metadata", "./slow-metadata"], after_any = True, implementation = "expand_ready", promises = {"fast": "compiled", "slow": "compiled"}, args = {"pending": {"fast": "fast-metadata", "slow": "slow-metadata"}, "round": 0}),"#,
        )
        .replace(
            r#"defer_graph(key = "slow", after = ["./slow-metadata"], implementation = "expand", promises = {"slow": "compiled"}, args = {"name": "slow"}),"#,
            "",
        );
    let module = format!(
        r#"{module}
def expand_ready(ctx):
    targets = []
    pending = {{}}
    for name, producer in ctx["args"]["pending"].items():
        if producer in ctx["inputs"]:
            targets.append({{"name": name, "kind": "compiled", "deps": ["./" + producer], "attrs": {{"value": name}}}})
        else:
            pending[name] = producer
    deferred = []
    if pending:
        round = ctx["args"]["round"] + 1
        deferred.append(defer_graph(key = "batch-" + str(round), after = ["./" + producer for producer in pending.values()], after_any = True, implementation = "expand_ready", promises = {{name: "compiled" for name in pending}}, args = {{"pending": pending, "round": round}}))
    return {{"targets": targets, "deferred": deferred}}
"#
    );
    for reversed in [false, true] {
        let module = if reversed {
            module
                .replace("fast", "SWAP")
                .replace("slow", "fast")
                .replace("SWAP", "slow")
        } else {
            module.clone()
        };
        let ready = if reversed { "slow" } else { "fast" };
        let expected = if reversed { "slow,fast" } else { "fast,slow" };
        let workspace = Workspace::new(&module);
        let output = workspace.invoke(&["build", "app", "--graph-inventory"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(workspace.text(".struo/out/app/result.txt"), expected);
        let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let target = record["graph_inventory"]["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|target| target["id"] == ready)
            .unwrap();
        assert_eq!(
            target["deps"],
            serde_json::json!([format!("{ready}-metadata")])
        );
        succeeds(workspace.invoke(&["build", "app"]));
        assert_eq!(workspace.text(".struo/out/app/result.txt"), expected);
    }

    let workspace = Workspace::new(&module.replace("after_any = True, ", ""));
    assert!(!workspace.invoke(&["build", "app"]).status.success());
    assert!(!workspace.root.path().join("fast-compiled").exists());

    let workspace = Workspace::new(&module.replace(
        r#"after = ["./fast-metadata", "./slow-metadata"], after_any = True"#,
        "after = [], after_any = True",
    ));
    let output = workspace.invoke(&["build", "app"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr)
        .contains("after_any requires at least one producer"));
}

#[test]
fn an_early_finalized_consumer_invalidates_cached_metadata_and_remains_affected() {
    let module = MODULE
        .replace(r#"{"name": "fast-metadata", "kind": "metadata", "attrs""#, r#"{"name": "fast-metadata", "kind": "metadata", "srcs": ["left.json"], "attrs""#)
        .replace(r#"write_path(out, "fast")"#, r#"copy_path("left.json", out)"#)
        .replace("test -f fast-compiled", "test -f .struo/out/fast/compiled.txt")
        .replace("cacheable = False", "cacheable = True")
        .replace(r#"verb("build", ["default"])], impl = _compile"#, r#"verb("build", ["default"]), verb("test", ["default"])], impl = _compile"#)
        .replace(
            r#"defer_graph(key = "fast", after = ["./fast-metadata"], implementation = "expand", promises = {"fast": "compiled"}, args = {"name": "fast"}),"#,
            r#"defer_graph(key = "batch", after = ["./fast-metadata", "./slow-metadata"], after_any = True, implementation = "expand_early", promises = {"fast": "compiled", "slow": "compiled"}, read = {"./fast-metadata": ["manifest.txt"]}),"#,
        )
        .replace(r#"defer_graph(key = "slow", after = ["./slow-metadata"], implementation = "expand", promises = {"slow": "compiled"}, args = {"name": "slow"}),"#, "");
    let module = format!(
        r#"{module}
def expand_early(ctx):
    if "fast-metadata" not in ctx["inputs"]:
        return {{"deferred": [defer_graph(key = "wait-fast", after = ["./fast-metadata"], implementation = "expand_early", promises = {{"fast": "compiled", "slow": "compiled"}}, read = {{"./fast-metadata": ["manifest.txt"]}})]}}
    value = ",".join(sorted(json_decode(ctx["inputs"]["fast-metadata"][0]["files"]["manifest.txt"])))
    return {{"targets": [{{"name": "fast", "kind": "compiled", "attrs": {{"value": value}}}}], "deferred": [defer_graph(key = "remaining", after = ["./slow-metadata"], implementation = "expand", promises = {{"slow": "compiled"}}, args = {{"name": "slow"}})]}}
"#
    );
    let workspace = Workspace::new(&module);
    for (metadata, expected) in [
        (r#"["gamma","alpha"]"#, "alpha,gamma,slow"),
        (r#"["gamma","alpha"]"#, "alpha,gamma,slow"),
        (r#"["changed"]"#, "changed,slow"),
    ] {
        std::fs::write(workspace.root.path().join("left.json"), metadata).unwrap();
        succeeds(workspace.invoke(&["build", "app"]));
        assert_eq!(workspace.text(".struo/out/app/result.txt"), expected);
        let output = workspace.invoke(&["query", "affected-tests", "--changed-path", "left.json"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let affected: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(affected
            .as_array()
            .unwrap()
            .iter()
            .any(|test| test["id"] == "fast"));
        std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
    }
}

#[test]
fn recursive_discovery_converges_diamond_requests_before_compilation() {
    let workspace = Workspace::new(CONVERGENCE);
    succeeds(workspace.invoke(&["build", "app"]));
    assert_eq!(
        workspace.text(".struo/out/shared/build.txt"),
        "alpha,beta,gamma"
    );
    assert_eq!(
        workspace.text(".struo/out/app/result.txt"),
        "alpha,beta,gamma"
    );
    std::fs::write(workspace.root.path().join("right.json"), "[\"delta\"]").unwrap();
    succeeds(workspace.invoke(&["build", "app"]));
    assert_eq!(
        workspace.text(".struo/out/shared/build.txt"),
        "alpha,delta,gamma"
    );
}

#[test]
fn a_promised_run_uses_its_concrete_definition_without_building_it_first() {
    let workspace = Workspace::new(CONVERGENCE);
    succeeds(workspace.invoke(&["run", "shared"]));
    assert_eq!(
        workspace.text(".struo/out/shared/run.txt"),
        "alpha,beta,gamma"
    );
    assert!(!workspace
        .root
        .path()
        .join(".struo/out/shared/build.txt")
        .exists());
}

#[test]
fn an_expansion_must_fulfill_every_typed_promise() {
    let workspace = Workspace::new(&CONVERGENCE.replace(
        "\"name\": \"shared\", \"kind\": \"product\"",
        "\"name\": \"unpromised\", \"kind\": \"product\"",
    ));
    let output = workspace.invoke(&["build", "app"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr)
        .contains("did not fulfill promised target `shared`"));
}

#[test]
fn a_later_expansion_validates_the_targets_it_makes_reachable() {
    let workspace = Workspace::new(&CONVERGENCE.replace(
        "\"kind\": \"product\", \"deps\": ctx[\"after\"]",
        "\"kind\": \"product\", \"deps\": ctx[\"after\"] + [\"unrelated\"]",
    ));
    let manifest = workspace.text("struo.star")
        + "\nload('modules/graph.star', 'record')\nrecord(name = 'unrelated', srcs = ['missing.json'], source = 'missing.json')\n";
    std::fs::write(workspace.root.path().join("struo.star"), manifest).unwrap();
    let output = workspace.invoke(&["build", "app"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("for target `unrelated`: source pattern matches no files"),
        "{stderr}"
    );
}

#[test]
fn queries_never_present_unresolved_promises_as_a_complete_graph() {
    let workspace = Workspace::new(CONVERGENCE);
    for warm in [false] {
        for args in [
            vec!["query", "targets"],
            vec!["query", "tests"],
            vec!["query", "affected-tests", "--changed-path", "left.json"],
            vec!["query", "test-plan"],
            vec!["query", "MATCH (t:Target) RETURN t.id"],
        ] {
            let output = workspace.invoke(&args);
            assert!(
                !output.status.success(),
                "incomplete graph accepted, warm={warm}, args={args:?}: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"),
                "args={args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}

#[test]
fn targetless_tests_settle_catalogs_before_selecting_discovered_tests() {
    let module = CONVERGENCE
        .replace("return {\"roots\": [\"./shared\"],", "return {\"attrs\": {\"_default_test_roots\": [\"shared\"]}, \"roots\": [\"./shared\"],")
        .replace("\"attrs\": {\"value\": \",\".join(sorted(features.keys()))}", "\"attrs\": {\"value\": \",\".join(sorted(features.keys())), \"_default_test_roots\": [\"unit\"]}")
        .replace("return {\"targets\": [{\"name\": \"shared\"", "return {\"targets\": [{\"name\": \"unit\", \"kind\": \"suite\", \"srcs\": [\"unit.txt\"]}, {\"name\": \"shared\"")
        .replace("product = target_kind(attrs = [", "product = target_kind(attrs = [attr(\"_default_test_roots\", \"list<string>\", configurable = False), ")
        .replace("project = target_kind(deps =", "project = target_kind(attrs = [attr(\"_default_test_roots\", \"list<string>\", configurable = False)], deps =");
    let workspace = Workspace::new(&format!(
        "{module}\nsuite = target_kind(verbs = [verb(\"test\", [\"default\"])])\n"
    ));
    std::fs::write(workspace.root.path().join("unit.txt"), "test source").unwrap();
    succeeds(workspace.invoke(&["test"]));
    assert!(!workspace
        .root
        .path()
        .join(".struo/out/shared/build.txt")
        .exists());
    let output = workspace.invoke(&["query", "affected-tests", "--changed-path", "unit.txt"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("unit"));
}

#[test]
fn explicit_tests_preserve_initial_resolution_evidence_for_read_only_replay() {
    let module = CONVERGENCE.replace(
        "verb(\"run\", [\"default\"])",
        "verb(\"run\", [\"default\"]), verb(\"test\", [\"default\"])",
    ).replace("def _seed(ctx):", "def _seed(ctx):\n    observed = host_file_read(workspace_root() + \"/resolver-input\")");
    let workspace = Workspace::new(&module);
    std::fs::write(workspace.root.path().join("resolver-input"), "first").unwrap();
    succeeds(workspace.invoke(&["test", "shared"]));
    succeeds(workspace.invoke(&["query", "targets"]));
    std::fs::write(workspace.root.path().join("resolver-input"), "second").unwrap();
    assert!(!workspace.invoke(&["query", "targets"]).status.success());
}

#[test]
#[allow(clippy::too_many_lines)]
fn extraction_producers_replay_without_restoring_generated_state() {
    for mode in ["direct", "same-target", "cross-target", "uncached"] {
        let generated = mode != "direct";
        let record = if mode == "cross-target" {
            "    archive = ctx[\"deps\"][0][\"archive\"]\n"
        } else if generated {
            "    archive = declare_output(\"metadata.tar\")\n    copy_path(ctx[\"attr\"][\"source\"], archive)\n"
        } else {
            "    archive = ctx[\"attr\"][\"source\"]\n"
        };
        let mut module = CONVERGENCE
            .replace(
                "    out = declare_output(\"record.json\")\n    copy_path(ctx[\"attr\"][\"source\"], out)",
                &format!("{record}    out = declare_output(\"records\")\n    extract_archive(source = archive, destination = out, format = \"tar\")"),
            )
            .replace(
                "            if tree[\"entries\"] != [\"record.json\"]:\n                fail(\"metadata entries must be output-relative\")",
                "            if \"record.json\" not in tree[\"files\"]:\n                continue",
            );
        if mode == "cross-target" {
            for name in ["left", "right"] {
                module = module.replace(
                    &format!("{{\"name\": \"{name}\", \"kind\": \"record\", \"srcs\": [\"{name}.json\"], \"attrs\": {{\"source\": \"{name}.json\"}}}}"),
                    &format!("{{\"name\": \"{name}-archive\", \"kind\": \"archive\", \"srcs\": [\"{name}.json\"], \"attrs\": {{\"source\": \"{name}.json\"}}}}, {{\"name\": \"{name}\", \"kind\": \"record\", \"deps\": [\"./{name}-archive\"], \"attrs\": {{\"source\": \"unused\"}}}}"),
                );
            }
            module = module.replace(
                "record = target_kind(attrs",
                "record = target_kind(deps = [dep(\"deps\", [\"archive\"])], attrs",
            );
            module.push_str(r#"
def _archive(ctx):
    out = declare_output("metadata.tar")
    copy_path(ctx["attr"]["source"], out)
    return {"archive": out}
archive = target_kind(attrs = [attr("source", "string", required = True)], providers = ["archive"], verbs = [verb("build", ["default"])], impl = _archive)
"#);
        } else if mode == "uncached" {
            module = module.replace(
                "copy_path(ctx[\"attr\"][\"source\"], archive)",
                "run_action(argv = [\"/bin/cp\", ctx[\"attr\"][\"source\"], archive], inputs = [ctx[\"attr\"][\"source\"]], outputs = [archive], cacheable = False)",
            );
        }
        let workspace = Workspace::new(&module);
        for (name, content) in [("left.json", "[\"alpha\"]"), ("right.json", "[\"beta\"]")] {
            let file = std::fs::File::create(workspace.root.path().join(name)).unwrap();
            let mut archive = tar::Builder::new(file);
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            archive
                .append_data(&mut header, "record.json", content.as_bytes())
                .unwrap();
            archive.finish().unwrap();
        }
        succeeds(workspace.invoke(&["build", "app"]));
        assert_eq!(workspace.text(".struo/out/app/result.txt"), "alpha,beta");
        succeeds(workspace.invoke(&["build", "app"]));
        std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
        let output = workspace.invoke(&["query", "target", "shared"]);
        if mode == "uncached" {
            assert!(!output.status.success());
            assert!(!workspace.root.path().join(".struo/out").exists());
            continue;
        }
        succeeds(output);
        assert!(!workspace.root.path().join(".struo/out").exists());
        let snapshot_path = workspace.root.path().join(".struo/deferred-graph.json");
        let snapshot: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&snapshot_path).unwrap()).unwrap();
        for missing in [false, true] {
            let mut incompatible = snapshot.clone();
            if missing {
                incompatible["evidence"]
                    .as_object_mut()
                    .unwrap()
                    .remove("extractions");
            } else {
                incompatible["schema"] = "struo.deferred-graph.v2".into();
            }
            std::fs::write(&snapshot_path, serde_json::to_vec(&incompatible).unwrap()).unwrap();
            assert!(!workspace
                .invoke(&["query", "target", "shared"])
                .status
                .success());
        }
        std::fs::write(&snapshot_path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
        if generated {
            let parent = workspace.root.path().join(".struo/out/left");
            let archive_parent = if mode == "cross-target" {
                workspace.root.path().join(".struo/out/left-archive")
            } else {
                parent.clone()
            };
            let archive = archive_parent.join("metadata.tar");
            let destination = parent.join("records");
            std::fs::create_dir_all(&parent).unwrap();
            std::fs::create_dir_all(&archive_parent).unwrap();
            std::fs::write(&archive, "untrusted leftover archive").unwrap();
            std::fs::create_dir(&destination).unwrap();
            std::fs::write(destination.join("record.json"), "[\"injected\"]").unwrap();
            let output = workspace.invoke(&["query", "target", "shared"]);
            assert!(String::from_utf8_lossy(&output.stdout).contains("alpha,beta"));
            succeeds(output);
            std::fs::remove_dir_all(&destination).unwrap();
            for source_link in [false, true] {
                let alias = if source_link { &archive } else { &destination };
                if source_link {
                    std::fs::remove_file(&archive).unwrap();
                }
                std::os::unix::fs::symlink(workspace.root.path().join("absent"), alias).unwrap();
                assert!(!workspace
                    .invoke(&["query", "target", "shared"])
                    .status
                    .success());
                std::fs::remove_file(alias).unwrap();
                if source_link {
                    std::fs::write(&archive, "untrusted leftover archive").unwrap();
                }
            }
            std::fs::hard_link(&archive, &destination).unwrap();
            assert!(!workspace
                .invoke(&["query", "target", "shared"])
                .status
                .success());
            std::fs::remove_file(&destination).unwrap();
            assert_eq!(
                std::fs::read_to_string(&archive).unwrap(),
                "untrusted leftover archive"
            );
        }
        std::fs::write(
            workspace.root.path().join("left.json"),
            "changed upstream source",
        )
        .unwrap();
        assert!(!workspace
            .invoke(&["query", "target", "shared"])
            .status
            .success());
    }
}

#[test]
fn another_checkout_takes_a_settled_graph_only_while_it_describes_its_sources() {
    // The product does not depend on the records it was derived from, so
    // only resolving the graph again restores them.
    let module = CONVERGENCE.replace(
        r#""kind": "product", "deps": ctx["after"],"#,
        r#""kind": "product","#,
    );
    let first = Workspace::new(&module);
    succeeds(first.invoke(&["build", "app"]));
    assert!(first.root.path().join(".struo/out/left").exists());

    let same = first.checkout();
    assert!(!same.invoke(&["query", "target", "shared"]).status.success());
    succeeds(same.invoke(&["build", "app"]));
    assert_eq!(same.text(".struo/out/app/result.txt"), "alpha,beta,gamma");
    assert!(
        !same.root.path().join(".struo/out/left").exists(),
        "the graph was resolved again"
    );
    // The checkout keeps the graph as its own, for what never resolves one.
    succeeds(same.invoke(&["query", "target", "shared"]));
    std::fs::write(same.root.path().join("right.json"), "[\"omega\"]").unwrap();
    succeeds(same.invoke(&["build", "app"]));
    assert_eq!(same.text(".struo/out/app/result.txt"), "alpha,gamma,omega");

    // A checkout whose sources differ derives its own graph, which replaces
    // the shared one without disturbing the checkouts that settled before.
    let edited = first.checkout();
    std::fs::write(edited.root.path().join("left.json"), "[\"delta\"]").unwrap();
    succeeds(edited.invoke(&["build", "app"]));
    assert_eq!(edited.text(".struo/out/app/result.txt"), "alpha,beta,delta");
    std::fs::remove_dir_all(first.root.path().join(".struo/out")).unwrap();
    succeeds(first.invoke(&["build", "app"]));
    assert_eq!(first.text(".struo/out/app/result.txt"), "alpha,beta,gamma");
    let late = first.checkout();
    succeeds(late.invoke(&["build", "app"]));
    assert_eq!(late.text(".struo/out/app/result.txt"), "alpha,beta,gamma");
}

#[test]
fn settled_definitions_replay_without_running_metadata_actions() {
    let module = CONVERGENCE.replace(
        "verb(\"run\", [\"default\"])",
        "verb(\"run\", [\"default\"]), verb(\"test\", [\"default\"])",
    );
    for partial in [false, true] {
        let module = if partial {
            format!(r#"{}
def converge_ready(ctx):
    if not ctx["args"].get("features") and sorted(ctx["inputs"].keys()) != ["left"]:
        fail("the first replay snapshot must be partial")
    features = dict(ctx["args"].get("features", {{}}))
    for trees in ctx["inputs"].values():
        for tree in trees:
            for feature in json_decode(tree["files"]["record.json"]):
                features[feature] = True
    pending = [producer for producer in ctx["after"] if producer not in ctx["inputs"]]
    if pending:
        return {{"deferred": [defer_graph(key = "remaining", after = pending, after_any = True, implementation = "converge_ready", promises = {{"shared": "product"}}, args = {{"features": features}}, read = {{producer: ["record.json"] for producer in pending}})]}}
    return {{"targets": [{{"name": "shared", "kind": "product", "deps": ctx["after"], "attrs": {{"value": ",".join(sorted(features.keys()))}}}}]}}
"#, module
                .replace(r#"after = ["./right", "./left"], implementation = "converge""#, r#"after = ["./right", "./left"], after_any = True, implementation = "converge_ready""#)
                .replace(r#"{"name": "right", "kind": "record", "srcs""#, r#"{"name": "right", "kind": "record", "deps": ["./left"], "srcs""#)
                .replace("record = target_kind(attrs =", "record = target_kind(deps = [dep(\"deps\", [\"metadata\"])], attrs ="))
        } else {
            module.clone()
        };
        let workspace = Workspace::new(&module);
        succeeds(workspace.invoke(&["--memory-limit", "1100MiB", "build", "app"]));
        assert_eq!(
            workspace.text(".struo/out/app/result.txt"),
            "alpha,beta,gamma"
        );
        std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
        let queries = [
            vec!["query", "targets"],
            vec!["query", "tests"],
            vec!["query", "affected-tests", "--changed-path", "left.json"],
            vec!["query", "test-plan"],
            vec!["query", "MATCH (t:Target) RETURN t.id"],
            vec!["query", "target", "shared"],
            vec!["query", "verbs", "shared"],
            vec!["query", "graph-fingerprint"],
        ];
        for args in &queries {
            let output = workspace.invoke(args);
            assert!(
                output.status.success(),
                "args={args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(text.contains("shared"), "args={args:?}: {text}");
            assert!(
                !workspace.root.path().join(".struo/out").exists(),
                "read-only query restored metadata outputs: {args:?}"
            );
        }
        std::fs::write(workspace.root.path().join("left.json"), "[\"changed\"]").unwrap();
        for args in &queries {
            let output = workspace.invoke(args);
            assert!(!output.status.success(), "stale replay accepted: {args:?}");
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"),
                "args={args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                !workspace.root.path().join(".struo/out").exists(),
                "read-only query executed stale metadata producers: {args:?}"
            );
        }
        std::fs::write(
            workspace.root.path().join("left.json"),
            "[\"gamma\",\"alpha\"]",
        )
        .unwrap();
        succeeds(workspace.invoke(&["build", "app"]));
        std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
        std::fs::write(
            workspace.root.path().join("right.json"),
            "[\"changed-right\"]",
        )
        .unwrap();
        let output = workspace.invoke(&["query", "target", "shared"]);
        assert!(
            !output.status.success(),
            "the second producer's stale evidence replayed"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
        assert!(!workspace.root.path().join(".struo/out").exists());
    }
}

#[test]
fn expansion_replay_revalidates_observed_files_and_new_directory_entries() {
    let module = CONVERGENCE.replace(
        "    features = {}",
        "    features = {}\n    for name in host_read_dir(workspace_root() + \"/extras\"):\n        features[host_file_read(workspace_root() + \"/extras/\" + name).strip()] = True",
    );
    let workspace = Workspace::new(&module);
    let extras = workspace.root.path().join("extras");
    std::fs::create_dir(&extras).unwrap();
    std::fs::write(extras.join("first"), "delta").unwrap();
    for expected in [
        "alpha,beta,delta,gamma",
        "alpha,beta,delta,gamma",
        "alpha,beta,epsilon,gamma",
        "alpha,beta,epsilon,gamma,zeta",
    ] {
        if expected.contains("epsilon") {
            std::fs::write(extras.join("first"), "epsilon").unwrap();
        }
        if expected.contains("zeta") {
            std::fs::write(extras.join("second"), "zeta").unwrap();
        }
        succeeds(workspace.invoke(&["build", "app"]));
        assert_eq!(workspace.text(".struo/out/app/result.txt"), expected);
    }
}

#[test]
fn deferred_reads_allow_only_contained_dangling_links_when_unselected() {
    for (link, selected, success) in [
        ("record.json/missing", false, true),
        ("record.json/missing", true, false),
        ("missing", false, true),
        ("nested/missing", false, true),
        ("absolute-missing", false, true),
        ("absolute-record", true, true),
        ("hop/record.json", true, true),
        ("record.json", true, true),
        ("missing", true, false),
        (".", true, false),
        ("../outside", false, false),
        ("nested/../../outside", false, false),
        ("hop/missing", false, false),
        ("cycle", false, false),
    ] {
        let hop = match link {
            "hop/missing" => "../outside",
            "hop/record.json" => ".",
            _ => "record.json",
        };
        let link_target = match link {
            "absolute-missing" => r#"\"$PWD/$2-alias/missing\""#,
            "absolute-record" => r#"\"$PWD/$2-alias/record.json\""#,
            _ => link,
        };
        let mut module = CONVERGENCE
            .replace("declare_output(\"record.json\")", "declare_output(\"metadata\")")
            .replace(
                "copy_path(ctx[\"attr\"][\"source\"], out)",
                &format!(r#"run_action(argv = ["/bin/sh", "-c", "mkdir -p \"$2\"; cp \"$1\" \"$2/record.json\"; ln -s \"$PWD/$2\" \"$2-alias\"; ln -s {hop} \"$2/hop\"; ln -s {link_target} \"$2/cycle\"", "sh", ctx["attr"]["source"], out], inputs = [ctx["attr"]["source"]], outputs = [out])"#),
            )
            .replace("tree[\"entries\"] != [\"record.json\"]", "tree[\"entries\"] != [\"cycle\", \"hop\", \"record.json\"]");
        if selected {
            module = module
                .replace(": [\"record.json\"]", ": [\"cycle\"]")
                .replace(
                    "tree[\"files\"][\"record.json\"]",
                    "tree[\"files\"][\"cycle\"]",
                );
        }
        let workspace = Workspace::new(&module);
        let output = workspace.invoke(&["build", "app"]);
        assert_eq!(
            output.status.success(),
            success,
            "link={link}, selected={selected}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        if success {
            assert_eq!(
                workspace.text(".struo/out/app/result.txt"),
                "alpha,beta,gamma"
            );
        }
    }
}

#[test]
fn deferred_reads_reject_symlink_output_roots() {
    let workspace = Workspace::new(&CONVERGENCE.replace(
        "copy_path(ctx[\"attr\"][\"source\"], out)",
        r#"run_action(argv = ["/bin/sh", "-c", "ln -s \"$PWD/$1\" \"$2\"", "sh", ctx["attr"]["source"], out], inputs = [ctx["attr"]["source"]], outputs = [out])"#,
    ));
    let output = workspace.invoke(&["build", "app"]);
    assert!(!output.status.success(), "symlink output was accepted");
    assert!(String::from_utf8_lossy(&output.stderr).contains("symlink"));
    assert!(!workspace
        .root
        .path()
        .join(".struo/out/shared/build.txt")
        .exists());
}

#[test]
fn deferred_targets_are_validated_before_they_execute() {
    let workspace = Workspace::new(&CONVERGENCE.replace(
        "{\"value\": \",\".join(sorted(features.keys()))}",
        "{\"value\": \",\".join(sorted(features.keys())), \"unknown\": True}",
    ));
    let output = workspace.invoke(&["build", "app"]);
    assert!(!output.status.success(), "invalid attributes were accepted");
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown"));
    assert!(!workspace
        .root
        .path()
        .join(".struo/out/shared/build.txt")
        .exists());
}

#[test]
fn a_promised_verb_reuses_the_exact_discovery_outcomes() {
    let workspace = Workspace::new(&CONVERGENCE.replace(
        "copy_path(ctx[\"attr\"][\"source\"], out)",
        r#"run_action(argv = ["/bin/sh", "-c", "n=$(cat count-$1 2>/dev/null || printf 0); n=$((n+1)); printf '%s' \"$n\" > count-$1; printf '[\"call-%s\"]' \"$n\" > \"$2\"", "sh", ctx["attr"]["source"], out], outputs = [out], cacheable = False)"#,
    ));
    succeeds(workspace.invoke(&["run", "shared"]));
    assert_eq!(workspace.text("count-left.json"), "1");
    assert_eq!(workspace.text("count-right.json"), "1");
    assert_eq!(workspace.text(".struo/out/shared/run.txt"), "call-1");
}

#[test]
fn an_unrelated_invalid_target_does_not_block_deferred_builds() {
    use std::io::Write;
    let workspace = Workspace::new(CONVERGENCE);
    std::fs::OpenOptions::new().append(true).open(workspace.root.path().join("struo.star")).unwrap()
        .write_all(b"\nload('modules/graph.star', 'product')\nproduct(name = 'broken', deps = ['Missing'], value = 'unused')\n").unwrap();
    succeeds(workspace.invoke(&["build", "app"]));
    assert_eq!(
        workspace.text(".struo/out/app/result.txt"),
        "alpha,beta,gamma"
    );
}

#[test]
fn schema_only_promises_are_resolved_before_fallback_or_filtering() {
    let module = CONVERGENCE
        .replace(
            "\"name\": \"shared\", \"kind\": \"product\"",
            "\"name\": \"unpromised\", \"kind\": \"product\"",
        )
        .replace(", impl = _product", "");
    for target in ["shared", "app"] {
        let workspace = Workspace::new(&module);
        let output = workspace.invoke(&["build", target]);
        assert!(!output.status.success(), "unfulfilled promise was skipped");
        assert!(String::from_utf8_lossy(&output.stderr)
            .contains("did not fulfill promised target `shared`"));
    }
}

#[test]
fn metadata_commands_must_be_actions_not_nested_callback_processes() {
    let workspace = Workspace::new(&MODULE.replace(
        "def expand(ctx):",
        "def expand(ctx):\n    host_command([\"/bin/true\"])",
    ));
    let output = workspace.invoke(&["build", "app"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("metadata-producing action"));
}

#[test]
fn rediscovery_reuses_a_completed_key_but_rejects_a_conflicting_request() {
    let module = MODULE.replace(
        "    name = ctx[\"args\"][\"name\"]\n    return",
        r#"    name = ctx["args"]["name"]
    if name == "slow":
        return {
            "targets": [{"name": name, "kind": "compiled", "deps": ctx["after"], "attrs": {"value": name}}],
            "deferred": [defer_graph(key = "fast", after = ["./fast-metadata"], implementation = "expand", promises = {"fast": "compiled"}, args = {"name": "fast"})],
        }
    return"#,
    );
    let workspace = Workspace::new(&module);
    succeeds(workspace.invoke(&["build", "app"]));
    assert_eq!(workspace.text(".struo/out/app/result.txt"), "fast,slow");

    let workspace = Workspace::new(&module.replace(
        "args = {\"name\": \"fast\"})],",
        "args = {\"name\": \"changed\"})],",
    ));
    let output = workspace.invoke(&["build", "app"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("conflicting expansion key"));
}

#[test]
fn completed_requests_survive_definition_resolution_before_execution() {
    let module = r#"
def _first(args = {"left": 1, "right": 2}):
    return defer_graph(key = "first", after = [], implementation = "first", promises = {"a": "product"}, args = args)

def _seed(ctx):
    return {"roots": ["./a"], "deferred": [_first()]}

def first(ctx):
    return {
        "targets": [{"name": "a", "kind": "product", "deps": ["./b"], "attrs": {"value": "a"}}],
        "deferred": [defer_graph(key = "second", after = [], implementation = "second", promises = {"b": "product"})],
    }

def second(ctx):
    return {"targets": [{"name": "b", "kind": "product", "attrs": {"value": "b"}}], "deferred": [_first({"right": 2, "left": 1})]}

def _product(ctx):
    out = declare_output("result.txt")
    write_path(out, ctx["attr"]["value"] + "".join([dep["value"] for dep in ctx["deps"]]))
    return {"value": ctx["attr"]["value"]}

project = target_kind(resolver = _seed)
product = target_kind(attrs = [attr("value", "string", required = True)], deps = [dep("deps", ["value"])], providers = ["value"], verbs = [verb("build", ["default"])], impl = _product)
"#;
    let workspace = Workspace::new(module);
    succeeds(workspace.invoke(&["build", "a"]));
    assert_eq!(workspace.text(".struo/out/a/result.txt"), "ab");

    let conflicting = module.replace(
        "_first({\"right\": 2, \"left\": 1})",
        "_first({\"right\": 2, \"left\": 3})",
    );
    let workspace = Workspace::new(&conflicting);
    let output = workspace.invoke(&["build", "a"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("conflicting expansion key"));
}

#[test]
fn rediscovery_reuses_identical_definitions_without_retroactive_provenance() {
    let module = MODULE.replace(
        "return {\"targets\": [{\"name\": name, \"kind\": \"compiled\", \"deps\": ctx[\"after\"], \"attrs\": {\"value\": name}}]}",
        "return {\"targets\": [{\"name\": \"helper\", \"kind\": \"metadata\", \"attrs\": {\"slow\": False}}, {\"name\": name, \"kind\": \"compiled\", \"deps\": ctx[\"after\"], \"attrs\": {\"value\": name}}]}",
    );
    let workspace = Workspace::new(&module);
    succeeds(workspace.invoke(&["build", "app"]));
    assert_eq!(workspace.text(".struo/out/app/result.txt"), "fast,slow");

    let conflicting = module.replace(
        "{\"name\": \"helper\", \"kind\": \"metadata\", \"attrs\": {\"slow\": False}}",
        "{\"name\": \"helper\", \"kind\": \"metadata\", \"attrs\": {\"slow\": name == \"slow\"}}",
    );
    let workspace = Workspace::new(&conflicting);
    let output = workspace.invoke(&["build", "app"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("conflicts with existing target `helper`")
    );
}

#[test]
fn definition_producers_obey_exact_target_visibility() {
    let module = MODULE
        .replace(
            "{\"name\": \"fast-metadata\", \"kind\": \"metadata\", \"attrs\": {\"slow\": False}}",
            "{\"name\": \"fast-metadata\", \"kind\": \"metadata\", \"visibility\": [\"./fast\"], \"attrs\": {\"slow\": False}}",
        )
        .replace(
            "return {\"targets\": [{\"name\": name, \"kind\": \"compiled\", \"deps\": ctx[\"after\"], \"attrs\": {\"value\": name}}]}",
            "return {\"targets\": [{\"name\": \"helper\", \"kind\": \"metadata\", \"attrs\": {\"slow\": False}}, {\"name\": name, \"kind\": \"compiled\", \"deps\": ctx[\"after\"], \"attrs\": {\"value\": name}}]}",
        );
    let workspace = Workspace::new(&module);
    let output = workspace.invoke(&["build", "fast"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("target `helper` cannot depend on `fast-metadata`"),
        "{error}"
    );
}

#[test]
fn metadata_provenance_survives_continuations_without_provider_dependencies() {
    let module = r#"
def _seed(ctx):
    return {
        "targets": [{"name": "metadata", "kind": "metadata", "srcs": ["left.json"]}],
        "roots": ["./consumer"],
        "deferred": [defer_graph(key = "metadata", after = ["./metadata"], implementation = "read_metadata", promises = {"consumer": "product"})],
    }

def _metadata(ctx):
    out = declare_output("source.txt")
    copy_path("left.json", out)
    return {}

def read_metadata(ctx):
    return {"deferred": [defer_graph(key = "finish", after = [], implementation = "finish", promises = {"consumer": "product"}, args = {"source": ctx["outputs"]["metadata"][0]})]}

def finish(ctx):
    source = ctx["args"]["source"]
    return {"targets": [
        {"name": "barrier", "kind": "barrier", "attrs": {"source": source}},
        {"name": "consumer", "kind": "product", "dependencies": {"barrier": ["./barrier"]}, "attrs": {"source": source}},
    ]}

def _barrier(ctx):
    out = declare_output("ready")
    write_path(out, "ready")
    return {"ready": True}

def _product(ctx):
    if ctx["deps"] or ctx["deps_by_role"] != {"deps": [], "barrier": [{"ready": True}]}:
        fail("definition inputs must not become provider dependencies")
    out = declare_output("result.txt")
    copy_path(ctx["attr"]["source"], out)
    return {}

def _root(ctx):
    return {}

metadata = target_kind(verbs = [verb("build", ["default"])], impl = _metadata)
barrier = target_kind(attrs = [attr("source", "string", required = True)], providers = ["barrier"], verbs = [verb("build", ["default"])], impl = _barrier)
product = target_kind(attrs = [attr("source", "string", required = True)], deps = [dep("barrier", ["barrier"])], providers = ["artifact"], verbs = [verb("build", ["default"])], impl = _product)
project = target_kind(deps = [dep("deps", ["artifact"])], verbs = [verb("build", ["default"])], resolver = _seed, impl = _root)
"#;
    let workspace = Workspace::new(module);
    for value in ["first", "first", "changed"] {
        std::fs::write(workspace.root.path().join("left.json"), value).unwrap();
        let output = workspace.root.path().join(".struo/out/metadata/source.txt");
        if output.exists() {
            std::fs::remove_file(output).unwrap();
        }
        succeeds(workspace.invoke_with_tracking(&["build", "app"], true));
        assert_eq!(workspace.text(".struo/out/consumer/result.txt"), value);
    }
}

#[test]
fn scheduled_tests_keep_uncached_discovery_and_ignore_unrelated_promises() {
    let module = r#"
def _seed(ctx):
    return {
        "attrs": {"_default_test_roots": ["ready"]},
        "targets": [{"name": "metadata", "kind": "record", "srcs": ["left.json"]}, {"name": "static", "kind": "suite"}],
        "deferred": [
            defer_graph(key = "ready", after = ["./metadata"], implementation = "discover", promises = {"ready": "catalog"}),
            defer_graph(key = "unrelated", after = [], implementation = "unrelated", promises = {"unrelated": "catalog"}),
        ],
    }

def discover(ctx):
    return {"targets": [
        {"name": "ready", "kind": "catalog", "attrs": {"_default_test_roots": ["unit"]}},
        {"name": "unit", "kind": "suite", "srcs": ["unit.txt"]},
    ]}

def unrelated(ctx):
    fail("unrelated discovery must not run")

def _record(ctx):
    out = declare_output("record.json")
    run_action(argv = ["/bin/sh", "-c", "cat left.json > \"$1\"; printf x >> discovery-count", "sh", out], inputs = ["left.json"], outputs = [out], cacheable = False)
    return {}

record = target_kind(verbs = [verb("build", ["default"])], impl = _record)
suite = target_kind(verbs = [verb("test", ["default"])])
catalog = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)])
project = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)], resolver = _seed)
"#;
    let workspace = Workspace::new(module);
    std::fs::write(workspace.root.path().join("unit.txt"), "test source").unwrap();
    succeeds(workspace.invoke(&["test", "static", "--jobs", "2"]));
    assert!(!workspace.root.path().join("discovery-count").exists());
    succeeds(workspace.invoke(&["test", "--jobs", "2"]));
    assert_eq!(workspace.text("discovery-count"), "x");
    assert!(!workspace
        .root
        .path()
        .join(".struo/deferred-graph.json")
        .exists());
}

#[test]
fn inherited_metadata_environment_cannot_replay_stale_definitions() {
    let module = CONVERGENCE.replace(
        "copy_path(ctx[\"attr\"][\"source\"], out)",
        r#"run_action(argv = ["/bin/sh", "-c", "printf '[\"%s\"]' \"$FEATURE\" > \"$1\"", "sh", out], outputs = [out], inherit_parent_env = True)"#,
    );
    let workspace = Workspace::new(&module);
    for feature in ["alpha", "beta"] {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(workspace.root.path())
            .args(["--format", "json", "build", "app"])
            .env("FEATURE", feature)
            .env("HOME", workspace.home.path())
            .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
            .env("XDG_STATE_HOME", workspace.home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap();
        succeeds(output);
        assert_eq!(workspace.text(".struo/out/app/result.txt"), feature);
        let query = workspace.invoke(&["query", "targets"]);
        assert!(
            !query.status.success(),
            "inherited action environment requires fresh discovery"
        );
        assert!(String::from_utf8_lossy(&query.stderr).contains("deferred_graph_incomplete"));
    }
}

#[test]
fn producer_host_commands_cannot_supply_read_only_replay_evidence() {
    let module = CONVERGENCE.replace(
        "copy_path(ctx[\"attr\"][\"source\"], out)",
        "write_path(out, host_command([\"/bin/cat\", workspace_root() + \"/\" + ctx[\"attr\"][\"source\"]]))",
    );
    let workspace = Workspace::new(&module);
    succeeds(workspace.invoke(&["build", "app"]));
    // Keep the old snapshot: readers must also reject evidence written before the fix.
    assert!(workspace
        .root
        .path()
        .join(".struo/deferred-graph.json")
        .is_file());
    std::fs::write(workspace.root.path().join("left.json"), "[\"changed\"]").unwrap();
    let output = workspace.invoke(&["query", "targets"]);
    assert!(
        !output.status.success(),
        "stale producer command output replayed"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
    assert_eq!(
        workspace.text(".struo/out/shared/build.txt"),
        "alpha,beta,gamma"
    );
}

#[test]
fn settled_replay_requires_original_loading_evidence() {
    let workspace = Workspace::new(CONVERGENCE);
    succeeds(workspace.invoke(&["build", "app"]));
    let path = workspace.root.path().join(".struo/deferred-graph.json");
    let original = workspace.text(".struo/deferred-graph.json");
    for invalid in ["loading", "reference", "schema"] {
        let mut legacy: serde_json::Value = serde_json::from_str(&original).unwrap();
        match invalid {
            "loading" => assert!(legacy.as_object_mut().unwrap().remove("loading").is_some()),
            "reference" => legacy["graph"]["targets"][0]["definition"] = usize::MAX.into(),
            _ => legacy["schema"] = "struo.deferred-graph.v3".into(),
        }
        std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert!(!workspace.invoke(&["query", "targets"]).status.success());
    }
    std::fs::write(&path, original).unwrap();
    let manifest = workspace.text("struo.star");
    std::fs::write(
        workspace.root.path().join("struo.star"),
        manifest + "\n# changed loading input\n",
    )
    .unwrap();
    let output = workspace.invoke(&["query", "targets"]);
    assert!(
        !output.status.success(),
        "fresh loading reads replaced original replay evidence"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
}

#[test]
fn settled_replay_binds_original_resolver_text_and_input_membership() {
    let workspace = Workspace::new(CONVERGENCE);
    let manifest = workspace
        .text("struo.star")
        .replace("name = 'app'", "name = 'app', srcs = ['*.native']");
    std::fs::write(workspace.root.path().join("struo.star"), manifest).unwrap();
    let input = workspace.root.path().join("manifest.native");
    std::fs::write(&input, "original native text").unwrap();
    succeeds(workspace.invoke(&["build", "app"]));
    succeeds(workspace.invoke(&["query", "targets"]));
    for change in ["comment", "membership"] {
        if change == "comment" {
            std::fs::write(&input, "original native text\n# comment\n").unwrap();
        } else {
            std::fs::write(&input, "original native text").unwrap();
            std::fs::write(workspace.root.path().join("new.native"), "new input").unwrap();
        }
        let output = workspace.invoke(&["query", "targets"]);
        assert!(
            !output.status.success(),
            "stale resolver {change} evidence replayed"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
    }
}

#[test]
fn settled_replay_binds_initial_resolver_observations() {
    let module = CONVERGENCE.replace("def _seed(ctx):", "def _seed(ctx):\n    ignored = host_file_read(workspace_root() + \"/resolver-observation\")");
    let workspace = Workspace::new(&module);
    let input = workspace.root.path().join("resolver-observation");
    std::fs::write(&input, "first").unwrap();
    succeeds(workspace.invoke(&["build", "app"]));
    succeeds(workspace.invoke(&["query", "targets"]));
    std::fs::write(input, "second").unwrap();
    let output = workspace.invoke(&["query", "targets"]);
    assert!(
        !output.status.success(),
        "initial resolver observations were discarded"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
}

#[test]
fn nested_default_catalogs_resolve_required_dependencies_only() {
    let module = r#"
def _seed(ctx):
    return {
        "attrs": {"_default_test_roots": ["catalog"]},
        "targets": [
            {"name": "catalog", "kind": "catalog", "deps": ["./helper"], "attrs": {"_default_test_roots": ["unit"]}},
            {"name": "unit", "kind": "suite"},
        ],
        "deferred": [
            defer_graph(key = "helper", after = [], implementation = "helper", promises = {"helper": "catalog"}),
            defer_graph(key = "unrelated", after = [], implementation = "unrelated", promises = {"unrelated": "catalog"}),
        ],
    }

def helper(ctx):
    return {"targets": [{"name": "helper", "kind": "catalog"}]}

def unrelated(ctx):
    fail("unrelated discovery must not run")

suite = target_kind(verbs = [verb("test", ["default"])])
catalog = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)], deps = [dep("deps", ["catalog"])], providers = ["catalog"])
project = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)], resolver = _seed)
"#;
    let workspace = Workspace::new(module);
    succeeds(workspace.invoke(&["test", "--jobs", "2"]));
}

#[test]
fn deferred_inputs_reject_a_budget_smaller_than_the_required_reservation() {
    let workspace = Workspace::new(CONVERGENCE);
    let output = workspace.invoke(&["--memory-limit", "128MiB", "build", "app"]);
    assert!(
        !output.status.success(),
        "deferred input reservation was clamped"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("memory"));
}

#[test]
fn deferred_inputs_distinguish_files_from_same_named_tree_entries() {
    let module = CONVERGENCE
        .replace(
            "copy_path(ctx[\"attr\"][\"source\"], out)",
            r#"copy_path(ctx["attr"]["source"], out)
    tree = declare_output("tree")
    run_action(argv = ["/bin/sh", "-c", "mkdir -p \"$1\"; cp \"$2\" \"$1/record.json\"", "sh", tree, ctx["attr"]["source"]], outputs = [tree])"#,
        )
        .replace(
            "if tree[\"entries\"] != [\"record.json\"]:",
            r#"expected_kind = "tree" if tree["output"].endswith("/tree") else "file"
            if tree["kind"] != expected_kind:
                fail("incorrect output kind")
            if tree["entries"] != ["record.json"]:"#,
        );
    let workspace = Workspace::new(&module);
    succeeds(workspace.invoke(&["build", "app"]));
    assert_eq!(
        workspace.text(".struo/out/shared/build.txt"),
        "alpha,beta,gamma"
    );
}

#[test]
fn ambiguous_unpromised_selectors_do_not_execute_unrelated_owners() {
    let module = r#"
def _seed(ctx):
    if ctx["label"]["name"] == "other":
        return {"deferred": [defer_graph(key = "other", after = [], implementation = "unrelated", promises = {"blocked": "product"})]}
    return {"deferred": [defer_graph(key = "ready", after = [], implementation = "discover", promises = {"ready": "product"})]}

def discover(ctx):
    return {"targets": [
        {"name": "ready", "kind": "product"},
        {"name": "generated-source-v2", "kind": "product"},
    ]}

def unrelated(ctx):
    fail("unrelated owner must not run")

def _product(ctx):
    write_path(declare_output("result.txt"), ctx["label"]["name"])
    return {}

product = target_kind(verbs = [verb("build", ["default"])], impl = _product)
project = target_kind(resolver = _seed)
"#;
    let workspace = Workspace::new(module);
    let manifest = workspace.text("struo.star")
        + "\nload('modules/graph.star', 'project')\nproject(name = 'other')\n";
    std::fs::write(workspace.root.path().join("struo.star"), manifest).unwrap();
    let output = workspace.invoke(&["build", "generated-source-v2"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("no target matches `generated-source-v2`"),
        "{error}"
    );
    assert!(!error.contains("unrelated owner must not run"), "{error}");
    succeeds(workspace.invoke(&["build", "ready"]));
    assert!(!workspace
        .root
        .path()
        .join(".struo/deferred-graph.json")
        .exists());
}

#[tokio::test]
async fn scheduled_handoff_rejects_insufficient_usable_memory_without_hanging() {
    let module = r#"
def _seed(ctx):
    return {"attrs": {"_default_test_roots": ["ready"]}, "deferred": [defer_graph(key = "ready", after = [], implementation = "discover", promises = {"ready": "catalog"})]}

def discover(ctx):
    return {"targets": [
        {"name": "ready", "kind": "catalog", "attrs": {"_default_test_roots": ["first", "second"]}},
        {"name": "first", "kind": "suite", "attrs": {"payload": "x" * 1048576}},
        {"name": "second", "kind": "suite", "attrs": {"payload": "y" * 1048576}},
    ]}

def _test(ctx):
    run_action(argv = ["/bin/sh", "-c", "printf ran >> executed"], cacheable = False, resources = {"memory_bytes": 512 * 1024 * 1024})
    return {}

suite = target_kind(attrs = [attr("payload", "string")], verbs = [verb("test", ["default"])], impl = _test)
catalog = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)])
project = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)], resolver = _seed)
"#;
    let workspace = Workspace::new(module);
    let child = tokio::process::Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(workspace.root.path())
        .args([
            "--format",
            "json",
            "--memory-limit",
            "1GiB",
            "--cpu-limit",
            "2",
            "test",
            "--jobs",
            "2",
        ])
        .env("HOME", workspace.home.path())
        .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
        .env("XDG_STATE_HOME", workspace.home.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env_remove("TUIST_TOKEN")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id().unwrap()).unwrap());
    let mut wait = Box::pin(child.wait_with_output());
    let output = if let Ok(output) =
        tokio::time::timeout(std::time::Duration::from_secs(30), &mut wait).await
    {
        output.unwrap()
    } else {
        let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGINT);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), &mut wait).await;
        panic!("scheduled child waited forever behind retained discovery state");
    };
    assert!(!output.status.success());
    let report = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        report.contains("cannot fit beside retained loading/discovery state"),
        "{report}"
    );
    assert!(!workspace.root.path().join("executed").exists());
    succeeds(workspace.invoke(&[
        "--memory-limit",
        "2GiB",
        "--cpu-limit",
        "2",
        "test",
        "--jobs",
        "2",
    ]));
    assert_eq!(workspace.text("executed"), "ranran");
}

const TRACKED_RECORD: &str = r#"run_action(argv = ["/bin/cat", workspace_root() + "/" + ctx["attr"]["source"]], stdout = out, outputs = [out], env = {"PATH": "/usr/bin:/bin"}, cacheable = False, sandbox = "read-only-workspace", network = "deny", track_reads = True)"#;

/// Whether this host cannot confine read-only workspace commands, in which
/// case the build failing says so and nothing else can be checked.
fn confinement_unavailable(output: &std::process::Output) -> bool {
    let error = String::from_utf8_lossy(&output.stderr);
    !output.status.success() && cfg!(target_os = "linux") && error.contains("Landlock")
}

#[test]
fn tracked_read_only_metadata_supplies_replay_evidence() {
    for tracked in [true, false] {
        let record = if tracked {
            TRACKED_RECORD.to_owned()
        } else {
            TRACKED_RECORD.replace(", track_reads = True", "")
        };
        let module = CONVERGENCE.replace("copy_path(ctx[\"attr\"][\"source\"], out)", &record);
        let workspace = Workspace::new(&module);
        let build = workspace.invoke(&["build", "app"]);
        if confinement_unavailable(&build) {
            return;
        }
        succeeds(build);
        assert_eq!(
            workspace.text(".struo/out/app/result.txt"),
            "alpha,beta,gamma"
        );
        std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
        let output = workspace.invoke(&["query", "target", "shared"]);
        assert!(
            !workspace.root.path().join(".struo/out").exists(),
            "a read-only query ran metadata producers"
        );
        // Only the Linux tracer records every read, so only there does an
        // uncached producer's answer count as evidence.
        if !tracked || !cfg!(target_os = "linux") {
            assert!(
                !output.status.success(),
                "untracked uncached evidence replayed"
            );
            assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
            continue;
        }
        succeeds(output);
        std::fs::write(workspace.root.path().join("right.json"), "[\"changed\"]").unwrap();
        let output = workspace.invoke(&["query", "target", "shared"]);
        assert!(!output.status.success(), "a stale tracked read replayed");
        assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
        assert!(!workspace.root.path().join(".struo/out").exists());
    }
}

/// The reads are described after the command ends, when an undone edit no
/// longer shows.
#[cfg(target_os = "linux")]
#[test]
fn a_graph_planned_from_an_edit_that_was_undone_never_settles() {
    let build = |record: &str| {
        Workspace::new(&CONVERGENCE.replace("copy_path(ctx[\"attr\"][\"source\"], out)", record))
    };
    if confinement_unavailable(&build(TRACKED_RECORD).invoke(&["build", "app"])) {
        return;
    }
    // Opening a pipe to write waits until the command opens it to read, which
    // tells the test how far a command that can't write anywhere has come.
    let workspace = build(
        &TRACKED_RECORD.replace(
            r#"["/bin/cat", workspace_root() + "/" + ctx["attr"]["source"]]"#,
            r#"["/bin/sh", "-c", 'test "$2" = right.json || cat "$1/.struo/read"; cat "$1/$2"; test "$2" = right.json || cat "$1/.struo/end"', "sh", workspace_root(), ctx["attr"]["source"]]"#,
        ),
    );
    let root = workspace.root.path();
    let pipes = ["read", "end"].map(|name| root.join(".struo").join(name));
    std::fs::create_dir(root.join(".struo")).unwrap();
    succeeds(Command::new("mkfifo").args(&pipes).output().unwrap());
    let original = workspace.text("left.json");
    std::thread::scope(|scope| {
        let running = scope.spawn(|| {
            for (pipe, text) in pipes.iter().zip(["[\"changed\"]", &original]) {
                let _pipe = std::fs::OpenOptions::new().write(true).open(pipe).unwrap();
                std::fs::write(root.join("left.json"), text).unwrap();
            }
        });
        succeeds(workspace.invoke(&["build", "app"]));
        running.join().unwrap();
    });
    assert_eq!(
        workspace.text(".struo/out/app/result.txt"),
        "alpha,beta,changed"
    );
    let output = workspace.invoke(&["query", "target", "shared"]);
    assert!(
        !output.status.success(),
        "a graph of the undone edit replayed"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
    for pipe in &pipes {
        std::fs::remove_file(pipe).unwrap();
        std::fs::write(pipe, "").unwrap();
    }
    succeeds(workspace.invoke(&["build", "app"]));
    assert_eq!(
        workspace.text(".struo/out/app/result.txt"),
        "alpha,beta,gamma"
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn builds_that_each_settle_part_of_a_graph_replay_together() {
    let module = format!(
        r#"
def _seed(ctx):
    return {{
        "targets": [
            {{"name": "left", "kind": "record", "srcs": ["left.json"], "attrs": {{"source": "left.json"}}}},
            {{"name": "right", "kind": "record", "srcs": ["right.json"], "attrs": {{"source": "right.json"}}}},
        ],
        "roots": ["./first", "./second"],
        "deferred": [
            defer_graph(key = "first", after = ["./left"], implementation = "define", promises = {{"first": "product"}}, args = "first", read = {{"./left": ["record.json"]}}),
            defer_graph(key = "second", after = ["./right"], implementation = "define", promises = {{"second": "product"}}, args = "second", read = {{"./right": ["record.json"]}}),
        ],
    }}

def define(ctx):
    features = []
    for trees in ctx["inputs"].values():
        for tree in trees:
            features += json_decode(tree["files"]["record.json"])
    return {{"targets": [{{"name": ctx["args"], "kind": "product", "deps": ctx["after"], "attrs": {{"value": ",".join(sorted(features))}}}}]}}

def _record(ctx):
    out = declare_output("record.json")
    {TRACKED_RECORD}
    return {{}}

def _product(ctx):
    write_path(declare_output("value.txt"), ctx["attr"]["value"])
    return {{"value": ctx["attr"]["value"]}}

def _project(ctx):
    write_path(declare_output("result.txt"), ",".join([dep["value"] for dep in ctx["deps"]]))
    return {{}}

record = target_kind(attrs = [attr("source", "string", required = True)], providers = ["metadata"], verbs = [verb("build", ["default"])], impl = _record)
product = target_kind(attrs = [attr("value", "string", required = True)], deps = [dep("deps", ["metadata"])], providers = ["product"], verbs = [verb("build", ["default"])], impl = _product)
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = _seed, impl = _project)
"#
    );
    let workspace = Workspace::new(&module);
    let build = workspace.invoke(&["build", "first"]);
    if confinement_unavailable(&build) || !cfg!(target_os = "linux") {
        return;
    }
    succeeds(build);
    assert_eq!(workspace.text(".struo/out/first/value.txt"), "alpha,gamma");
    let output = workspace.invoke(&["query", "target", "first"]);
    assert!(!output.status.success(), "a partly settled graph replayed");
    assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));

    // What another version of Struo stored must not stop this one from storing.
    let path = workspace
        .root
        .path()
        .join(".struo/deferred-graph.partial.json");
    let stored =
        || -> serde_json::Value { serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap() };
    let key = stored()["key"].clone();
    let mut older = stored();
    older["key"] = "older".into();
    std::fs::write(&path, serde_json::to_vec(&older).unwrap()).unwrap();
    // The first build also shared its graph, which would replace this one.
    let removed = Command::new("find")
        .arg(workspace.home.path())
        .args([
            "-name",
            "partial-graphs",
            "-prune",
            "-print",
            "-exec",
            "rm",
            "-r",
            "{}",
            "+",
        ])
        .output()
        .unwrap();
    assert!(!removed.stdout.is_empty());
    succeeds(workspace.invoke(&["build", "first"]));
    assert_eq!(stored()["key"], key);

    // Another derivation, such as one scoped to another app, keeps its own
    // graph, and each finds its own again without storing it a second time.
    let manifest = workspace.text("struo.star");
    let other = manifest.replace("name = 'app'", "name = 'other'");
    std::fs::write(workspace.root.path().join("struo.star"), &other).unwrap();
    succeeds(workspace.invoke(&["build", "first"]));
    let other_key = stored()["key"].clone();
    assert_ne!(other_key, key);
    std::fs::write(workspace.root.path().join("struo.star"), &manifest).unwrap();
    succeeds(workspace.invoke(&["build", "first"]));
    assert_eq!(stored()["key"], other_key);

    succeeds(workspace.invoke(&["build", "second"]));
    assert_eq!(workspace.text(".struo/out/second/value.txt"), "alpha,beta");
    // Finishing this graph leaves the other app's progress in place.
    assert!(workspace
        .root
        .path()
        .join(format!(
            ".struo/deferred-graphs/{}.partial.json",
            other_key.as_str().unwrap()
        ))
        .exists());
    std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
    for target in ["first", "second"] {
        succeeds(workspace.invoke(&["query", "target", target]));
    }
    assert!(!workspace.root.path().join(".struo/out").exists());
    // The first build's producer read left.json; its evidence must survive
    // the second build's record.
    std::fs::write(workspace.root.path().join("left.json"), "[\"changed\"]").unwrap();
    let output = workspace.invoke(&["query", "target", "second"]);
    assert!(
        !output.status.success(),
        "the earlier build's stale evidence replayed"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"));
    assert!(!workspace.root.path().join(".struo/out").exists());
}

fn invoke_with_remote(
    workspace: &Workspace,
    args: &[&str],
    extra_env: &[(&str, &str)],
) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .arg("-C")
        .arg(workspace.root.path())
        .args(["--format", "json"])
        .args(args)
        .env("HOME", workspace.home.path())
        .env("XDG_CACHE_HOME", workspace.home.path().join("cache"))
        .env("XDG_STATE_HOME", workspace.home.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env_remove("STRUO_CACHE_PROVIDER")
        .env_remove("TUIST_TOKEN");
    for (k, v) in extra_env {
        command.env(k, v);
    }
    command.output().unwrap()
}

fn write_remote_manifest(workspace: &Workspace, store: &std::path::Path, extra_target: &str) {
    let manifest = format!(
        r"load('modules/graph.star', 'project')
use_infrastructure(cache = {{'provider': 'shared'}})
infrastructure(name = 'shared', kind = 'object_store', url = 'file://{}')
modules(paths = ['modules/*.star'])
project(name = 'app')
{extra_target}
",
        store.display()
    );
    std::fs::write(workspace.root.path().join("struo.star"), manifest).unwrap();
}

#[test]
fn partial_settled_graph_shares_across_checkouts_and_remote_cache() {
    let module = r#"
def _seed(ctx):
    return {
        "targets": [
            {"name": "left", "kind": "record", "srcs": ["left.json"], "attrs": {"source": "left.json"}},
            {"name": "right", "kind": "record", "srcs": ["right.json"], "attrs": {"source": "right.json"}},
        ],
        "roots": ["./first", "./second"],
        "deferred": [
            defer_graph(key = "first", after = ["./left"], implementation = "define", promises = {"first": "product"}, args = "first", read = {"./left": ["record.json"]}),
            defer_graph(key = "second", after = ["./right"], implementation = "define", promises = {"second": "product"}, args = "second", read = {"./right": ["record.json"]}),
        ],
    }

def define(ctx):
    features = []
    for trees in ctx["inputs"].values():
        for tree in trees:
            features += json_decode(tree["files"]["record.json"])
    return {"targets": [{"name": ctx["args"], "kind": "product", "attrs": {"value": ",".join(sorted(features))}}]}

def _record(ctx):
    out = declare_output("record.json")
    copy_path(ctx["attr"]["source"], out)
    return {}

def _product(ctx):
    write_path(declare_output("value.txt"), ctx["attr"]["value"])
    return {"value": ctx["attr"]["value"]}

def _project(ctx):
    write_path(declare_output("result.txt"), ",".join([dep["value"] for dep in ctx["deps"]]))
    return {}

record = target_kind(attrs = [attr("source", "string", required = True)], providers = ["metadata"], verbs = [verb("build", ["default"])], impl = _record)
product = target_kind(attrs = [attr("value", "string", required = True)], providers = ["product"], verbs = [verb("build", ["default"])], impl = _product)
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = _seed, impl = _project)
"#;
    let store = tempfile::tempdir().unwrap();
    let first = Workspace::new(module);
    write_remote_manifest(&first, store.path(), "");

    // Checkout 1 settles only `first`, publishing a partial snapshot to the remote store.
    succeeds(invoke_with_remote(&first, &["build", "first"], &[]));
    assert_eq!(first.text(".struo/out/first/value.txt"), "alpha,gamma");
    assert!(first.root.path().join(".struo/out/left").exists());
    assert!(!first.root.path().join(".struo/out/right").exists());

    // Checkout 2 has a completely separate local cache and shares only the remote store.
    let second = Workspace::new(module);
    write_remote_manifest(&second, store.path(), "");

    // Read-only queries never accept a partial snapshot.
    let query = invoke_with_remote(&second, &["query", "target", "first"], &[]);
    assert!(
        !query.status.success(),
        "query accepted a remote partial graph"
    );
    assert!(String::from_utf8_lossy(&query.stderr).contains("deferred_graph_incomplete"));

    // Building `first` adopts the remote partial snapshot without running `left`.
    succeeds(invoke_with_remote(&second, &["build", "first"], &[]));
    assert_eq!(second.text(".struo/out/first/value.txt"), "alpha,gamma");
    assert!(
        !second.root.path().join(".struo/out/left").exists(),
        "partial graph was not reused from remote cache"
    );

    // Adopting a partial snapshot still leaves queries rejected until every promise settles.
    let query = invoke_with_remote(&second, &["query", "target", "first"], &[]);
    assert!(
        !query.status.success(),
        "adopted partial graph answered a query"
    );
    assert!(String::from_utf8_lossy(&query.stderr).contains("deferred_graph_incomplete"));

    // Settling `second` merges seeded evidence from `first` and promotes to a complete snapshot.
    succeeds(invoke_with_remote(&second, &["build", "second"], &[]));
    assert_eq!(second.text(".struo/out/second/value.txt"), "alpha,beta");
    std::fs::remove_dir_all(second.root.path().join(".struo/out")).unwrap();
    for target in ["first", "second"] {
        succeeds(invoke_with_remote(
            &second,
            &["query", "target", target],
            &[],
        ));
    }
    assert!(!second.root.path().join(".struo/out").exists());

    // Evidence from `first` (`left.json`) survived promotion and invalidates the complete snapshot.
    std::fs::write(second.root.path().join("left.json"), "[\"changed\"]").unwrap();
    let stale = invoke_with_remote(&second, &["query", "target", "second"], &[]);
    assert!(
        !stale.status.success(),
        "stale evidence from the remote partial snapshot still replayed"
    );
    assert!(String::from_utf8_lossy(&stale.stderr).contains("deferred_graph_incomplete"));

    // Checkout 3 (fresh, empty local cache) adopts the promoted remote complete snapshot.
    let third = Workspace::new(module);
    write_remote_manifest(&third, store.path(), "");
    succeeds(invoke_with_remote(&third, &["build", "first"], &[]));
    assert!(!third.root.path().join(".struo/out/left").exists());
    assert!(!third.root.path().join(".struo/out/right").exists());
    succeeds(invoke_with_remote(
        &third,
        &["query", "target", "second"],
        &[],
    ));
}

#[test]
fn per_step_remote_expansion_reuses_matching_step_and_rejects_stale_observations() {
    let module = r#"
def _seed(ctx):
    return {
        "targets": [
            {"name": "left", "kind": "record", "srcs": ["left.json"], "attrs": {"source": "left.json"}},
        ],
        "roots": ["./first"],
        "deferred": [
            defer_graph(key = "first", after = ["./left"], implementation = "define", promises = {"first": "product"}, args = "first", read = {"./left": ["record.json"]}),
        ],
    }

def define(ctx):
    features = []
    for trees in ctx["inputs"].values():
        for tree in trees:
            features += json_decode(tree["files"]["record.json"])
    extra = host_file_read(workspace_root() + "/extra.txt").strip()
    features.append(extra)
    return {"targets": [{"name": ctx["args"], "kind": "product", "attrs": {"value": ",".join(sorted(features))}}]}

def _record(ctx):
    out = declare_output("record.json")
    copy_path(ctx["attr"]["source"], out)
    return {}

def _product(ctx):
    write_path(declare_output("value.txt"), ctx["attr"]["value"])
    return {"value": ctx["attr"]["value"]}

def _project(ctx):
    write_path(declare_output("result.txt"), ",".join([dep["value"] for dep in ctx["deps"]]))
    return {}

def _extra(ctx):
    write_path(declare_output("extra.txt"), "ok")
    return {}

record = target_kind(attrs = [attr("source", "string", required = True)], providers = ["metadata"], verbs = [verb("build", ["default"])], impl = _record)
product = target_kind(attrs = [attr("value", "string", required = True)], providers = ["product"], verbs = [verb("build", ["default"])], impl = _product)
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = _seed, impl = _project)
extra_kind = target_kind(verbs = [verb("build", ["default"])], impl = _extra)
"#;
    let store = tempfile::tempdir().unwrap();
    let first = Workspace::new(module);
    write_remote_manifest(&first, store.path(), "");
    std::fs::write(first.root.path().join("extra.txt"), "one\n").unwrap();

    // Checkout 1 expands `first` and publishes the per-step record to the remote store.
    let out1 = invoke_with_remote(&first, &["build", "first"], &[("RUST_LOG", "struo=debug")]);
    succeeds(out1);
    assert_eq!(first.text(".struo/out/first/value.txt"), "alpha,gamma,one");

    // Checkout 2 has a different workspace seed (extra unrelated target) so whole-graph
    // replay misses, and an empty local cache so local memo misses, but the same `first`
    // step and `extra.txt` hit the per-step remote expansion cache.
    let second = Workspace::new(module);
    write_remote_manifest(
        &second,
        store.path(),
        "\nload('modules/graph.star', 'extra_kind')\nextra_kind(name = 'unrelated')\n",
    );
    std::fs::write(second.root.path().join("extra.txt"), "one\n").unwrap();
    let out2 = invoke_with_remote(&second, &["build", "first"], &[("RUST_LOG", "struo=debug")]);
    let stderr2 = String::from_utf8_lossy(&out2.stderr).into_owned();
    succeeds(out2);
    assert_eq!(second.text(".struo/out/first/value.txt"), "alpha,gamma,one");
    assert!(
        stderr2.contains("reused remote deferred graph step"),
        "expected per-step remote cache hit, stderr:\n{stderr2}"
    );
    assert!(
        !stderr2.contains("expanded deferred graph"),
        "step ran Starlark instead of reusing the remote record, stderr:\n{stderr2}"
    );

    // Checkout 3 has different `extra.txt`, so the remote step's host observation fails
    // validation and Struo re-expands with the new value.
    let third = Workspace::new(module);
    write_remote_manifest(
        &third,
        store.path(),
        "\nload('modules/graph.star', 'extra_kind')\nextra_kind(name = 'unrelated')\n",
    );
    std::fs::write(third.root.path().join("extra.txt"), "two\n").unwrap();
    let out3 = invoke_with_remote(&third, &["build", "first"], &[("RUST_LOG", "struo=debug")]);
    let stderr3 = String::from_utf8_lossy(&out3.stderr).into_owned();
    succeeds(out3);
    assert_eq!(third.text(".struo/out/first/value.txt"), "alpha,gamma,two");
    assert!(
        stderr3.contains("remote deferred graph step no longer holds"),
        "expected stale remote step rejection, stderr:\n{stderr3}"
    );
}

#[test]
fn resolving_again_leaves_unread_cached_outputs_in_the_remote_cache() {
    let module = r#"
def _seed(ctx):
    return {
        "targets": [{"name": "left", "kind": "record", "srcs": ["left.json"], "attrs": {"source": "left.json"}}],
        "roots": ["./first"],
        "deferred": [defer_graph(key = "first", after = ["./left"], implementation = "define", promises = {"first": "consumer"}, read = {"./left": ["record.json"]})],
    }

def define(ctx):
    names = json_decode(list(ctx["inputs"].values())[0][0]["files"]["record.json"])
    return {"targets": [
        {"name": "library", "kind": "library", "attrs": {"value": ",".join(names)}},
        {"name": "first", "kind": "consumer", "deps": ["./library"]},
    ]}

def _record(ctx):
    copy_path(ctx["attr"]["source"], declare_output("record.json"))
    return {}

def _library(ctx):
    out = declare_output("library.txt")
    run_action(argv = ["/bin/sh", "-c", "printf %s \"$1\" > \"$2\"", "sh", ctx["attr"]["value"], out], outputs = [out])
    return {"path": out}

def _consumer(ctx):
    library = ctx["deps"][0]["path"]
    out = declare_output("value.txt")
    run_action(argv = ["/bin/sh", "-c", "cat \"$1\" > \"$2\"", "sh", library, out], inputs = [library], outputs = [out])
    return {}

record = target_kind(attrs = [attr("source", "string", required = True)], providers = ["metadata"], verbs = [verb("build", ["default"])], impl = _record)
library = target_kind(attrs = [attr("value", "string", required = True)], providers = ["library"], verbs = [verb("build", ["default"])], impl = _library)
consumer = target_kind(deps = [dep("deps", ["library"])], providers = ["product"], verbs = [verb("build", ["default"])], impl = _consumer)
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = _seed)
"#;
    let store = tempfile::tempdir().unwrap();
    let first = Workspace::new(module);
    write_remote_manifest(&first, store.path(), "");
    succeeds(invoke_with_remote(&first, &["build", "first"], &[]));
    assert_eq!(first.text(".struo/out/first/value.txt"), "gamma,alpha");

    // Other rules cannot use the settled graph, so this checkout resolves it
    // again. Resolution reads `left`; nothing has to read `library`.
    let commented = Workspace::new(&format!("{module}\n# Another version.\n"));
    write_remote_manifest(&commented, store.path(), "");
    succeeds(invoke_with_remote(&commented, &["build", "first"], &[]));
    assert_eq!(commented.text(".struo/out/first/value.txt"), "gamma,alpha");
    assert!(
        commented.root.path().join(".struo/out/left").exists(),
        "the graph was not resolved again"
    );
    assert!(
        !commented.root.path().join(".struo/out/library").exists(),
        "an output nothing read was downloaded"
    );

    // A rule change that alters the graph takes effect.
    let changed = Workspace::new(&module.replace("\",\".join(names)", "\"+\".join(names)"));
    write_remote_manifest(&changed, store.path(), "");
    succeeds(invoke_with_remote(&changed, &["build", "first"], &[]));
    assert_eq!(changed.text(".struo/out/first/value.txt"), "gamma+alpha");
}

#[test]
fn a_checkout_with_other_configuration_does_not_reuse_a_shared_graph() {
    let module = r#"
def _seed(ctx):
    return {
        "targets": [{"name": "left", "kind": "record", "srcs": ["left.json"], "attrs": {"source": "left.json"}}],
        "roots": ["./first"],
        "deferred": [defer_graph(key = "first", after = ["./left"], implementation = "define", promises = {"first": "product"}, read = {"./left": ["record.json"]})],
    }

def define(ctx):
    value = "plus" if "plus" in ctx["configuration"]["tokens"] else "plain"
    return {"targets": [{"name": "first", "kind": "product", "attrs": {"value": value}}]}

def _record(ctx):
    copy_path(ctx["attr"]["source"], declare_output("record.json"))
    return {}

def _product(ctx):
    write_path(declare_output("value.txt"), ctx["attr"]["value"])
    return {}

record = target_kind(attrs = [attr("source", "string", required = True)], providers = ["metadata"], verbs = [verb("build", ["default"])], impl = _record)
product = target_kind(attrs = [attr("value", "string", required = True)], providers = ["product"], verbs = [verb("build", ["default"])], impl = _product)
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = _seed)
"#;
    let store = tempfile::tempdir().unwrap();
    let value = |config: &[&str]| {
        let checkout = Workspace::new(module);
        write_remote_manifest(&checkout, store.path(), "");
        let output = invoke_with_remote(
            &checkout,
            &[&["build", "first"], config].concat(),
            &[("RUST_LOG", "struo=debug")],
        );
        let expanded = String::from_utf8_lossy(&output.stderr).contains("expanded deferred graph");
        succeeds(output);
        let resolved = checkout.root.path().join(".struo/out");
        let mut found = Vec::new();
        let mut pending = vec![resolved];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.ends_with("value.txt") {
                    found.push(std::fs::read_to_string(path).unwrap());
                }
            }
        }
        (found.concat(), expanded)
    };
    assert_eq!(value(&[]), ("plain".to_string(), true));
    assert_eq!(
        value(&["--config", "token=plus"]),
        ("plus".to_string(), true)
    );
    assert_eq!(value(&[]), ("plain".to_string(), false));
}

#[test]
fn a_fresh_checkout_restores_undeclared_files_behind_a_path_a_step_names() {
    let module = r#"
def _seed(ctx):
    return {
        "roots": ["./first"],
        "deferred": [defer_graph(key = "first", after = [], implementation = "define", promises = {"first": "consumer"})],
    }

def define(ctx):
    return {"targets": [
        {"name": "library", "kind": "library"},
        {"name": "unused", "kind": "library"},
        {"name": "first", "kind": "consumer", "srcs": ["left.json"], "deps": ["./library", "./unused"]},
    ]}

def _library(ctx):
    out = declare_output("include/value.txt")
    run_action(argv = ["/bin/sh", "-c", "printf %s \"$1\" > \"$2\"", "sh", ctx["label"]["name"], out], outputs = [out])
    return {"dir": ctx["build_dir"] + "/include"}

def _consumer(ctx):
    library = ctx["deps"][0]["dir"]
    out = declare_output("value.txt")
    run_action(argv = ["/bin/sh", "-c", "cat \"${1#-I}/value.txt\" left.json > \"$2\"", "sh", "-I" + library, out], inputs = ["left.json"], outputs = [out], sandbox = "off")
    return {}

library = target_kind(providers = ["library"], verbs = [verb("build", ["default"])], impl = _library)
consumer = target_kind(deps = [dep("deps", ["library"])], providers = ["product"], verbs = [verb("build", ["default"])], impl = _consumer)
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = _seed)
"#;
    let store = tempfile::tempdir().unwrap();
    // The second checkout reuses the settled graph. The third has other rules,
    // so it resolves the graph again.
    for (edit, rules) in [
        ("one", ""),
        ("two", ""),
        ("three", "\n# Another version.\n"),
    ] {
        let checkout = Workspace::new(&format!("{module}{rules}"));
        write_remote_manifest(&checkout, store.path(), "");
        std::fs::write(checkout.root.path().join("left.json"), edit).unwrap();
        succeeds(invoke_with_remote(&checkout, &["build", "first"], &[]));
        assert_eq!(
            checkout.text(".struo/out/first/value.txt"),
            format!("library{edit}")
        );
        assert_eq!(
            checkout.root.path().join(".struo/out/unused").exists(),
            edit == "one",
            "an output no step names was downloaded"
        );
    }
}

#[test]
fn settled_replay_does_not_trust_unchanged_workspace_without_matching_position() {
    let module = r#"
def _seed(ctx):
    return {
        "targets": [
            {"name": "left", "kind": "record", "srcs": ["left.json"], "attrs": {"source": "left.json"}},
        ],
        "roots": ["./first", "./second"],
        "deferred": [
            defer_graph(key = "first", after = ["./left"], implementation = "define_first", promises = {"first": "product"}, args = "first", read = {"./left": ["record.json"]}),
            defer_graph(key = "second", after = ["./left"], implementation = "define_second", promises = {"second": "product"}, args = "second", read = {"./left": ["record.json"]}),
        ],
    }

def define_first(ctx):
    files = sorted(glob(["items/*.txt"]))
    return {"targets": [{"name": "first", "kind": "product", "attrs": {"value": ",".join(files)}}]}

def define_second(ctx):
    return {"targets": [{"name": "second", "kind": "product", "attrs": {"value": "second"}}]}

def _record(ctx):
    out = declare_output("record.json")
    copy_path(ctx["attr"]["source"], out)
    return {}

def _product(ctx):
    write_path(declare_output("value.txt"), ctx["attr"]["value"])
    return {"value": ctx["attr"]["value"]}

def _project(ctx):
    write_path(declare_output("result.txt"), "|".join([dep["value"] for dep in ctx["deps"]]))
    return {}

record = target_kind(attrs = [attr("source", "string", required = True)], providers = ["metadata"], verbs = [verb("build", ["default"])], impl = _record)
product = target_kind(attrs = [attr("value", "string", required = True)], providers = ["product"], verbs = [verb("build", ["default"])], impl = _product)
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = _seed, impl = _project)
"#;
    let workspace = Workspace::new(module);
    std::fs::create_dir_all(workspace.root.path().join("items")).unwrap();
    std::fs::write(workspace.root.path().join("items/a.txt"), "a\n").unwrap();

    // Build 1 settles the full graph at P1 and writes SETTLED observing items/*.txt == [items/a.txt].
    succeeds(workspace.invoke_with_tracking(&["build", "app"], true));
    assert_eq!(workspace.text(".struo/out/first/value.txt"), "items/a.txt");
    assert!(workspace
        .root
        .path()
        .join(".struo/deferred-graph.json")
        .is_file());
    assert!(workspace
        .root
        .path()
        .join(".struo/deferred-graph.position.json")
        .is_file());

    // Add items/b.txt (invalidating SETTLED's glob) and drop the resolution cache so
    // Build 2 re-derives the same seed_key at P2 while settling only `second` (writing
    // PARTIAL and leaving the stale P1 SETTLED file on disk).
    std::fs::write(workspace.root.path().join("items/b.txt"), "b\n").unwrap();
    for file in [".struo/resolution.json", ".struo/resolution.meta.json"] {
        let path = workspace.root.path().join(file);
        if path.exists() {
            std::fs::remove_file(path).unwrap();
        }
    }
    succeeds(workspace.invoke_with_tracking(&["build", "second"], true));
    assert!(workspace
        .root
        .path()
        .join(".struo/deferred-graph.json")
        .is_file());
    assert!(workspace
        .root
        .path()
        .join(".struo/resolution.meta.json")
        .is_file());

    // Build 3 builds `first` (which has no build receipt of its own) with no edits since P2.
    // `direct_settled` sees resolution metadata at P2 with an empty changed-paths set, but
    // SETTLED was never stamped at P2, so validation must re-check items/*.txt on disk and
    // pick up items/b.txt instead of replaying the stale P1 graph.
    succeeds(workspace.invoke_with_tracking(&["build", "first"], true));
    assert_eq!(
        workspace.text(".struo/out/first/value.txt"),
        "items/a.txt,items/b.txt"
    );
}
