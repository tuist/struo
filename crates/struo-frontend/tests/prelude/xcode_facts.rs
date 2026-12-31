use super::*;

const MANIFEST: &str = r#"
toolchain(
    name = "xcode-27",
    family = "xcode",
    select = {"version": "27.3", "build": "27C5035i"},
    platforms = ["macos-arm64"],
    components = ["iphonesimulator"],
    facts = "toolchains/xcode-27.facts.json",
)
"#;

const DEVELOPER: &str = "{{struo.toolchain:xcode-27:developer_dir}}";
const SIMULATOR: &str = "{{struo.toolchain:xcode-27:iphonesimulator}}";

/// A committed Xcode 27.3 record shaped like the one refresh writes, with
/// only the iPhone simulator SDK.
pub(super) fn workspace() -> TempDir {
    let tree =
        |root: &str, path: &str| serde_json::json!({"root": root, "kind": "tree", "path": path});
    let record = serde_json::json!({
        "format": 1,
        "family": "xcode",
        "schema": "struo.xcode.facts.v1",
        "selector": {"version": "27.3", "build": "27C5035i"},
        "platforms": ["macos-arm64"],
        "components": ["iphonesimulator"],
        "depends_on": [],
        "variants": {"macos-arm64": {
            "roots": {
                "contents": {"candidates": ["/Applications/*.app/Contents"]},
                "developer_dir": {"within": "contents", "path": "Developer"},
            },
            "evidence": {"format": "v1", "roots": {"contents": "sha256:contents", "developer_dir": "sha256:developer"}, "entries": [
                {"root": "contents", "kind": "file", "path": "version.plist"},
                tree("developer_dir", "usr/bin"),
                tree("developer_dir", "Toolchains/XcodeDefault.xctoolchain/usr/bin"),
                tree("developer_dir", "Toolchains/XcodeDefault.xctoolchain/usr/lib"),
            ]},
            "components": {"iphonesimulator": {
                "roots": {"iphonesimulator": {"within": "developer_dir", "path": "Platforms/iPhoneSimulator.platform"}},
                "evidence": {"format": "v1", "roots": {"iphonesimulator": "sha256:simulator"}, "entries": [
                    tree("iphonesimulator", "Developer/SDKs/iPhoneSimulator.sdk"),
                    tree("iphonesimulator", "Developer/Library"),
                    tree("iphonesimulator", "Developer/usr"),
                ]},
                "record": {
                    "sdk": "Developer/SDKs/iPhoneSimulator.sdk",
                    "build": "24C5049b",
                    "settings": {
                        "CanonicalName": "iphonesimulator27.3",
                        "IsBaseSDK": "YES",
                        "PropertyConditionFallbackNames": ["embeddedsimulator"],
                        "SupportedTargets": {"iphonesimulator": {
                            "DeploymentTargetSettingName": "IPHONEOS_DEPLOYMENT_TARGET",
                            "RecommendedDeploymentTarget": "18.0",
                        }},
                    },
                },
            }},
            "action_env": {"DEVELOPER_DIR": [{"root": "developer_dir"}], "TOOLCHAINS": null},
            "record": {"version": "27.3", "build": "27C5035i", "default_toolchain": "Toolchains/XcodeDefault.xctoolchain", "swift_version": "6.4.4"},
        }},
    });
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("struo.star"), MANIFEST).unwrap();
    std::fs::create_dir_all(workspace.path().join("toolchains")).unwrap();
    std::fs::write(
        workspace.path().join("toolchains/xcode-27.facts.json"),
        super::toolchain_path::sealed(record),
    )
    .unwrap();
    workspace
}

/// The Xcode prelude with every host probe failing, so a passing result
/// proves the facts alone answered it.
fn run(workspace: &Path, body: &str) -> std::result::Result<String, String> {
    let source = format!(
        "{}\ndef host_command(*args, **kwargs):\n    fail(\"probed the host\")\n\ndef host_file_exists(*args, **kwargs):\n    fail(\"probed the host\")\n\n{body}",
        xcode_prelude_source()
    );
    super::toolchain_path::run(workspace, &source).1
}

#[test]
fn xcode_settings_come_from_toolchain_facts_without_probing_the_host() {
    let workspace = workspace();
    let result = run(
        workspace.path(),
        "ctx = {'attr': {}, '_xcode_facts': _apple_xcode_facts()}\n\
         subs = _xcode_setting_subs(ctx, 'App', 'App', 'iphonesimulator', sdk_name = 'iphonesimulator')\n\
         subs['SDKROOT'] = _apple_facts_text(ctx['_xcode_facts'], 'iphonesimulator', 'Developer/SDKs/iPhoneSimulator.sdk')\n\
         flags = _xcode_resolve_vars(['-L$(DT_TOOLCHAIN_DIR)/usr/lib/swift', '-F$(PLATFORM_DIR)/Developer/Library/Frameworks', '-isysroot', '$(SDKROOT)'], subs)\n\
         run_action(flags, requires_toolchain = [toolchain_requirement('xcode-27', 'macos-arm64', ['iphonesimulator'])])\n\
         result = [subs[key] for key in ['XCODE_VERSION_ACTUAL', 'XCODE_VERSION_MAJOR', 'XCODE_PRODUCT_BUILD_VERSION', 'DEVELOPER_DIR', 'RECOMMENDED_IPHONEOS_DEPLOYMENT_TARGET']] + flags",
    );
    assert_eq!(
        result.unwrap(),
        format!(
            "[\"27.3\", \"2700\", \"27C5035i\", \"{DEVELOPER}\", \"18.0\", \"-L{DEVELOPER}/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift\", \"-F{SIMULATOR}/Developer/Library/Frameworks\", \"-isysroot\", \"{SIMULATOR}/Developer/SDKs/iPhoneSimulator.sdk\"]"
        )
    );

    let missing = run(
        workspace.path(),
        "result = _xcode_setting_subs({'attr': {}, '_xcode_facts': _apple_xcode_facts()}, 'App', 'App', 'iphoneos', sdk_name = 'iphoneos17.0')",
    )
    .unwrap_err();
    assert!(
        missing.contains("toolchain_component_missing")
            && missing
                .contains("add `iphoneos` to `components` in `toolchain(name = \\\"xcode-27\\\")`"),
        "{missing}"
    );
}

#[test]
fn script_lists_resolve_sdk_paths_on_the_execution_host() {
    let workspace = workspace();
    let result = run(
        workspace.path(),
        r#"
def host_file_exists(path):
    return path.endswith("inputs.xcfilelist")
def host_file_read(path):
    return "$(SDKROOT)/usr/include/stdio.h\n"
ctx = {"attr": {"project": "App.xcodeproj"}, "label": {"package": "", "id": "App"}, "build_dir": ".struo/out/App"}
subs = {"SDKROOT": _apple_facts_sdk_path(_apple_xcode_facts(), "iphonesimulator")}
phase = {"isa": "PBXShellScriptBuildPhase", "shellPath": "/bin/sh", "shellScript": "cat $SCRIPT_INPUT_FILE_LIST_0", "inputFileListPaths": ["inputs.xcfilelist"]}
actions = _xcode_shell_script_phases(ctx, {"phase": phase}, {"buildPhases": ["phase"]}, subs, "", "App")["actions"]
_apple_run_build_actions(ctx, actions, "prebuild_action")
result = json_decode(actions[0])["inputs"]
"#,
    );
    assert_eq!(result.unwrap(), r#"["inputs.xcfilelist"]"#);
}

#[test]
fn apple_tools_from_toolchain_facts_require_the_instance_without_probing_the_host() {
    let workspace = workspace();
    let result = run(
        workspace.path(),
        "swiftc = _resolve_swiftc('ios', 'simulator', '')\n\
         clang = _resolve_clang('ios', 'simulator', '')\n\
         requires = _apple_requires(swiftc, clang)\n\
         run_action([swiftc['swiftc_path'], '-sdk', swiftc['env']['SDKROOT']], env = swiftc['env'], requires_toolchain = requires)\n\
         script_env = {'SDKROOT': swiftc['env']['SDKROOT'], 'CONFIGURATION': 'Debug'}\n\
         run_action(['/bin/echo'], env = script_env, requires_toolchain = _apple_requires_text(['/bin/echo'], script_env))\n\
         result = [swiftc['swiftc_path'], swiftc['env']['SDKROOT'], clang['toolchain'], _apple_requires_text(['/bin/echo'], {'CONFIGURATION': 'Debug'}), _resolve_codesign('')['codesign_path']]",
    );
    assert_eq!(
        result.unwrap(),
        format!(
            "[\"{DEVELOPER}/Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc\", \"{SIMULATOR}/Developer/SDKs/iPhoneSimulator.sdk\", {{\"instance\": \"xcode-27\", \"platform\": \"macos-arm64\", \"components\": [\"iphonesimulator\"]}}, None, \"/usr/bin/codesign\"]"
        )
    );
}

#[test]
fn remote_executors_without_a_linux_toolchain_use_the_facts() {
    let workspace = workspace();
    let result = run(
        workspace.path(),
        "def execution_context():\n    return {'provider': 'pool', 'executor': 'remote-mac', 'properties': {}}\n\n\
         result = [_resolve_swiftc('ios', 'simulator', '')['swiftc_path'], _apple_execution_os()]",
    );
    assert_eq!(
        result.unwrap(),
        format!("[\"{DEVELOPER}/Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc\", \"macos\"]")
    );
}

#[test]
fn xcframework_info_plists_decode_without_plutil() {
    let workspace = workspace();
    let bundle = workspace.path().join("Vendor.xcframework");
    std::fs::create_dir_all(&bundle).unwrap();
    std::fs::write(
        bundle.join("Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>AvailableLibraries</key><array>
<dict><key>LibraryIdentifier</key><string>ios-arm64</string><key>LibraryPath</key><string>Vendor.framework</string><key>SupportedArchitectures</key><array><string>arm64</string></array><key>SupportedPlatform</key><string>ios</string></dict>
<dict><key>LibraryIdentifier</key><string>ios-arm64_x86_64-simulator</string><key>LibraryPath</key><string>Vendor.framework</string><key>SupportedArchitectures</key><array><string>arm64</string><string>x86_64</string></array><key>SupportedPlatform</key><string>ios</string><key>SupportedPlatformVariant</key><string>simulator</string></dict>
</array></dict></plist>
"#,
    )
    .unwrap();
    std::fs::write(bundle.join("Binary.plist"), b"bplist00\xd1\x01\x02").unwrap();
    let info = bundle.join("Info.plist");
    let result = run(
        workspace.path(),
        &format!(
            "data = _apple_plist_file({info:?})\n\
             result = [_apple_xcframework_select_library(data, 'ios', variant, 'x86_64') for variant in ['simulator', 'device']]",
            info = info.to_str().unwrap()
        ),
    );
    assert_eq!(
        result.unwrap(),
        "[{\"LibraryIdentifier\": \"ios-arm64_x86_64-simulator\", \"LibraryPath\": \"Vendor.framework\", \"SupportedArchitectures\": [\"arm64\", \"x86_64\"], \"SupportedPlatform\": \"ios\", \"SupportedPlatformVariant\": \"simulator\"}, None]"
    );

    let binary = run(
        workspace.path(),
        &format!(
            "def host_which_optional(name):\n    return ''\n\nresult = _apple_plist_file({path:?})",
            path = bundle.join("Binary.plist").to_str().unwrap()
        ),
    )
    .unwrap_err();
    assert!(binary.contains("plutil -convert xml1"), "{binary}");
}

#[test]
fn intent_definition_outputs_match_intentbuilderc_without_running_it() {
    let workspace = workspace();
    let intent = |name: &str, kind: &str| {
        format!("<dict><key>INIntentName</key><string>{name}</string><key>INIntentType</key><string>{kind}</string></dict>")
    };
    let enumeration = |name: &str, header: &str| {
        format!("<dict><key>INEnumName</key><string>{name}</string><key>INEnumGeneratesHeader</key><{header}/></dict>")
    };
    let definition = |manual: &str| {
        format!(
            "<plist version=\"1.0\"><dict><key>INIntentDefinitionManualCodegen</key><{manual}/>\
             <key>INIntents</key><array>{}{}{}</array>\
             <key>INEnums</key><array>{}{}</array>\
             <key>INTypes</key><array><dict><key>INTypeName</key><string>Bowl</string></dict></array></dict></plist>",
            intent("OrderSoup", "Custom"),
            intent("SendMessage", "System"),
            intent("CheckIntent", "system"),
            enumeration("Flavor", "true"),
            enumeration("Size", "false"),
        )
    };
    let generated = workspace.path().join("Generated.intentdefinition");
    let manual = workspace.path().join("Manual.intentdefinition");
    std::fs::write(&generated, definition("false")).unwrap();
    std::fs::write(&manual, definition("true")).unwrap();
    let result = run(
        workspace.path(),
        &format!(
            "result = [_xcode_intent_generated_files({:?}), _xcode_intent_generated_files({:?})]",
            generated.to_str().unwrap(),
            manual.to_str().unwrap()
        ),
    );
    // Only an intent whose type is exactly `System` is skipped, and the intent
    // suffix is added even to a name that already ends in `Intent`.
    assert_eq!(
        result.unwrap(),
        "[[\"OrderSoupIntent.swift\", \"CheckIntentIntent.swift\", \"Flavor.swift\", \"Bowl.swift\"], []]"
    );
}

#[test]
fn swiftpm_configuration_is_captured_without_a_host_swift() {
    let workspace = workspace();
    let home = workspace.path().join("home");
    let configuration = home.join(".swiftpm/configuration");
    let fingerprints = home.join(".swiftpm/security/fingerprints");
    std::fs::create_dir_all(&configuration).unwrap();
    std::fs::create_dir_all(fingerprints.join("nested")).unwrap();
    std::fs::write(configuration.join("registries.json"), "{\"version\": 1}").unwrap();
    std::fs::write(fingerprints.join("example.json"), "{}").unwrap();
    let home = home.to_str().unwrap();
    let request = "{'operation': 'registry', 'common_files': [], 'library': {'files': [], 'directories': []}, \
         'fallback': {'files': ['\\x00home/.swiftpm/configuration/registries.json', '\\x00home/.swiftpm/configuration/mirrors.json'], \
         'directories': ['\\x00home/.swiftpm/security/fingerprints']}}".to_string();
    let host = |body: &str| {
        super::toolchain_path::run(
            workspace.path(),
            &format!("{}\n{body}", xcode_prelude_source()),
        )
        .1
    };
    let result = host(
        &format!(
            "observed = _swiftpm_host_observation({{'HOME': {home:?}}}, {request})\n\
             result = [observed['locations'], {{path[len(observed['locations']['home']):]: value for path, value in observed['files'].items()}}, \
             [entry for value in observed['directories'].values() for entry in value['entries']]]"
        ),
    );
    let canonical = std::fs::canonicalize(home).unwrap();
    let canonical = canonical.to_str().unwrap();
    assert_eq!(
        result.unwrap(),
        format!(
            "[{{\"schema\": 1, \"home\": \"{canonical}\", \"library\": None, \"cache\": None}}, \
             {{\"/.swiftpm/configuration/mirrors.json\": None, \"/.swiftpm/configuration/registries.json\": {{\"contents\": \"{{\\\"version\\\": 1}}\", \"mode\": 420}}}}, \
             [{{\"name\": \"example.json\", \"kind\": \"NSFileTypeRegular\"}}, {{\"name\": \"nested\", \"kind\": \"NSFileTypeDirectory\"}}]]"
        )
    );

    std::os::unix::fs::symlink("/etc", configuration.parent().unwrap().join("alias")).unwrap();
    let alias = host(
        &format!(
            "result = _swiftpm_host_observation({{'HOME': {home:?}}}, {{'operation': 'inspect', 'files': [{:?}], 'directories': []}})",
            format!("{home}/.swiftpm/alias/hosts")
        ),
    )
    .unwrap_err();
    assert!(alias.contains("aliases are unsupported"), "{alias}");
}

#[test]
fn xcframeworks_that_import_several_others_load_a_valid_graph() {
    let workspace = workspace();
    let write = |path: &str, text: &str| {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    for (name, imports) in [
        ("CoreA", ""),
        ("CoreB", "import CoreA\n"),
        ("Top", "import CoreA\nimport CoreB\n"),
    ] {
        let slice = format!("{name}.xcframework/simulator");
        write(
            &format!("{name}.xcframework/Info.plist"),
            &format!(
                "<plist version=\"1.0\"><dict><key>AvailableLibraries</key><array><dict><key>LibraryIdentifier</key><string>simulator</string><key>LibraryPath</key><string>{name}.framework</string><key>SupportedArchitectures</key><array><string>arm64</string><string>x86_64</string></array><key>SupportedPlatform</key><string>ios</string><key>SupportedPlatformVariant</key><string>simulator</string></dict></array></dict></plist>"
            ),
        );
        write(&format!("{slice}/{name}.framework/{name}"), "");
        for arch in ["arm64", "x86_64"] {
            write(
                &format!("{slice}/{name}.framework/Modules/{name}.swiftmodule/{arch}-apple-ios-simulator.swiftinterface"),
                &format!("// swift-interface-format-version: 1.0\nimport Swift\n{imports}"),
            );
        }
    }
    write("App.swift", "import Top\n");
    write(
        "App.xcodeproj/project.pbxproj",
        r#"// !$*UTF8*$!
{
  archiveVersion = 1;
  classes = {};
  objectVersion = 56;
  objects = {
    PROJECT = {isa = PBXProject; buildConfigurationList = PROJECT_CONFIGS; mainGroup = ROOT; targets = (APP); };
    PROJECT_CONFIGS = {isa = XCConfigurationList; buildConfigurations = (PROJECT_DEBUG); defaultConfigurationName = Debug; };
    PROJECT_DEBUG = {isa = XCBuildConfiguration; name = Debug; buildSettings = {SDKROOT = iphoneos; IPHONEOS_DEPLOYMENT_TARGET = 17.0; SWIFT_VERSION = 5.0; }; };
    ROOT = {isa = PBXGroup; children = (SOURCE, CORE_A, CORE_B, TOP); sourceTree = "<group>"; };
    SOURCE = {isa = PBXFileReference; path = App.swift; sourceTree = "<group>"; };
    CORE_A = {isa = PBXFileReference; lastKnownFileType = wrapper.xcframework; path = CoreA.xcframework; sourceTree = "<group>"; };
    CORE_B = {isa = PBXFileReference; lastKnownFileType = wrapper.xcframework; path = CoreB.xcframework; sourceTree = "<group>"; };
    TOP = {isa = PBXFileReference; lastKnownFileType = wrapper.xcframework; path = Top.xcframework; sourceTree = "<group>"; };
    SOURCE_BUILD = {isa = PBXBuildFile; fileRef = SOURCE; };
    CORE_A_BUILD = {isa = PBXBuildFile; fileRef = CORE_A; };
    CORE_B_BUILD = {isa = PBXBuildFile; fileRef = CORE_B; };
    TOP_BUILD = {isa = PBXBuildFile; fileRef = TOP; };
    SOURCES = {isa = PBXSourcesBuildPhase; files = (SOURCE_BUILD); };
    FRAMEWORKS = {isa = PBXFrameworksBuildPhase; files = (CORE_A_BUILD, CORE_B_BUILD, TOP_BUILD); };
    APP_CONFIGS = {isa = XCConfigurationList; buildConfigurations = (APP_DEBUG); defaultConfigurationName = Debug; };
    APP_DEBUG = {isa = XCBuildConfiguration; name = Debug; buildSettings = {PRODUCT_NAME = App; PRODUCT_BUNDLE_IDENTIFIER = com.example.app; }; };
    APP = {isa = PBXNativeTarget; buildConfigurationList = APP_CONFIGS; buildPhases = (SOURCES, FRAMEWORKS); dependencies = (); name = App; productName = App; productType = "com.apple.product-type.application"; };
  };
  rootObject = PROJECT;
}
"#,
    );
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let diagnostics = struo_frontend::validate_workspace_graph(workspace.path(), &graph).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
    let deps = |id: &str| {
        let target = graph.iter().find(|target| target.label.id == id).unwrap();
        target.deps.iter().map(String::as_str).collect::<Vec<_>>()
    };
    assert_eq!(
        deps("XCFramework_Top.xcframework"),
        [
            "XCFramework_CoreA.xcframework",
            "XCFramework_CoreB.xcframework"
        ]
    );
    assert_eq!(
        deps("XCFramework_CoreB.xcframework"),
        ["XCFramework_CoreA.xcframework"]
    );
}
