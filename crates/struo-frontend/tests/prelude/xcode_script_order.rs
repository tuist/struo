use super::*;

#[test]
fn generated_sources_inform_framework_selection_and_run_without_scheduling_actions() {
    let source = format!(
        r#"{}
def declared(verb, outputs):
    attrs = {{"prebuild_actions": [_json_encode({{"outputs": outputs}})]}}
    return _apple_declared_source_paths({{"verb": verb, "srcs": [], "attr": attrs}})
mixed = _apple_framework_uses_mixed_lowering(["Lib.swift"] + declared("build", ["Generated.m"]), {{}})
result = repr([mixed, declared("run", ["Main.swift", "Stamp.txt"])])
"#,
        apple_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[True, ["Main.swift"]]"#
    );
}

#[test]
fn unresolved_bootstrap_file_lists_allow_import_but_block_execution() {
    let source = format!(
        r#"{}
def workspace_root():
    return "/workspace"
phase = {{"isa": "PBXShellScriptBuildPhase", "shellScript": "generate", "inputFileListPaths": ["${{PODS_ROOT}}/inputs.xcfilelist"]}}
phases = _xcode_shell_script_phases({{"label": {{"package": "", "id": "Seed"}}, "attr": {{"project": "App.xcodeproj"}}}}, {{"phase": phase}}, {{"buildPhases": ["phase"]}}, {{}}, "", "App")
action = json_decode(phases["actions"][0])
result = repr([action["cacheable"], action["unresolved_file_lists"]])
"#,
        xcode_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[False, ["${PODS_ROOT}/inputs.xcfilelist"]]"#
    );
    let source = format!(
        r#"{}
_apple_run_prebuild_actions({{"verb": "build", "label": {{"id": "App"}}, "attr": {{}}, "build_dir": ".struo/out/App"}}, {{"prebuild_actions": [_json_encode({{"unresolved_file_lists": ["${{PODS_ROOT}}/inputs.xcfilelist"]}})]}})
result = repr(True)
"#,
        apple_prelude_source()
    );
    assert!(eval_prelude_source_to_repr(source)
        .unwrap_err()
        .contains("Prepare the project's dependencies"));
}

#[test]
fn unresolved_script_outputs_block_execution_instead_of_renumbering_outputs() {
    let source = format!(
        r#"{}
def workspace_root():
    return "/workspace"
phase = {{"isa": "PBXShellScriptBuildPhase", "shellScript": "touch \"$SCRIPT_OUTPUT_FILE_0\"", "outputPaths": ["$(WRAPPER_NAME)/config", "$(DERIVED_FILE_DIR)/stamp"]}}
ctx = {{"verb": "build", "label": {{"package": "", "id": "App"}}, "attr": {{"project": "App.xcodeproj"}}, "build_dir": ".struo/out/App"}}
phases = _xcode_shell_script_phases(ctx, {{"phase": phase}}, {{"buildPhases": ["phase"]}}, {{}}, "", "App")
_apple_run_prebuild_actions(ctx, {{"prebuild_actions": phases["actions"]}})
result = repr(True)
"#,
        xcode_prelude_source()
    );
    assert!(eval_prelude_source_to_repr(source).unwrap_err().contains(
        "script inputs or outputs contain unresolved build settings: $(WRAPPER_NAME)/config"
    ));
}

#[test]
fn unresolved_script_inputs_block_execution_instead_of_renumbering_inputs() {
    let source = format!(
        r#"{}
def workspace_root():
    return "/workspace"
phase = {{"isa": "PBXShellScriptBuildPhase", "shellScript": "cat \"$SCRIPT_INPUT_FILE_0\"", "inputPaths": ["prefix/${{SCRIPT_INPUT_DIR}}/first.txt", "$(SRCROOT)/value.txt", "prefix/$(SCRIPT_INPUT_DIR)/second.txt"], "outputPaths": ["$(DERIVED_FILE_DIR)/stamp"]}}
ctx = {{"verb": "build", "label": {{"package": "", "id": "App"}}, "attr": {{"project": "App.xcodeproj"}}, "build_dir": ".struo/out/App"}}
phases = _xcode_shell_script_phases(ctx, {{"phase": phase}}, {{"buildPhases": ["phase"]}}, {{}}, "", "App")
_apple_run_prebuild_actions(ctx, {{"prebuild_actions": phases["actions"]}})
result = repr(True)
"#,
        xcode_prelude_source()
    );
    assert!(eval_prelude_source_to_repr(source).unwrap_err().contains(
        "script inputs or outputs contain unresolved build settings: prefix/${SCRIPT_INPUT_DIR}/first.txt, prefix/$(SCRIPT_INPUT_DIR)/second.txt"
    ));
}

#[test]
fn scripts_run_before_the_native_phases_that_consume_their_outputs() {
    let source = format!(
        r#"{}
def workspace_root():
    return "/workspace"
objects = {{
    "sources": {{"isa": "PBXSourcesBuildPhase"}},
    "link-generator": {{"isa": "PBXShellScriptBuildPhase", "shellScript": "generate", "outputPaths": ["$(TARGET_BUILD_DIR)/Generated.framework", "$(TARGET_BUILD_DIR)/tool-without-extension"]}},
    "frameworks": {{"isa": "PBXFrameworksBuildPhase"}},
    "resource-generator": {{"isa": "PBXShellScriptBuildPhase", "shellScript": "generate", "outputPaths": ["$(TARGET_BUILD_DIR)/Generated.bundle"]}},
    "resources": {{"isa": "PBXResourcesBuildPhase"}},
    "after": {{"isa": "PBXShellScriptBuildPhase", "shellScript": "verify"}},
}}
phases = _xcode_shell_script_phases(
    {{"label": {{"package": "", "id": "Seed"}}, "attr": {{"project": "App.xcodeproj"}}}},
    objects, {{"buildPhases": ["sources", "link-generator", "frameworks", "resource-generator", "resources", "after"]}}, {{}}, "", "App",
)
result = repr([[json_decode(action)["id"] for action in phases[key]] for key in ["actions", "prepackage_actions", "postbuild_actions"]])
"#,
        xcode_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["link-generator"], ["resource-generator"], ["after"]]"#
    );
}

#[test]
fn generated_asset_catalogs_precede_compiler_asset_accessors() {
    let source = format!(
        r#"{}
def workspace_root():
    return "/workspace"
objects = {{"sources": {{"isa": "PBXSourcesBuildPhase"}}, "generate": {{"isa": "PBXShellScriptBuildPhase", "shellScript": "generate", "outputPaths": ["$(TARGET_BUILD_DIR)/Generated.xcassets"]}}, "resources": {{"isa": "PBXResourcesBuildPhase"}}}}
phases = _xcode_shell_script_phases({{"label": {{"package": "", "id": "Seed"}}, "attr": {{"project": "App.xcodeproj"}}}}, objects, {{"buildPhases": ["sources", "generate", "resources"]}}, {{}}, "", "App")
result = repr([len(phases["actions"]), len(phases["prepackage_actions"]), len(phases["postbuild_actions"])])
"#,
        xcode_prelude_source()
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "[1, 0, 0]");
}

#[test]
fn later_cached_scripts_consume_the_effective_bundle_tree() {
    let workspace = TempDir::new().unwrap();
    let source = format!(
        r#"{}
ctx = {{"label": {{"id": "App"}}, "attr": {{}}, "build_dir": ".struo/out/App"}}
_apple_run_postbuild_actions(ctx, {{"postbuild_actions": [
    _json_encode({{"id": "first", "shell": "/bin/sh", "script": "write-new-resource", "cacheable": False}}),
    _json_encode({{"id": "second", "shell": "/bin/sh", "script": "read-new-resource", "outputs": [".struo/out/App/App.app/observed.txt"], "cacheable": True}}),
]}}, [".struo/out/App/App.app/App"], ".struo/out/App/App.app")
result = repr(True)
"#,
        apple_prelude_source()
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    let second = action_by_identifier(&store, "postbuild_action:App:second");
    assert!(second.cacheable);
    assert_eq!(second.sandbox.as_deref(), Some("off"));
    assert!(second
        .inputs
        .contains(&".struo/out/App/App.app".to_string()));
    assert_eq!(second.outputs, [".struo/out/App/App.app/observed.txt"]);
}

#[test]
fn cached_scripts_capture_product_outputs_through_the_product_tree() {
    let workspace = TempDir::new().unwrap();
    let source = format!(
        r#"{}
ctx = {{"label": {{"id": "App"}}, "attr": {{}}, "build_dir": ".struo/out/App"}}
result = repr(_apple_run_prepackage_actions(ctx, {{"prepackage_actions": [
    _json_encode({{"id": "fixtures", "shell": "/bin/sh", "script": "copy-only-for-ui-tests", "inputs": ["Fixtures"], "outputs": [".struo/out/App/App.app/Fixtures", ".struo/out/App/Generated.swift"], "cacheable": True}}),
]}}, [".struo/out/App/App.app/App"], ".struo/out/App/App.app"))
"#,
        apple_prelude_source()
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(
        result.unwrap(),
        r#"[".struo/out/App/App.app", ".struo/out/App/Generated.swift"]"#
    );
    let action = action_by_identifier(&store, "prepackage_action:App:fixtures");
    assert!(action.cacheable);
    assert!(action.inherit_parent_env);
    assert_eq!(action.sandbox.as_deref(), Some("off"));
    assert_eq!(
        action.outputs,
        vec![
            ".struo/out/App/Generated.swift".to_string(),
            ".struo/out/App/App.app".to_string(),
        ]
    );
}

#[test]
fn generated_bundles_are_declared_trees_before_their_contents_exist() {
    let workspace = TempDir::new().unwrap();
    let source = format!(
        r#"{}
ctx = {{"label": {{"id": "App", "package": ""}}, "build_dir": ".struo/out/config/App", "attr": {{"prepackage_actions": [_json_encode({{"build_dir": ".struo/out/App", "outputs": [".struo/out/App/Generated.bundle"]}})]}}}}
result = repr(_apple_materialize_resources(ctx, [".struo/out/App/Generated.bundle"], "App.app", "macos", "13.0", "", "App", "resource"))
"#,
        apple_prelude_source()
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    let action = action_by_identifier(&store, "resource_generated_tree_Generated.bundle");
    assert!(action
        .inputs
        .contains(&".struo/out/config/App/Generated.bundle".to_string()));
    assert!(matches!(
        &action.operation,
        Some(DeclaredActionOperation::CopyPath {
            mode: DeclaredCopyPathMode::Tree,
            ..
        })
    ));
}
