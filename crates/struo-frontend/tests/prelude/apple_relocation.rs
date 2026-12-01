use super::*;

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
    "deps": [], "srcs": ["Value.swift"], "build_dir": ".struo/out/Pkg/Native", "capability": "build",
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
    }},
    "deps": [], "srcs": ["Sources/*.swift", "Sources/*.c"],
    "build_dir": ".struo/out/Pkg/Base", "capability": "build",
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
def host_command(argv, env = None, merge_stderr = None):
    if argv[0] == "plutil":
        return _json_encode({{"AvailableLibraries": [
            {{"LibraryIdentifier": "ios-" + arch + suffix, "LibraryPath": "libValue.a", "SupportedPlatform": "ios", "SupportedPlatformVariant": variant, "SupportedArchitectures": [arch]}}
            for arch in ["arm64", "x86_64"]
            for variant, suffix in [("simulator", "-simulator"), ("", "")]
        ]}})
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
        "deps": deps, "srcs": srcs, "build_dir": ".struo/out/fixture", "capability": "build",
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
