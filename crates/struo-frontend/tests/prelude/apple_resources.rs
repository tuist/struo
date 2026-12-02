use super::*;

#[test]
fn swift_package_coverage_instruments_only_reachable_product_sources() {
    let workspace = TempDir::new().unwrap();
    for file in [
        "Product/value.swift",
        "Native/value.c",
        "Macro/plugin.swift",
        "Other/value.swift",
    ] {
        let path = workspace.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    let source = format!(
        r#"{}
def _xcode_local_swift_package_specs(ctx, packages, platform, minimum_os, variant, root_identities = None, owner_package = None, target_prefix = "", resolved_traits = None, module_aliases = {{}}, host_module_aliases = None):
    return {{"products": {{}}, "modules": {{}}, "specs": [
        {{"name":"Product", "kind":"apple_library", "srcs":["Product/**/*"], "deps":["Native", "Macro"], "attrs":{{"swift_flags":["-DKEEP"]}}}},
        {{"name":"Native", "kind":"apple_library", "srcs":["Native/**/*"], "deps":[], "attrs":{{}}}},
        {{"name":"Macro", "kind":"swift_macro", "srcs":["Macro/**/*"], "deps":[], "attrs":{{}}}},
        {{"name":"Other", "kind":"apple_library", "srcs":["Other/**/*"], "deps":[], "attrs":{{}}}},
        {{"name":"Tests", "kind":"apple_test_bundle", "deps":["./Product"], "attrs":{{}}}},
    ]}}
def configurations():
    results = []
    pin = {{"identity": "coverage", "root": True, "package_name": "Coverage", "path": workspace_root(), "manifest": {{"name": "Coverage", "targets": [], "products": []}}}}
    selection = {{"status": "resolved", "pins": [pin], "traits": {{"coverage": []}}, "sources": {{_swiftpm_source_key(pin): {{"path": "", "local": True}}}}}}
    for enabled in [False, True]:
        graph = swift_package_workspace_lower({{"args":{{"attrs":{{"coverage_per_test":enabled}}, "selection": selection, "root_identity": "coverage", "catalog": "catalog"}}, "label":{{"package":"", "name":"root", "id":"root"}}}})
        results.append([target["attrs"] for target in graph["targets"] if target["kind"] != "swift_package_catalog"])
    return results
result = repr(configurations())
"#,
        all_prelude_source()
    );
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(
        result.unwrap(),
        r#"[[{"swift_flags": ["-DKEEP"]}, {}, {}, {}, {}], [{"swift_flags": ["-DKEEP", "-profile-generate", "-profile-coverage-mapping"], "clang_flags": ["-fprofile-instr-generate", "-fcoverage-mapping"]}, {"swift_flags": ["-profile-generate", "-profile-coverage-mapping"], "clang_flags": ["-fprofile-instr-generate", "-fcoverage-mapping"]}, {}, {}, {"coverage_per_test": True, "coverage_sources": ["Product/value.swift", "Native/value.c"]}]]"#
    );
}

#[test]
fn implicit_catalog_discovery_supports_a_package_root_target() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir(workspace.path().join("Assets.xcassets")).unwrap();
    std::fs::write(workspace.path().join("Assets.xcassets/Contents.json"), "{}").unwrap();
    let source = format!(
        r#"{}
info = _xcode_swift_package_with_implicit_resources("", workspace_root(), {{"targets": [{{
    "type": "regular", "name": "Root", "path": ".",
}}]}})
result = repr(info["targets"][0].get("resources"))
"#,
        xcode_prelude_source()
    );
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(
        result.unwrap(),
        r#"[{"path": "Assets.xcassets", "rule": {"process": {}}}]"#
    );
}

#[test]
fn native_package_root_generates_bundle_accessors_for_implicit_catalogs() {
    let workspace = TempDir::new().unwrap();
    let sources = workspace.path().join("Sources/Lib");
    std::fs::create_dir_all(sources.join("Assets.xcassets")).unwrap();
    std::fs::write(sources.join("Assets.xcassets/Contents.json"), "{}").unwrap();
    std::fs::write(sources.join("Lib.swift"), "import Foundation").unwrap();
    let source = format!(
        r#"{}
pin = {{"identity": "resources", "root": True, "package_name": "Resources", "path": workspace_root(), "manifest": {{"name": "Resources", "products": [], "targets": [{{"name": "Lib", "type": "regular"}}]}}}}
selection = {{"status": "resolved", "pins": [pin], "traits": {{"resources": []}}, "sources": {{_swiftpm_source_key(pin): {{"path": "", "local": True}}}}}}
graph = swift_package_workspace_lower({{
    "args": {{"attrs": {{}}, "selection": selection, "root_identity": "resources", "catalog": "SwiftPackage"}},
    "label": {{"package": "", "name": "root", "id": "root"}},
}})
lib = [target for target in graph["targets"] if target["name"] == "SwiftPackage_Resources_Lib"][0]
result = repr([lib["attrs"]["resources"], lib["attrs"]["resource_bundle_name"],
    [json_decode(action)["outputs"] for action in lib["attrs"]["prebuild_actions"]]])
"#,
        all_prelude_source()
    );
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(
        result.unwrap(),
        r#"[["Sources/Lib/Assets.xcassets"], "Resources_Lib.bundle", [[".struo/out/SwiftPackage_Resources_Lib/resource_bundle_accessor.swift"]]]"#
    );
}

#[test]
fn resource_bundles_compile_catalogs_together_but_preserve_copied_trees() {
    let workspace = TempDir::new().unwrap();
    for path in [
        "Processed/One.xcassets/Contents.json",
        "Processed/One.xcassets/Red.colorset/Contents.json",
        "Processed/Two.xcassets/Contents.json",
        "Processed/Two.xcassets/Blue.colorset/Contents.json",
        "Processed/Empty.xcassets/Contents.json",
        "Processed/message.txt",
        "Copied/Raw.xcassets/Contents.json",
        "Copied/Raw.xcassets/Red.colorset/Contents.json",
    ] {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "{}").unwrap();
    }
    let source = format!(
        r#"{}
def _resolve_actool(developer):
    return {{"actool_path": "/actool", "env": {{}}, "identity": "actool"}}
ctx = {{
    "label": {{"package": "", "name": "Resources", "id": "Resources"}},
    "attr": {{"platform": "ios", "sdk_variant": "device", "minimum_os": "16.0",
        "resources": ["Processed", "Copied"], "structured_resources": ["Copied"]}},
    "build_dir": ".struo/out/Resources", "deps": [], "srcs": [],
}}
result = repr(_apple_resource_bundle_target_impl(ctx))
"#,
        apple_prelude_source()
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    let catalogs: Vec<_> = store
        .actions
        .iter()
        .filter(|action| action.argv.first().is_some_and(|arg| arg == "/actool"))
        .collect();
    assert_eq!(catalogs.len(), 1);
    let catalog = catalogs[0];
    assert_eq!(
        catalog.inputs,
        ["Processed/One.xcassets", "Processed/Two.xcassets"]
    );
    assert!(catalog
        .argv
        .windows(2)
        .any(|pair| pair == ["--platform", "iphoneos"]));
    assert!(catalog
        .outputs
        .iter()
        .any(|output| output.ends_with("/Assets.car")));
    assert!(!store.actions.iter().any(|action| action
        .outputs
        .iter()
        .any(|output| output.ends_with("/Contents.json"))));
    assert!(store.actions.iter().any(|action| action
        .outputs
        .iter()
        .any(|output| output.ends_with("/Copied"))));
    assert!(store.actions.iter().any(|action| action
        .outputs
        .iter()
        .any(|output| output.ends_with("/message.txt"))));
}

#[test]
fn resource_compiles_and_embedded_signs_use_their_own_inputs() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir(workspace.path().join("fr.lproj")).unwrap();
    for path in ["fr.lproj/First.xib", "fr.lproj/Second.storyboard"] {
        std::fs::write(workspace.path().join(path), "").unwrap();
    }
    let source = format!(
        r#"{}
def _resolve_ibtool(developer):
    return {{"path": "/ibtool", "env": {{}}, "identity": "ibtool"}}
ctx = {{
    "label": {{"package": "", "name": "App", "id": "App"}},
    "attr": {{"platform": "ios"}},
    "build_dir": _parent_dir(declare_output("App.app")),
}}
_apple_materialize_resources(ctx, ["fr.lproj/First.xib", "fr.lproj/Second.storyboard"],
    "App.app", "ios", "17.0", "", "App", "resources")
deps = [{{"transitive_framework_bundles": [
    {{"path": ".struo/out/One/One.framework"}},
    {{"path": ".struo/out/Two/Two.framework"}},
]}}]
codesign = {{"codesign_path": "/codesign", "env": {{}}, "identity": "codesign"}}
result = repr(_apple_embed_framework_bundles(ctx, deps, "App.app", "Frameworks", codesign, "embed"))
"#,
        apple_prelude_source()
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();

    for (source, output) in [
        ("First.xib", "First.nib"),
        ("Second.storyboard", "Second.storyboardc"),
    ] {
        let compile = action_by_identifier(&store, &format!("resources_interface_{source}"));
        assert!(!compile.depends_on_prior_actions);
        assert_eq!(compile.inputs, [format!("fr.lproj/{source}")]);
        let [output_path] = compile.outputs.as_slice() else {
            panic!("expected one compiled Interface Builder output");
        };
        assert!(output_path.ends_with(&format!("/App.app/fr.lproj/{output}")));
    }

    let index = |identifier: &str| {
        store
            .actions
            .iter()
            .position(|action| action.identifier.as_deref() == Some(identifier))
            .unwrap()
    };
    for name in ["One", "Two"] {
        let copy = &store.actions[index(&format!("embed_copy_{name}.framework"))];
        let sign_index = index(&format!("embed_{name}.framework"));
        let sign = &store.actions[sign_index];
        assert!(!sign.depends_on_prior_actions);
        assert_eq!(sign.inputs, copy.outputs);
        assert_eq!(sign.outputs, copy.outputs);
        for preceding in ["One", "Two"] {
            assert!(index(&format!("embed_copy_{preceding}.framework")) < sign_index);
        }
    }
}

#[test]
fn package_resource_discovery_respects_versions_explicit_rules_and_ignored_paths() {
    let source = format!(
        r#"{}
def glob(patterns):
    return ["Sources/Lib/" + path for path in [
        "Images.xcassets/Contents.json", "Panel.nib/objects.nib", "View.xib", "Main.storyboard",
        "Localizable.xcstrings", "Model.xcdatamodeld/Model.xcdatamodel/contents",
        "Mapping.xcmappingmodel/contents", "Old/Legacy.xib", "Oldish/Kept.xib",
        ".hidden/Hidden.xib", "Nested.xcodeproj/Hidden.xib", "Code/Explicit.xib",
    ]]
def resources(version, declared = [], excluded = ["Old"], sources = ["Code"]):
    info = {{"toolsVersion": {{"_version": version}}, "targets": [{{
        "type": "regular", "name": "Lib", "resources": declared,
        "exclude": excluded, "sources": sources,
    }}]}}
    result = _xcode_swift_package_with_implicit_resources("", "/workspace", info)
    return [resource["path"] for resource in result["targets"][0]["resources"]]
result = repr([
    resources("5.2"), resources("5.3"), resources("5.9"),
    resources("6.0", [{{"path": ".", "rule": {{"process": {{}}}}}}]),
    resources("6.0", [{{"path": "./Images.xcassets/", "rule": {{"copy": {{}}}}}}]),
    resources("6.0", excluded = ["."]),
])
"#,
        xcode_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[], ["Images.xcassets", "Panel.nib", "View.xib", "Main.storyboard", "Model.xcdatamodeld", "Mapping.xcmappingmodel", "Oldish/Kept.xib"], ["Images.xcassets", "Panel.nib", "View.xib", "Main.storyboard", "Localizable.xcstrings", "Model.xcdatamodeld", "Mapping.xcmappingmodel", "Oldish/Kept.xib"], ["."], ["./Images.xcassets/", "Panel.nib", "View.xib", "Main.storyboard", "Localizable.xcstrings", "Model.xcdatamodeld", "Mapping.xcmappingmodel", "Oldish/Kept.xib"], []]"#
    );
}

#[test]
fn fetched_package_resource_discovery_treats_lproj_files_as_localized_resources() {
    let workspace = TempDir::new().unwrap();
    let package = workspace.path().join(".struo/xcode-packages/Lib");
    for file in [
        "Sources/Lib/Localization/en.lproj/Localizable.strings",
        "Sources/Lib/Localization/de.lproj/Localizable.stringsdict",
        "Sources/Lib/en.lproj/Code.swift",
        "Sources/Lib/en.lproj/Nested/Deep.strings",
        "Sources/Lib/Images.xcassets/fr.lproj/Contents.json",
        "Sources/Lib/Lib.swift",
    ] {
        let path = package.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    let source = format!(
        r#"{}
info = {{"toolsVersion": {{"_version": "5.9"}}, "targets": [{{"type": "regular", "name": "Lib"}}]}}
result = _xcode_swift_package_with_implicit_resources(".struo/xcode-packages/Lib", "{}", info)
result = repr(sorted([resource["path"] for resource in result["targets"][0]["resources"]]))
"#,
        xcode_prelude_source(),
        package.display()
    );
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(
        result.unwrap(),
        r#"["Images.xcassets", "Localization/de.lproj/Localizable.stringsdict", "Localization/en.lproj/Localizable.strings"]"#
    );
}

#[test]
fn info_plist_templates_receive_build_entries_like_xcode() {
    let merge = |template_minimum: &str| {
        let template = format!(
            "<plist version=\"1.0\"><dict><key>MinimumOSVersion</key><string>{template_minimum}</string><key>UIDeviceFamily</key><array><integer>1</integer></array><key>NSExtension</key><dict><key>NSExtensionPointIdentifier</key><string>com.apple.widgetkit-extension</string></dict></dict></plist>"
        );
        let source = format!(
            r#"{}
result = _apple_plist_with_build_entries(
    {template:?},
    {{"MinimumOSVersion": "17.4", "DTPlatformName": "iphonesimulator"}},
    {{"CFBundleSupportedPlatforms": ["iPhoneSimulator"], "UIDeviceFamily": [{{"integer": 1}}, {{"integer": 2}}]}},
    ["UIDeviceFamily"],
)
"#,
            apple_prelude_source()
        );
        plist::Value::from_reader_xml(std::io::Cursor::new(
            eval_prelude_source_to_repr(source).unwrap(),
        ))
        .unwrap()
        .into_dictionary()
        .unwrap()
    };
    let raised = merge("16.0");
    assert_eq!(raised["MinimumOSVersion"].as_string(), Some("17.4"));
    assert_eq!(
        raised["DTPlatformName"].as_string(),
        Some("iphonesimulator")
    );
    assert_eq!(
        raised["UIDeviceFamily"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_signed_integer().unwrap())
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(
        raised["CFBundleSupportedPlatforms"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(raised["NSExtension"].as_dictionary().unwrap().len(), 1);
    assert_eq!(
        merge("17.10")["MinimumOSVersion"].as_string(),
        Some("17.10")
    );
}
