use tempfile::TempDir;

use struo_frontend::analysis::{AnalysisStore, DeclaredActionOperation};

use super::{
    action_by_identifier, eval_prelude_source_to_repr, with_active_store, xcode_prelude_source,
};

/// A package whose library applies its own build-tool plugin and one from a
/// dependency. `Generate` runs a tool built from source; `Format` is a command
/// plugin, which a build never compiles or runs.
const PACKAGES: &str = r#"
def workspace_root():
    return "/w"
def host_command(argv, cwd = None, env = None):
    fail("lowering must not run the native package manager")
app = {"identity": "app", "path": "", "files": [
    "Package.swift",
    "Plugins/Format/Format.swift",
    "Plugins/Generate/Generate.swift",
    "Plugins/Generate/Support.swift",
    "Sources/App/App.swift",
    "Sources/App/Notes.md",
    "Sources/App/openapi.yaml",
    "Sources/Generator/main.swift",
], "info": {"name": "App", "toolsVersion": {"_version": "6.0.0"}, "dependencies": [{"fileSystem": [{"identity": "lint"}]}], "products": [
    {"name": "App", "type": {"library": ["automatic"]}, "targets": ["App"]},
    {"name": "Generator", "type": {"executable": None}, "targets": ["Generator"]},
], "targets": [
    {"name": "App", "type": "regular", "exclude": ["Notes.md"], "dependencies": [{"product": ["Rules", "lint", None, None]}], "pluginUsages": [{"plugin": ["Generate", None]}, {"plugin": ["Lint", "lint"]}]},
    {"name": "Generate", "type": "plugin", "pluginCapability": {"buildTool": None}, "dependencies": [{"byName": ["Generator", None]}]},
    {"name": "Format", "type": "plugin", "pluginCapability": {"command": [{"custom": {"verb": "format", "description": "Format"}}, []]}},
    {"name": "Generator", "type": "executable"},
]}}
lint = {"identity": "lint", "path": "Vendor/lint", "pin": {"identity": "lint", "kind": "remoteSourceControl", "location": "https://example.invalid/lint", "state": {"revision": "abc", "version": "1.2.3"}}, "files": [
    "Vendor/lint/Tools/LintPlugin/Plugin.swift",
    "Vendor/lint/Sources/Rules/Rules.swift",
], "info": {"name": "Lint", "toolsVersion": {"_version": "5.9.0"}, "products": [
    {"name": "Lint", "type": {"plugin": None}, "targets": ["LintPlugin"]},
    {"name": "Rules", "type": {"library": ["static"]}, "targets": ["Rules"]},
], "targets": [
    {"name": "LintPlugin", "type": "plugin", "path": "Tools/LintPlugin", "pluginCapability": {"buildTool": None}},
    {"name": "Rules", "type": "regular"},
]}}
graph = _xcode_local_swift_package_specs({"label": {"package": ""}, "attr": {}}, [app, lint], "macos", "13.0", "simulator")
specs = {spec["name"]: spec for spec in graph["specs"]}
"#;

fn evaluate(body: &str) -> String {
    eval_prelude_source_to_repr(format!("{}\n{PACKAGES}\n{body}", xcode_prelude_source())).unwrap()
}

#[test]
fn build_tool_plugins_compile_once_and_each_target_plans_with_them() {
    assert_eq!(
        evaluate(
            r#"
plugins = sorted([name for name, spec in specs.items() if spec["kind"] == "swift_package_plugin"])
generate = specs["SwiftPackage_app_Generate"]
tools = specs["SwiftPackage_app_App_BuildTools"]
result = repr([
    any(["_dependency_inventory" in spec["attrs"] for spec in specs.values()]),
    plugins,
    generate["deps"], generate["srcs"], generate["attrs"]["plugin_name"], generate["attrs"]["tools_version"], json_decode(generate["attrs"]["tools"]),
    specs["SwiftPackage_lint_LintPlugin"]["srcs"], specs["SwiftPackage_lint_LintPlugin"]["attrs"]["tools_version"],
    tools["kind"], tools["deps"], json_decode(tools["attrs"]["plugin_plan"])["plugins"],
    specs["SwiftPackage_app_App_MacroHost_BuildTools"]["deps"],
    specs["SwiftPackage_app_App"]["deps"],
])
"#
        ),
        concat!(
            r#"[False, ["SwiftPackage_app_Generate", "SwiftPackage_lint_LintPlugin"], "#,
            r#"["./SwiftPackage_app_Generator_MacroHost"], "#,
            r#"["Plugins/Generate/Generate.swift", "Plugins/Generate/Support.swift"], "Generate", "6.0.0", "#,
            r#"[{"deps": ["./SwiftPackage_app_Generator_MacroHost"], "name": "Generator"}], "#,
            r#"["Vendor/lint/Tools/LintPlugin/Plugin.swift"], "5.9.0", "#,
            r#""swift_package_build_tools", ["./SwiftPackage_app_Generate", "./SwiftPackage_lint_LintPlugin"], "#,
            r#"[{"label": "./SwiftPackage_app_Generate", "name": "Generate"}, {"label": "./SwiftPackage_lint_LintPlugin", "name": "Lint"}], "#,
            r#"["./SwiftPackage_app_Generate", "./SwiftPackage_lint_LintPlugin"], "#,
            r#"["./SwiftPackage_lint_Rules", "./SwiftPackage_app_App_BuildTools"]]"#,
        )
    );
}

#[test]
fn a_plan_describes_the_target_package_with_files_and_its_dependencies_without() {
    assert_eq!(
        evaluate(
            r#"
plan = json_decode(specs["SwiftPackage_app_App_BuildTools"]["attrs"]["plugin_plan"])
packages = {package["identity"]: package for package in plan["packages"]}
targets = {target["name"]: target for target in packages[""]["targets"]}
result = repr([
    plan["package"], plan["missing"], plan["run_output_free"], [package["identity"] for package in plan["packages"]],
    packages[""]["origin"], packages[""]["dependencies"], packages[""]["products"],
    sorted(targets.keys()), targets["App"]["files"], targets["App"]["dependencies"],
    packages["lint"]["origin"], packages["lint"]["tools_version"], packages["lint"]["products"],
    [[target["name"], target["path"], target.get("files")] for target in packages["lint"]["targets"]],
])
"#
        ),
        concat!(
            r#"["", [], True, ["", "lint"], "#,
            r#"["root"], ["lint"], [{"linkage": "automatic", "name": "App", "targets": ["App"], "type": "library"}, {"main": "Generator", "name": "Generator", "targets": ["Generator"], "type": "executable"}], "#,
            r#"["App", "Generator"], [["Sources/App/App.swift", "source"], ["Sources/App/openapi.yaml", "unknown"]], [["product", "Rules", "lint"]], "#,
            r#"["repository", "https://example.invalid/lint", "1.2.3", "abc"], [5, 9, 0], [{"linkage": "static", "name": "Rules", "targets": ["Rules"], "type": "library"}], "#,
            r#"[["Rules", "Vendor/lint/Sources/Rules", None]]]"#,
        )
    );
}

#[test]
fn the_plugin_request_names_every_entity_by_its_index() {
    assert_eq!(
        evaluate(
            r#"
plan = json_decode(specs["SwiftPackage_app_App_BuildTools"]["attrs"]["plugin_plan"])
message = _apple_plugin_wire_message(plan, "App", "/w/.struo/out/tools/plugins/Generate", {"Generator": {"path": ".struo/out/Generator", "triples": None}}, ["/toolchain/bin"])["createBuildToolCommands"]
context = message["context"]
def path(index):
    parts = []
    for _ in range(len(context["paths"])):
        if index == None:
            break
        parts.insert(0, context["paths"][index]["subpath"])
        if context["paths"][index]["baseURLId"] != context["paths"][index]["basePathId"]:
            fail("both parent keys must agree")
        index = context["paths"][index]["baseURLId"]
    return "/" + "/".join(parts)
app = context["targets"][message["targetId"]]
package = context["packages"][message["rootPackageId"]]
result = repr([
    app["name"], path(app["directoryId"]), app["dependencies"], app["info"]["swiftSourceModuleInfo"]["kind"],
    [[path(file["basePathId"]), file["name"], file["type"]] for file in app["info"]["swiftSourceModuleInfo"]["sourceFiles"]],
    package["identity"], package["displayName"], path(package["directoryId"]), package["origin"], package["toolsVersion"], package["dependencies"],
    [context["products"][index]["name"] for index in package["productIds"]], context["products"][1]["info"],
    context["packages"][1]["origin"], [context["targets"][index]["name"] for index in context["packages"][1]["targetIds"]],
    path(context["pluginWorkDirId"]), [path(index) for index in context["toolSearchDirIds"]],
    path(context["accessibleTools"]["Generator"]["path"]), context["accessibleTools"]["Generator"]["triples"],
    context["xcodeTargets"], context["xcodeProjects"], message["pluginGeneratedSources"], message["pluginGeneratedResources"],
])
"#
        ),
        concat!(
            r#"["App", "/w/Sources/App", [{"product": {"productId": 2}}], "generic", "#,
            r#"[["/w/Sources/App", "App.swift", "source"], ["/w/Sources/App", "openapi.yaml", "unknown"]], "#,
            r#""w", "App", "/w", {"root": {}}, {"major": 6, "minor": 0, "patch": 0}, [{"packageId": 1}], "#,
            r#"["App", "Generator"], {"executable": {"mainTargetId": 1}}, "#,
            r#"{"repository": {"url": "https://example.invalid/lint", "displayVersion": "1.2.3", "scmRevision": "abc"}}, ["Rules"], "#,
            r#""/w/.struo/out/tools/plugins/Generate", ["/toolchain/bin"], "#,
            r#""/w/.struo/out/Generator", None, [], [], [], []]"#,
        )
    );
}

#[test]
fn plugin_replies_become_prebuild_commands_then_build_commands_in_dependency_order() {
    assert_eq!(
        evaluate(
            r#"
def command(kind, name, inputs = [], outputs = [], directory = None):
    body = {"configuration": {"version": 2, "displayName": name, "executable": "file:///usr/bin/tool", "arguments": ["--flag", "a b"], "environment": {"KEY": "value"}}}
    if directory:
        body["outputFilesDirectory"] = directory
    else:
        body["inputFiles"] = inputs
        body["outputFiles"] = outputs
    return {kind: body}
commands = _apple_plugin_reply_commands([
    {"emitDiagnostic": {"severity": "warning", "message": "ignored"}},
    command("defineBuildCommand", "compile", inputs = ["file:///w/out/Generated.swift"], outputs = ["file:///w/out/Final.swift"]),
    command("defineBuildCommand", "generate", outputs = ["file:///w/out/Generated.swift"]),
    command("definePrebuildCommand", "discover", directory = "file:///w/out/pre%20dir/"),
    {"defineBuildCommand": {"configuration": {"executable": "/usr/bin/old", "arguments": []}, "inputFiles": [], "outputFiles": ["/w/out/Old.swift"]}},
])
ordered = _apple_plugin_ordered_build_commands([entry for entry in commands if not entry["prebuild"]])
result = repr([
    [[entry["name"], entry["prebuild"], entry["directory"], entry["outputs"]] for entry in commands],
    commands[0]["argv"], commands[0]["env"], commands[3]["argv"],
    [entry["name"] for entry in ordered],
])
"#
        ),
        concat!(
            r#"[[["compile", False, "", ["/w/out/Final.swift"]], ["generate", False, "", ["/w/out/Generated.swift"]], "#,
            r#"["discover", True, "/w/out/pre dir", []], ["", False, "", ["/w/out/Old.swift"]]], "#,
            r#"["/usr/bin/tool", "--flag", "a b"], {"KEY": "value"}, ["/usr/bin/old"], "#,
            r#"["generate", "", "compile"]]"#,
        )
    );
}

#[test]
fn a_plugin_no_package_declares_is_reported_by_name() {
    assert_eq!(
        evaluate(
            r#"
orphan = {"identity": "orphan", "path": "Orphan", "files": ["Orphan/Sources/Lib/Lib.swift"], "info": {"targets": [
    {"name": "Lib", "type": "regular", "pluginUsages": [{"plugin": ["Absent", None]}]},
]}}
spec = [spec for spec in _xcode_local_swift_package_specs({"label": {"package": ""}, "attr": {}}, [orphan], "macos", "13.0", "simulator")["specs"] if spec["name"].endswith("_Lib_BuildTools")][0]
plan = json_decode(spec["attrs"]["plugin_plan"])
result = repr([spec["deps"], plan["plugins"], plan["missing"]])
"#
        ),
        r#"[[], [], ["Absent"]]"#
    );
}

const TOOLCHAIN: &str = r#"
def _resolve_swiftc(platform, sdk_variant, xcode_developer_dir):
    return {"argv": ["/toolchain/usr/bin/swiftc", "-sdk", "/sdk"], "swiftc_path": "/toolchain/usr/bin/swiftc", "sdk_path": "/sdk", "identity": "toolchain", "env": {"PATH": "/toolchain/usr/bin"}}
def _apple_execution_toolchain():
    return None
def host_env(name, default = ""):
    return "/usr/bin:relative"
def context(name, deps):
    return {"label": {"package": "", "id": name, "name": name}, "attr": specs[name]["attrs"], "deps": deps, "srcs": specs[name]["srcs"]}
"#;

const PLUGIN_OUT: &str = ".struo/out/SwiftPackage_app_Generate";
const TOOLS_OUT: &str = ".struo/out/SwiftPackage_app_App_BuildTools";

/// A workspace holding the sources of `PACKAGES`, in which target kind
/// implementations run against a stand-in toolchain.
struct Planner {
    workspace: TempDir,
}

impl Planner {
    fn new() -> Self {
        let workspace = TempDir::new().unwrap();
        for source in [
            "Sources/App/App.swift",
            "Sources/Generator/main.swift",
            "Plugins/Generate/Generate.swift",
            "Plugins/Generate/Support.swift",
            "Vendor/lint/Sources/Rules/Rules.swift",
        ] {
            let path = workspace.path().join(source);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        Self { workspace }
    }

    fn root(&self) -> &str {
        self.workspace.path().to_str().unwrap()
    }

    fn evaluate(&self, target: &str, body: &str) -> (AnalysisStore, String) {
        let source = format!(
            "{}\n{PACKAGES}\n{TOOLCHAIN}\n{body}",
            xcode_prelude_source()
        )
        .replace("\"/w\"", &format!("{:?}", self.root()));
        let store = AnalysisStore::new(
            self.workspace.path().to_path_buf(),
            String::new(),
            format!(".struo/out/{target}"),
        );
        let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
        (store, result.unwrap())
    }

    fn compile_plugin(&self) -> (AnalysisStore, String) {
        self.evaluate(
            "SwiftPackage_app_Generate",
            r#"result = _json_encode(_apple_package_plugin_impl(context("SwiftPackage_app_Generate", [{"label_id": "SwiftPackage_app_Generator_MacroHost", "app_executable": ".struo/out/Host/Generator"}])))"#,
        )
    }

    fn plan_target(&self) -> (AnalysisStore, String) {
        let plugin = self.compile_plugin().1;
        self.evaluate(
            "SwiftPackage_app_App_BuildTools",
            &format!(
                r#"result = _json_encode(_apple_build_tools_impl(context("SwiftPackage_app_App_BuildTools", [json_decode({plugin:?}), {{"label_id": "SwiftPackage_lint_LintPlugin", "plugin_executable": "lint/Lint", "plugin_host": "lint/plugin-host", "plugin_tools": {{}}, "plugin_search_directories": []}}])))"#
            ),
        )
    }
}

/// The plugin target compiles the plugin against the toolchain's plugin
/// library, once, and names the tools its commands run.
#[test]
fn a_plugin_target_compiles_the_plugin_and_its_host_and_names_its_tools() {
    let (store, plugin) = Planner::new().compile_plugin();
    assert_eq!(
        plugin,
        format!(
            r#"{{"label_id":"SwiftPackage_app_Generate","plugin_executable":"{PLUGIN_OUT}/Generate","plugin_host":"{PLUGIN_OUT}/plugin-host","plugin_name":"Generate","plugin_search_directories":["/toolchain/usr/bin"],"plugin_tools":{{"Generator":{{"path":".struo/out/Host/Generator","triples":null}}}}}}"#
        )
    );
    let compile = action_by_identifier(&store, "compile_package_plugin");
    assert_eq!(
        compile.argv.to_vec().join(" "),
        format!(
            "/toolchain/usr/bin/swiftc -sdk /sdk -L /toolchain/usr/lib/swift/pm/PluginAPI -lPackagePlugin -Xlinker -rpath -Xlinker /toolchain/usr/lib/swift/pm/PluginAPI -I /toolchain/usr/lib/swift/pm/PluginAPI -swift-version 6 -package-description-version 6.0.0 -parse-as-library -module-name Generate -o {PLUGIN_OUT}/Generate Plugins/Generate/Generate.swift Plugins/Generate/Support.swift"
        )
    );
    assert!(compile.cacheable);
    assert_eq!(
        action_by_identifier(&store, "compile_package_plugin_host").outputs,
        [format!("{PLUGIN_OUT}/plugin-host")]
    );
}

/// The target that applies plugins writes each one a request, runs it outside
/// the cache, and defers the commands until the replies exist.
#[test]
fn a_planned_target_runs_each_plugin_and_defers_its_commands() {
    let planner = Planner::new();
    let (store, tools) = planner.plan_target();
    let root = planner.root();
    assert_eq!(
        tools,
        format!(
            r#"{{"build_tool_replies":["{TOOLS_OUT}/replies/Generate.json","{TOOLS_OUT}/replies/Lint.json"],"generated_build_role":"destination","generated_clang_flags":{{"c":"[]","cxx":"[]"}},"generated_files_root":"{TOOLS_OUT}/plugins","generated_target_name":"App","label_id":"SwiftPackage_app_App_BuildTools"}}"#
        )
    );
    let run = action_by_identifier(&store, "plan_build_tools_Generate");
    assert_eq!(
        run.argv.to_vec(),
        [
            format!("{root}/{PLUGIN_OUT}/plugin-host"),
            format!("{root}/{PLUGIN_OUT}/Generate"),
            format!("{root}/{TOOLS_OUT}/requests/Generate.json"),
            format!("{root}/{TOOLS_OUT}/replies/Generate.json"),
        ]
    );
    assert!(!run.cacheable && run.inherit_parent_env);
    assert_eq!(run.cwd.as_deref(), Some("."));
    assert!(run
        .create_dirs
        .contains(&format!("{TOOLS_OUT}/plugins/Generate")));
    let request = store
        .actions
        .iter()
        .find_map(|action| match &action.operation {
            Some(DeclaredActionOperation::WriteFile { path, bytes })
                if path.ends_with("requests/Generate.json") =>
            {
                Some(serde_json::from_slice::<serde_json::Value>(bytes).unwrap())
            }
            _ => None,
        })
        .unwrap();
    let context = &request["createBuildToolCommands"]["context"];
    assert_eq!(context["targets"][0]["name"], "App");
    assert_eq!(context["toolSearchDirIds"].as_array().unwrap().len(), 2);
    assert!(context["accessibleTools"]["Generator"]["path"].is_u64());
    assert!(store.actions.iter().any(|action| matches!(
        &action.operation,
        Some(DeclaredActionOperation::ExpandActions { implementation, .. })
            if implementation == "apple_build_tool_commands"
    )));
}

/// Prebuild commands run first and build commands follow in dependency
/// order. The consumer then receives declared outputs and the top-level
/// entries a prebuild command left behind, by what each one is.
#[test]
fn plugin_replies_become_command_actions_and_generated_files() {
    let planner = Planner::new();
    let tools = planner.plan_target().1;
    let root = planner.root();
    let work = format!("{root}/{TOOLS_OUT}/plugins/Generate");
    let replies = serde_json::json!([
        {"defineBuildCommand": {"configuration": {"displayName": "Lint", "executable": "file:///usr/bin/lint", "arguments": [], "environment": {}}, "inputFiles": [format!("file://{work}/Generated.swift")], "outputFiles": []}},
        {"defineBuildCommand": {"configuration": {"displayName": "Generate", "executable": format!("file://{root}/.struo/out/Host/Generator"), "arguments": ["--out"], "environment": {"MODE": "fast"}}, "inputFiles": [], "outputFiles": [format!("file://{work}/Generated.swift"), format!("file://{work}/include/Config.h"), format!("file://{work}/value.txt")]}},
        {"definePrebuildCommand": {"configuration": {"displayName": "Discover", "executable": "file:///usr/bin/discover", "arguments": [], "environment": {}}, "outputFilesDirectory": format!("file://{work}/pre/")}},
    ]);
    for (path, contents) in [
        ("replies/Generate.json", replies.to_string()),
        ("replies/Lint.json", "[]".to_string()),
        ("plugins/Generate/pre/Found.swift", String::new()),
        ("plugins/Generate/pre/Assets/icon.txt", String::new()),
        ("plugins/Generate/pre/notes.txt", String::new()),
    ] {
        let path = planner.workspace.path().join(TOOLS_OUT).join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let (store, files) = planner.evaluate(
        "SwiftPackage_app_App_BuildTools",
        &format!(
            r#"apple_build_tool_commands({{"args": {{"replies": ["{TOOLS_OUT}/replies/Generate.json", "{TOOLS_OUT}/replies/Lint.json"], "package_path": "{root}", "run_output_free": True}}}})
result = repr(_apple_build_tool_files({{"deps": [json_decode({tools:?})]}}))"#
        ),
    );
    let commands: Vec<_> = store
        .actions
        .iter()
        .map(|action| {
            (
                action.identifier.clone().unwrap(),
                action.argv.to_vec()[0].clone(),
            )
        })
        .collect();
    assert_eq!(
        commands,
        [
            (
                "prebuild_tool_0".to_string(),
                "/usr/bin/discover".to_string()
            ),
            (
                "build_tool_1".to_string(),
                format!("{root}/.struo/out/Host/Generator")
            ),
            ("build_tool_2".to_string(), "/usr/bin/lint".to_string()),
        ]
    );
    let generate = action_by_identifier(&store, "build_tool_1");
    assert_eq!(generate.env["MODE"], "fast");
    assert_eq!(generate.outputs.len(), 3);
    assert!(generate
        .inputs
        .iter()
        .any(|input| input == ".struo/out/Host/Generator"));
    assert!(!generate.cacheable);
    assert!(action_by_identifier(&store, "prebuild_tool_0")
        .create_dirs
        .contains(&format!("{TOOLS_OUT}/plugins/Generate/pre")));
    let generated = format!("{TOOLS_OUT}/plugins/Generate");
    assert_eq!(
        files,
        format!(
            r#"{{"sources": ["{generated}/Generated.swift", "{generated}/pre/Found.swift"], "headers": ["{generated}/include/Config.h"], "resources": ["{generated}/value.txt", "{generated}/pre/notes.txt"], "structured_resources": ["{generated}/pre/Assets"]}}"#
        )
    );
}
