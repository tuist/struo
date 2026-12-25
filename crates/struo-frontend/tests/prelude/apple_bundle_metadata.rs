use super::*;
use std::fmt::Write as _;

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
    if argv[0] == "/usr/bin/find" and (argv[1].endswith("/Notice.txt") or argv[1].endswith("/Interface.storyboard")):
        return ""
    fail("unexpected host_command: " + str(argv))
"#;

fn build_application(attrs: &str, files: &[(&str, &str)], deps: &str) -> AnalysisStore {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join("app/Sources")).unwrap();
    std::fs::write(workspace.path().join("app/Sources/App.swift"), "").unwrap();
    std::fs::write(workspace.path().join("app/Notice.txt"), "Sample resource").unwrap();
    std::fs::write(workspace.path().join("app/Interface.storyboard"), "").unwrap();
    let mut host_files = String::new();
    for (name, contents) in files {
        let path = workspace.path().join("app").join(name);
        let _ = writeln!(
            host_files,
            "_HOST_FILES[{:?}] = {contents:?}",
            path.to_str().unwrap()
        );
    }
    let source = format!(
        r#"{prelude}
{XCODE_HOST}
{host_files}
_apple_application_impl({{
    "label": {{"package": "app", "name": "App", "id": "app/App"}},
    "attr": dict({{"bundle_id": "dev.struo.App", "minimum_os": "17.0", "families": ["iphone"]}}, **{attrs}),
    "deps": {deps},
    "srcs": ["Sources/*.swift"],
    "build_dir": ".struo/out/app/App",
    "verb": "build",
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
        &[],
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
        &[],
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
fn watch_application_seals_linked_storyboards_while_ios_seals_compiled_storyboards() {
    for (platform, expected, other) in [
        (
            "watchos",
            "Intermediates/LinkedWatchStoryboards",
            "App.app/Interface.storyboardc",
        ),
        (
            "ios",
            "App.app/Interface.storyboardc",
            "Intermediates/LinkedWatchStoryboards",
        ),
    ] {
        let store = build_application(
            &format!(
                r#"{{"platform": "{platform}", "sdk_variant": "simulator", "resources": ["Interface.storyboard"]}}"#
            ),
            &[],
            "[]",
        );
        let expected = format!(".struo/out/app/{expected}");
        let other = format!(".struo/out/app/{other}");
        assert!(store
            .actions
            .iter()
            .any(|action| action.outputs.contains(&expected)));
        assert!(store
            .actions
            .iter()
            .all(|action| !action.outputs.contains(&other)));
        let codesign = action_by_identifier(&store, "apple_application_codesign_App");
        assert!(codesign.inputs.contains(&expected));
        assert!(!codesign.inputs.contains(&other));
    }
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
        &[("Info.plist", template)],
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
        &[],
        "[]",
    );

    assert!(store.actions.iter().all(|action| action
        .outputs
        .iter()
        .all(|output| !output.ends_with("PkgInfo"))));
    let plist = written(&store, ".struo/out/app/App.appex/Info.plist").unwrap();
    assert_xcode_build_keys(&plist, "iphonesimulator", "18.2", "22C146");
}

fn processed_entitlements(store: &AnalysisStore) -> Option<plist::Dictionary> {
    let xml = written(store, ".struo/out/app/App/processed-entitlements.plist")?;
    Some(
        plist::Value::from_reader_xml(xml.as_bytes())
            .unwrap()
            .into_dictionary()
            .unwrap(),
    )
}

fn embeds_entitlements_section(store: &AnalysisStore) -> bool {
    action_by_identifier(store, "apple_application_compile_App")
        .argv
        .windows(3)
        .any(|args| {
            args == [
                "__entitlements",
                "-Xlinker",
                ".struo/out/app/App/processed-entitlements.plist",
            ]
        })
}

#[test]
fn simulator_entitlements_expand_signing_prefixes_like_xcode() {
    let entitlements = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>dev.struo.nested</key>
	<dict>
		<key>flag</key>
		<true/>
	</dict>
	<key>keychain-access-groups</key>
	<array>
		<string>$(AppIdentifierPrefix)dev.struo.shared</string>
	</array>
	<key>com.apple.security.application-groups</key>
	<array>
		<string>${TeamIdentifierPrefix}dev.struo.group</string>
	</array>
</dict>
</plist>
"#;
    // Without a team, Xcode signs simulator products for `FAKETEAMID` and
    // leaves the team prefix empty.
    for (team, prefix, team_prefix) in [
        ("", "FAKETEAMID.", ""),
        ("TEAM123456", "TEAM123456.", "TEAM123456."),
    ] {
        let store = build_application(
            &format!(
                r#"{{"platform": "ios", "sdk_variant": "simulator", "entitlements": "App.entitlements", "development_team": "{team}"}}"#
            ),
            &[("App.entitlements", entitlements)],
            "[]",
        );

        let entitlements = processed_entitlements(&store).unwrap();
        let string = |key: &str| entitlements.get(key).and_then(plist::Value::as_string);
        let first = |key: &str| {
            entitlements
                .get(key)
                .and_then(plist::Value::as_array)
                .and_then(|values| values.first())
                .and_then(plist::Value::as_string)
        };
        assert_eq!(
            string("application-identifier"),
            Some(format!("{prefix}dev.struo.App").as_str()),
            "team {team:?}"
        );
        assert_eq!(
            first("keychain-access-groups"),
            Some(format!("{prefix}dev.struo.shared").as_str()),
            "team {team:?}"
        );
        assert_eq!(
            first("com.apple.security.application-groups"),
            Some(format!("{team_prefix}dev.struo.group").as_str()),
            "team {team:?}"
        );
        let nested = entitlements
            .get("dev.struo.nested")
            .and_then(plist::Value::as_dictionary)
            .unwrap();
        assert_eq!(nested.len(), 1, "team {team:?}: {nested:?}");
        assert!(embeds_entitlements_section(&store), "team {team:?}");
    }
}

#[test]
fn simulator_apps_without_entitlements_file_embed_application_identifier() {
    for (attrs, expected) in [
        (
            r#"{"platform": "ios", "sdk_variant": "simulator"}"#,
            Some("FAKETEAMID.dev.struo.App"),
        ),
        (
            r#"{"platform": "ios", "sdk_variant": "simulator", "application_extension": True, "development_team": "TEAM123456"}"#,
            Some("TEAM123456.dev.struo.App"),
        ),
        (r#"{"platform": "ios", "sdk_variant": "device"}"#, None),
        (r#"{"platform": "macos"}"#, None),
    ] {
        let store = build_application(attrs, &[], "[]");

        let entitlements = processed_entitlements(&store);
        let identifier = entitlements.as_ref().map(|entitlements| {
            assert_eq!(entitlements.len(), 1, "{attrs}: {entitlements:?}");
            entitlements
                .get("application-identifier")
                .and_then(plist::Value::as_string)
                .unwrap()
        });
        assert_eq!(identifier, expected, "{attrs}");
        assert_eq!(
            embeds_entitlements_section(&store),
            expected.is_some(),
            "{attrs}"
        );
        assert!(
            !action_by_identifier(&store, "apple_application_codesign_App")
                .argv
                .iter()
                .any(|arg| arg.contains("entitlements"))
        );
    }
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
fn testable_app_modules_allow_attribute_based_entry_points() {
    // A module-only swiftc invocation on an @main source must not parse it as
    // a top-level script. This applies to both app module-emission paths.
    for native in ["False", "True"] {
        let store = build_application(
            &format!(
                r#"{{"platform": "ios", "enable_testing": True, "_xcode_batch_swift_framework": {native}, "swift_flags": ["-enable-batch-mode"]}}"#
            ),
            &[],
            "[]",
        );
        let module = action_by_identifier(&store, "apple_application_module_App");
        for flag in ["-emit-module", "-parse-as-library", "-enable-testing"] {
            assert!(
                module.argv.iter().any(|arg| arg == flag),
                "{flag}: {native}"
            );
        }
    }
}

fn native_swift_framework_source(
    platform: &str,
    count: usize,
    extra: &str,
    linkopts: &str,
) -> String {
    format!(
        r#"{}
{XCODE_HOST}
def host_file_exists(path):
    return path in _HOST_FILES or path.endswith(("/bin/swift", "/toolchain/swift", "/libSwiftParser.dylib"))

def host_cached_command(argv, **kwargs):
    return "ready" if argv[-1].endswith("/Reuse.swift") else fail("unexpected probe")

result = repr(_apple_framework_impl({{
    "label": {{"package": "", "name": "Kit", "id": "Kit"}},
    "attr": {{"platform": "{platform}", "_xcode_batch_swift_framework": True,
              "swift_flags": ["-enable-batch-mode", "-D", "FEATURE"{extra}],
              "linkopts": ["-Xlinker", "-u", "-Xlinker", "-profile-coverage-mapping",
                           {linkopts}"Vendor/Extra.o"]}},
    "deps": [{{"label_id": "Dep", "transitive_archives": ["Vendor/Dep.a"],
               "transitive_link_framework_bundles": [{{"path": "Vendor/Dep.framework", "module_name": "Dep",
                   "binary": "Vendor/Dep.framework/Dep",
                   "files": ["Vendor/Dep.framework/Dep", "Vendor/Dep.framework/Headers", "Vendor/Dep.framework/Modules/module.modulemap"]}}]}}],
    "srcs": ["Part" + str(i) + ".swift" for i in range({count})],
    "build_dir": ".struo/out/Kit", "verb": "build",
}})["action_completion_outputs"])
"#,
        macos_prelude_source(),
    )
}

#[test]
fn native_swift_state_publishes_only_the_objects_the_linker_reads() {
    let workspace = TempDir::new().unwrap();
    for i in 0..26 {
        std::fs::write(workspace.path().join(format!("Part{i}.swift")), "").unwrap();
    }
    for (platform, count, flags, enabled, managed) in [
        ("ios", 26, "-Onone", true, true),
        ("macos", 26, "-Onone", true, true),
        ("macos", 26, "-Onone", false, false),
        ("macos", 25, "-Onone", true, false),
        ("macos", 26, "-O", true, false),
        (
            "macos",
            26,
            r#"-Onone", "-module-cache-path=other"#,
            true,
            false,
        ),
        ("macos", 26, r#"-Onone", "-profile-generate"#, true, false),
    ] {
        let source = native_swift_framework_source(
            platform,
            count,
            &format!(r#", "-Xfrontend", "-g", "{flags}""#),
            "",
        );
        let mut initial = store_for(workspace.path(), "");
        if enabled {
            initial.local_execution_state = struo_frontend::analysis::LocalStateUse::Always;
        }
        let (store, result) = with_active_store(initial, || eval_prelude_source_to_repr(source));
        result.unwrap();
        let compile = action_by_identifier(&store, "apple_framework_compile_Kit");
        let link = action_by_identifier(&store, "apple_framework_link_Kit");
        assert_eq!(compile.local_state.is_some(), managed, "{count} {flags}");
        assert_eq!(
            link.inputs.iter().any(|p| p.ends_with("/Objects/Swift")),
            !managed
        );
        if let Some(state) = &compile.local_state {
            assert_eq!(state.timestamp_inputs.len(), count);
            assert!(state
                .timestamp_inputs
                .iter()
                .all(|p| Path::new(p).extension().is_some_and(|ext| ext == "swift")));
            assert!(state
                .compatibility_inputs
                .iter()
                .any(|p| p.ends_with("module.modulemap")));
            assert_eq!(compile.outputs.len(), count);
            for object in &compile.outputs {
                assert!(state.outputs.contains_key(object));
                assert!(link.inputs.contains(object) && link.argv.contains(object));
            }
            assert!(link.local_state.is_none());
            let module = action_by_identifier(&store, "apple_framework_module_Kit");
            assert_eq!(module.local_state.is_some(), platform == "macos");
            if let Some(snapshot) = &module.local_state {
                let helper = action_by_identifier(&store, "apple_compile_module_helper");
                assert_eq!(
                    helper.outputs,
                    [format!("{}/Objects/Reuse", store.build_dir)]
                );
                assert_eq!(module.argv[0], helper.outputs[0]);
                assert!(module.inputs.contains(&helper.outputs[0]));
                assert_eq!(helper.inputs.len(), 1);
                assert!(action_has_input_suffix(helper, "/Reuse.swift"));
                assert_ne!(snapshot.path, state.path);
                for src in &state.timestamp_inputs {
                    assert!(module.inputs.contains(src) && module.argv.contains(src));
                    assert!(!snapshot.compatibility_inputs.contains(src));
                }
                assert!(snapshot
                    .compatibility_inputs
                    .iter()
                    .any(|p| p.ends_with("module.modulemap")));
            }
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn native_swift_framework_splits_small_batch_without_linking_during_compile() {
    let workspace = TempDir::new().unwrap();
    for i in 0..26 {
        std::fs::write(workspace.path().join(format!("Part{i}.swift")), "").unwrap();
    }
    for (count, extra, linkopts, split, ast) in [
        (7, "", "", false, false),
        (8, r#", "-Xfrontend", "-g""#, "", true, false),
        (25, r#", "-g""#, "", true, true),
        (26, "", "", true, false),
        (8, r#", "-Xfrontend", "-emit-tbd""#, "", false, false),
        (8, "", r#""Vendor/Library.tbd", "#, false, false),
    ] {
        let source = native_swift_framework_source(
            "ios",
            count,
            extra,
            &format!(r#""-profile-generate", {linkopts}"#),
        );
        let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(source)
        });
        let early = result.unwrap();
        let compile = action_by_identifier(&store, "apple_framework_compile_Kit");
        let has_action = |identifier: &str| {
            store
                .actions
                .iter()
                .any(|action| action.identifier.as_deref() == Some(identifier))
        };
        assert_eq!(
            has_action("apple_framework_link_Kit"),
            split,
            "{count} {extra} {linkopts}"
        );
        assert_eq!(has_action("apple_framework_module_Kit"), count > 25);
        if !split || count > 25 {
            continue;
        }
        let link = action_by_identifier(&store, "apple_framework_link_Kit");
        for flag in [
            "-c",
            "-emit-module",
            "-emit-objc-header",
            "-profile-generate",
            "FEATURE",
        ] {
            assert!(compile.argv.iter().any(|arg| arg == flag), "{flag}");
        }
        for flag in [
            "-emit-library",
            "-profile-coverage-mapping",
            "-Xlinker",
            "Vendor/Extra.o",
        ] {
            assert!(!compile.argv.iter().any(|arg| arg == flag), "{flag}");
        }
        for suffix in [
            "/Headers",
            ".swiftmodule",
            ".swiftdoc",
            ".abi.json",
            "/Objects/Swift",
        ] {
            assert!(
                compile.outputs.iter().any(|path| path.ends_with(suffix)),
                "{suffix}"
            );
        }
        assert!(early.contains("Kit.framework/Headers") && early.contains(".swiftmodule"));
        for path in [
            "Vendor/Dep.framework/Headers",
            "Vendor/Dep.framework/Modules/module.modulemap",
            "Part7.swift",
        ] {
            assert!(compile.inputs.iter().any(|input| input == path), "{path}");
            assert!(!link.inputs.iter().any(|input| input == path), "{path}");
        }
        for path in ["Vendor/Dep.framework/Dep", "Vendor/Dep.a", "Vendor/Extra.o"] {
            assert!(link.inputs.iter().any(|input| input == path), "{path}");
            assert!(!compile.inputs.iter().any(|input| input == path), "{path}");
        }
        assert!(link.argv.windows(5).any(|args| args
            == [
                "-Xlinker",
                "-u",
                "-Xlinker",
                "-profile-coverage-mapping",
                "-profile-generate"
            ]));
        assert!(!link
            .argv
            .iter()
            .any(|arg| arg == "-Xfrontend" || arg == "FEATURE"));
        assert_eq!(link.argv.iter().any(|arg| arg == "-add_ast_path"), ast);
        assert_eq!(
            link.inputs
                .iter()
                .any(|path| path.ends_with(".swiftmodule")),
            ast
        );
    }
}

#[test]
fn dependents_link_against_a_frameworks_stub_instead_of_its_binary() {
    let workspace = TempDir::new().unwrap();
    for name in ["Core", "Kit", "Mixed", "App"] {
        std::fs::create_dir(workspace.path().join(name)).unwrap();
        for i in 0..8 {
            std::fs::write(workspace.path().join(format!("{name}/Part{i}.swift")), "").unwrap();
        }
    }
    std::fs::write(workspace.path().join("Mixed/Notice.txt"), "").unwrap();
    std::fs::write(workspace.path().join("App/Badge.m"), "").unwrap();
    // A stub cannot describe what a re-exporting framework forwards.
    for (linkopts, stubbed) in [
        ("[]", true),
        (
            r#"["-Xlinker", "-reexport_framework", "-Xlinker", "Other"]"#,
            false,
        ),
    ] {
        let source = format!(
            r#"{}
{XCODE_HOST}
_HOST_FILES["/toolchain/tapi"] = ""

def _target(name, deps, attrs):
    return {{
        "label": {{"package": "", "name": name, "id": name}},
        "attr": dict({{
            "platform": "ios", "_xcode_batch_swift_framework": True, "swift_flags": ["-enable-batch-mode"],
        }}, **attrs),
        "deps": deps,
        "srcs": [name + "/*.swift", name + "/*.m"],
        "build_dir": ".struo/out/",
        "verb": "build",
    }}

core = _apple_framework_impl(_target("Core", [], {{"linkopts": {linkopts}}}))
kit = _apple_framework_impl(_target("Kit", [core], {{}}))
mixed = _apple_mixed_framework_impl(_target("Mixed", [kit], {{"resources": ["Mixed/Notice.txt"]}}))
_apple_application_impl(_target("App", [kit, mixed], {{
    "bundle_id": "dev.struo.App", "minimum_os": "17.0", "families": ["iphone"],
}}))
result = repr([bundle["files"] for bundle in core["transitive_framework_bundles"]])
"#,
            macos_prelude_source(),
        );
        let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(source)
        });
        assert!(!result.unwrap().contains("LinkStubs"));
        let binary = ".struo/out//Core.framework/Core";
        let stub = ".struo/out//LinkStubs/Core.framework/Core.tbd";
        let reads =
            |action: &DeclaredAction, path: &str| action.inputs.iter().any(|input| input == path);

        if stubbed {
            let action = action_by_identifier(&store, "apple_framework_link_stub_Core");
            assert!(reads(action, binary));
            assert_eq!(action.outputs, [stub]);
        }
        for identifier in [
            "apple_framework_link_Kit",
            "apple_framework_link_Mixed",
            "apple_application_link_App",
        ] {
            let link = action_by_identifier(&store, identifier);
            assert_eq!(reads(link, stub), stubbed, "{identifier}");
            assert_eq!(reads(link, binary), !stubbed, "{identifier}");
            let searches = |dir: &str| link.argv.windows(2).any(|args| args == ["-F", dir]);
            assert_eq!(searches(".struo/out//LinkStubs"), stubbed, "{identifier}");
            assert_eq!(searches(".struo/out/"), !stubbed, "{identifier}");
        }
        for identifier in ["apple_framework_compile_Kit", "swift_module_compile_Mixed"] {
            let compile = action_by_identifier(&store, identifier);
            assert!(!reads(compile, stub), "{identifier}");
            assert!(!reads(compile, binary), "{identifier}");
        }
    }
}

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
            &[],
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
