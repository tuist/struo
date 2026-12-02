use super::*;

// A host with Xcode 16.2, the iOS 18.2 and macOS 15.2 SDKs, on macOS build
// 24B91: the version files Xcode reads its Info.plist build keys from.
const XCODE_HOST: &str = r#"
_XCODE = "/Applications/Xcode.app/Contents/Developer"
_IOS_SDK = _XCODE + "/Platforms/iPhoneSimulator.platform/Developer/SDKs/iPhoneSimulator18.2.sdk"
_MACOS_SDK = _XCODE + "/Platforms/MacOSX.platform/Developer/SDKs/MacOSX15.2.sdk"

def _version_plist(entries):
    body = "".join(["<key>" + key + "</key><string>" + value + "</string>" for key, value in entries.items()])
    return "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>" + body + "</dict></plist>"

_HOST_FILES = {
    "/Applications/Xcode.app/Contents/version.plist": _version_plist({"CFBundleShortVersionString": "16.2", "ProductBuildVersion": "16C5032a"}),
    "/System/Library/CoreServices/SystemVersion.plist": _version_plist({"ProductVersion": "15.1", "ProductBuildVersion": "24B91"}),
    _IOS_SDK + "/SDKSettings.json": '{"CanonicalName": "iphonesimulator18.2", "Version": "18.2"}',
    _IOS_SDK + "/System/Library/CoreServices/SystemVersion.plist": _version_plist({"ProductVersion": "18.2", "ProductBuildVersion": "22C146"}),
    _MACOS_SDK + "/SDKSettings.json": '{"CanonicalName": "macosx15.2", "Version": "15.2"}',
    _MACOS_SDK + "/System/Library/CoreServices/SystemVersion.plist": _version_plist({"ProductVersion": "15.2", "ProductBuildVersion": "24C94"}),
}

def host_file_exists(path):
    return path in _HOST_FILES

def host_file_read(path):
    return _HOST_FILES[path]

def _apple_module_toolchain_identity(swiftc):
    return "compiler-and-development-kit"

def host_which(name):
    return "/usr/bin/" + name

def host_command(argv, env = None, merge_stderr = None):
    if "--find" in argv:
        return "/toolchain/" + argv[len(argv) - 1] + "\n"
    if "--show-sdk-path" in argv:
        return (_MACOS_SDK if "macosx" in argv else _IOS_SDK) + "\n"
    if "--version" in argv:
        return "Swift version test\n"
    if "-print-resource-dir" in argv:
        return "/toolchain/resource\n"
    if argv[0] == "/usr/bin/find" and argv[1].endswith("/Notice.txt"):
        return ""
    fail("unexpected host_command: " + str(argv))
"#;

fn build_application(attrs: &str, template: Option<&str>, deps: &str) -> AnalysisStore {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join("app/Sources")).unwrap();
    std::fs::write(workspace.path().join("app/Sources/App.swift"), "").unwrap();
    std::fs::write(workspace.path().join("app/Notice.txt"), "Sample resource").unwrap();
    let template = template.map_or_else(String::new, |contents| {
        let path = workspace.path().join("app/Info.plist");
        format!("_HOST_FILES[{:?}] = {contents:?}", path.to_str().unwrap())
    });
    let source = format!(
        r#"{prelude}
{XCODE_HOST}
{template}
_apple_application_impl({{
    "label": {{"package": "app", "name": "App", "id": "app/App"}},
    "attr": dict({{"bundle_id": "dev.struo.App", "minimum_os": "17.0", "families": ["iphone"]}}, **{attrs}),
    "deps": {deps},
    "srcs": ["Sources/*.swift"],
    "build_dir": ".struo/out/app/App",
    "capability": "build",
}})
result = ""
"#,
        prelude = macos_prelude_source(),
    );
    let (store, out) = with_active_store(store_for(workspace.path(), "app"), || {
        eval_prelude_source_to_repr(source)
    });
    out.unwrap();
    store
}

fn written(store: &AnalysisStore, path: &str) -> Option<String> {
    store
        .actions
        .iter()
        .find_map(|action| match &action.operation {
            Some(DeclaredActionOperation::WriteFile { path: p, bytes }) if p == path => {
                Some(String::from_utf8(bytes.clone()).unwrap())
            }
            _ => None,
        })
}

fn plist_string(plist: &str, key: &str) -> Option<String> {
    let after = &plist[plist.find(&format!("<key>{key}</key>"))?..];
    let value = &after[after.find("<string>")? + "<string>".len()..];
    Some(value[..value.find("</string>")?].to_string())
}

fn assert_xcode_build_keys(plist: &str, sdk_name: &str, sdk_version: &str, sdk_build: &str) {
    for (key, expected) in [
        ("DTSDKName", format!("{sdk_name}{sdk_version}")),
        ("DTSDKBuild", sdk_build.to_string()),
        ("DTPlatformVersion", sdk_version.to_string()),
        ("DTPlatformBuild", sdk_build.to_string()),
        (
            "DTCompiler",
            "com.apple.compilers.llvm.clang.1_0".to_string(),
        ),
        ("DTXcode", "1620".to_string()),
        ("DTXcodeBuild", "16C5032a".to_string()),
        ("BuildMachineOSBuild", "24B91".to_string()),
    ] {
        assert_eq!(
            plist_string(plist, key).as_deref(),
            Some(expected.as_str()),
            "{key} in {plist}"
        );
    }
    assert_eq!(plist.matches("<key>DTSDKName</key>").count(), 1, "{plist}");
}

#[test]
fn ios_application_bundle_matches_xcode_pkginfo_and_build_keys() {
    let store = build_application(
        r#"{"platform": "ios", "sdk_variant": "simulator"}"#,
        None,
        "[]",
    );

    assert_eq!(
        written(&store, ".struo/out/app/App.app/PkgInfo").as_deref(),
        Some("APPL????")
    );
    let codesign = action_by_identifier(&store, "apple_application_codesign_App");
    assert!(codesign
        .inputs
        .contains(&".struo/out/app/App.app/PkgInfo".to_string()));
    let plist = written(&store, ".struo/out/app/App.app/Info.plist").unwrap();
    assert_xcode_build_keys(&plist, "iphonesimulator", "18.2", "22C146");
}

#[test]
fn postbuild_scripts_see_packaged_resources_and_metadata_before_signing() {
    let store = build_application(
        r#"{
            "platform": "ios",
            "sdk_variant": "simulator",
            "resources": ["Notice.txt"],
            "postbuild_actions": ['{"id": "after", "argv": ["/bin/sh", "-c", "true"]}'],
        }"#,
        None,
        "[]",
    );

    let writes = |suffix: &str| {
        store
            .actions
            .iter()
            .position(|action| action.outputs.iter().any(|output| output.ends_with(suffix)))
            .unwrap()
    };
    let at = |identifier: &str| {
        store
            .actions
            .iter()
            .position(|action| action.identifier.as_deref() == Some(identifier))
            .unwrap()
    };
    let resource = writes("/App.app/Notice.txt");
    let script = at("postbuild_action:app/App:after");
    assert!(writes("/App.app/PkgInfo") < resource);
    assert!(resource < script);
    assert!(script < at("apple_application_codesign_App"));
    assert!(store.actions[script]
        .inputs
        .iter()
        .any(|input| input.ends_with("/App.app/Notice.txt")));
}

#[test]
fn macos_application_template_gets_xcode_build_keys_and_contents_pkginfo() {
    // Xcode overwrites build keys a template carries, so a stale copy is replaced.
    let template = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key>
	<string>App</string>
	<key>DTXcode</key>
	<string>0941</string>
</dict>
</plist>
"#;
    let store = build_application(
        r#"{"platform": "macos", "info_plist": "Info.plist"}"#,
        Some(template),
        "[]",
    );

    assert_eq!(
        written(&store, ".struo/out/app/App.app/Contents/PkgInfo").as_deref(),
        Some("APPL????")
    );
    let plist = written(&store, ".struo/out/app/App.app/Contents/Info.plist").unwrap();
    assert_xcode_build_keys(&plist, "macosx", "15.2", "24C94");
    assert_eq!(plist.matches("<key>DTXcode</key>").count(), 1, "{plist}");
}

#[test]
fn application_extension_has_no_pkginfo() {
    let store = build_application(
        r#"{"platform": "ios", "sdk_variant": "simulator", "application_extension": True}"#,
        None,
        "[]",
    );

    assert!(store.actions.iter().all(|action| action
        .outputs
        .iter()
        .all(|output| !output.ends_with("PkgInfo"))));
    let plist = written(&store, ".struo/out/app/App.appex/Info.plist").unwrap();
    assert_xcode_build_keys(&plist, "iphonesimulator", "18.2", "22C146");
}

const IOS_WATCH_DEPENDENCIES: &str = r#"[
    {
        "label_id": "app/Companion",
        "target_kind": "apple_application",
        "platform": "watchos",
        "module_name": "Companion",
        "app_path": ".struo/out/app/Companion.app",
        "transitive_swiftmodule_dirs": [".struo/out/app/Companion"],
        "transitive_swiftmodule_inputs": [".struo/out/app/Companion/Companion.swiftmodule"],
        "transitive_framework_search_dirs": [".struo/out/app/WatchSupport"],
        "transitive_framework_files": [".struo/out/app/WatchSupport/WatchSupport.framework/WatchSupport"],
        "transitive_plugin_resource_inputs": [".struo/out/app/WatchSupport/WatchPlugin.bundle"],
    },
    {
        "label_id": "app/PhoneSupport",
        "target_kind": "apple_framework",
        "platform": "ios",
        "module_name": "PhoneSupport",
        "transitive_framework_search_dirs": [".struo/out/app/PhoneSupport"],
        "transitive_framework_files": [".struo/out/app/PhoneSupport/PhoneSupport.framework/PhoneSupport"],
    },
    {
        "label_id": "app/Widget",
        "target_kind": "apple_application",
        "platform": "ios",
        "application_extension": True,
        "app_path": ".struo/out/app/Widget.appex",
        "app_files": [".struo/out/app/Widget.appex/Info.plist"],
    },
]"#;

#[test]
fn ios_application_does_not_consume_watch_application_compile_inputs() {
    for (extension, explicit, dependency_check) in [
        ("False", "False", "off"),
        ("True", "False", "off"),
        ("True", "True", "error"),
    ] {
        let store = build_application(
            &format!(
                r#"{{"platform": "ios", "sdk_variant": "simulator", "enable_testing": True, "application_extension": {extension}, "explicit_modules": {explicit}, "dependency_check": "{dependency_check}"}}"#
            ),
            None,
            IOS_WATCH_DEPENDENCIES,
        );
        for identifier in [
            "apple_application_compile_App",
            "apple_application_module_App",
        ] {
            let scan_identifier = format!("module_scan_{identifier}");
            let action = if explicit == "True" {
                let plan = store
                    .actions
                    .iter()
                    .find_map(|action| match &action.operation {
                        Some(DeclaredActionOperation::ExpandActions {
                            implementation,
                            args,
                            ..
                        }) if implementation == "apple_explicit_module_plan"
                            && args["action"]["identifier"] == identifier =>
                        {
                            Some(args)
                        }
                        _ => None,
                    })
                    .expect(identifier);
                assert_eq!(plan["direct_modules"]["PhoneSupport"], "app/PhoneSupport");
                assert!(plan["direct_modules"].get("Companion").is_none());
                for field in ["argv", "inputs"] {
                    let values = plan["action"][field].as_array().unwrap();
                    assert!(
                        values.iter().all(|value| {
                            let value = value.as_str().unwrap();
                            !value.contains("/Companion") && !value.contains("/WatchSupport")
                        }),
                        "deferred {identifier} {field}: {values:?}"
                    );
                }
                action_by_identifier(&store, &scan_identifier)
            } else {
                action_by_identifier(&store, identifier)
            };
            assert!(action
                .argv
                .windows(2)
                .any(|args| args == ["-F", ".struo/out/app/PhoneSupport"]));
            assert!(action
                .inputs
                .iter()
                .any(|path| path.ends_with("PhoneSupport.framework/PhoneSupport")));
            let watch_inputs: Vec<_> = action
                .argv
                .iter()
                .chain(&action.inputs)
                .filter(|arg| arg.contains("/Companion") || arg.contains("/WatchSupport"))
                .collect();
            assert!(
                watch_inputs.is_empty(),
                "extension={extension}, explicit={explicit}, {identifier}: {watch_inputs:?}"
            );
        }
        if extension == "False" {
            let codesign = action_by_identifier(&store, "apple_application_codesign_App");
            assert!(codesign
                .inputs
                .iter()
                .any(|path| path.ends_with("App.app/PlugIns/Widget.appex")));
        }
    }
}
