use super::*;

#[test]
fn xcode_inferred_static_imports_preserve_only_implicit_autolink() {
    let source = format!(
        r#"{}
archive = "Payload.xcframework/arm64/Payload.framework/Payload"
bundle = {{"path": "Payload.xcframework/arm64/Payload.framework", "module_name": "Payload", "label_id": "Pkg/Payload", "files": [archive], "linkage": "static"}}
payload = {{"label_id": "Pkg/Payload", "transitive_archives": [archive], "transitive_link_framework_bundles": [bundle]}}
bridge = {{"label_id": "Pkg/Bridge", "transitive_link_framework_bundles": [bundle]}}
explicit = {{"label_id": "Pkg/Explicit", "transitive_archives": [archive]}}
library = {{"label_id": "Pkg/Library", "transitive_archives": ["Library.xcframework/arm64/libPayload.a"]}}

def link_inputs(refs, deps):
    ctx = {{"label": {{"id": "Pkg/Consumer", "package": "Pkg"}}, "attr": {{"_xcode_inferred_xcframeworks": refs}}, "deps": deps}}
    native = _apple_native_deps(ctx)
    argv = []
    _apple_disable_static_framework_autolinking(argv, _apple_collect_link_framework_bundles(native), native)
    _, _, _, _, archives, _, _, files, _, _, _, _, _, _ = _collect_dep_compile_inputs(native, "")
    return [archive in archives, archive in files, "Payload" in argv]

search = _apple_native_deps({{"label": {{"id": "Pkg/Consumer", "package": "Pkg"}}, "attr": {{"_xcode_inferred_xcframeworks": ["./Library"]}}, "deps": [library]}})[0]["transitive_linkopts"]
result = repr([link_inputs(["./Payload"], [bridge, payload]), link_inputs([], [payload]), link_inputs(["./Payload"], [bridge, payload, explicit]), search])
"#,
        macos_prelude_source(),
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[False, True, False], [True, True, True], [True, True, True], ["-LLibrary.xcframework/arm64"]]"#
    );
}

#[test]
fn nested_xcode_library_compiles_with_its_module_map() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join("Pkg/Headers")).unwrap();
    std::fs::write(
        workspace.path().join("Pkg/Value.swift"),
        "import Native\npublic func value() {}\n",
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("Pkg/Headers/Native.modulemap"),
        "module Native { header \"Value.h\" export * }\n",
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("Pkg/Headers/Value.h"),
        "#define VALUE 1\n",
    )
    .unwrap();
    let source = format!(
        r#"{}
def host_arch():
    return "arm64"
def host_command(argv, env = None, merge_stderr = None):
    return "Swift version 6.0\n"
ctx = {{
    "label": {{"package": "Pkg", "name": "Native", "id": "Pkg/Native"}},
    "attr": {{"platform": "ios", "sdk_variant": "simulator", "xcode_developer_dir": "/opt/Xcode/Developer"}},
    "deps": [], "srcs": ["Value.swift"], "build_dir": ".struo/out/Pkg/Native", "verb": "build",
}}
ctx["attr"].update(_xcode_lowered_attrs(ctx, {{"modulemap": "Pkg/Headers/Native.modulemap"}}, "apple_library"))
native = _apple_library_impl(ctx)
consumer = dict(ctx)
consumer.update({{"label": {{"package": "Pkg", "name": "Consumer", "id": "Pkg/Consumer"}}, "deps": [native], "build_dir": ".struo/out/Pkg/Consumer"}})
consumer["attr"] = {{"platform": "ios", "sdk_variant": "simulator", "xcode_developer_dir": "/opt/Xcode/Developer"}}
result = repr(_apple_library_impl(consumer))
"#,
        xcode_prelude_source(),
    );
    let (store, result) = with_active_store(store_for(workspace.path(), "Pkg"), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    let compile = action_by_identifier(&store, "swift_module_compile_Native");
    assert!(compile
        .inputs
        .contains(&"Pkg/Headers/Native.modulemap".into()));
    assert!(compile.inputs.contains(&"Pkg/Headers/Value.h".into()));
    assert!(compile
        .argv
        .contains(&"-fmodule-map-file=Pkg/Headers/Native.modulemap".into()));
    let consumer = action_by_identifier(&store, "swift_module_compile_Consumer");
    assert!(consumer.inputs.contains(&"Pkg/Headers/Value.h".into()));
}

fn library_hmap(umbrella: bool) -> (TempDir, Vec<u8>, String, Vec<String>, Option<Vec<u8>>) {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new_in(workspace.path().parent().unwrap()).unwrap();
    std::fs::write(external.path().join("Explicit.h"), "#define EXPLICIT 1\n").unwrap();
    let sibling = external.path().file_name().unwrap().to_str().unwrap();
    for (path, contents) in [
        ("Pkg/Sources/Value.swift", "public func value() {}\n"),
        ("Pkg/Sources/Use.c", "int use(void) { return 0; }\n"),
        ("Pkg/Sources/Private.h", "#define PRIVATE_VALUE 2\n"),
        (
            "Pkg/Sources/Value.h",
            "#error private must not shadow public\n",
        ),
        ("Pkg/include/Value.h", "#define PUBLIC_VALUE 1\n"),
        ("Pkg/include/Base.h", "#include \"Value.h\"\n"),
    ] {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let source = format!(
        r#"{}
def host_arch():
    return "arm64"
def host_command(argv, env = None, merge_stderr = None):
    if "--version" in argv:
        return "Swift version 6.0\n"
    fail("unexpected host command: " + str(argv))
ctx = {{
    "label": {{"package": "Pkg", "name": "Base", "id": "Pkg/Base"}},
    "attr": {{
        "platform": "ios", "sdk_variant": "simulator",
        "xcode_developer_dir": "/opt/Xcode/Developer", "enable_modules": True,
        "exported_headers": {}, "private_header_dirs": ["Sources", "."],
        "private_headers": ["../{sibling}/Explicit.h"],
    }},
    "deps": [], "srcs": ["Sources/*.swift", "Sources/*.c"],
    "build_dir": ".struo/out/Pkg/Base", "verb": "build",
}}
result = repr(_apple_library_impl(ctx))
"#,
        apple_prelude_source(),
        if umbrella {
            r#"["include/Base.h", "include/Value.h"]"#
        } else {
            r#"["include/Value.h"]"#
        },
    );
    let (store, result) = with_active_store(store_for(workspace.path(), "Pkg"), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    let action = store
        .actions
        .iter()
        .find(|action| {
            action
                .outputs
                .iter()
                .any(|path| path.ends_with("Base.hmap"))
        })
        .unwrap();
    let Some(DeclaredActionOperation::WriteFile { bytes, .. }) = &action.operation else {
        panic!("header map must be a write action");
    };
    let generated_header = if umbrella {
        ".struo/out/Pkg/Base.framework/Headers/Base-Swift.h"
    } else {
        ".struo/out/Pkg/Base/Headers/Base/Base-Swift.h"
    };
    let compiler = store
        .actions
        .iter()
        .find(|action| {
            action
                .argv
                .last()
                .is_some_and(|arg| arg == "Pkg/Sources/Use.c")
        })
        .unwrap();
    let search_flags = compiler
        .argv
        .windows(2)
        .filter(|args| args[0] == "-I")
        .flat_map(<[std::string::String]>::to_vec)
        .collect();
    if !umbrella {
        let swift = action_by_identifier(&store, "swift_module_compile_Base");
        assert!(swift.argv.windows(8).any(|args| {
            args == [
                "-Xcc",
                "-I",
                "-Xcc",
                ".struo/out/Pkg/Base.hmap",
                "-Xcc",
                "-I",
                "-Xcc",
                ".",
            ]
        }));
    }
    let overlay = store
        .actions
        .iter()
        .find_map(|action| match &action.operation {
            Some(DeclaredActionOperation::WriteFile { path, bytes })
                if path.ends_with("framework-headers-overlay.yaml") =>
            {
                Some(bytes.clone())
            }
            _ => None,
        });
    (
        workspace,
        bytes.clone(),
        generated_header.to_string(),
        search_flags,
        overlay,
    )
}

fn hmap_entries(bytes: &[u8]) -> BTreeMap<String, String> {
    let word = |offset| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
    let strings = word(8);
    let string = |offset| {
        let tail = &bytes[strings + offset..];
        std::str::from_utf8(&tail[..tail.iter().position(|byte| *byte == 0).unwrap()])
            .unwrap()
            .to_string()
    };
    let mut entries = BTreeMap::new();
    for bucket in 0..word(16) {
        let offset = 24 + bucket * 12;
        if word(offset) != 0 {
            entries.insert(
                string(word(offset)),
                string(word(offset + 4)) + &string(word(offset + 8)),
            );
        }
    }
    entries
}

#[test]
fn hmap_values_are_execution_root_relative_for_public_private_and_swift_headers() {
    for umbrella in [false, true] {
        let (_workspace, bytes, generated_header, _, _) = library_hmap(umbrella);
        let entries = hmap_entries(&bytes);
        for key in ["Value.h", "Base/Value.h"] {
            assert_eq!(entries[key], "Pkg/include/Value.h");
        }
        for key in ["Private.h", "Base/Private.h"] {
            assert_eq!(entries[key], "Pkg/Sources/Private.h");
        }
        assert!(entries["Base/Explicit.h"].ends_with("/Explicit.h"));
        assert_eq!(entries["Base/Base-Swift.h"], generated_header);
        assert!(entries.values().all(|path| Path::new(path).is_relative()));
    }
}

#[test]
fn framework_header_overlay_is_execution_root_relative() {
    let (workspace, _, _, _, overlay) = library_hmap(true);
    let overlay: serde_json::Value = serde_json::from_slice(&overlay.unwrap()).unwrap();
    let root = &overlay["roots"][0];
    assert_eq!(root["name"], ".struo/out/Pkg/Base.framework/Headers");
    let contents = root["contents"].as_array().unwrap();
    assert!(contents
        .iter()
        .any(|entry| entry["external-contents"] == "Pkg/include/Value.h"));
    assert!(
        !overlay
            .to_string()
            .contains(workspace.path().to_str().unwrap()),
        "{overlay}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn clang_reads_generated_hmaps_locally_and_after_execution_root_relocation() {
    for umbrella in [false, true] {
        let (workspace, bytes, generated_header, search_flags, _) = library_hmap(umbrella);
        let worker = TempDir::new().unwrap();
        for root in [workspace.path(), worker.path()] {
            for (path, contents) in [
                ("Pkg/include/Value.h", "#define PUBLIC_VALUE 1\n"),
                ("Pkg/Sources/Private.h", "#define PRIVATE_VALUE 2\n"),
                (generated_header.as_str(), "#define SWIFT_VALUE 3\n"),
                (
                    "Use.c",
                    "#include <Base/Value.h>\n#include <Base/Private.h>\n#include <Base/Base-Swift.h>\n_Static_assert(PUBLIC_VALUE + PRIVATE_VALUE + SWIFT_VALUE == 6, \"headers\");\n",
                ),
            ] {
                let path = root.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, contents).unwrap();
            }
            let map = root.join(".struo/out/Pkg/Base.hmap");
            std::fs::create_dir_all(map.parent().unwrap()).unwrap();
            std::fs::write(map, &bytes).unwrap();
        }
        let compile = |root: &Path| {
            let result = Command::new("/usr/bin/clang")
                .current_dir(root)
                .arg("-fsyntax-only")
                .args(&search_flags)
                .arg("Use.c")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "umbrella={umbrella}, root={root:?}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        };
        compile(workspace.path());
        workspace.close().unwrap();
        compile(worker.path());
    }
}

#[cfg(target_os = "macos")]
fn compile_application_header_after_relocation(bridging_header: bool) {
    let producer = TempDir::new().unwrap();
    let consumer = TempDir::new().unwrap();
    for root in [&producer, &consumer] {
        std::fs::create_dir_all(root.path().join("App/Sources")).unwrap();
        if bridging_header {
            std::fs::write(
                root.path().join("App/Sources/Bridge.h"),
                "#import <Foundation/Foundation.h>\n@interface Shared : NSObject\n@end\n",
            )
            .unwrap();
        }
        std::fs::write(
            root.path().join("App/Sources/Use.m"),
            "#import \"App-Swift.h\"\nvoid use(void) { [Widget new]; }\n",
        )
        .unwrap();
    }
    let (swift, bridge_attr) = if bridging_header {
        (
            "@objc public final class Widget: Shared {}\n",
            r#", "bridging_header": "Sources/Bridge.h""#,
        )
    } else {
        (
            "import Foundation\n@objc public final class Widget: NSObject {}\n",
            "",
        )
    };
    std::fs::write(producer.path().join("App/Sources/Widget.swift"), swift).unwrap();
    let source = format!(
        r#"{prelude}
result = repr(_apple_application_impl({{
    "label": {{"package": "App", "name": "App", "id": "App/App"}},
    "attr": {{"platform": "macos", "bundle_id": "com.example.App", "minimum_os": "14.0"{bridge_attr}}},
    "deps": [],
    "srcs": ["Sources/*.swift", "Sources/*.m"],
    "build_dir": ".struo/out/App",
    "verb": "build",
}}))
"#,
        prelude = macos_prelude_source(),
    );
    let (store, result) = with_active_store(store_for(producer.path(), "App"), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    let module = action_by_identifier(&store, "apple_application_module_App");
    for action in &store.actions {
        if let Some(DeclaredActionOperation::WriteFile { path, bytes }) = &action.operation {
            if module.inputs.contains(path) {
                let path = producer.path().join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, bytes).unwrap();
            }
        }
    }
    let run = |action: &DeclaredAction, root: &Path| {
        for dir in &action.create_dirs {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for path in &action.outputs {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        }
        let argv = struo_foundation::resolve_execution_argv(
            &action.argv.to_vec(),
            &root.canonicalize().unwrap(),
        );
        let result = Command::new(&argv[0])
            .current_dir(root)
            .args(&argv[1..])
            .envs(&action.env)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    run(module, producer.path());

    let path = ".struo/out/App/App-Swift.h";
    let restored = consumer.path().join(path);
    std::fs::create_dir_all(restored.parent().unwrap()).unwrap();
    std::fs::copy(producer.path().join(path), restored).unwrap();
    producer.close().unwrap();
    let clang = action_by_identifier(
        &store,
        "apple_application_clang_compile_App_App_Sources_Use.m",
    );
    run(clang, consumer.path());
}

#[cfg(target_os = "macos")]
#[test]
fn swift_application_header_with_bridge_compiles_after_relocation() {
    compile_application_header_after_relocation(true);
}

#[cfg(target_os = "macos")]
#[test]
fn swift_application_header_without_bridge_compiles_after_relocation() {
    compile_application_header_after_relocation(false);
}

#[test]
fn xcframework_import_defaults_to_execution_arch_and_preserves_explicit_override() {
    let source = format!(
        r#"{}
def workspace_root():
    return "/workspace"
def host_arch():
    return "arm64"
execution = {{}}
def execution_context():
    return execution
def host_file_exists(path):
    return True
def host_which(name):
    return name
def _apple_plist_file(path):
    return json_decode(_json_encode({{"AvailableLibraries": [
        {{"LibraryIdentifier": "ios-" + arch + suffix, "LibraryPath": "libValue.a", "SupportedPlatform": "ios", "SupportedPlatformVariant": variant, "SupportedArchitectures": [arch]}}
        for arch in ["arm64", "x86_64"]
        for variant, suffix in [("simulator", "-simulator"), ("", "")]
    ]}}))
def host_command(argv, env = None, merge_stderr = None):
    if argv[0] == "find":
        return argv[2] + "/libValue.a\n"
    fail("unexpected host command: " + str(argv))
ctx = {{
    "label": {{"package": "", "name": "Imported", "id": "Imported"}},
    "attr": {{"bundle": "Value.xcframework", "platform": "ios", "sdk_variant": "simulator"}},
    "deps": [],
}}
local = _apple_xcframework_import_impl(ctx)["transitive_archives"]
worker = {{"schema_version": 1, "environment": "image", "os": "linux", "arch": "x86_64", "bin": "/usr/bin", "developer_dir": "/sdk/Developer", "tools": "/tools", "sdks": {{}}}}
execution.update({{"provider": "workers", "executor": "docker", "environment": "image", "properties": {{"apple": worker}}}})
remote = _apple_xcframework_import_impl(ctx)["transitive_archives"]
ctx["attr"]["arch"] = "arm64"
explicit = _apple_xcframework_import_impl(ctx)["transitive_archives"]
ctx["attr"].pop("arch")
ctx["attr"]["sdk_variant"] = "device"
device = _apple_xcframework_import_impl(ctx)["transitive_archives"]
result = repr([local, remote, explicit, device])
"#,
        apple_prelude_source(),
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["Value.xcframework/ios-arm64-simulator/libValue.a"], ["Value.xcframework/ios-x86_64-simulator/libValue.a"], ["Value.xcframework/ios-arm64-simulator/libValue.a"], ["Value.xcframework/ios-arm64/libValue.a"]]"#
    );
}

fn analyze_framework_testing_consumers(
    workspace: &Path,
    xctest: bool,
    testing: bool,
    mixed: bool,
) -> AnalysisStore {
    for (path, contents) in [
        ("Seed.swift", "public func value() {}"),
        ("Facade.swift", "import Seed"),
        ("Facade.c", "int value(void) { return 1; }"),
        ("Top.swift", "import Facade"),
        ("Consumer.swift", "import Top"),
    ] {
        std::fs::write(workspace.join(path), contents).unwrap();
    }
    let source = format!(
        r#"{}
def host_arch():
    return "arm64"
def host_which(name):
    return "/usr/bin/" + name
def host_command(argv, env = None, merge_stderr = None):
    if "--find" in argv:
        return "/tools/" + argv[-1]
    if "--version" in argv:
        return "Swift version 6.0"
    if "-print-resource-dir" in argv:
        return "/tools/resource"
    fail("unexpected host command: " + str(argv))
def context(name, srcs, deps, attrs = {{}}):
    settings = {{"platform": "ios", "xcode_developer_dir": "/opt/Xcode/Developer"}}
    settings.update(attrs)
    return {{
        "label": {{"package": "", "name": name, "id": name}}, "attr": settings,
        "deps": deps, "srcs": srcs, "build_dir": ".struo/out/" + name, "verb": "build",
    }}
seed = _apple_library_impl(context("Seed", ["Seed.swift"], [], {{"xctest_support": {}, "swift_testing": {}}}))
facade = _apple_framework_impl(context("Facade", {}, [seed]))
top = _apple_framework_impl(context("Top", ["Top.swift"], [facade]))
result = repr(_apple_library_impl(context("Consumer", ["Consumer.swift"], [top])))
_apple_application_impl(context("App", ["Consumer.swift"], [top], {{"bundle_id": "dev.struo.app", "enable_testing": True}}))
_apple_application_impl(context("Native", ["Consumer.swift", "Facade.c"], [top], {{
    "bundle_id": "dev.struo.native", "_xcode_batch_swift_framework": True, "swift_flags": ["-enable-batch-mode"],
}}))
"#,
        macos_prelude_source(),
        if xctest { "True" } else { "False" },
        if testing { "True" } else { "False" },
        if mixed {
            r#"["Facade.swift", "Facade.c"]"#
        } else {
            r#"["Facade.swift"]"#
        },
    );
    let (store, result) = with_active_store(store_for(workspace, ""), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    store
}

#[test]
fn framework_consumers_preserve_transitive_testing_search_paths() {
    let host = TempDir::new().unwrap();
    let facts = super::xcode_facts::workspace();
    for (workspace, platform) in [
        (
            &host,
            "/opt/Xcode/Developer/Platforms/iPhoneSimulator.platform",
        ),
        (&facts, "{{struo.toolchain:xcode-27:iphonesimulator}}"),
    ] {
        assert_framework_testing_search_paths(workspace.path(), platform);
    }
}

fn assert_framework_testing_search_paths(workspace: &Path, platform: &str) {
    for (xctest, testing) in [(false, false), (true, false), (false, true), (true, true)] {
        for mixed in [false, true] {
            let store = analyze_framework_testing_consumers(workspace, xctest, testing, mixed);
            let mut identifiers = vec![
                if mixed {
                    "swift_module_compile_Facade"
                } else {
                    "apple_framework_compile_Facade"
                },
                "apple_framework_compile_Top",
                "swift_module_compile_Consumer",
                "apple_application_compile_App",
                "apple_application_module_App",
                "apple_application_compile_Native",
                "apple_application_module_Native",
                "apple_application_link_Native",
            ];
            if mixed {
                identifiers.push("apple_framework_link_Facade");
            }
            for identifier in identifiers {
                let action = action_by_identifier(&store, identifier);
                let library_search = if identifier.contains("_link_") {
                    "-L"
                } else {
                    "-I"
                };
                for (flag, suffix) in [
                    ("-F", "/Developer/Library/Frameworks"),
                    (library_search, "/Developer/usr/lib"),
                ] {
                    let expected =
                        if flag == "-I" && identifier.starts_with("swift_module_compile_") {
                            xctest
                        } else {
                            xctest || testing
                        };
                    let mut found = false;
                    for args in action
                        .argv
                        .windows(2)
                        .filter(|args| args[0] == flag && args[1].ends_with(suffix))
                    {
                        assert_eq!(args[1], format!("{platform}{suffix}"), "{identifier}");
                        found = true;
                    }
                    assert_eq!(
                        found, expected,
                        "{identifier}: XCTest={xctest}, Testing={testing}, mixed={mixed}, {flag}",
                    );
                }
            }
        }
    }
}

fn analyze_framework_consumers(workspace: &TempDir) -> AnalysisStore {
    for (path, contents) in [
        ("Seed.swift", "public func seed() -> Int { 1 }\n"),
        ("Seed.c", "int native_seed(void) { return 1; }\n"),
        ("Seed.h", "int native_seed(void);\n"),
        ("Facade.swift", "import Seed\n"),
        ("Read.c", "#include <Seed/Seed.h>\n"),
        ("Read.m", "#import <Seed/Seed-Swift.h>\n"),
        ("ViaFacade.c", "#include <Seed/Seed.h>\n"),
        ("Link.c", "int link_seed(void) { return 0; }\n"),
        (
            "Main.c",
            "#include <Seed/Seed.h>\nint main(void) { return native_seed(); }\n",
        ),
    ] {
        std::fs::write(workspace.path().join(path), contents).unwrap();
    }
    let source = format!(
        r#"{}
def host_arch():
    return "arm64"
def host_which(name):
    return "/usr/bin/" + name
def host_command(argv, env = None, merge_stderr = None):
    if "--find" in argv:
        return "/tools/" + argv[-1]
    if "--version" in argv:
        return "Swift version 6.0"
    if "-print-resource-dir" in argv:
        return "/tools/resource"
    fail("unexpected host command: " + str(argv))
def context(name, srcs, deps, attrs = {{}}):
    settings = {{"platform": "ios", "xcode_developer_dir": "/opt/Xcode/Developer"}}
    settings.update(attrs)
    return {{
        "label": {{"package": "", "name": name, "id": name}},
        "attr": settings,
        "deps": deps, "srcs": srcs, "build_dir": ".struo/out/fixture", "verb": "build",
    }}
seed = _apple_framework_impl(context("Seed", ["Seed.swift", "Seed.c"], [], {{
    "exported_headers": ["Seed.h"], "enable_modules": True,
}}))
facade = _apple_framework_impl(context("Facade", ["Facade.swift"], [seed]))
opaque = {{"transitive_framework_files": ["Imported/Opaque.framework"]}}
result = repr(_apple_library_impl(context("Consumer", ["Read.c", "Read.m"], [seed, opaque])))
_apple_library_impl(context("Indirect", ["ViaFacade.c"], [facade]))
_apple_framework_impl(context("Linker", ["Link.c"], [seed]))
_apple_executable_impl(context("Tool", ["Main.c"], [seed, opaque], {{"platform": "macos"}}))
host = _apple_application_impl(context("Host", ["Main.c", "Facade.swift"], [seed, opaque], {{"bundle_id": "dev.struo.host"}}))
_apple_test_bundle_impl(context("Hosted", ["Read.m"], [host]))
macro = _swift_macro_impl(context("Macro", ["Facade.swift"], [seed, opaque]))
_apple_test_bundle_impl(context("MacroTests", ["Read.m"], [macro]))
engine = _apple_library_impl(context("Engine", ["Seed.swift"], []))
bridge = _apple_framework_impl(context("Bridge", ["Link.c"], [engine]))
wrapper = _apple_library_impl(context("Wrapper", ["Seed.c"], [bridge], {{"exported_deps": ["Bridge"]}}))
_apple_application_impl(context("Wrapped", ["Read.m"], [wrapper], {{"bundle_id": "dev.struo.wrapped"}}))
_apple_application_impl(context("Direct", ["Read.m"], [engine], {{"bundle_id": "dev.struo.direct"}}))
"#,
        macos_prelude_source(),
    );
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        String::new(),
        ".struo/out/fixture".into(),
    );
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    store
}

#[test]
fn private_swift_modules_behind_a_framework_do_not_select_the_app_linker() {
    let workspace = TempDir::new().unwrap();
    let store = analyze_framework_consumers(&workspace);
    let wrapped = action_by_identifier(&store, "apple_application_clang_link_Wrapped");
    assert!(wrapped.argv[0].ends_with("/clang"), "{:?}", wrapped.argv);
    assert!(wrapped.argv.iter().any(|arg| arg == "-fobjc-link-runtime"));
    let direct = action_by_identifier(&store, "apple_application_clang_link_Direct");
    assert!(direct.argv[0].ends_with("/swiftc"), "{:?}", direct.argv);
}

#[test]
fn clang_compile_uses_framework_headers_without_link_or_swift_module_inputs() {
    let workspace = TempDir::new().unwrap();
    let store = analyze_framework_consumers(&workspace);
    let dylib = "Seed.framework/Seed";
    let swiftmodule = "Seed.swiftmodule/arm64-apple-ios-simulator.swiftmodule";
    for source in ["Read.c", "Read.m"] {
        let compile = action_by_identifier(&store, &format!("clang_compile_Consumer_{source}"));
        assert!(!action_has_input_suffix(compile, dylib));
        assert!(!action_has_input_suffix(compile, swiftmodule));
        for needed in [
            "Seed.framework/Headers/Seed.h",
            "Seed.framework/Headers/Seed-Swift.h",
            "Seed.framework/Modules/module.modulemap",
            "framework-headers-overlay.yaml",
            "Imported/Opaque.framework",
        ] {
            assert!(action_has_input_suffix(compile, needed), "missing {needed}");
        }
        assert!(compile.argv.windows(2).any(|args| {
            args == [
                "-isysroot",
                "/opt/Xcode/Developer/Platforms/iPhoneSimulator.platform/Developer/SDKs/iPhoneSimulator.sdk",
            ]
        }));
    }
    let indirect = action_by_identifier(&store, "clang_compile_Indirect_ViaFacade.c");
    assert!(action_has_input_suffix(
        indirect,
        "Seed.framework/Headers/Seed.h"
    ));
    assert!(!action_has_input_suffix(indirect, dylib));
    assert!(!action_has_input_suffix(indirect, swiftmodule));
    let executable_compile = store
        .actions
        .iter()
        .find(|action| action.display_name.as_deref() == Some("Compile Main.c"))
        .unwrap();
    assert!(!action_has_input_suffix(executable_compile, dylib));
    assert!(!action_has_input_suffix(executable_compile, swiftmodule));
    assert!(action_has_input_suffix(
        executable_compile,
        "Seed.framework/Headers/Seed.h"
    ));
    assert!(action_has_input_suffix(
        executable_compile,
        "Imported/Opaque.framework"
    ));
    let executable_link = store
        .actions
        .iter()
        .find(|action| action.display_name.as_deref() == Some("Link C executable · Tool"))
        .unwrap();
    assert!(action_has_input_suffix(executable_link, dylib));
    for (identifier, header) in [
        ("apple_application_clang_compile_Host_Main.c", "Seed.h"),
        (
            "apple_test_bundle_clang_compile_Hosted_Read.m",
            "Seed-Swift.h",
        ),
        (
            "apple_test_bundle_clang_compile_MacroTests_Read.m",
            "Seed-Swift.h",
        ),
    ] {
        let compile = action_by_identifier(&store, identifier);
        assert!(action_has_input_suffix(
            compile,
            &format!("Seed.framework/Headers/{header}")
        ));
        assert!(action_has_input_suffix(
            compile,
            "Imported/Opaque.framework"
        ));
        assert!(!action_has_input_suffix(compile, dylib));
        assert!(!action_has_input_suffix(compile, swiftmodule));
    }
    let (swift_and_link, link) = (
        action_by_identifier(&store, "apple_framework_compile_Facade"),
        action_by_identifier(&store, "apple_framework_link_Linker"),
    );
    assert!(action_has_input_suffix(swift_and_link, swiftmodule));
    for action in [swift_and_link, link] {
        assert!(action_has_input_suffix(action, dylib));
        assert!(action
            .argv
            .windows(2)
            .any(|args| args == ["-framework", "Seed"]));
    }
}

const TWIN_ARCHIVE: &str = "Twin.xcframework/macos/Twin.framework/Twin";

fn analyze_swift_framework_links(workspace: &TempDir) -> AnalysisStore {
    std::fs::write(
        workspace.path().join("Consumer.swift"),
        "public func value() {}",
    )
    .unwrap();
    for index in 0..25 {
        std::fs::write(workspace.path().join(format!("Part_{index}.swift")), "").unwrap();
    }
    for directory in [
        "Decoy",
        "Developer/Platforms/MacOSX.platform/Developer/Library/Frameworks",
    ] {
        let decoy = workspace.path().join(directory).join("Twin.framework");
        std::fs::create_dir_all(&decoy).unwrap();
        std::fs::write(decoy.join("Twin"), "").unwrap();
    }
    let source = format!(
        r#"{}
def host_arch():
    return "arm64"
def host_which(name):
    return "/usr/bin/" + name
def host_command(argv, env = None, merge_stderr = None):
    if "--find" in argv:
        return "/tools/" + argv[-1]
    if "--version" in argv:
        return "Swift version 6.0"
    fail("unexpected host command: " + str(argv))

archive = "{TWIN_ARCHIVE}"
dep = {{
    "transitive_archives": [archive],
    "transitive_link_framework_bundles": [{{
        "path": "Twin.xcframework/macos/Twin.framework",
        "module_name": "Twin",
        "linkage": "static",
        "files": [archive],
    }}],
}}
earlier = {{
    "transitive_link_framework_bundles": [{{
        "path": "Decoy/Earlier.framework",
        "module_name": "Earlier",
        "linkage": "static",
        "files": ["Decoy/Earlier.framework/Earlier"],
    }}],
}}
def link(name, options, extra_sources = 0, testing = False, shadowed = False, alwayslink = False, sdk = [], dep_sdk = []):
    archive_dep = dict(dep)
    archive_dep["transitive_sdk_frameworks"] = dep_sdk
    if alwayslink:
        archive_dep["transitive_alwayslink_archives"] = [archive]
    _apple_framework_impl({{
        "label": {{"package": "", "name": name, "id": name}},
        "attr": {{
            "platform": "macos",
            "xcode_developer_dir": workspace_root() + "/Developer",
            "xctest_support": testing,
            "sdk_frameworks": sdk,
            "_xcode_batch_swift_framework": extra_sources > 0,
            "swift_flags": ["-enable-batch-mode"] if extra_sources else [],
            "linkopts": ["-Xlinker", "-ObjC"] + options + ["-Xlinker", "-rpath", "-Xlinker", "@loader_path/Frameworks"],
        }},
        "deps": [earlier, archive_dep] if shadowed else [archive_dep],
        "srcs": ["Consumer.swift"] + ["Part_" + str(index) + ".swift" for index in range(extra_sources)],
        "build_dir": ".struo/out/" + name,
        "verb": "build",
    }})

named = ["-framework", "Twin"]
link("Named", named)
link("Unnamed", [])
link("Override", named + ["-Xlinker", "-F", "-Xlinker", "Other"])
link("AlwaysLink", named, alwayslink = True)
link("ForceLoad", named + ["-Xlinker", "-force_load", "-Xlinker", archive])
link("CombinedTesting", named, testing = True)
link("Small", named, extra_sources = 7)
link("SmallTesting", named, extra_sources = 7, testing = True)
link("LargeTesting", named, extra_sources = 25, testing = True)
link("LargeShadowed", named, extra_sources = 25, testing = True, shadowed = True)
link("Sdk", [], sdk = ["Twin"])
link("SmallSdk", [], extra_sources = 7, sdk = ["Twin"])
link("SmallSdkTesting", [], extra_sources = 7, testing = True, sdk = ["Twin"])
link("LargeDependencySdk", [], extra_sources = 25, testing = True, dep_sdk = ["Twin"])
result = repr(True)
"#,
        macos_prelude_source(),
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    store
}

#[test]
fn swift_framework_preserves_objc_archive_input_when_omitting_its_duplicate_argument() {
    let workspace = TempDir::new().unwrap();
    let store = analyze_swift_framework_links(&workspace);
    let archive = TWIN_ARCHIVE;
    for (name, action_kind, archive_count, named, force_loaded) in [
        ("Named", "compile", 0, true, false),
        ("Unnamed", "compile", 1, false, false),
        ("Override", "compile", 1, true, false),
        ("AlwaysLink", "compile", 1, true, true),
        ("ForceLoad", "compile", 1, true, true),
        ("CombinedTesting", "compile", 1, true, false),
        ("Small", "link", 0, true, false),
        ("SmallTesting", "link", 1, true, false),
        ("LargeTesting", "link", 0, true, false),
        ("LargeShadowed", "link", 1, true, false),
        ("Sdk", "compile", 0, true, false),
        ("SmallSdk", "link", 0, true, false),
        ("SmallSdkTesting", "link", 1, true, false),
        ("LargeDependencySdk", "link", 0, true, false),
    ] {
        let action = action_by_identifier(&store, &format!("apple_framework_{action_kind}_{name}"));
        assert!(action_has_input_suffix(action, archive), "{name}");
        assert_eq!(
            action.argv.iter().filter(|arg| *arg == archive).count(),
            archive_count,
            "{name}"
        );
        assert_eq!(
            action
                .argv
                .windows(4)
                .any(|args| args == ["-Xlinker", "-force_load", "-Xlinker", archive]),
            force_loaded,
            "{name}"
        );
        assert_eq!(
            action
                .argv
                .windows(2)
                .any(|args| args == ["-framework", "Twin"]),
            named,
            "{name}"
        );
        assert!(action
            .argv
            .windows(4)
            .any(|args| args == ["-Xlinker", "-rpath", "-Xlinker", "@loader_path/Frameworks"]));
        let module_action = format!("apple_framework_module_{name}");
        assert_eq!(
            store
                .actions
                .iter()
                .any(|action| action.identifier.as_deref() == Some(module_action.as_str())),
            name.starts_with("Large"),
            "{name}"
        );
    }
}
