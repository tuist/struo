use super::{eval_prelude_function_in, eval_prelude_source_to_repr, xcode_prelude_source};

/// Swift Package Manager hands the linker every object file a target
/// produced, so a file whose only contribution is a protocol conformance
/// still reaches the binary. Struo collects a target into an archive instead,
/// and an archive member nothing references is dropped, which loses the
/// conformance at runtime. Library targets therefore force-load; a test
/// bundle and an executable are linked directly and do not.
#[test]
fn library_targets_force_load_so_conformances_survive() {
    let result = eval_prelude_source_to_repr(format!(
        "{}\n{}",
        xcode_prelude_source(),
        r#"
def workspace_root():
    return "/workspace"
def host_file_exists(path):
    return False
def host_file_read(path):
    return ""
def _xcode_swift_package_target_sources(package_path, target, files = None):
    return ["Sources/" + target["name"] + ".swift"]
packages = [{"identity": "kit", "path": "", "pin": {"identity": "kit", "kind": "remoteSourceControl", "location": "https://user:secret@example.com/kit.git?token=secret#tag", "version": "1.2.3", "revision": "abc123"}, "info": {"targets": [
    {"name": "Kit", "type": "regular"},
    {"name": "KitTests", "type": "test"},
    {"name": "kit-cli", "type": "executable"},
]}}]
graph = _xcode_local_swift_package_specs({"label": {"package": "", "id": "deps"}, "attr": {}}, packages, "macos", "13.0", "simulator")
specs = {spec["name"]: spec for spec in graph["specs"]}
def check_inventory():
    for spec in graph["specs"]:
        inventory = spec["attrs"].get("_dependency_inventory")
        if inventory == None or inventory["name"] != "kit" or inventory["version"] != "1.2.3" or inventory["revision"] != "abc123":
            fail("Every selected package build target must retain the resolved pin")
        if inventory["source_id"] != content_sha256("swift.source.v1\nremoteSourceControl:https://example.com/kit.git") or inventory.get("osv_ecosystem"):
            fail("Native Swift identities must strip credentials and not guess public OSV coordinates")
check_inventory()
result = repr([
    [specs[name]["kind"], specs[name]["attrs"].get("alwayslink")]
    for name in ["SwiftPackage_kit_Kit", "SwiftPackage_kit_KitTests", "SwiftPackage_kit_kit-cli"]
])
"#
    ))
    .unwrap();
    assert_eq!(
        result,
        r#"[["apple_library", True], ["apple_test_bundle", None], ["apple_application", None]]"#
    );
}

#[test]
fn package_settings_preserve_linking_warning_levels_and_conditions() {
    let result = eval_prelude_source_to_repr(format!("{}\n{}", xcode_prelude_source(), r#"
def workspace_root():
    return "/workspace"
def host_file_exists(path):
    return False
def host_file_read(path):
    return ""
def _xcode_swift_package_target_sources(package_path, target, files = None):
    return ["Sources/Kit.swift", "Sources/native.c", "Sources/native.cpp"]
packages = [{"identity": "kit", "path": "", "info": {"targets": [{"name": "Kit", "type": "regular", "settings": [
    {"tool": "linker", "kind": {"linkedLibrary": {"_0": "sqlite3"}}},
    {"tool": "linker", "kind": {"linkedLibrary": {"_0": "c++"}}},
    {"tool": "linker", "kind": {"linkedFramework": {"_0": "Security"}}, "condition": {"platformNames": ["macos"]}},
    {"tool": "linker", "kind": {"linkedFramework": {"_0": "Foundation"}}, "condition": {"platformNames": ["macos"]}},
    {"tool": "linker", "kind": {"unsafeFlags": {"_0": ["-Xlinker", "-dead_strip"]}}, "condition": {"config": "release"}},
    {"tool": "linker", "kind": {"linkedLibrary": {"_0": "disabled"}}, "condition": {"traits": ["Disabled"]}},
    {"tool": "swift", "kind": {"treatAllWarnings": {"_0": "error"}}},
    {"tool": "swift", "kind": {"treatAllWarnings": {"_0": "warning"}}, "condition": {"platformNames": ["ios"]}},
    {"tool": "c", "kind": {"treatAllWarnings": {"_0": "error"}}},
    {"tool": "cxx", "kind": {"treatAllWarnings": {"_0": "warning"}}},
]}]}}]
def inspect_settings():
    result = []
    for platform, configuration in [("macos", "Debug"), ("ios", "Release")]:
        graph = _xcode_local_swift_package_specs({"label": {"package": ""}, "attr": {}}, packages, platform, "13.0", "simulator", configuration)
        attrs = graph["specs"][0]["attrs"]
        result.append([attrs["linkopts"], [flag for flag in attrs["swift_flags"] if "warnings-as-errors" in flag], attrs["clang_flags"]])
    return repr(result)
result = inspect_settings()
"#)).unwrap();
    assert_eq!(
        result,
        r#"[[["-lsqlite3", "-lc++", "-framework", "Security", "-framework", "Foundation"], ["-warnings-as-errors"], ["-Werror", "-Wno-error"]], [["-lsqlite3", "-lc++", "-Xlinker", "-dead_strip"], ["-warnings-as-errors", "-no-warnings-as-errors"], ["-Werror", "-Wno-error"]]]"#
    );
}

#[test]
fn swift_warnings_are_suppressed_only_for_managed_dependencies() {
    let result = eval_prelude_source_to_repr(format!(
        "{}\n{}",
        xcode_prelude_source(),
        r#"
def workspace_root():
    return "/workspace"
def host_file_exists(path):
    return False
def host_file_read(path):
    return ""
def _xcode_swift_package_target_sources(package_path, target, files = None):
    return ["Sources/Kit.swift"]
forwarded = ["-Xcc", "-Werror", "-Xclang-linker", "-Werror", "-Xlinker-driver", "-Werror", "-DKEEP"]
def warning_flags(kind, target_type):
    target = {"name": "Kit", "type": target_type, "settings": [
        {"tool": "swift", "kind": {"treatAllWarnings": {"_0": "error"}}},
        {"tool": "swift", "kind": {"unsafeFlags": {"_0": ["-Wwarning", "DeprecatedDeclaration"] + forwarded}}},
    ]}
    package = {"identity": "kit", "path": "Kit", "pin": {"kind": kind, "identity": "kit", "root": kind == "root"}, "info": {"targets": [target]}}
    graph = _xcode_local_swift_package_specs({"label": {"package": "", "id": "deps"}, "attr": {}}, [package], "macos", "13.0", "simulator")
    flags = graph["specs"][0]["attrs"]["swift_flags"]
    return [flag for flag in flags if flag in forwarded or flag in ["-warnings-as-errors", "-suppress-warnings", "-Wwarning", "DeprecatedDeclaration"]]
local = ["-warnings-as-errors", "-Wwarning", "DeprecatedDeclaration"] + forwarded
managed = forwarded + ["-suppress-warnings"]
result = repr([
    warning_flags("root", "regular") == local,
    warning_flags("fileSystem", "regular") == local,
    warning_flags("remoteSourceControl", "regular") == managed,
    warning_flags("localSourceControl", "regular") == managed,
    warning_flags("registry", "macro") == managed,
])
"#
    ))
    .unwrap();
    assert_eq!(result, "[True, True, True, True, True]");
}

#[test]
fn declared_package_names_preserve_destination_host_and_deferred_graph_edges() {
    let result = eval_prelude_source_to_repr(format!(
        "{}\n{}",
        xcode_prelude_source(),
        r#"
def workspace_root():
    return "/workspace"
def host_file_exists(path):
    return False
def host_file_read(path):
    return ""
def _xcode_swift_package_target_sources(package_path, target, files = None):
    return ["Sources/" + target["name"] + ".swift"]
packages = [
    {"identity": "appauth-ios", "path": "", "info": {
        "products": [{"name": "AppAuth", "targets": ["Core", "Extras"]}],
        "targets": [{"name": "Core", "type": "regular"}, {"name": "Extras", "type": "regular"}],
    }},
    {"identity": "macro-tools", "path": "", "info": {
        "products": [{"name": "BuildMacros", "targets": ["Builder"]}],
        "targets": [{"name": "Builder", "type": "macro"}],
    }},
    {"identity": "LocalAlias", "path": "", "info": {
        "products": [{"name": "Local", "targets": ["Local"]}],
        "targets": [{"name": "Local", "type": "regular"}],
    }},
    {"identity": "scope.registry", "path": "", "info": {
        "products": [{"name": "Registered", "targets": ["Registered"]}],
        "targets": [{"name": "Registered", "type": "regular"}],
    }},
    {"identity": "consumer", "path": "", "info": {
        "dependencies": [
            {"sourceControl": [{"identity": "appauth-ios", "nameForTargetDependencyResolutionOnly": "Auth"}]},
            {"sourceControl": [{"identity": "macro-tools", "nameForTargetDependencyResolutionOnly": "Tools"}]},
            {"sourceControl": [{"identity": "not-yet", "nameForTargetDependencyResolutionOnly": "Future"}]},
            {"fileSystem": [{"identity": "local-real", "nameForTargetDependencyResolutionOnly": "LocalAlias"}]},
            {"registry": [{"identity": "scope.registry"}]},
        ],
        "targets": [
            {"name": "Client", "type": "regular", "dependencies": [
                {"product": ["AppAuth", "Auth", None, {"platformNames": ["ios"]}]},
                {"product": ["Local", "LocalAlias", None, None]},
                {"product": ["Registered", "scope.registry", None, None]},
                {"product": ["Later", "Future", None, None]},
            ]},
            {"name": "Plugin", "type": "macro", "dependencies": [{"product": ["AppAuth", "Auth", None, None]}]},
            {"name": "MacroTests", "type": "test", "dependencies": [
                {"product": ["BuildMacros", "Tools", None, None]},
                {"product": ["AppAuth", "Auth", None, None]},
            ]},
        ],
    }},
    {"identity": "unrelated", "path": "", "info": {
        "products": [{"name": "AppAuth", "targets": ["Decoy"]}],
        "targets": [{"name": "Decoy", "type": "regular"}],
    }},
]
graph = _xcode_local_swift_package_specs(
    {"label": {"package": ""}, "attr": {}}, packages, "ios", "17.0", "simulator",
    lazy_products = {"not-yet\x1fLater": True}, lazy_dependency = "Resolve",
)
specs = {spec["name"]: spec for spec in graph["specs"]}
result = repr([
    specs["SwiftPackage_consumer_Client"]["deps"],
    specs["SwiftPackage_consumer_Client_MacroHost"]["deps"],
    specs["SwiftPackage_consumer_Plugin"]["deps"],
    [specs["SwiftPackage_consumer_MacroTests"]["attrs"]["platform"], specs["SwiftPackage_consumer_MacroTests"]["deps"]],
])
"#
    ))
    .unwrap();
    assert_eq!(
        result,
        r#"[["./SwiftPackage_appauth-ios_Core", "./SwiftPackage_appauth-ios_Extras", "./SwiftPackage_LocalAlias_Local", "./SwiftPackage_scope.registry_Registered", "./Resolve"], ["./SwiftPackage_LocalAlias_Local_MacroHost", "./SwiftPackage_scope.registry_Registered_MacroHost", "./Resolve"], ["./SwiftPackage_appauth-ios_Core_MacroHost", "./SwiftPackage_appauth-ios_Extras_MacroHost"], ["macos", ["./SwiftPackage_macro-tools_Builder", "./SwiftPackage_appauth-ios_Core_MacroHost", "./SwiftPackage_appauth-ios_Extras_MacroHost"]]]"#
    );
}

#[test]
fn prelude_xcode_swift_package_dependencies_resolve_a_declared_package_name() {
    let prelude = xcode_prelude_source();
    let call = |aliases: &str| {
        eval_prelude_function_in(
            &prelude,
            "_xcode_swift_package_dependencies",
            &format!(
                r#"(
                    {{"dependencies": [{{"product": ["AppAuth", "AppAuth", None, None]}}]}},
                    "googlesignin-ios",
                    {{}},
                    {{"appauth-ios\x1fAppAuth": "AppAuthTarget"}},
                    "ios",
                    [],
                    {{}},
                    "",
                    {aliases},
                )"#
            ),
        )
        .unwrap()
    };
    let aliases = r#"_xcode_swift_package_dependency_aliases({
        "dependencies": [{
            "sourceControl": [{
                "identity": "appauth-ios",
                "nameForTargetDependencyResolutionOnly": "AppAuth",
            }],
        }],
    })"#;

    assert_eq!(call("{}"), "[]");
    assert_eq!(call(aliases), r#"["./AppAuthTarget"]"#);
}
