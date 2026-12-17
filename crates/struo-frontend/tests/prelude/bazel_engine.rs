use super::*;
use serde_json::json;

#[test]
fn bazel_inventory_excludes_unselected_repositories_and_retains_native_identities() {
    let result = eval_prelude_json(r#"
ctx = {"label": {"id": "workspace/bazel"}}
catalog = {
    "selected": {"kind": "bcr", "name": "real-name", "version": "1.8.3"},
    "unused": {"kind": "bcr", "name": "unused", "version": "9.0.0"},
    "crate": {"kind": "cargo_crate", "name": "itoa", "version": "1.0.15", "source": "registry+https://github.com/rust-lang/crates.io-index", "checksum": "pin"},
    "archive": {"kind": "http_archive", "attrs": {"urls": ["https://user:credential@example.test/source?token=secret"], "sha256": "abc"}},
    "custom": {"kind": "starlark_repo_rule", "attrs": {"url": {"secret": True}, "urls": 7, "remote": ["mirror-a", "mirror-b"], "commit": False}},
}
repositories = _bazel_engine_inventory(ctx, catalog, {})
actions = [{"inputs": ["external/selected/include.h", "bazel-out/k8/bin/external/crate/lib.rlib", "external/archive/source.h", "external/custom/data"], "outputs": ["bazel-out/k8/bin/pkg/external/unused/app"]}]
result = _json_encode(_bazel_dependency_inventories(ctx, actions, repositories))
"#).unwrap();
    let records = result.as_array().unwrap();
    assert_eq!(records.len(), 5);
    assert!(!records.iter().any(|record| record["name"] == "unused"));
    let selected = records
        .iter()
        .find(|record| record["name"] == "real-name")
        .unwrap();
    assert_eq!(selected["version"], "1.8.3");
    assert_eq!(selected["namespace"], "bazel");
    assert!(selected.get("osv_ecosystem").is_none());
    let cargo = records
        .iter()
        .find(|record| record["name"] == "itoa")
        .unwrap();
    assert_eq!(cargo["osv_ecosystem"], "crates.io");
    assert_eq!(cargo["osv_version"], "1.0.15");
    let archive = records
        .iter()
        .find(|record| record["name"] == "archive")
        .unwrap();
    assert_eq!(archive["version"], "");
    assert_eq!(archive["complete"], "false");
    let custom = records
        .iter()
        .find(|record| record["name"] == "custom")
        .unwrap();
    assert_eq!(custom["version"], "");
    assert_eq!(custom["complete"], "false");
    assert!(custom.get("osv_ecosystem").is_none());
    assert_eq!(custom["revision"], "");
    for secret in ["credential", "secret", "example.test"] {
        assert!(!result.to_string().contains(secret));
    }
}

#[test]
fn bazel_workspace_inventory_follows_local_repository_action_inputs() {
    let workspace = TempDir::new().unwrap();
    for (path, contents) in [
        ("MODULE.bazel", "module(name='app')\nbazel_dep(name='selected', version='1.2.0')\nlocal_path_override(module_name='selected', path='vendor/selected')\nbazel_dep(name='unused', version='4.0.0')\nlocal_path_override(module_name='unused', path='vendor/unused')\ncrate = use_extension('//:extensions.bzl', 'crate')\ncrate.from_cargo(name='crates', cargo_toml='//:Cargo.toml', cargo_lock='//:Cargo.lock')\nuse_repo(crate, 'crates')\n"),
        ("Cargo.toml", "[package]\nname = 'app'\nversion = '0.1.0'\n"),
        ("Cargo.lock", "version = 4\n[[package]]\nname = 'app'\nversion = '0.1.0'\n"),
        ("BUILD.bazel", "genrule(name='app', srcs=['@selected//:input.txt'], outs=['app.txt'], cmd='cat $< > $@')\n"),
        ("vendor/selected/BUILD.bazel", "exports_files(['input.txt'])\n"),
        ("vendor/selected/input.txt", "selected"),
        ("vendor/unused/BUILD.bazel", "exports_files(['unused.txt'])\n"),
        ("vendor/unused/unused.txt", "unused"),
    ] {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let diagnostics = struo_frontend::validate_workspace_graph(workspace.path(), &graph).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let target = graph
        .iter()
        .find(|target| {
            target
                .attrs
                .get("bazel_label")
                .and_then(struo_frontend::AttrValue::as_str)
                == Some("//:app")
        })
        .unwrap();
    let inventory = serde_json::to_value(&target.attrs["_dependency_inventories"]).unwrap();
    let records = inventory.as_array().unwrap();
    assert!(records.iter().any(|record| record["name"] == "selected"
        && record["version"] == ""
        && record["complete"] == "false"));
    assert!(!records.iter().any(|record| record["name"] == "unused"));
}

#[test]
fn bazel_source_only_targets_report_external_dependencies_without_actions() {
    let workspace = TempDir::new().unwrap();
    for (path, contents) in [
        ("MODULE.bazel", "module(name='app')\nbazel_dep(name='headers', version='1.2.0')\nlocal_path_override(module_name='headers', path='vendor/headers')\n"),
        ("BUILD.bazel", "filegroup(name='headers', srcs=['@headers//:header.h'])\n"),
        ("vendor/headers/BUILD.bazel", "exports_files(['header.h'])\n"),
        ("vendor/headers/header.h", ""),
    ] {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let target = graph
        .iter()
        .find(|target| {
            target
                .attrs
                .get("bazel_label")
                .and_then(struo_frontend::AttrValue::as_str)
                == Some("//:headers")
        })
        .unwrap();
    let records = serde_json::to_value(&target.attrs["_dependency_inventories"]).unwrap();
    assert!(records
        .as_array()
        .unwrap()
        .iter()
        .any(|record| record["name"] == "headers"
            && record["version"] == ""
            && record["complete"] == "false"));

    let result = eval_prelude_json(r#"
def _bazel_native_record(ctx, target):
    return ({"files": {"stdout.txt": "{\"artifacts\": [], \"actions\": []}", "configured-outputs.json": "{\"//:headers\": [\"external/headers/header.h\"]}"}}, {"exit_code": 0})
def _bazel_graph_file(ctx, target, name):
    return "{}"
ctx = {"label": {"id": "bazel"}}
record = _dependency_inventory_record(ctx, "bazel.v1", "bazel", "headers", "1.2.0")
ctx["args"] = {"analysis": "analysis", "rule": {"label": "//:headers", "kind": "filegroup"}, "target": "headers", "attrs": {}, "inventory_repositories": {"headers": record}}
result = _json_encode(bazel_workspace_actions_ready(ctx)["targets"][0]["attrs"]["_dependency_inventories"])
"#).unwrap();
    assert!(result
        .as_array()
        .unwrap()
        .iter()
        .any(|record| record["name"] == "headers" && record["version"] == "1.2.0"));
}

fn eval_prelude_json(body: &str) -> std::result::Result<serde_json::Value, String> {
    eval_prelude_source_to_repr(format!("{}\n{body}", all_prelude_source()))
        .map(|text| serde_json::from_str(&text).unwrap())
}

// Expected actions come from `bazel aquery //...` with Bazel 9.3.3 on
// linux-x86_64 for the same packages, not from the engine itself.

fn analyze(
    files: &str,
    packages: &str,
    requests: &str,
) -> std::result::Result<serde_json::Value, String> {
    analyze_with_settings(files, packages, requests, "{}")
}

fn analyze_with_settings(
    files: &str,
    packages: &str,
    requests: &str,
    build_settings: &str,
) -> std::result::Result<serde_json::Value, String> {
    let body = format!(
        r#"
config = {{"cpu": "k8", "target_cpu": "x86_64", "compilation_mode": "fastbuild", "constraints": ["@@platforms//os:linux", "@@platforms//cpu:x86_64"], "build_settings": {build_settings}}}
repos = {{"": {{"mapping": {{"": "", "bazel_tools": "bazel_tools", "platforms": "platforms"}}}}, "bazel_tools": {{"mapping": {{"": "bazel_tools", "bazel_tools": "bazel_tools"}}}}, "platforms": {{"mapping": {{"": "platforms", "platforms": "platforms"}}}}}}
result = _json_encode(_bazel_engine_evaluate({files}, {packages}, repos, config, requests = {requests}))
"#
    );
    eval_prelude_source_to_repr(format!("{}\n{body}", all_prelude_source()))
        .map(|text| serde_json::from_str(&text).unwrap())
}

const GENRULES: &str = r#"{"@@//pkg:BUILD": '''
genrule(
    name = "one",
    srcs = ["a.txt"],
    outs = ["one.out"],
    cmd = "cat $< > $@ && echo $(COMPILATION_MODE) $(BINDIR) $(GENDIR) $(TARGET_CPU) $(RULEDIR) $(@D) >> $@",
)
genrule(
    name = "two",
    srcs = ["a.txt", "b.txt", ":one"],
    outs = ["sub/x.out", "sub/y.out"],
    cmd = "cat $(SRCS) > $(location sub/x.out); echo $(OUTS) $(execpaths :one) $(rootpath a.txt) > $(execpath sub/y.out)",
)
genrule(
    name = "tool",
    outs = ["tool.sh"],
    cmd = "printf '#!/bin/sh\\\\necho hi > $$1\\\\n' > $@",
    executable = True,
)
genrule(
    name = "uses",
    outs = ["used.out"],
    tools = [":tool"],
    cmd = "$(location :tool) $@",
)
'''}"#;

const GENRULE_PACKAGES: &str = r#"{"@@//pkg": {"files": ["BUILD", "a.txt", "b.txt"]}}"#;

fn action<'a>(result: &'a serde_json::Value, output: &str) -> &'a serde_json::Value {
    result["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| {
            action["outputs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|path| path == output)
        })
        .unwrap_or_else(|| panic!("no action produces {output}: {result:#}"))
}

#[test]
fn genrule_actions_stage_executable_tools_in_the_exec_configuration() {
    let result = analyze(GENRULES, GENRULE_PACKAGES, "None").unwrap();
    let setup = "source external/bazel_tools/tools/genrule/genrule-setup.sh; ";
    let one = action(&result, "bazel-out/k8-fastbuild/bin/pkg/one.out");
    assert_eq!(one["mnemonic"], "Genrule");
    assert_eq!(
        one["arguments"],
        serde_json::json!(["/bin/bash", "-c", format!("{setup}cat pkg/a.txt > bazel-out/k8-fastbuild/bin/pkg/one.out && echo fastbuild bazel-out/k8-fastbuild/bin bazel-out/k8-fastbuild/bin x86_64 bazel-out/k8-fastbuild/bin/pkg bazel-out/k8-fastbuild/bin/pkg >> bazel-out/k8-fastbuild/bin/pkg/one.out")])
    );
    assert_eq!(
        one["env"],
        serde_json::json!({"PATH": "/bin:/usr/bin:/usr/local/bin"})
    );
    assert_eq!(
        one["inputs"],
        serde_json::json!([
            "pkg/a.txt",
            "external/bazel_tools/tools/genrule/genrule-setup.sh"
        ])
    );
    let two = action(&result, "bazel-out/k8-fastbuild/bin/pkg/sub/y.out");
    assert_eq!(
        two["arguments"][2],
        format!("{setup}cat pkg/a.txt pkg/b.txt bazel-out/k8-fastbuild/bin/pkg/one.out > bazel-out/k8-fastbuild/bin/pkg/sub/x.out; echo bazel-out/k8-fastbuild/bin/pkg/sub/x.out bazel-out/k8-fastbuild/bin/pkg/sub/y.out bazel-out/k8-fastbuild/bin/pkg/one.out pkg/a.txt > bazel-out/k8-fastbuild/bin/pkg/sub/y.out")
    );
    assert_eq!(
        two["outputs"],
        serde_json::json!([
            "bazel-out/k8-fastbuild/bin/pkg/sub/x.out",
            "bazel-out/k8-fastbuild/bin/pkg/sub/y.out"
        ])
    );
    assert_eq!(
        two["inputs"],
        serde_json::json!([
            "pkg/a.txt",
            "pkg/b.txt",
            "bazel-out/k8-fastbuild/bin/pkg/one.out",
            "external/bazel_tools/tools/genrule/genrule-setup.sh"
        ])
    );
    // Tools build in the exec configuration; an executable genrule has no runfiles tree.
    let uses = action(&result, "bazel-out/k8-fastbuild/bin/pkg/used.out");
    assert_eq!(
        uses["arguments"][2],
        format!(
            "{setup}bazel-out/k8-opt-exec/bin/pkg/tool.sh bazel-out/k8-fastbuild/bin/pkg/used.out"
        )
    );
    assert_eq!(
        uses["inputs"],
        serde_json::json!([
            "bazel-out/k8-opt-exec/bin/pkg/tool.sh",
            "external/bazel_tools/tools/genrule/genrule-setup.sh"
        ])
    );
    let tool = action(&result, "bazel-out/k8-opt-exec/bin/pkg/tool.sh");
    assert_eq!(tool["mnemonic"], "ExecutableSymlink");
    let staged = "bazel-out/k8-opt-exec/bin/pkg/.generated/tool.sh";
    assert_eq!(tool["inputs"], serde_json::json!([staged]));
    assert_eq!(
        action(&result, staged)["arguments"][2],
        format!("{setup}printf '#!/bin/sh\\necho hi > $1\\n' > {staged}")
    );
    let mnemonics = result["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|action| action["mnemonic"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(mnemonics.iter().filter(|&&m| m == "Genrule").count(), 5);
    assert_eq!(
        mnemonics
            .iter()
            .filter(|&&m| m == "ExecutableSymlink")
            .count(),
        2
    );
    assert_eq!(mnemonics.len(), 7, "{mnemonics:?}");
}

// `rules/shell_command` from bazelbuild/examples, reduced to the parts that
// shape the action: `run_shell` with a command string and with arguments.
const SHELL_RULES: &str = r#"{"@@//shell_command:BUILD": '''
load(":rules.bzl", "convert_to_uppercase", "emit_size")
emit_size(name = "foo", file = "foo.txt")
convert_to_uppercase(name = "make_uppercase", input = "foo.txt", output = "upper_foo.txt")
''', "@@//shell_command:rules.bzl": '''
def _emit_size_impl(ctx):
    in_file = ctx.file.file
    out_file = ctx.actions.declare_file("%s.size" % ctx.attr.name)
    ctx.actions.run_shell(
        inputs = [in_file],
        outputs = [out_file],
        command = "wc -c '%s' | awk '{print $1}' > '%s'" % (in_file.path, out_file.path),
    )
    return [DefaultInfo(files = depset([out_file]))]

emit_size = rule(implementation = _emit_size_impl, attrs = {"file": attr.label(mandatory = True, allow_single_file = True)})

def _convert_to_uppercase_impl(ctx):
    in_file = ctx.file.input
    out_file = ctx.outputs.output
    ctx.actions.run_shell(
        outputs = [out_file],
        inputs = [in_file],
        arguments = [in_file.path, out_file.path],
        command = "tr '[:lower:]' '[:upper:]' < \\"$1\\" > \\"$2\\"",
    )

convert_to_uppercase = rule(
    implementation = _convert_to_uppercase_impl,
    attrs = {"input": attr.label(allow_single_file = True, mandatory = True), "output": attr.output()},
)
'''}"#;

#[test]
fn starlark_rule_actions_match_native_bazel() {
    let result = analyze(
        SHELL_RULES,
        r#"{"@@//shell_command": {"files": ["BUILD", "foo.txt", "rules.bzl"]}}"#,
        "None",
    )
    .unwrap();
    let size = action(&result, "bazel-out/k8-fastbuild/bin/shell_command/foo.size");
    assert_eq!(size["mnemonic"], "Action");
    assert_eq!(
        size["arguments"],
        serde_json::json!(["/bin/bash", "-c", "wc -c 'shell_command/foo.txt' | awk '{print $1}' > 'bazel-out/k8-fastbuild/bin/shell_command/foo.size'"])
    );
    assert_eq!(size["inputs"], serde_json::json!(["shell_command/foo.txt"]));
    let upper = action(
        &result,
        "bazel-out/k8-fastbuild/bin/shell_command/upper_foo.txt",
    );
    assert_eq!(
        upper["arguments"],
        serde_json::json!([
            "/bin/bash",
            "-c",
            "tr '[:lower:]' '[:upper:]' < \"$1\" > \"$2\"",
            "",
            "shell_command/foo.txt",
            "bazel-out/k8-fastbuild/bin/shell_command/upper_foo.txt"
        ])
    );
}

#[test]
fn unsupplied_loads_and_packages_are_requested_instead_of_guessed() {
    let loads = analyze(
        r#"{"@@//a:BUILD": 'load("//b:defs.bzl", "x")'}"#,
        r#"{"@@//a": {"files": ["BUILD"]}}"#,
        "None",
    )
    .unwrap();
    assert_eq!(
        loads,
        serde_json::json!({"missing_modules": ["@@//b:defs.bzl"]})
    );
    let packages = analyze(
        r#"{"@@//a:BUILD": 'filegroup(name = "g", srcs = ["//b:data", "@bazel_tools//tools:x"])'}"#,
        r#"{"@@//a": {"files": ["BUILD"]}}"#,
        "None",
    )
    .unwrap();
    assert_eq!(
        packages,
        serde_json::json!({"missing_packages": ["@@//b", "@@bazel_tools//tools"]})
    );
    let unknown = analyze(
        r#"{"@@//a:BUILD": 'filegroup(name = "g", srcs = ["missing.txt"])'}"#,
        r#"{"@@//a": {"files": ["BUILD"]}}"#,
        "None",
    )
    .unwrap_err();
    assert!(
        unknown.contains("no such target '@@//a:missing.txt'"),
        "{unknown}"
    );
}

#[test]
fn select_and_depset_order_follow_bazel_semantics() {
    let files = r#"{"@@//a:BUILD": '''
load(":defs.bzl", "order")
config_setting(name = "opt", values = {"compilation_mode": "opt"})
config_setting(name = "fast", values = {"compilation_mode": "fastbuild"})
genrule(name = "g", outs = ["g.out"], cmd = select({":opt": "echo opt > $@", ":fast": "echo fast > $@"}) + " && true")
order(name = "o")
''', "@@//a:defs.bzl": '''
def _impl(ctx):
    left = depset(["l"], transitive = [depset(["a"]), depset(["b"])], order = "postorder")
    top = depset(["t"], transitive = [depset(["x"], transitive = [depset(["y"])], order = "topological")], order = "topological")
    pre = depset(["p"], transitive = [depset(["c"]), depset(["d"])], order = "preorder")
    out = ctx.actions.declare_file("o.txt")
    ctx.actions.write(out, ",".join(left.to_list() + top.to_list() + pre.to_list()))
    return [DefaultInfo(files = depset([out]))]
order = rule(implementation = _impl)
'''}"#;
    let packages = r#"{"@@//a": {"files": ["BUILD", "defs.bzl"]}}"#;
    let result = analyze(files, packages, "None").unwrap();
    assert_eq!(action(&result, "bazel-out/k8-fastbuild/bin/a/g.out")["arguments"][2], "source external/bazel_tools/tools/genrule/genrule-setup.sh; echo fast > bazel-out/k8-fastbuild/bin/a/g.out && true");
    // Bazel: postorder lists children before direct items, topological lists
    // parents first, preorder lists direct items first.
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/a/o.txt")["file_contents"],
        "a,b,l,t,x,y,p,c,d"
    );
}

#[test]
fn aspects_propagate_across_dependencies() {
    let files = r#"{"@@//a:BUILD": '''
load(":defs.bzl", "leaf", "mid", "collector")
leaf(name = "l1", tag = "one")
leaf(name = "l2", tag = "two")
mid(name = "m", deps = [":l1", ":l2"])
collector(name = "c", dep = ":m")
''', "@@//a:defs.bzl": '''
LeafInfo = provider(fields = ["tag"])
AuditInfo = provider(fields = ["visited"])

def _audit_impl(target, ctx):
    direct = [target[LeafInfo].tag] if LeafInfo in target else [ctx.rule.attr.name]
    trans = [d[AuditInfo].visited for d in getattr(ctx.rule.attr, "deps", []) if AuditInfo in d]
    return [AuditInfo(visited = depset(direct, transitive = trans))]

audit_aspect = aspect(
    implementation = _audit_impl,
    attr_aspects = ["deps"],
)

def _leaf_impl(ctx):
    return [LeafInfo(tag = ctx.attr.tag)]

leaf = rule(implementation = _leaf_impl, attrs = {"tag": attr.string()})

def _mid_impl(ctx):
    return [DefaultInfo()]

mid = rule(implementation = _mid_impl, attrs = {"deps": attr.label_list()})

def _collector_impl(ctx):
    out = ctx.actions.declare_file("audit.txt")
    ctx.actions.write(out, ",".join(ctx.attr.dep[AuditInfo].visited.to_list()))
    return [DefaultInfo(files = depset([out]))]

collector = rule(implementation = _collector_impl, attrs = {"dep": attr.label(aspects = [audit_aspect])})
'''}"#;
    let packages = r#"{"@@//a": {"files": ["BUILD", "defs.bzl"]}}"#;
    let result = analyze(files, packages, r#"["@@//a:c"]"#).unwrap();
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/a/audit.txt")["file_contents"],
        "one,two,m"
    );
}

#[test]
fn transitions_split_and_build_settings_produce_isolated_configs() {
    let files = r#"{"@@//a:BUILD": '''
load(":defs.bzl", "string_flag", "producer", "splitter")
string_flag(name = "flavor", build_setting_default = "plain")
config_setting(name = "is_spicy", flag_values = {":flavor": "spicy"})
config_setting(name = "is_mild", flag_values = {":flavor": "mild"})
producer(
    name = "item",
    text = select({
        ":is_spicy": "SPICY",
        ":is_mild": "MILD",
        "//conditions:default": "PLAIN",
    }),
)
splitter(name = "both", dep = ":item")
''', "@@//a:defs.bzl": '''
def _flag_impl(ctx):
    return [BuildSettingInfo(value = ctx.build_setting_value)]

string_flag = rule(
    implementation = _flag_impl,
    build_setting = config.string(flag = True),
)

def _split_impl(settings, attr):
    return {
        "spicy": {"//a:flavor": "spicy"},
        "mild": {"//a:flavor": "mild"},
    }

flavor_split = transition(
    implementation = _split_impl,
    inputs = [],
    outputs = ["//a:flavor"],
)

def _producer_impl(ctx):
    out = ctx.actions.declare_file(ctx.attr.name + ".txt")
    ctx.actions.write(out, ctx.attr.text + ":" + ctx.configuration.short_id)
    return [DefaultInfo(files = depset([out]))]

producer = rule(implementation = _producer_impl, attrs = {"text": attr.string()})

def _splitter_impl(ctx):
    spicy_files = ctx.split_attr.dep["spicy"].files.to_list()
    mild_files = ctx.split_attr.dep["mild"].files.to_list()
    out = ctx.actions.declare_file("summary.txt")
    ctx.actions.write(out, spicy_files[0].path + "|" + mild_files[0].path)
    return [DefaultInfo(files = depset([out] + spicy_files + mild_files))]

splitter = rule(implementation = _splitter_impl, attrs = {"dep": attr.label(cfg = flavor_split)})
'''}"#;
    let packages = r#"{"@@//a": {"files": ["BUILD", "defs.bzl"]}}"#;
    let result = analyze(files, packages, r#"["@@//a:both"]"#).unwrap();
    let summary = action(&result, "bazel-out/k8-fastbuild/bin/a/summary.txt")["file_contents"]
        .as_str()
        .unwrap()
        .to_string();
    let parts: Vec<&str> = summary.split('|').collect();
    assert_eq!(parts.len(), 2);
    assert_ne!(
        parts[0], parts[1],
        "split transition branches must have distinct output paths"
    );
    assert!(parts[0].contains("-ST-"));
    assert!(parts[1].contains("-ST-"));
    assert!(action(&result, parts[0])["file_contents"]
        .as_str()
        .unwrap()
        .starts_with("SPICY:"));
    assert!(action(&result, parts[1])["file_contents"]
        .as_str()
        .unwrap()
        .starts_with("MILD:"));
}

#[test]
fn toolchains_parent_rules_template_dict_json_and_depset_truthiness() {
    let files = r#"{"@@platforms//os:BUILD": '''
constraint_setting(name = "os")
constraint_value(name = "linux", constraint_setting = ":os")
''', "@@//tc:BUILD": '''
load(":defs.bzl", "my_tc", "derived")
toolchain_type(name = "type")
my_tc(name = "impl", greeting = "hola")
toolchain(
    name = "reg",
    toolchain = ":impl",
    toolchain_type = ":type",
    target_compatible_with = ["@@platforms//os:linux"],
)
derived(name = "d", src = "in.tpl")
''', "@@//tc:defs.bzl": '''
MyInfo = provider(fields = ["k", "v"])

def _tc_impl(ctx):
    return [ToolchainInfo(greeting = ctx.attr.greeting)]

my_tc = rule(implementation = _tc_impl, attrs = {"greeting": attr.string()})

def _base_impl(ctx):
    return []

base = rule(
    implementation = _base_impl,
    attrs = {"src": attr.label(allow_single_file = True)},
    toolchains = ["//tc:type"],
)

def _derived_impl(ctx):
    tc = ctx.toolchains["//tc:type"]
    empty_bool = bool(depset())
    nonempty_bool = bool(depset(["x"]))
    eq_check = MyInfo(k = "a", v = 1) == MyInfo(k = "a", v = 1)
    encoded = json.encode(MyInfo(k = tc.greeting, v = 42))
    out = ctx.actions.declare_file("out.txt", sibling = ctx.file.src)
    td = ctx.actions.template_dict()
    td.add("{GREET}", tc.greeting)
    td.add_joined("{META}", depset(["e=" + str(empty_bool), "n=" + str(nonempty_bool), "q=" + str(eq_check)]), join_with = ",")
    ctx.actions.expand_template(
        template = ctx.file.src,
        output = out,
        substitutions = {"{JSON}": encoded},
        computed_substitutions = td,
    )
    return [DefaultInfo(files = depset([out]))]

derived = rule(implementation = _derived_impl, parent = base)
'''}"#;
    let packages = r#"{"@@platforms//os": {"files": ["BUILD"]}, "@@//tc": {"files": ["BUILD", "defs.bzl", "in.tpl"]}}"#;
    let result = analyze(files, packages, r#"["@@//tc:d"]"#).unwrap();
    let act = action(&result, "bazel-out/k8-fastbuild/bin/tc/out.txt");
    assert_eq!(act["kind"], "template");
    assert_eq!(act["substitutions"]["{GREET}"], "hola");
    assert_eq!(act["substitutions"]["{META}"], "e=False,n=True,q=True");
    assert!(act["substitutions"]["{JSON}"]
        .as_str()
        .unwrap()
        .contains("hola"));
}

#[test]
#[allow(clippy::too_many_lines)]
fn builtin_cc_sh_py_go_rust_rules_produce_complete_actions() {
    let files = r#"{"@@//app:BUILD": '''
cc_library(
    name = "math",
    srcs = ["math.cc"],
    hdrs = ["include/math.h"],
    strip_include_prefix = "include",
    defines = ["MATH_V=2"],
    local_defines = ["INTERNAL=1"],
)
cc_binary(
    name = "calc",
    srcs = ["main.cc"],
    deps = [":math"],
)
cc_test(
    name = "calc_test",
    srcs = ["test.cc"],
    deps = [":math"],
)
sh_binary(name = "run_sh", srcs = ["run.sh"], data = [":calc"])
sh_test(name = "check_sh", srcs = ["check.sh"])
py_library(name = "pylib", srcs = ["util.py"])
py_binary(name = "pyapp", srcs = ["app.py"], deps = [":pylib"])
py_test(name = "pytest", srcs = ["app_test.py"], deps = [":pylib"])
go_library(name = "golib", srcs = ["lib.go"], importpath = "example.com/lib")
go_binary(name = "gobin", srcs = ["main.go"], deps = [":golib"])
go_test(name = "gotest", srcs = ["lib_test.go"], embed = [":golib"])
rust_library(name = "rslib", srcs = ["lib.rs"])
rust_binary(name = "rsbin", srcs = ["main.rs"], deps = [":rslib"])
rust_test(name = "rstest", crate = ":rslib")
'''}"#;
    let packages = r#"{"@@//app": {"files": ["BUILD", "math.cc", "include/math.h", "main.cc", "test.cc", "run.sh", "check.sh", "util.py", "app.py", "app_test.py", "lib.go", "main.go", "lib_test.go", "lib.rs", "main.rs"]}}"#;
    let result = analyze(files, packages, "None").unwrap();
    // Verify virtual include symlink, C++ compile + archive + link, Shell, Python, Go, Rust actions!
    assert_eq!(
        action(
            &result,
            "bazel-out/k8-fastbuild/bin/app/_virtual_includes/math/math.h"
        )["kind"],
        "symlink"
    );
    let math_obj = action(
        &result,
        "bazel-out/k8-fastbuild/bin/app/_objs/math/math.pic.o",
    );
    assert_eq!(math_obj["mnemonic"], "CppCompile");
    assert!(math_obj["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a == "-DMATH_V=2"));
    assert!(math_obj["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a == "-DINTERNAL=1"));
    // Consumer must see MATH_V=2 (defines) and NOT INTERNAL=1 (local_defines)
    let main_obj = action(
        &result,
        "bazel-out/k8-fastbuild/bin/app/_objs/calc/main.pic.o",
    );
    assert!(main_obj["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a == "-DMATH_V=2"));
    assert!(!main_obj["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a == "-DINTERNAL=1"));
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/libmath.a")["mnemonic"],
        "CppArchive"
    );
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/calc")["mnemonic"],
        "CppLink"
    );
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/calc_test")["mnemonic"],
        "CppLink"
    );
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/run_sh")["mnemonic"],
        "ExecutableSymlink"
    );
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/pyapp")["kind"],
        "write"
    );
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/golib.a")["mnemonic"],
        "GoCompilePkg"
    );
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/gobin")["mnemonic"],
        "GoLink"
    );
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/gotest")["mnemonic"],
        "GoTestLink"
    );
    assert!(result["actions"].as_array().unwrap().iter().any(|a| {
        a["mnemonic"] == "Rustc"
            && a["outputs"].as_array().unwrap().iter().any(|o| {
                o.as_str().is_some_and(|p| {
                    p.starts_with("bazel-out/k8-fastbuild/bin/app/librslib-")
                        && std::path::Path::new(p)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("rlib"))
                })
            })
    }));
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/rsbin")["mnemonic"],
        "Rustc"
    );
    assert_eq!(
        action(&result, "bazel-out/k8-fastbuild/bin/app/rstest")["mnemonic"],
        "Rustc"
    );
}

#[test]
fn rust_executables_link_c_libraries_reached_through_rust_libraries() {
    let files = r#"{"@@//app:BUILD": '''
cc_library(name = "answer", srcs = ["answer.c"], hdrs = ["answer.h"])
rust_library(name = "greeting", srcs = ["lib.rs"], deps = [":answer"])
rust_binary(name = "hello", srcs = ["main.rs"], deps = [":greeting"])
rust_test(name = "greeting_test", srcs = ["test.rs"], deps = [":greeting"])
'''}"#;
    let packages = r#"{"@@//app": {"files": ["BUILD", "answer.c", "answer.h", "lib.rs", "main.rs", "test.rs"]}}"#;
    let result = analyze(files, packages, "None").unwrap();
    let archive = "bazel-out/k8-fastbuild/bin/app/libanswer.a";
    let links_archive = |action: &serde_json::Value| {
        action["arguments"]
            .as_array()
            .unwrap()
            .windows(2)
            .any(|pair| pair[0] == "-C" && pair[1] == format!("link-arg={archive}"))
    };
    for executable in ["hello", "greeting_test"] {
        let rustc = action(
            &result,
            &format!("bazel-out/k8-fastbuild/bin/app/{executable}"),
        );
        assert!(
            links_archive(rustc),
            "{executable} must link {archive}: {rustc:#}"
        );
    }
    let library = result["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| {
            action["mnemonic"] == "Rustc" && action["arguments"].to_string().contains("lib.rs")
        })
        .unwrap();
    assert!(
        !links_archive(library),
        "an rlib does not link: {library:#}"
    );
}

#[test]
fn bazel_query_patch_and_rc_work_in_pure_starlark() {
    let script = r#"
rc_files = {
    "common.bazelrc": "build --copt=-Wall\nbuild:release -c opt\n",
    ".bazelrc": "import %workspace%/common.bazelrc\ntry-import %workspace%/missing.bazelrc\ncommon --enable_platform_specific_config\nbuild:linux --cxxopt=-std=c++20\nbuild --define=FOO=bar\nbuild --//flags:mode=turbo\n",
}
rc = _bazel_rc_load_full("/ws", command = "build", active_configs = ["release"], platform_os = "linux", file_map = rc_files)
ws_src = '''
workspace(name = "demo_ws")
load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_archive")
http_archive(
    name = "ext_lib",
    urls = ["https://example.invalid/ext.tar.gz"],
    sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    strip_prefix = "ext-1.0",
)
local_repository(name = "local_dep", path = "../local_dep")
register_toolchains("//tc:all")
'''
ws = _bazel_eval_workspace_source(ws_src)
patched = _bazel_patch_apply_tree(
    {"a.txt": "line1\nline2\nline3\n"},
    "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n line1\n-line2\n+LINE2\n line3\n",
    strip = 1,
)
graph = {
    "targets": {
        "@@//lib:core": {"kind": "rule", "rule_kind": "cc_library", "attrs": {"tags": []}, "deps": [], "manual": False, "package": "@@//lib"},
        "@@//app:bin": {"kind": "rule", "rule_kind": "cc_binary", "attrs": {"tags": []}, "deps": ["@@//lib:core"], "manual": False, "package": "@@//app"},
        "@@//app:bin_test": {"kind": "rule", "rule_kind": "cc_test", "attrs": {"tags": ["unit"]}, "deps": ["@@//app:bin"], "manual": False, "package": "@@//app"},
        "@@//app:suite": {"kind": "rule", "rule_kind": "test_suite", "attrs": {"tests": ["@@//app:bin_test"]}, "deps": ["@@//app:bin_test"], "manual": False, "package": "@@//app"},
    },
    "repos": {},
}
q_tests = _bazel_query_evaluate('tests(//app:suite)', graph)
q_rdeps = _bazel_query_evaluate('rdeps(//..., //lib:core)', graph)
q_kind = _bazel_query_evaluate('kind("cc_.* rule", //...) except //app:bin_test', graph)
q_path = _bazel_query_evaluate('allpaths(//app:bin_test, //lib:core)', graph)
result = _json_encode({"rc": rc, "ws": ws, "patched": patched, "q_tests": q_tests, "q_rdeps": q_rdeps, "q_kind": q_kind, "q_path": q_path})
"#;
    let out = eval_prelude_json(script).unwrap();
    assert_eq!(out["rc"]["compilation_mode"], "opt");
    assert_eq!(out["rc"]["copts"], json!(["-Wall"]));
    assert_eq!(out["rc"]["cxxopts"], json!(["-std=c++20"]));
    assert_eq!(out["rc"]["defines"]["FOO"], "bar");
    assert_eq!(out["rc"]["build_settings"]["//flags:mode"], "turbo");
    assert_eq!(out["ws"]["workspace_name"], "demo_ws");
    assert_eq!(out["ws"]["repos"]["ext_lib"]["kind"], "http_archive");
    assert_eq!(out["ws"]["repos"]["local_dep"]["kind"], "local_repository");
    assert_eq!(out["ws"]["registered_toolchains"], json!(["//tc:all"]));
    assert_eq!(out["patched"]["a.txt"], "line1\nLINE2\nline3\n");
    assert_eq!(out["q_tests"], json!(["@@//app:bin_test"]));
    assert_eq!(
        out["q_rdeps"],
        json!([
            "@@//app:bin",
            "@@//app:bin_test",
            "@@//app:suite",
            "@@//lib:core"
        ])
    );
    assert_eq!(out["q_kind"], json!(["@@//app:bin", "@@//lib:core"]));
    assert_eq!(
        out["q_path"],
        json!(["@@//app:bin", "@@//app:bin_test", "@@//lib:core"])
    );
}

#[test]
fn test_suite_tags_filter_the_tests_a_suite_holds_directly() {
    let script = r#"
def rule(kind, tags = [], size = None, tests = None, manual = False):
    attrs = {"tags": tags}
    if size:
        attrs["size"] = size
    if tests != None:
        attrs["tests"] = tests
    return {"kind": "rule", "rule_kind": kind, "attrs": attrs, "deps": [], "manual": manual, "package": "@@//t"}
graph = {
    "targets": {
        "@@//t:small": rule("cc_test", size = "small"),
        "@@//t:flaky": rule("cc_test", tags = ["flaky"], size = "small"),
        "@@//t:plain": rule("cc_test"),
        "@@//t:manual": rule("cc_test", tags = ["manual"], size = "small", manual = True),
        "@@//t:every": rule("test_suite"),
        "@@//t:stable_small": rule("test_suite", tags = ["small", "-flaky"]),
        "@@//t:medium": rule("test_suite", tags = ["+medium"], tests = ["@@//t:small", "@@//t:plain", "@@//t:every"]),
    },
    "repos": {},
}
def emitted(name):
    info = graph["targets"]["@@//t:" + name]
    summary = {"tests": info["attrs"].get("tests") or [], "tags": info["attrs"]["tags"]}
    return _bazel_test_suite("@@//t:" + name, name, summary, {}, graph)["attrs"]["tests"]
result = _json_encode({
    "query": {name: _bazel_query_evaluate("tests(//t:" + name + ")", graph) for name in ["every", "stable_small", "medium"]},
    "emitted": {name: emitted(name) for name in ["every", "stable_small", "medium"]},
})
"#;
    let out = eval_prelude_json(script).unwrap();
    assert_eq!(
        out["query"],
        json!({
            "every": ["@@//t:flaky", "@@//t:plain", "@@//t:small"],
            "stable_small": ["@@//t:small"],
            // `small` fails the medium size filter, but reaches the suite
            // again through `every`, whose tests are not filtered again.
            "medium": ["@@//t:flaky", "@@//t:plain", "@@//t:small"],
        })
    );
    assert_eq!(
        out["emitted"],
        json!({
            "every": ["./bz_t_flaky", "./bz_t_plain", "./bz_t_small"],
            "stable_small": ["./bz_t_small"],
            "medium": ["./bz_t_plain", "./bz_t_every"],
        })
    );
}

fn evaluate_with_builtins(
    files: &serde_json::Value,
    packages: &serde_json::Value,
    repos: &serde_json::Value,
    config: &serde_json::Value,
    scope_packages: Option<&[&str]>,
) -> serde_json::Value {
    let scope_arg = scope_packages.map_or_else(
        || "None".to_owned(),
        |pkgs| serde_json::to_string(pkgs).unwrap(),
    );
    let script = format!(
        r#"
def _run():
    files = {files}
    packages = {packages}
    repos = {repos}
    config = {config}
    out = None
    for _ in range(8):
        out = _bazel_engine_evaluate(files, packages, repos, config, scope_packages = {scope_arg})
        if "missing_modules" not in out and "missing_packages" not in out:
            break
        for mf in out.get("missing_modules", []):
            repo, pkg, name = _bazel_engine_split(mf)
            rel = (pkg + "/" if pkg else "") + name
            src = _bazel_virtual_file_read(repo, rel)
            if src != None:
                files[mf] = src
        for mp in out.get("missing_packages", []):
            repo_part, _, pkg = mp.partition("//")
            repo = repo_part[2:]
            for bn in ["BUILD.bazel", "BUILD"]:
                rel = (pkg + "/" if pkg else "") + bn
                src = _bazel_virtual_file_read(repo, rel)
                if src != None:
                    files[mp + ":" + bn] = src
                    packages[mp] = {{"files": [bn]}}
                    break
    return out
result = _json_encode(_run())
"#
    );
    eval_prelude_json(&script).unwrap()
}

#[test]
fn select_unmapped_repos_target_compatible_with_and_scope_packages_match_bazel() {
    let files = json!({
        "@@//app:BUILD.bazel": r#"
config_setting(
    name = "is_linux",
    constraint_values = ["@platforms//os:linux"],
)
config_setting(
    name = "is_windows",
    constraint_values = ["@platforms//os:windows"],
)
genrule(
    name = "main",
    srcs = ["//lib:used"] + select({
        ":is_linux": [],
        ":is_windows": ["@unmapped_win_repo//:win_tool"],
    }),
    outs = ["main.txt"],
    cmd = "echo ok > $@",
)
genrule(
    name = "win_only",
    target_compatible_with = ["@platforms//os:windows"],
    srcs = ["@unmapped_win_repo//:never_loaded"],
    outs = ["win.txt"],
    cmd = "echo win > $@",
)
"#,
        "@@//lib:BUILD.bazel": r#"
genrule(
    name = "used",
    outs = ["used.txt"],
    cmd = "echo used > $@",
)
genrule(
    name = "unrelated_sibling",
    srcs = ["@unmapped_sibling_repo//:broken"],
    outs = ["sibling.txt"],
    cmd = "echo sibling > $@",
)
"#,
    });
    let packages = json!({
        "@@//app": {"files": ["BUILD.bazel"]},
        "@@//lib": {"files": ["BUILD.bazel"]},
    });
    let repos = json!({
        "": {"mapping": {"": "", "bazel_tools": "bazel_tools", "platforms": "platforms"}},
        "bazel_tools": {"mapping": {"": "bazel_tools", "bazel_tools": "bazel_tools"}},
        "platforms": {"mapping": {"": "platforms", "platforms": "platforms"}},
    });
    let config = json!({
        "cpu": "k8",
        "target_cpu": "x86_64",
        "compilation_mode": "fastbuild",
        "constraints": ["@@platforms//os:linux", "@@platforms//cpu:x86_64"],
    });
    let out = evaluate_with_builtins(&files, &packages, &repos, &config, Some(&["@@//app"]));
    let targets = out["targets"]
        .as_array()
        .unwrap_or_else(|| panic!("expected targets: {out}"));
    let main = targets
        .iter()
        .find(|t| t["label"] == "@@//app:main")
        .expect("main target analyzed");
    assert_eq!(main["incompatible"], false);
    let win_only = targets.iter().find(|t| t["label"] == "@@//app:win_only");
    assert!(
        win_only.is_none() || win_only.unwrap()["incompatible"] == true,
        "incompatible target should be marked incompatible or skipped: {win_only:?}"
    );
    assert!(
        !targets
            .iter()
            .any(|t| t["label"] == "@@//lib:unrelated_sibling"),
        "unrelated sibling in transitively loaded package should not be analyzed: {targets:?}"
    );
}

#[test]
fn rust_rules_support_build_script_proc_macro_crate_test_and_default_edition() {
    let files = json!({
        "@@//:BUILD.bazel": r#"
load("@rules_rust//cargo:defs.bzl", "cargo_build_script")
load("@rules_rust//rust:defs.bzl", "rust_library", "rust_proc_macro", "rust_test")

cargo_build_script(
    name = "bs",
    srcs = ["build.rs"],
    edition = "2021",
)
rust_proc_macro(
    name = "mac",
    srcs = ["mac.rs"],
    edition = "2021",
)
rust_library(
    name = "legacy_edition",
    srcs = ["legacy.rs"],
)
rust_library(
    name = "mylib",
    srcs = ["lib.rs"],
    edition = "2024",
    deps = [":bs"],
    proc_macro_deps = [":mac"],
)
rust_test(
    name = "mylib_test",
    crate = ":mylib",
)
"#,
    });
    let packages = json!({
        "@@//": {"files": ["BUILD.bazel", "build.rs", "mac.rs", "legacy.rs", "lib.rs"]},
    });
    let repos = json!({
        "": {"mapping": {"": "", "bazel_tools": "bazel_tools", "rules_rust": "rules_rust", "platforms": "platforms"}},
        "bazel_tools": {"mapping": {"": "bazel_tools", "bazel_tools": "bazel_tools"}},
        "rules_rust": {"mapping": {"": "rules_rust", "rules_rust": "rules_rust"}},
        "platforms": {"mapping": {"": "platforms", "platforms": "platforms"}},
    });
    let config = json!({
        "cpu": "k8",
        "target_cpu": "x86_64",
        "compilation_mode": "fastbuild",
        "constraints": ["@@platforms//os:linux", "@@platforms//cpu:x86_64"],
        "rust_default_edition": "2024",
        "tools": {"rustc": "/usr/bin/rustc"},
    });
    let out = evaluate_with_builtins(&files, &packages, &repos, &config, None);

    let actions = out["actions"]
        .as_array()
        .unwrap_or_else(|| panic!("expected actions: {out}"));
    let mac_action = actions
        .iter()
        .find(|a| a["mnemonic"] == "Rustc" && a["arguments"].to_string().contains("mac.rs"))
        .expect("proc_macro Rustc action");
    let mac_argv: Vec<String> = mac_action["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(
        mac_argv.windows(2).any(|w| w == ["--extern", "proc_macro"]),
        "proc_macro must pass --extern proc_macro: {mac_argv:?}"
    );

    let legacy_action = actions
        .iter()
        .find(|a| a["mnemonic"] == "Rustc" && a["arguments"].to_string().contains("legacy.rs"))
        .expect("legacy Rustc action");
    let legacy_argv = legacy_action["arguments"].to_string();
    assert!(
        legacy_argv.contains("--edition=2024"),
        "rust_library without explicit edition must inherit rust_default_edition: {legacy_argv}"
    );

    let test_action = actions
        .iter()
        .find(|a| a["mnemonic"] == "Rustc" && a["arguments"].to_string().contains("\"--test\""))
        .expect("rust_test Rustc action");
    let test_argv = test_action["arguments"].to_string();
    assert!(
        test_argv.contains("--edition=2024") && test_argv.contains("lib.rs"),
        "rust_test(crate = ':mylib') must inherit crate edition and srcs: {test_argv}"
    );

    let bs_run = actions
        .iter()
        .find(|a| a["mnemonic"] == "CargoBuildScriptRun")
        .expect("CargoBuildScriptRun action");
    assert!(!bs_run["outputs"].as_array().unwrap().is_empty());
}

#[test]
fn cargo_cfg_matcher_and_feature_resolution_handle_nested_predicates_and_dep_features() {
    let script = r#"
cfg_results = [
    _bazel_cargo_cfg_matches_host('cfg(unix)', 'linux', 'x86_64'),
    _bazel_cargo_cfg_matches_host('cfg(windows)', 'linux', 'x86_64'),
    _bazel_cargo_cfg_matches_host('cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))', 'linux', 'x86_64'),
    _bazel_cargo_cfg_matches_host('cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))', 'macos', 'aarch64'),
    _bazel_cargo_cfg_matches_host('cfg(any(target_arch = "x86_64", target_arch = "aarch64"))', 'linux', 'x86_64'),
    _bazel_cargo_cfg_matches_host('x86_64-unknown-linux-gnu', 'linux', 'x86_64'),
    _bazel_cargo_cfg_matches_host('aarch64-apple-darwin', 'linux', 'x86_64'),
]
crate_toml = {
    "features": {
        "default": ["std"],
        "std": ["alloc", "dep:serde", "serde?/derive"],
        "alloc": [],
        "extra": ["serde/rc"],
    },
    "dependencies": {
        "serde": {"version": "1.0", "optional": True},
    },
}
feats, opt_deps, dep_feats = _bazel_cargo_resolve_crate_features(crate_toml, ["extra"], True)
result = _json_encode({"cfg": cfg_results, "features": feats, "optional_deps": sorted(opt_deps.keys()), "dep_features": dep_feats})
"#;
    let out = eval_prelude_json(script).unwrap();
    assert_eq!(
        out["cfg"],
        json!([true, false, true, false, true, true, false])
    );
    let feats: Vec<String> = out["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(feats.contains(&"default".to_string()), "{feats:?}");
    assert!(feats.contains(&"std".to_string()), "{feats:?}");
    assert!(feats.contains(&"alloc".to_string()), "{feats:?}");
    assert!(feats.contains(&"extra".to_string()), "{feats:?}");
    assert_eq!(out["optional_deps"], json!(["serde"]));
    let dep_feats = out["dep_features"]["serde"].as_array().unwrap();
    assert!(dep_feats.contains(&json!("derive")), "{dep_feats:?}");
    assert!(dep_feats.contains(&json!("rc")), "{dep_feats:?}");
}

#[test]
fn pure_starlark_repository_rule_generates_repo_files_without_bazel() {
    let bzl = r#"
def _custom_impl(rctx):
    rctx.file("BUILD.bazel", "exports_files(['info.txt'])\n")
    rctx.file("info.txt", "os=" + rctx.os.name + " tag=" + rctx.attr.tag + "\n")

custom_repo = repository_rule(
    implementation = _custom_impl,
    attrs = {
        "tag": attr.string(default = "none"),
    },
)
"#;
    let mounted = json!({
        "custom": {"virtual_files": {"custom_repo.bzl": bzl}},
    });
    let script = format!(
        r#"
res = _bazel_eval_starlark_repo_rule(
    "@custom//:custom_repo.bzl",
    "custom_repo",
    "my_custom",
    {{"tag": "v1"}},
    "/unused",
    {mounted},
    "linux",
    "x86_64",
    {{}},
)
result = _json_encode(res)
"#
    );
    let out = eval_prelude_json(&script).unwrap();
    assert_eq!(out["BUILD.bazel"], "exports_files(['info.txt'])\n");
    assert_eq!(out["info.txt"], "os=linux tag=v1\n");
}

#[test]
fn starlark_repository_rule_supports_loads_template_execute_delete_and_downloads() {
    let helper_bzl = r#"
def make_banner(tag, cmd_out):
    return "tag=" + tag + " cmd=" + cmd_out.strip() + "\n"
"#;
    let rule_bzl = r#"
load(":helper.bzl", "make_banner")

def _adv_impl(rctx):
    res = rctx.execute(["python3", "-c", "print('ok-exec')"])
    if res.return_code != 0:
        fail("execute failed: " + res.stderr)
    rctx.file("temp.txt", "remove-me")
    rctx.delete("temp.txt")
    rctx.template("rendered.txt", rctx.attr.tpl, {"@VAL@": make_banner(rctx.attr.tag, res.stdout)})
    rctx.download_and_extract(
        url = "https://example.invalid/archive.tar.gz",
        sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        stripPrefix = "pkg-1.0",
    )
    rctx.file("BUILD.bazel", "exports_files(['rendered.txt'])\n")

adv_repo = repository_rule(
    implementation = _adv_impl,
    attrs = {
        "tag": attr.string(default = "v2"),
        "tpl": attr.label(),
    },
)
"#;
    let mounted = json!({
        "adv": {
            "virtual_files": {
                "helper.bzl": helper_bzl,
                "adv_repo.bzl": rule_bzl,
                "in.tpl": "HEADER:@VAL@",
            }
        }
    });
    let script = format!(
        r#"
_exec_calls = []
def host_cached_command(argv, inputs, env = None, cwd = None, check = None, identity = None, files = None, merge_stderr = None):
    _exec_calls.append({{"argv": argv, "cwd": cwd, "identity": identity}})
    return _json_encode({{"return_code": 0, "stdout": "ok-exec\n", "stderr": ""}})

res = _bazel_eval_starlark_repo_rule(
    "@adv//:adv_repo.bzl",
    "adv_repo",
    "my_adv",
    {{"tag": "v9", "tpl": "@adv//:in.tpl"}},
    "/tmp",
    {mounted},
    "linux",
    "x86_64",
    {{}},
)
result = _json_encode({{"res": res, "exec_calls": _exec_calls}})
"#
    );
    let wrapper = eval_prelude_json(&script).unwrap();
    let exec_calls = wrapper["exec_calls"].as_array().expect("exec calls");
    assert_eq!(exec_calls.len(), 1);
    assert_eq!(exec_calls[0]["identity"], "struo.bazel.repo_rule.exec.v1");
    let out = &wrapper["res"];
    let files = out["_repo_rule_files"]
        .as_object()
        .expect("repo rule files");
    assert!(
        !files.contains_key("temp.txt"),
        "rctx.delete should remove temp.txt"
    );
    assert_eq!(files["rendered.txt"], "HEADER:tag=v9 cmd=ok-exec\n");
    assert_eq!(files["BUILD.bazel"], "exports_files(['rendered.txt'])\n");
    let ops = out["_repo_rule_ops"].as_array().expect("repo rule ops");
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["op"], "download_and_extract");
    assert_eq!(ops[0]["strip_prefix"], "pkg-1.0");
    assert_eq!(
        ops[0]["urls"],
        json!(["https://example.invalid/archive.tar.gz"])
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn cross_target_action_sharing_and_cc_private_headers_work_together() {
    let build = r#"
cc_library(
    name = "shared",
    srcs = ["shared.cc", "shared_internal.h"],
    hdrs = ["shared.h"],
)

cc_binary(
    name = "app_a",
    srcs = ["app_a.cc"],
    deps = [":shared"],
)

cc_binary(
    name = "app_b",
    srcs = ["app_b.cc"],
    deps = [":shared"],
)
"#;
    let files = json!({
        "MODULE.bazel": "module(name = \"shared_demo\")\n",
        "BUILD.bazel": build,
        "shared_internal.h": "#define SECRET 42\n",
        "shared.h": "#include \"shared_internal.h\"\nint get_val();\n",
        "shared.cc": "#include \"shared.h\"\nint get_val() { return SECRET; }\n",
        "app_a.cc": "#include \"shared.h\"\nint main() { return get_val() - 42; }\n",
        "app_b.cc": "#include \"shared.h\"\nint main() { return get_val() - 42; }\n",
    });
    let file_list = json!([
        "MODULE.bazel",
        "BUILD.bazel",
        "shared_internal.h",
        "shared.h",
        "shared.cc",
        "app_a.cc",
        "app_b.cc",
    ]);
    let script = format!(
        r#"
def walk_workspace_files(*args, **kwargs):
    return {file_list}
resolved = bazel_workspace["resolver"]({{
    "label": {{"id": "root/ws", "package": "", "name": "ws"}},
    "files": {files},
    "attr": {{}},
}})
result = _json_encode(resolved)
"#
    );
    let out = eval_prelude_json(&script).unwrap();
    let targets = out["targets"].as_array().expect("generated targets");

    let shared = targets
        .iter()
        .find(|t| t["name"] == "bz_shared")
        .expect("bz_shared target");
    let app_a = targets
        .iter()
        .find(|t| t["name"] == "bz_app_a")
        .expect("bz_app_a target");
    let app_b = targets
        .iter()
        .find(|t| t["name"] == "bz_app_b")
        .expect("bz_app_b target");

    // Both binaries must depend on the shared target instead of duplicating its compile/archive actions.
    let a_deps = app_a["deps"].as_array().unwrap();
    let b_deps = app_b["deps"].as_array().unwrap();
    assert!(a_deps.contains(&json!("./bz_shared")), "{a_deps:?}");
    assert!(b_deps.contains(&json!("./bz_shared")), "{b_deps:?}");

    let shared_plan: serde_json::Value =
        serde_json::from_str(shared["attrs"]["_engine_plan"].as_str().unwrap()).unwrap();
    let a_plan: serde_json::Value =
        serde_json::from_str(app_a["attrs"]["_engine_plan"].as_str().unwrap()).unwrap();
    let b_plan: serde_json::Value =
        serde_json::from_str(app_b["attrs"]["_engine_plan"].as_str().unwrap()).unwrap();

    let shared_owners: Vec<&str> = shared_plan["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["owner"].as_str().unwrap())
        .collect();
    assert!(shared_owners.iter().all(|o| *o == "@@//:shared"));
    assert!(
        shared_plan["actions"].as_array().unwrap().len() >= 2,
        "shared should compile and archive"
    );

    // Neither app_a nor app_b should duplicate @@//:shared actions, and app_a's compile inputs must
    // include the transitive private header `shared_internal.h` referenced by `shared.h`.
    for (name, plan) in [("app_a", &a_plan), ("app_b", &b_plan)] {
        let acts = plan["actions"].as_array().unwrap();
        assert!(
            acts.iter().all(|a| a["owner"] != "@@//:shared"),
            "{name} duplicated shared actions: {acts:?}"
        );
        let compile = acts
            .iter()
            .find(|a| a["mnemonic"] == "CppCompile")
            .expect("binary CppCompile");
        let inputs: Vec<&str> = compile["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(
            inputs.contains(&"shared_internal.h"),
            "{name} CppCompile inputs missing transitive private header: {inputs:?}"
        );
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn proto_java_swift_and_android_rulesets_produce_complete_actions() {
    let build = r#"
load("@rules_proto//proto:defs.bzl", "proto_library")
load("@protobuf//bazel:cc_proto_library.bzl", "cc_proto_library")
load("@protobuf//bazel:py_proto_library.bzl", "py_proto_library")
load("@protobuf//bazel:java_proto_library.bzl", "java_proto_library")
load("@protobuf//rust:defs.bzl", "rust_proto_library")
load("@rules_java//java:defs.bzl", "java_library", "java_binary", "java_test", "java_import", "java_plugin")
load("@rules_swift//swift:swift.bzl", "swift_library", "swift_binary", "swift_test")
load("@rules_android//android:rules.bzl", "android_library", "android_binary", "android_local_test", "aar_import")

proto_library(name = "msg_proto", srcs = ["msg.proto"])
cc_proto_library(name = "msg_cc_proto", deps = [":msg_proto"])
py_proto_library(name = "msg_py_proto", deps = [":msg_proto"])
java_proto_library(name = "msg_java_proto", deps = [":msg_proto"])
rust_proto_library(name = "msg_rust_proto", deps = [":msg_proto"])

java_import(name = "ext_jar", jars = ["ext.jar"])
java_plugin(name = "my_plugin", srcs = ["Proc.java"], processor_class = "com.example.Proc")
java_library(name = "jlib", srcs = ["Lib.java"], deps = [":ext_jar", ":msg_java_proto"], plugins = [":my_plugin"])
java_binary(name = "jbin", srcs = ["Main.java"], main_class = "Main", deps = [":jlib"])
java_test(name = "jtest", srcs = ["LibTest.java"], test_class = "LibTest", deps = [":jlib"])

swift_library(name = "slib", srcs = ["Lib.swift"], module_name = "MyLib")
swift_binary(name = "sbin", srcs = ["main.swift"], deps = [":slib"])
swift_test(name = "stest", srcs = ["Test.swift"], deps = [":slib"])

aar_import(name = "dep_aar", aar = "dep.aar")
android_library(name = "alib", srcs = ["Helper.java"], manifest = "LibManifest.xml", resource_files = ["res.xml"], deps = [":dep_aar"])
android_binary(name = "app", srcs = ["App.java"], manifest = "AndroidManifest.xml", deps = [":alib"])
android_local_test(name = "atest", srcs = ["AppTest.java"], test_class = "AppTest", deps = [":alib"])
"#;

    let files = json!({"@@//multi:BUILD.bazel": build});
    let packages = json!({
        "@@//multi": {
            "files": [
                "BUILD.bazel", "msg.proto", "ext.jar", "Proc.java", "Lib.java", "Main.java",
                "LibTest.java", "Lib.swift", "main.swift", "Test.swift", "dep.aar",
                "Helper.java", "LibManifest.xml", "res.xml", "App.java", "AndroidManifest.xml",
                "AppTest.java"
            ]
        }
    });
    let repos = json!({
        "": {"mapping": {
            "": "",
            "bazel_tools": "bazel_tools",
            "platforms": "platforms",
            "rules_proto": "rules_proto",
            "protobuf": "protobuf",
            "rules_java": "rules_java",
            "rules_swift": "rules_swift",
            "rules_android": "rules_android",
        }},
        "bazel_tools": {"mapping": {"": "bazel_tools", "bazel_tools": "bazel_tools"}},
        "platforms": {"mapping": {"": "platforms", "platforms": "platforms"}},
        "rules_proto": {"mapping": {"": "rules_proto", "rules_proto": "rules_proto"}},
        "protobuf": {"mapping": {"": "protobuf", "protobuf": "protobuf"}},
        "rules_java": {"mapping": {"": "rules_java", "rules_java": "rules_java"}},
        "rules_swift": {"mapping": {"": "rules_swift", "rules_swift": "rules_swift"}},
        "rules_android": {"mapping": {"": "rules_android", "rules_android": "rules_android"}},
    });
    let config = json!({
        "cpu": "k8",
        "target_cpu": "x86_64",
        "compilation_mode": "fastbuild",
        "constraints": ["@@platforms//os:linux", "@@platforms//cpu:x86_64"],
        "tools": {
            "protoc": "/usr/bin/protoc",
            "javac": "/usr/bin/javac",
            "jar": "/usr/bin/jar",
            "java": "/usr/bin/java",
            "swiftc": "/usr/bin/swiftc",
            "ar": "/usr/bin/ar",
            "cc": "/usr/bin/cc",
            "cxx": "/usr/bin/c++",
            "python3": "/usr/bin/python3",
        },
    });
    let out = evaluate_with_builtins(&files, &packages, &repos, &config, None);

    assert!(out.get("missing_modules").is_none(), "{out}");
    assert!(out.get("missing_packages").is_none(), "{out}");
    let actions = out["actions"].as_array().expect("actions");
    let mnemonics: Vec<&str> = actions
        .iter()
        .map(|a| a["mnemonic"].as_str().unwrap_or(""))
        .collect();
    for expected in [
        "GenProtoDescriptorSet",
        "GenProto",
        "CppCompile",
        "CppArchive",
        "GenPyProto",
        "GenJavaProto",
        "GenRustProto",
        "Javac",
        "SwiftCompile",
        "SwiftLink",
        "ApkBuilder",
    ] {
        assert!(
            mnemonics.contains(&expected),
            "missing mnemonic `{expected}` in {mnemonics:?}"
        );
    }

    let targets = out["targets"].as_array().expect("targets");
    let find_target = |label: &str| {
        targets
            .iter()
            .find(|t| t["label"] == label)
            .unwrap_or_else(|| panic!("missing target {label} in {targets:?}"))
    };
    assert_eq!(
        find_target("@@//multi:jbin")["executable"],
        json!("bazel-out/k8-fastbuild/bin/multi/jbin")
    );
    assert_eq!(find_target("@@//multi:jtest")["kind"], json!("java_test"));
    assert_eq!(find_target("@@//multi:stest")["kind"], json!("swift_test"));
    assert_eq!(
        find_target("@@//multi:atest")["kind"],
        json!("android_local_test")
    );
    assert!(find_target("@@//multi:app")["outputs"]
        .as_array()
        .unwrap()
        .contains(&json!("bazel-out/k8-fastbuild/bin/multi/app.apk")));
}

#[test]
fn bazel_engine_scan_excludes_nested_subrepository_boundaries() {
    let out = eval_prelude_json(
        r#"
pkgs = _bazel_engine_scan_repo_packages(
    [
        "MODULE.bazel",
        "BUILD.bazel",
        "app/BUILD.bazel",
        "app/main.cc",
        "nested_mod/MODULE.bazel",
        "nested_mod/BUILD.bazel",
        "nested_mod/sub/BUILD.bazel",
        "nested_ws/WORKSPACE.bazel",
        "nested_ws/BUILD.bazel",
        "nested_repo/REPO.bazel",
        "nested_repo/BUILD.bazel",
    ],
    "",
    [],
)
result = _json_encode(sorted(pkgs.keys()))
"#,
    )
    .unwrap();
    assert_eq!(out, json!(["@@//", "@@//app"]));
}

#[test]
fn config_setting_reads_flags_whose_rule_returns_no_build_setting_info() {
    let files = r#"{"@@//a:BUILD": '''
load(":defs.bzl", "string_flag")
string_flag(name = "mode", build_setting_default = "fast")
config_setting(name = "opt", flag_values = {":mode": "opt"})
genrule(
    name = "mode_file",
    outs = ["mode.txt"],
    cmd = "echo " + select({":opt": "opt", "//conditions:default": "fast"}) + " > $@",
)
''', "@@//a:defs.bzl": '''
def _flag_impl(ctx):
    return [DefaultInfo()]

string_flag = rule(
    implementation = _flag_impl,
    build_setting = config.string(flag = True),
)
'''}"#;
    let packages = r#"{"@@//a": {"files": ["BUILD", "defs.bzl"]}}"#;
    let command = |settings: &str| {
        let result =
            analyze_with_settings(files, packages, r#"["@@//a:mode_file"]"#, settings).unwrap();
        action(&result, "bazel-out/k8-fastbuild/bin/a/mode.txt")["arguments"][2]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert!(command("{}").contains("echo fast"), "{}", command("{}"));
    let opt = command(r#"{"//a:mode": "opt"}"#);
    assert!(opt.contains("echo opt"), "{opt}");
}

#[test]
fn targets_that_depend_on_incompatible_targets_are_incompatible_too() {
    let files = json!({
        "@@//app:BUILD.bazel": r#"
genrule(
    name = "win_only",
    target_compatible_with = ["@platforms//os:windows"],
    outs = ["win.txt"],
    cmd = "echo win > $@",
)
genrule(
    name = "uses",
    srcs = [":win_only"],
    outs = ["uses.txt"],
    cmd = "cat $< > $@",
)
alias(name = "latest", actual = ":uses")
platform(name = "windows", constraint_values = ["@platforms//os:windows"])
genrule(
    name = "plain",
    outs = ["plain.txt"],
    cmd = "echo plain > $@",
)
"#,
    });
    let packages = json!({"@@//app": {"files": ["BUILD.bazel"]}});
    let repos = json!({
        "": {"mapping": {"": "", "bazel_tools": "bazel_tools", "platforms": "platforms"}},
        "bazel_tools": {"mapping": {"": "bazel_tools", "bazel_tools": "bazel_tools"}},
        "platforms": {"mapping": {"": "platforms", "platforms": "platforms"}},
    });
    let config = json!({
        "cpu": "k8",
        "target_cpu": "x86_64",
        "compilation_mode": "fastbuild",
        "constraints": ["@@platforms//os:linux", "@@platforms//cpu:x86_64"],
    });
    let summaries = |config: &serde_json::Value| {
        let out = evaluate_with_builtins(&files, &packages, &repos, config, Some(&["@@//app"]));
        out["targets"]
            .as_array()
            .unwrap_or_else(|| panic!("expected targets: {out}"))
            .clone()
    };
    let find = |targets: &[serde_json::Value], label: &str| {
        targets
            .iter()
            .find(|t| t["label"] == label)
            .cloned()
            .unwrap_or_else(|| panic!("{label} analyzed: {targets:?}"))
    };
    let host = summaries(&config);
    let win_only = find(&host, "@@//app:win_only");
    assert_eq!(win_only["incompatible"], true);
    assert_eq!(win_only["unmet"], json!(["@@platforms//os:windows"]));
    let uses = find(&host, "@@//app:uses");
    assert_eq!(uses["incompatible"], true);
    assert_eq!(uses["incompatible_through"], "@@//app:win_only");
    assert_eq!(find(&host, "@@//app:latest")["incompatible"], true);
    assert_eq!(find(&host, "@@//app:plain")["incompatible"], false);

    let mut windows = config.clone();
    windows["platforms"] = json!(["@@//app:windows"]);
    let targeted = summaries(&windows);
    for label in ["@@//app:win_only", "@@//app:uses", "@@//app:latest"] {
        assert_eq!(find(&targeted, label)["incompatible"], false, "{label}");
    }
}

#[test]
fn hidden_dependencies_mark_only_their_consumer() {
    let files = json!({
        "@@//lib:BUILD.bazel": r#"
package_group(name = "friends", packages = ["//app/..."])
genrule(
    name = "private",
    outs = ["private.txt"],
    cmd = "echo private > $@",
    visibility = [":friends"],
)
"#,
        "@@//app/sub:BUILD.bazel": r#"
genrule(name = "friend", srcs = ["//lib:private"], outs = ["friend.txt"], cmd = "cat $< > $@")
"#,
        "@@//other:BUILD.bazel": r#"
genrule(name = "stranger", srcs = ["//lib:private"], outs = ["stranger.txt"], cmd = "cat $< > $@")
"#,
    });
    let packages = json!({
        "@@//lib": {"files": ["BUILD.bazel"]},
        "@@//app/sub": {"files": ["BUILD.bazel"]},
        "@@//other": {"files": ["BUILD.bazel"]},
    });
    let repos = json!({
        "": {"mapping": {"": "", "bazel_tools": "bazel_tools", "platforms": "platforms"}},
        "bazel_tools": {"mapping": {"": "bazel_tools", "bazel_tools": "bazel_tools"}},
        "platforms": {"mapping": {"": "platforms", "platforms": "platforms"}},
    });
    let config = json!({
        "cpu": "k8",
        "target_cpu": "x86_64",
        "compilation_mode": "fastbuild",
        "constraints": ["@@platforms//os:linux", "@@platforms//cpu:x86_64"],
    });
    let out = evaluate_with_builtins(
        &files,
        &packages,
        &repos,
        &config,
        Some(&["@@//lib", "@@//app/sub", "@@//other"]),
    );
    let targets = out["targets"]
        .as_array()
        .unwrap_or_else(|| panic!("expected targets: {out}"));
    let hidden = |label: &str| {
        targets
            .iter()
            .find(|t| t["label"] == label)
            .unwrap_or_else(|| panic!("{label} analyzed: {targets:?}"))["visibility_error"]
            .clone()
    };
    assert_eq!(hidden("@@//other:stranger"), "@@//lib:private");
    assert!(hidden("@@//app/sub:friend").is_null());
    assert!(hidden("@@//lib:private").is_null());
}
