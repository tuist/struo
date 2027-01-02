use super::*;

#[test]
fn pub_workspace_discovers_member_programs_and_tests_without_a_manifest() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    for (path, source) in [
        (
            "Cargo.toml",
            "[package]\nname = \"native_tool\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        ),
        (
            "Cargo.lock",
            "version = 4\n[[package]]\nname = \"native_tool\"\nversion = \"1.0.0\"\n",
        ),
        ("src/main.rs", "fn main() {}"),
        ("pubspec.yaml", "name: cargo\nworkspace: [packages/*]\n"),
        ("bin/cargo.dart", "void main() {}"),
        ("pubspec.lock", "packages: {}\n"),
        (
            "packages/cli/pubspec.yaml",
            "name: cli\nresolution: workspace\ndependencies: {helper: any}\n",
        ),
        ("packages/cli/bin/cli.dart", "void main() {}"),
        ("packages/cli/test/nested/cli_test.dart", "void main() {}"),
        (
            "packages/helper/pubspec.yaml",
            "name: helper\nresolution: workspace\n",
        ),
        ("packages/helper/lib/helper.dart", ""),
        ("packages/helper/test/fixture.dart", ""),
        ("other/pubspec.yaml", "name: unrelated\n"),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, source).unwrap();
    }
    let graph = struo_frontend::load_graph_workspace(root).unwrap();
    let targets: BTreeMap<_, _> = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target.kind.as_str()))
        .collect();
    assert!(targets.contains_key("cargo"));
    assert_eq!(targets["cargo.cargo"], "dart_binary");
    assert_eq!(targets["cli.cli"], "dart_binary");
    assert_eq!(targets["cli.test"], "dart_test");
    assert_eq!(targets["helper.check"], "dart_package");
    for id in ["cli.cli", "cli.test"] {
        let target = graph.iter().find(|target| target.label.id == id).unwrap();
        assert!(target
            .srcs
            .iter()
            .any(|src| src.starts_with("packages/helper/lib/")));
        assert!(!target
            .srcs
            .iter()
            .any(|src| src.starts_with("packages/helper/test/")));
    }
    assert!(!targets.contains_key("helper.test"));
    assert!(!targets.contains_key("unrelated.check"));
    assert!(struo_frontend::validate_workspace(root).unwrap().is_empty());
}

#[test]
fn flutter_sdk_packages_do_not_get_plain_dart_targets() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("pubspec.lock"), "packages: {}\n").unwrap();
    std::fs::write(
        workspace.path().join("pubspec.yaml"),
        "name: mobile\ndependencies:\n  flutter:\n    sdk: flutter\n",
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    assert!(graph.iter().all(|target| target.kind == "pub_workspace"));
}

#[test]
fn metadata_only_resolvers_reject_graph_mutations() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        "load('defs.star', 'metadata')\nmodules(paths = ['defs.star'])\nmetadata(name = 'app')\n",
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("defs.star"),
        "def resolve(ctx):\n    return {\"targets\": []}\nmetadata = target_kind(resolver = resolve, resolver_metadata_only = True)\n",
    )
    .unwrap();
    let error = struo_frontend::load_graph_workspace(workspace.path()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("metadata-only resolvers may only return attrs"),
        "{error:#}"
    );
}

#[test]
fn deferred_apple_imports_keep_producer_inventory_without_rerunning_resolvers() {
    use std::sync::Arc;
    use struo_frontend::analysis::AnalysisEngine;
    use struo_frontend::deferred_graph::DeferredExpansion;
    use struo_frontend::GraphTarget;

    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"modules(
    paths = ["defs.star"],
)
"#,
    )
    .unwrap();
    std::fs::write(workspace.path().join("defs.star"), r#"
def imports_ready(ctx):
    record = _dependency_inventory_record(ctx, "swift-package.v1", "swift", "library", "2.4.1")
    return {"targets": [
        {"name": "framework", "kind": "apple_xcframework_import", "attrs": {"bundle": "Library.xcframework", "platform": "ios", "_dependency_inventory": record}},
        {"name": "artifact", "kind": "apple_artifact_bundle_import", "attrs": {"bundle": "Library.artifactbundle", "platform": "macos", "_dependency_inventory": record}},
    ]}
"#).unwrap();
    let engine = AnalysisEngine::for_workspace(workspace.path()).unwrap();
    let mut owner: GraphTarget = serde_json::from_value(serde_json::json!({
        "label": {"id": "owner", "package": "", "name": "owner"},
        "kind": "custom", "verbs": [],
    }))
    .unwrap();
    owner.deferred = Some(Arc::new(DeferredExpansion {
        owner: owner.label.clone(),
        request: serde_json::from_value(serde_json::json!({
            "key": "imports", "after": [], "implementation": "workspace//defs.star:imports_ready",
            "promises": {"framework": "apple_xcframework_import", "artifact": "apple_artifact_bundle_import"},
            "args": {},
        }))
        .unwrap(),
    }));
    let expansion = engine
        .expand_graph(workspace.path(), &owner, &serde_json::json!({}))
        .unwrap();
    assert_eq!(expansion.targets.len(), 2);
    for target in expansion.targets {
        let record = serde_json::to_value(&target.attrs["_dependency_inventory"]).unwrap();
        assert_eq!(record["name"], "library");
        assert_eq!(record["version"], "2.4.1");
    }
}

#[test]
fn opaque_native_targets_report_incomplete_coverage_without_inventing_versions() {
    for (kind, attrs) in [
        ("cmake_project", "products = ['library.a']"),
        ("cmake_test", ""),
        ("dockerfile_image", ""),
        (
            "react_native_android_application",
            "application_id = 'test.app'",
        ),
        ("react_native_apple_application", "bundle_id = 'test.app'"),
        (
            "apple_xcframework_import",
            "bundle = 'Library.xcframework', platform = 'ios'",
        ),
        (
            "apple_artifact_bundle_import",
            "bundle = 'Library.artifactbundle', platform = 'macos'",
        ),
    ] {
        let workspace = TempDir::new().unwrap();
        std::fs::write(
            workspace.path().join("struo.star"),
            format!("{kind}(name = 'app', srcs = ['large.bin'], {attrs})\n"),
        )
        .unwrap();
        std::fs::File::create(workspace.path().join("large.bin"))
            .unwrap()
            .set_len(20 * 1024 * 1024)
            .unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let diagnostics =
            struo_frontend::validate_workspace_graph(workspace.path(), &graph).unwrap();
        assert!(diagnostics.is_empty(), "{kind}: {diagnostics:?}");
        let target = graph
            .iter()
            .find(|target| target.label.id == "app")
            .unwrap();
        let inventory = serde_json::to_value(&target.attrs["_dependency_inventory"]).unwrap();
        assert_eq!(inventory["complete"], "false", "{kind}");
        assert!(inventory.get("version").is_none_or(|version| version == ""));
        assert!(inventory.get("osv_ecosystem").is_none());
    }
}

#[test]
fn apple_prebuilt_inventory_uses_the_selected_bundle_path() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"apple_xcframework_import(
    name = "framework",
    bundle = select({"default": "Default.xcframework", "release": "Release.xcframework"}),
    platform = "ios",
)

apple_artifact_bundle_import(
    name = "artifact",
    bundle = select({"default": "Default.artifactbundle", "release": "Release.artifactbundle"}),
    platform = "macos",
)
"#,
    )
    .unwrap();
    for (tokens, expected) in [(vec![], "Default"), (vec!["release".into()], "Release")] {
        let configuration = struo_frontend::BuildConfiguration::from_explicit(
            std::env::consts::OS,
            std::env::consts::ARCH,
            tokens,
        )
        .unwrap();
        let graph = struo_frontend::load_graph_workspace_with_configuration(
            workspace.path(),
            &configuration,
        )
        .unwrap();
        assert_eq!(graph.len(), 2);
        for target in graph {
            let record = serde_json::to_value(&target.attrs["_dependency_inventory"]).unwrap();
            let extension = if target.label.id == "framework" {
                "xcframework"
            } else {
                "artifactbundle"
            };
            assert_eq!(record["name"], format!("{expected}.{extension}"));
        }
    }
}

#[test]
fn installed_inventory_stops_reading_when_its_aggregate_budget_is_exhausted() {
    let workspace = TempDir::new().unwrap();
    let mut manifest = r#"{"name":"library","version":"1.0.0"}"#.to_string();
    manifest.push_str(&" ".repeat(1024 * 1024 - manifest.len()));
    for index in 0..5 {
        let path = workspace
            .path()
            .join(format!("node_modules/package{index}"));
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("package.json"), &manifest).unwrap();
    }
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(format!(
            r#"{}
ctx = {{"label": {{"id": "app", "package": ""}}}}
records = _javascript_installed_inventory(ctx, [""])["attrs"]["_dependency_inventories"]
result = _json_encode([len(records), records[0]["complete"]])
"#,
            all_prelude_source()
        ))
    });
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result.unwrap()).unwrap(),
        serde_json::json!([5, "false"])
    );
}

#[test]
fn cocoapods_inventory_reads_installed_podspecs_and_keeps_missing_metadata_partial() {
    let workspace = TempDir::new().unwrap();
    let directory = workspace.path().join("Pods/Local Podspecs");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("Library.podspec.json"), r#"{"name":"Library", "version":"1.7.3", "source":{"git":"https://user:secret@example.test/library.git", "tag":"1.7.3"}, "license":{"type":"MIT", "file":"LICENSE"}}"#).unwrap();
    std::fs::write(directory.join("Unreadable.podspec.json"), [0xff]).unwrap();
    let store = store_for(workspace.path(), "");
    let (_, result) = with_active_store(store, || {
        eval_prelude_source_to_repr(format!(
            r#"{}
ctx = {{"label": {{"id": "xcode"}}}}
result = _json_encode([_xcode_pod_inventory(ctx, "Pods", name) for name in ["Library", "Missing", "Library/Subspec", "Unreadable"]])
"#,
            all_prelude_source()
        ))
    });
    let result: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
    assert_eq!(result[0]["name"], "Library");
    assert_eq!(result[0]["version"], "1.7.3");
    assert_eq!(result[0]["license_declaration"], "MIT");
    for record in result.as_array().unwrap() {
        assert_eq!(record["complete"], "false");
        assert!(record.get("osv_ecosystem").is_none());
    }
    assert!(result[1].get("name").is_none());
    assert!(result[2].get("name").is_none());
    assert!(result[3].get("name").is_none());
    assert!(!result.to_string().contains("secret"));
    assert!(!result.to_string().contains("example.test"));
}

#[test]
fn cocoapods_workspace_reports_installed_versions_on_selected_native_targets() {
    let workspace = TempDir::new().unwrap();
    let project = serde_json::json!({
        "rootObject": "PROJECT",
        "objects": {
            "PROJECT": {"isa": "PBXProject", "buildConfigurationList": "CONFIGS", "targets": ["LIBRARY"]},
            "LIBRARY": {"isa": "PBXNativeTarget", "name": "Library", "productType": "com.apple.product-type.bundle", "buildConfigurationList": "CONFIGS", "buildPhases": []},
            "CONFIGS": {"isa": "XCConfigurationList", "buildConfigurations": ["DEBUG"], "defaultConfigurationName": "Debug"},
            "DEBUG": {"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {"SDKROOT": "macosx"}},
        },
    }).to_string();
    for (path, contents) in [
        (
            "Demo.xcworkspace/contents.xcworkspacedata",
            "<Workspace>\n<FileRef location=\"group:Pods/Pods.xcodeproj\"/>\n</Workspace>\n",
        ),
        ("Pods/Pods.xcodeproj/project.pbxproj", &project),
        (
            "Pods/Local Podspecs/Library.podspec.json",
            r#"{"name":"Library","version":"2.3.4","license":"MIT"}"#,
        ),
    ] {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let source = format!(
        r#"{}
def host_which(name):
    return name
def _xcode_read_pbxproj(ctx, path):
    return json_decode({project:?})
def host_command(argv, **kwargs):
    if argv == ["xcrun", "--sdk", "macosx", "--show-sdk-path"]:
        return "/SDK"
    if argv == ["xcrun", "xcodebuild", "-version"]:
        return "Xcode 16.0"
    fail("unexpected host command: " + repr(argv))
def inventories(project):
    ctx = {{"label": {{"package": "", "id": "xcode", "name": "xcode"}}, "attr": {{"project": project}}}}
    return [spec["attrs"]["_dependency_inventory"] for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "Library"]
result = _json_encode([inventories(path) for path in ["Demo.xcworkspace", "Pods/Pods.xcodeproj/project.pbxproj", "Pods/Pods.xcodeproj/project.xcproj"]])
"#,
        xcode_prelude_source()
    );
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    let records: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
    assert_eq!(records.as_array().unwrap().len(), 3);
    for records in records.as_array().unwrap() {
        assert_eq!(records.as_array().unwrap().len(), 1);
        assert_eq!(records[0]["name"], "Library");
        assert_eq!(records[0]["version"], "2.3.4");
        assert_eq!(records[0]["license_declaration"], "MIT");
        assert_eq!(records[0]["complete"], "false");
    }
}

#[test]
fn xcode_rejects_unsupported_native_products_instead_of_omitting_targets() {
    let source = package_source(
        r#"
def host_which(name):
    return name
def _xcode_pbxproj_source(path):
    return '{"rootObject":"ROOT","objects":{"ROOT":{"isa":"PBXProject","targets":["APP"]},"APP":{"isa":"PBXNativeTarget","name":"ReproApp","productType":"com.apple.product-type.future-product"}}}'
def host_command(argv, **kwargs):
    fail("unexpected host command: " + repr(argv))
ctx = {"label": {"id": "app/xcode", "name": "xcode", "package": "app"}, "attr": {"project": "Repro.xcodeproj"}}
result = repr(_xcode_workspace_resolver(ctx))
"#,
    );
    let error = eval_prelude_source_to_repr(source).unwrap_err();
    for expected in [
        "struo.diagnostic.v1",
        "xcode_product_type_unsupported",
        "ReproApp",
        "com.apple.product-type.future-product",
        "project",
        "repairs",
    ] {
        assert!(error.contains(expected), "missing {expected}: {error}");
    }
}

#[test]
fn xcode_bind_names_nearby_targets_and_phases_when_one_is_missing() {
    let error = |bind: &str| {
        eval_prelude_source_to_repr(package_source(&format!(
            r#"
def host_which(name):
    return name
def _xcode_pbxproj_source(path):
    return '{{"rootObject":"ROOT","objects":{{"ROOT":{{"isa":"PBXProject","targets":["APP","WIDGET"]}},"APP":{{"isa":"PBXNativeTarget","name":"ReproApp","productType":"com.apple.product-type.future-product","buildPhases":["LINT"]}},"WIDGET":{{"isa":"PBXNativeTarget","name":"ReproWidget","productType":"com.apple.product-type.future-product"}},"LINT":{{"isa":"PBXShellScriptBuildPhase","name":"SwiftLint","shellScript":"lint"}}}}}}'
def host_command(argv, **kwargs):
    fail("unexpected host command: " + repr(argv))
ctx = {{"label": {{"id": "app/xcode", "name": "xcode", "package": "app"}}, "attr": {{"project": "Repro.xcodeproj", "bind": {bind}}}}}
result = repr(_xcode_workspace_resolver(ctx))
"#
        )))
        .unwrap_err()
    };
    let target = error(r#"{"ReproAp": {"SwiftLint": {"ROOT": "tool"}}}"#);
    for expected in [
        "xcode.bind",
        "No Xcode target is named `ReproAp`",
        "ReproApp, ReproWidget",
    ] {
        assert!(target.contains(expected), "missing {expected}: {target}");
    }
    let phase = error(r#"{"*": {"Swiftlint": {"ROOT": "tool"}}}"#);
    for expected in ["xcode.bind", "`Swiftlint`", "such as: SwiftLint"] {
        assert!(phase.contains(expected), "missing {expected}: {phase}");
    }
}

#[test]
fn host_lock_returns_callback_value_and_releases_on_failure() {
    let workspace = TempDir::new().unwrap();
    let store = AnalysisStore::new(workspace.path().to_path_buf(), String::new(), String::new());
    assert!(with_active_store(store, || {
        eval_prelude_source_to_repr("result = host_with_lock('discovery', lambda: 0)".into())
    })
    .1
    .unwrap_err()
    .contains("only available to graph resolvers"));
    let eval = |source: &str| {
        let mut store =
            AnalysisStore::new(workspace.path().to_path_buf(), String::new(), String::new());
        store.resolving_graph = true;
        with_active_store(store, || eval_prelude_source_to_repr(source.into())).1
    };
    assert!(
        eval("result = host_with_lock('discovery', lambda: fail('native failure'))")
            .unwrap_err()
            .contains("native failure")
    );
    assert!(
        eval("result = host_with_lock('first', lambda: host_with_lock('second', lambda: 0))")
            .unwrap_err()
            .contains("cannot be nested")
    );
    assert_eq!(
        eval("result = repr(host_with_lock('discovery', lambda: [1, 2]))").unwrap(),
        "[1, 2]"
    );
}

#[cfg(unix)]
fn eval_xcode_linker_response(workspace: &Path, setting: &str) -> Result<String, String> {
    let workspace = workspace.canonicalize().unwrap();
    let source = format!(
        r#"{}
flags = _xcode_resolved_linkopts(
    {{"OTHER_LDFLAGS": {setting:?}}},
    {{"PROJECT_DIR": "Project", "SRCROOT": "Project"}},
    resolve_response_paths = True,
)
expanded, inputs = _apple_xcode_linker_response(flags, working_directory = "Project")
result = _json_encode([_apple_xcode_normalize_linkopts(expanded), inputs])
"#,
        xcode_prelude_source(),
    );
    let store = AnalysisStore::new(workspace, String::new(), String::new());
    with_active_store(store, || eval_prelude_source_to_repr(source)).1
}

#[cfg(unix)]
#[test]
fn xcode_linker_response_expands_before_linker_option_parsing() {
    let workspace = TempDir::new().unwrap();
    let project = workspace.path().join("Project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(
        project.join("Link Flags.resp"),
        "// -emit-objc-header\r\n\"@loader_path/Extra Frameworks\"\r\n\
         -F'Framework Space'\u{a0}-lEscaped\\ Library\r\n\
         -Xlinker -force_load -Xlinker Vendor/libPayload.a\n\
         -Wl,-exported_symbols_list,Symbols.txt -L Libraries\n\
         -Xlinker -rpath -Xlinker Runtime.a\n",
    )
    .unwrap();
    for argument in [r#""@Link Flags.resp""#, r#""@$(SRCROOT)/Link Flags.resp""#] {
        let setting = format!("-rpath {argument}");
        let result = eval_xcode_linker_response(workspace.path(), &setting).unwrap();
        let result: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            result,
            serde_json::json!([
                [
                    "-Xlinker",
                    "-rpath",
                    "-Xlinker",
                    "@loader_path/Extra Frameworks",
                    "-FProject/Framework Space",
                    "-lEscaped Library",
                    "-Xlinker",
                    "-force_load",
                    "-Xlinker",
                    "Project/Vendor/libPayload.a",
                    "-Xlinker",
                    "-exported_symbols_list",
                    "-Xlinker",
                    "Project/Symbols.txt",
                    "-L",
                    "Project/Libraries",
                    "-Xlinker",
                    "-rpath",
                    "-Xlinker",
                    "Runtime.a",
                ],
                ["Project/Link Flags.resp"]
            ])
        );
    }
}

#[cfg(unix)]
#[test]
fn xcode_linker_response_expands_nested_files_in_order() {
    let workspace = TempDir::new().unwrap();
    let project = workspace.path().join("Project");
    std::fs::create_dir_all(project.join("Flags")).unwrap();
    std::fs::write(
        project.join("Flags/outer.resp"),
        "-lBefore @inner.resp -lBetween @inner.resp -lAfter",
    )
    .unwrap();
    std::fs::write(
        project.join("Flags/inner.resp"),
        "-lWrongContainingDirectory",
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("inner.resp"),
        "-lWrongWorkspaceDirectory",
    )
    .unwrap();
    std::fs::write(project.join("inner.resp"), "-lInner @deep.resp").unwrap();
    std::fs::write(project.join("deep.resp"), "-lDeep").unwrap();
    let result = eval_xcode_linker_response(workspace.path(), "@Flags/outer.resp").unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result).unwrap(),
        serde_json::json!([
            [
                "-lBefore",
                "-lInner",
                "-lDeep",
                "-lBetween",
                "-lInner",
                "-lDeep",
                "-lAfter",
            ],
            [
                "Project/Flags/outer.resp",
                "Project/inner.resp",
                "Project/deep.resp"
            ],
        ])
    );
}

#[cfg(unix)]
#[test]
fn xcode_linker_response_rejects_missing_non_file_external_and_cyclic_paths() {
    let workspace = TempDir::new().unwrap();
    let project = workspace.path().join("Project");
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(project.join("not-a-file")).unwrap();
    std::fs::write(project.join("nested.resp"), "@second.resp").unwrap();
    std::fs::write(project.join("second.resp"), "@alias.resp").unwrap();
    std::os::unix::fs::symlink(project.join("nested.resp"), project.join("alias.resp")).unwrap();
    std::fs::write(
        project.join("filelist.resp"),
        "-Xlinker -filelist -Xlinker objects.txt,Objects",
    )
    .unwrap();
    for (setting, message) in [
        ("@missing.resp", "Linker response file is missing"),
        ("@not-a-file", "must be a readable regular file"),
        ("@../../external.resp", "must be inside the workspace"),
        ("@nested.resp", "Cyclic linker response file"),
        (
            "@filelist.resp",
            "Linker response file lists are not supported",
        ),
    ] {
        let error = eval_xcode_linker_response(workspace.path(), setting).unwrap_err();
        assert!(error.contains("invalid_attr"), "{error}");
        assert!(error.contains(message), "{error}");
    }
}

#[cfg(unix)]
#[test]
fn xcode_linker_response_rejects_outside_symlink() {
    let workspace = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let project = workspace.path().join("Project");
    std::fs::create_dir(&project).unwrap();
    let external_response = outside.path().join("flags.resp");
    std::fs::write(&external_response, "-FFrameworks").unwrap();
    std::os::unix::fs::symlink(external_response, project.join("linker.resp")).unwrap();
    let error = eval_xcode_linker_response(workspace.path(), "@linker.resp").unwrap_err();
    assert!(error.contains("must be inside the workspace"), "{error}");
}

#[test]
fn yaml_decode_reads_structured_values_without_echoing_invalid_input() {
    let source = r#"result = repr(yaml_decode("choice: ['item # literal', false] # comment"))"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.into()).unwrap(),
        r#"{"choice": ["item # literal", False]}"#,
    );
    let source = "source = 'do-not-echo: ['\nresult = repr(yaml_decode(source))";
    let error = eval_prelude_source_to_repr(source.into()).unwrap_err();
    assert!(error.contains("could not decode YAML"), "{error}");
    assert!(!error.contains("do-not-echo"), "{error}");
}

#[test]
fn bazel_workspace_only_resolves_without_native_bazel_binary() {
    for marker in ["WORKSPACE", "WORKSPACE.bazel"] {
        let source = format!(
            r#"{}
def host_which_optional(name):
    if name in ("bazel", "bazelisk"):
        fail("NATIVE_BAZEL_LOOKUP_MUST_NOT_RUN")
    return ""
def host_command(*args, **kwargs):
    fail("NATIVE_SELECTION_MUST_NOT_RUN")
def host_env(name):
    return ""
def host_platform():
    return {{"os": "linux", "arch": "x86_64"}}
def host_list_dir(path):
    return []
def host_read_file(path):
    return ""
def host_read_file_optional(path):
    return None
def host_path_exists(path):
    return False
def walk_workspace_files(*args, **kwargs):
    return [{marker:?}, "BUILD.bazel"]
result = _json_encode(bazel_workspace["resolver"]({{"label": {{"id": "app/native", "name": "native", "package": "app"}}, "files": {{{marker:?}: "workspace(name='app')", "BUILD.bazel": "genrule(name = 'hello', outs = ['out.txt'], cmd = 'echo hi > $@')"}}, "attr": {{}}}}))
"#,
            all_prelude_source(),
        );
        let repr = eval_prelude_source_to_repr(source).unwrap();
        assert!(
            repr.contains("bz_hello"),
            "expected zero-Bazel target for {marker}: {repr}"
        );
    }
}

#[test]
fn bazel_graph_coverage_cannot_bypass_graph_verb_rejection() {
    let source = format!(
        r#"{}
def host_which_optional(name):
    fail("NATIVE_COVERAGE_SELECTION_MUST_NOT_RUN")
ctx = {{"label": {{"id": "app/bz_tests", "name": "bz_tests", "package": "app"}}, "verb": "test", "attr": {{"_bazel_resolved": True, "_graph_actions": '{{"actions": []}}', "_graph_outputs": [], "coverage_per_test": True, "bazel_label": "//:tests", "bazel_rule_kind": "custom_test"}}}}
result = repr(bazel_test["impl"](ctx))
"#,
        all_prelude_source(),
    );
    let error = eval_prelude_source_to_repr(source).unwrap_err();
    assert!(error.contains("bazel_graph_verb_pending"), "{error}");
    assert!(
        !error.contains("NATIVE_COVERAGE_SELECTION_MUST_NOT_RUN"),
        "{error}"
    );
}

#[test]
fn bazel_test_query_selects_roots_without_removing_build_targets() {
    let source = format!(
        r#"{}
def _bazel_native_record(ctx, producer):
    rules = [("unit", "cc_test"), ("outside_graph", "cc_test")] if producer.endswith("_tests") else [("library", "cc_library"), ("unit", "cc_test"), ("benchmark", "cc_test"), ("manual", "cc_test")]
    text = "\n".join([_json_encode({{"rule": {{"name": "//:" + name, "ruleClass": kind, "attribute": [{{"name": "tags", "stringListValue": ["manual"] if name == "manual" else []}}]}}}}) for name, kind in rules])
    return {{"files": {{"stdout.txt": text}}}}, {{"exit_code": 0}}
def _bazel_native_discovery(state):
    return {{"targets": [], "deferred": []}}
graph = bazel_workspace_rules_ready({{"args": {{"name": "bazel", "query": "query", "attrs": {{"test_query": "selected"}}, "files": {{}}, "tool": {{}}, "selected": {{}}}}}})
ready = graph["targets"][-1]
result = repr([ready["deps"], ready["attrs"]["_default_test_roots"], [item["promises"].keys()[0] for item in graph["deferred"]]])
"#,
        all_prelude_source(),
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["./bz_library", "./bz_unit", "./bz_benchmark"], ["bz_unit"], ["bz_library", "bz_unit", "bz_benchmark", "bz_manual"]]"#
    );
}

#[test]
fn bazel_rc_keeps_configured_output_fallback_in_the_build_configuration() {
    let source = format!(
        r#"{}
def _bazel_native_record(ctx, producer):
    return {{"files": {{"stdout.txt": '{{"rule":{{"name":"//:lib","ruleClass":"cc_library"}}}}'}}}}, {{"exit_code": 0}}
graph = {{"name": "bazel", "query": "query", "attrs": {{"native_flags": ["--cpu=k8", "--repo_env=DECLARED=x"]}}, "files": {{}}, "tool": {{}}, "selected": {{}}, "rc": _bazel_rc_read("build --java_language_version=17 --noincompatible_disallow_empty_glob --cxxopt='-DVALUE=two words'\nbuild --cxxopt=-DVALUE=one \ncommon --java_language_version 11 --incompatible_java_info_merge_runtime_module_flags\ntest --java_language_version=21 --nointerface_shared_objects")}}
targets = bazel_workspace_rules_ready({{"args": graph}})["targets"]
result = _json_encode({{
    "requests": [[target["attrs"]["_native_request"]["operation"], target["attrs"]["_native_request"]["flags"][target["attrs"]["_native_request"]["flags"].index("--incompatible_autoload_externally=") + 1:]] for target in targets[:-1]],
    "query": _bazel_rc_flags(graph, "query"),
    "repository": _bazel_rc_flags(graph, "repository"),
    "extension": _bazel_rc_flags(graph, "extension"),
}})
"#,
        all_prelude_source(),
    );
    let actual: serde_json::Value =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    let mut build = vec![
        "--java_language_version=11",
        "--incompatible_java_info_merge_runtime_module_flags",
        "--java_language_version=17",
        "--noincompatible_disallow_empty_glob",
        "--cxxopt=-DVALUE=two words",
        "--cxxopt=-DVALUE=one\u{a0}",
    ];
    let mut repository = build.clone();
    repository.extend([
        "--java_language_version=21",
        "--nointerface_shared_objects",
        "--repo_env=DECLARED=x",
    ]);
    build.extend(["--cpu=k8", "--repo_env=DECLARED=x"]);
    assert_eq!(
        actual,
        serde_json::json!({
            "requests": [["aquery", build], ["cquery", build]],
            "query": ["--incompatible_java_info_merge_runtime_module_flags", "--noincompatible_disallow_empty_glob"],
            "repository": repository,
            "extension": repository,
        })
    );
}

#[test]
fn bazel_workspace_forwards_declared_environment_to_generated_targets() {
    let source = format!(
        r#"{}
def _bazel_native_record(ctx, producer):
    return {{"files": {{"stdout.txt": '{{"actions": []}}' if producer == "./analysis" else ""}}}}, {{"exit_code": 0}}
def _bazel_graph_file(ctx, producer, name):
    return "{{}}"
ctx = {{"label": {{"id": "bazel"}}, "args": {{"analysis": "analysis", "outputs": "outputs", "target": "bz_lib_core", "attrs": {{"env": {{"SDK_ROOT": "", "CUSTOM": "declared"}}}}, "rule": {{"label": "//lib:core", "kind": "cc_library"}}}}}}
graph = bazel_workspace_actions_ready(ctx)
result = repr(graph["targets"][0]["attrs"]["env"])
"#,
        all_prelude_source(),
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"{"SDK_ROOT": "", "CUSTOM": "declared"}"#
    );
}

#[test]
fn bazel_explicit_executable_does_not_fall_back_to_bazelisk() {
    let source = format!(
        r#"{}
def host_which_optional(name):
    return "/tools/bazelisk" if name == "bazelisk" else ""
def host_file_exists(path):
    return False
result = repr(_bazel_resolve_executable({{"label": {{"id": "bazel"}}, "attr": {{"bazel": "missing-bazel"}}}}))
"#,
        all_prelude_source(),
    );
    assert!(eval_prelude_source_to_repr(source)
        .unwrap_err()
        .contains("Bazel executable `missing-bazel` was not found"));
}

#[test]
fn bazel_actions_preserve_empty_overrides_and_native_action_environment() {
    for (mnemonic, native) in [("CppCompile", true), ("Unsupported", false)] {
        let workspace = TempDir::new().unwrap();
        let source = format!(
            r#"{}
def host_env(name):
    return "/tools" if name == "PATH" else ""
def host_which_optional(name):
    return "/tools/bazel"
def host_command(argv, cwd = None, env = None, max_output_bytes = None):
    if argv[1:] == ["info", "execution_root"]:
        fail("an action without a runfiles manifest must not probe the execution root")
    if len(argv) > 1 and argv[1] == "aquery":
        if env.get("SDK_ROOT") != "" or env.get("CUSTOM") != "declared":
            fail("missing analysis environment")
        return '{{"actions": [{{"mnemonic": "{mnemonic}", "arguments": {arguments}, "environmentVariables": [{{"key": "CUSTOM", "value": "native"}}]}}]}}'
    return "/output-base" if len(argv) > 1 and argv[1] == "info" else ""
ctx = {{
    "label": {{"id": "library", "name": "library", "package": ""}},
    "attr": {{"_bazel_resolved": True, "bazel_label": "//:library", "bazel_rule_kind": "cc_library", "env": {{"SDK_ROOT": "", "CUSTOM": "declared"}}}},
    "verb": "build",
}}
result = repr(bazel_target["impl"](ctx))
"#,
            all_prelude_source(),
            arguments = if native {
                r#"["cc", "source.cc"]"#
            } else {
                "[]"
            },
        );
        let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(source)
        });
        result.unwrap();
        let action = store.actions.last().unwrap();
        assert_eq!(action.env.get("SDK_ROOT").map(String::as_str), Some(""));
        assert_eq!(
            action.env.get("CUSTOM").map(String::as_str),
            Some(if native { "native" } else { "declared" })
        );
    }
}

#[test]
fn bazel_aquery_resolves_shared_artifact_paths_once_per_response() {
    let prelude = all_prelude_source().replacen(
        "def _bazel_path_of_pf(",
        "def _original_bazel_path_of_pf(",
        1,
    );
    let source = format!(
        r#"{prelude}
lookups = []
def _bazel_path_of_pf(fragments, id):
    lookups.append(id)
    return _original_bazel_path_of_pf(fragments, id)
def parse(prefix):
    return _bazel_parse_aquery(_json_encode({{
        "pathFragments": [{{"id": 1, "label": prefix}}, {{"id": "2", "parentId": 1, "label": "input"}}, {{"id": 3, "parentId": 1, "label": "output"}}],
        "artifacts": [{{"id": 1, "pathFragmentId": "2"}}, {{"id": 2, "pathFragmentId": 3}}],
        "depSetOfFiles": [{{"id": 1, "directArtifactIds": [1]}}, {{"id": 2, "directArtifactIds": [2], "transitiveDepSetIds": [1]}}],
        "actions": [{{"inputDepSetIds": [1], "outputIds": [2]}}, {{"inputDepSetIds": [1, 2]}}],
    }}))
first = parse("first")
second = parse("second")
result = repr([first[0]["outputs"], first[1]["inputs"], second[1]["inputs"], lookups])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["first/output"], ["first/input", "first/output"], ["second/input", "second/output"], ["2", 3, "2", 3]]"#,
    );
}

#[test]
fn bazel_selected_outputs_only_choose_test_runner_for_test_status_roots() {
    let prelude = all_prelude_source();
    let source = format!(
        r#"{prelude}
actions = [
    {{"mnemonic": "FileWrite", "inputs": [], "outputs": ["test"]}},
    {{"mnemonic": "RunfilesTree", "inputs": ["test"], "outputs": ["test.runfiles"]}},
    {{"mnemonic": "TestRunner", "inputs": ["test.runfiles"], "outputs": ["test.log", "test.xml"]}},
    {{"mnemonic": "TestRunner", "inputs": [], "outputs": ["unrelated.log"]}},
]
build = _bazel_required_actions(actions, ["test", "test.runfiles"], selected_outputs_only = True)
test = _bazel_required_actions(actions, ["test.log"], selected_outputs_only = True)
result = repr([[action["mnemonic"] for action in build], [action["mnemonic"] for action in test]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["FileWrite", "RunfilesTree"], ["FileWrite", "RunfilesTree", "TestRunner"]]"#,
    );
}

#[test]
fn bazel_legacy_test_lowers_a_bazel_8_middleman_runfiles_edge() {
    let workspace = TempDir::new().unwrap();
    let source = format!(
        r#"{}
def host_command(argv, cwd = None, env = None):
    return '{{"rule": {{}}}}' if argv[1] == "query" else "{{}}"
def host_which_optional(name):
    return "/tools/timeout" if name == "timeout" else None
runner = {{"arguments": ["test-setup.sh", "bin/app"], "inputs": ["middleman"], "outputs": ["logs/test.log"], "env": {{}}}}
middleman = {{"mnemonic": "Middleman", "arguments": [], "inputs": ["bin/app.runfiles/MANIFEST"], "outputs": ["middleman"]}}
ctx = {{"label": {{"package": ""}}, "attr": {{"bazel_label": "//:app"}}}}
_bazel_emit_empty_write_action(ctx, middleman, 0, "shadow")
_bazel_emit_test_action(ctx, "/tools/bazel", runner, "shadow", {{"bin/app.runfiles_manifest": [["_main/bin/app", "/native/bin/app"]]}}, [middleman])
result = _bazel_classify_action(middleman)
"#,
        all_prelude_source(),
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(result.unwrap(), "empty_write");
    let action = store.actions.last().unwrap();
    assert_eq!(action.env["TEST_SRCDIR"], "bin/app.runfiles");
    assert!(action
        .inputs
        .iter()
        .any(|input| input == "shadow/middleman"));
    assert!(action
        .inputs
        .iter()
        .any(|input| input == "shadow/bin/app.runfiles/_main/bin/app"));
}

#[test]
fn bazel_runfiles_manifest_uses_only_declared_inputs() {
    let prelude = all_prelude_source();
    let source = format!(
        r#"{prelude}
paths = {{"execution_root": "/cafÃ©/native/execroot/_main", "output_base": "/cafÃ©/native", "workspace": "/cafÃ©/staged", "staged_repositories": {{"repo": True}}}}
result = repr(_bazel_graph_runfiles_entries(
    " _main/data\\sfile /cafÃ©/staged/data\\sfile\n_main/app /cafÃ©/native/execroot/_main/bazel-out/bin/app\nrepo/file /cafÃ©/native/external/repo/file\nrepo/staged /cafÃ©/staged/repos/repo/external/repo/file\n_main/empty \n",
    paths,
    ["data file", "bazel-out/bin/app", "external/repo/file"],
))
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["_main/data file", "data file"], ["_main/app", "bazel-out/bin/app"], ["repo/file", "external/repo/file"], ["repo/staged", "external/repo/file"], ["_main/empty", ""]]"#,
    );
    for (manifest, diagnostic) in [
        ("_main/../outside /staged/ok\n", "normalized relative path"),
        ("_main/input /native/not-the-execroot/ok\n", "outside"),
        ("_main/input /staged/undeclared\n", "not a declared input"),
        ("manifest /staged/ok\n", "reserved"),
        ("_main/Data /staged/ok\n_main/data/child \n", "overlapping"),
        ("_main/Data/one \n_main/data/two \n", "overlapping"),
        ("_main/café \n", "not portable ASCII"),
        (
            "_main/input /staged/ok\n_main/input/child \n",
            "overlapping",
        ),
    ] {
        let source = format!(
            "{prelude}\nresult = _bazel_graph_runfiles_entries({manifest:?}, {{\"execution_root\": \"/native/execroot/_main\", \"output_base\": \"/native\", \"workspace\": \"/staged\"}}, [\"ok\"])"
        );
        let error = eval_prelude_source_to_repr(source).unwrap_err();
        assert!(error.contains(diagnostic), "{error}");
    }
}

#[test]
fn bazel_settles_delegation_before_the_aquery_payload_and_keeps_native_flags() {
    // A required template expansion has no argv, so Struo delegates without
    // the payload. The same action in an unused output group does not count.
    for (template_output, delegated) in [("bazel-out/app.txt", true), ("bazel-out/unused", false)] {
        let workspace = TempDir::new().unwrap();
        let source = format!(
            r#"{}
def host_which_optional(name):
    return "/tools/bazel"
calls = []
def host_command(argv, cwd = None, env = None, max_output_bytes = None):
    calls.append(argv)
    if argv[1] == "aquery":
        copy = '' if {delegated} else '{{"mnemonic": "Copy", "arguments": ["cp"], "outputIds": [2]}}, '
        return '{{"pathFragments": [{{"id": 1, "label": "{template_output}"}}, {{"id": 2, "label": "bazel-out/app.txt"}}], "artifacts": [{{"id": 1, "pathFragmentId": 1}}, {{"id": 2, "pathFragmentId": 2}}], "actions": [' + copy + '{{"mnemonic": "TemplateExpand", "outputIds": [1]}}]}}'
    if argv[1] == "cquery":
        return "bazel-out/app.txt\n"
    return "/output-base" if argv[1] == "info" else ""
ctx = {{
    "label": {{"id": "app", "name": "app", "package": ""}},
    "attr": {{"_bazel_resolved": True, "bazel_label": "//:app", "bazel_rule_kind": "genrule"}},
    "verb": "build",
}}
mode = bazel_target["impl"](ctx)["execution_mode"]
result = repr([mode, len([argv for argv in calls if "--include_param_files" in argv])])
"#,
            all_prelude_source(),
            delegated = if delegated { "True" } else { "False" },
        );
        let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(source)
        });
        let argv = &store.actions.last().unwrap().argv;
        if delegated {
            assert_eq!(result.unwrap(), r#"["delegated", 0]"#);
            assert_eq!(
                argv,
                &[
                    "/tools/bazel",
                    "build",
                    "//:app",
                    "--noshow_progress",
                    "--experimental_convenience_symlinks=ignore"
                ]
            );
        } else {
            assert_eq!(result.unwrap(), r#"["own", 1]"#);
            assert_eq!(argv, &["cp"]);
        }
    }
}

fn package_source(source: &str) -> String {
    format!(
        "{}\n{}\n{}\n{source}",
        xcode_prelude_source(),
        include_str!("../../prelude/swift_package_workspace.star"),
        include_str!("../../prelude/swift_package.star")
    )
}

#[test]
fn native_package_options_propagate_without_inferred_dependencies() {
    let source = package_source(
        r#"
def host_command(argv, env = None):
    fail("lowering must not resolve or evaluate native packages")
def walk_workspace_files(path):
    return []
def _xcode_local_swift_package_specs(ctx, packages, platform, minimum_os, variant, root_identities = None, owner_package = None, resolved_traits = None, module_aliases = None, host_module_aliases = None, target_prefix = ""):
    return {"specs": [{"name": "library", "kind": "apple_library", "attrs": {}, "deps": ["./Declared"]}, {"name": "archive", "kind": "archive_download", "attrs": {}}], "products": {}, "modules": {}}
pin = {"identity": "root", "root": True, "package_name": "Root", "path": ".", "manifest": {"products": [], "targets": [], "dependencies": []}}
selection = {"status": "resolved", "pins": [pin], "traits": {"root": []}, "sources": {_swiftpm_source_key(pin): {"local": True, "path": ""}}}
graph = swift_package_workspace_lower({
    "label": {"id": "root", "name": "root", "package": ""},
    "args": {"attrs": {"explicit_modules": True, "dependency_check": "error"}, "selection": _json_encode(selection), "root_identity": "root", "catalog": "catalog"},
})
result = repr([[spec["attrs"], spec.get("deps")] for spec in graph["targets"] if spec["kind"] != "swift_package_catalog"])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[{"explicit_modules": True, "dependency_check": "error"}, ["./Declared"]], [{}, None]]"#
    );
}

#[test]
fn registered_swift_package_declares_metadata_authority_options() {
    let source = package_source(
        r#"result = repr(sorted([attribute["name"] for attribute in swift_package_workspace["attrs"] if attribute["name"].startswith("dependency_")]))"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["dependency_cache_only", "dependency_check", "dependency_refresh_identity", "dependency_trust_identity"]"#
    );
}

#[test]
fn local_package_metadata_uses_the_working_tree_without_git_or_native_resolution() {
    let source = package_source(
        r#"
def workspace_root():
    return "/workspace"
def walk_workspace_files(path):
    if path != "Packages/Local":
        fail("wrong local source tree")
    return ["Packages/Local/Package.swift", "Packages/Local/selection.txt"]
def host_command(argv, env = None):
    fail("local dependency discovery must not run host commands")
state = {"roots": [{"identity": "local", "requirement": {"unversioned": "/workspace/Packages/Local"}}], "selection_name": "selection", "swift": "/swift", "toolchain_identity": "swift-6.4", "tools_version": "6.4.0"}
first = swift_package_resolution_round({"args": state, "label": {"package": ""}, "after": [], "inputs": {}})
second = swift_package_resolution_round({"args": first["deferred"][0]["args"], "label": {"package": ""}, "after": [], "inputs": {}})
target = second["targets"][0]
result = repr([first["targets"], target["attrs"]["operation"], target["attrs"]["source"], target["attrs"]["source_inputs"], target["deps"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[], "tools", "Packages/Local", ["Packages/Local/Package.swift", "Packages/Local/selection.txt"], []]"#
    );
}

#[test]
fn registered_workspace_defers_manifest_evaluation_and_keeps_opaque_tool_identity() {
    for (reported, expected) in [
        ("6.4", "6.4.0"),
        ("6.4.2", "6.4.2"),
        ("6.4-dev", "6.4.0-dev"),
    ] {
        let source = package_source(
        r#"
def _resolve_swiftc(platform, variant, developer):
    return {"swiftc_path": "/tools/swiftc", "env": {}, "identity": "opaque-sdk-identity"}
def _swiftpm_swift_executable(requested, developer, compiler):
    return requested
def _swiftpm_absolute_package_path(ctx, path):
    return "/workspace/Tool"
def workspace_root():
    return "/workspace"
def host_command(argv, env = None):
    if argv != ["/tools/swiftc", "--version"]:
        fail("only compiler identity discovery may run during loading")
    return "Apple Swift version 6.4.2 (swiftlang-fixture)\nTarget: arm64-apple-macos"
graph = _swift_package_workspace_resolver({
    "attrs": {"package_path": "Tool", "swift": "/tools/swift"},
    "files": {"Tool/Package.swift": "manifest", "Tool/Package.resolved": "unchanged-lock", "Tool/selection.txt": "2.0.0"},
    "label": {"id": "tool", "name": "tool", "package": ""},
})
state = graph["deferred"][0]["args"]
target = graph["targets"][0]
result = repr([state["current_tools_version"], state["toolchain_identity"], state["previous_lock"], state["path"], target["attrs"]["operation"], target["attrs"]["source_inputs"]])
"#.replace("6.4.2", reported).as_str(),
    );
        assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["6.4.2", "opaque-sdk-identity", "unchanged-lock", "Tool", "manifest", ["Tool/Package.resolved", "Tool/Package.swift", "Tool/selection.txt"]]"#.replace("6.4.2", expected)
    );
    }
}

#[test]
fn registered_nested_workspace_qualifies_metadata_input_paths() {
    let source = package_source(
        r#"
def _resolve_swiftc(platform, variant, developer):
    return {"swiftc_path": "/tools/swiftc", "env": {}, "identity": "opaque-sdk"}
def _swiftpm_swift_executable(requested, developer, compiler):
    return "/tools/swift"
def host_command(argv, env = None):
    if argv != ["/tools/swiftc", "--version"]:
        fail("manifest evaluation and native solving must be graph actions")
    return "Apple Swift version 6.4.2 (fixture)"
def _swiftpm_absolute_package_path(ctx, path):
    return "/workspace/Apps/App"
def workspace_root():
    return "/workspace"
graph = _swift_package_workspace_resolver({"label": {"id": "Apps/App/app", "package": "Apps/App"}, "attrs": {}, "files": {"Package.swift": "manifest", "Package@swift-6.swift": "manifest", "Sources/App.swift": "source"}})
result = repr([graph["targets"][0]["attrs"]["source_inputs"], graph["owner_srcs"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["Apps/App/Package.swift", "Apps/App/Package@swift-6.swift", "Apps/App/Sources/App.swift"], ["Package@swift-6.swift"]]"#
    );
}

#[test]
fn only_versioned_manifests_beside_a_package_manifest_are_workspace_sources() {
    let source = package_source(
        r#"
result = repr(_swiftpm_versioned_manifests({
    "Package.swift": "", "Package@swift-6.swift": "", "Package@swift-[.swift": "", "Package@swift-6.2.1.0.swift": "",
    "Fixtures/Package@swift-6.swift": "",
    "Local[fixture]/Package.swift": "", "Local[fixture]/Package@swift-6.2.swift": "",
}))
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["Local[fixture]/Package@swift-6.2.swift", "Package@swift-6.swift"]"#
    );
}

#[test]
fn registered_selections_namespace_their_concrete_compilation_targets() {
    let source = package_source(
        r#"
def walk_workspace_files(path):
    return ["Sources/Library/file.swift"]
pin = {"identity": "library", "root": True, "package_name": "A-B", "path": "/workspace/A", "manifest": {"name": "Library", "products": [{"name": "Library", "targets": ["Library"]}], "targets": [{"name": "Library", "type": "regular"}]}}
selection = {"status": "resolved", "pins": [pin], "traits": {"library": []}, "sources": {_swiftpm_source_key(pin): {"path": "", "local": True}}}
def names(catalog):
    graph = swift_package_workspace_lower({"label": {"id": catalog, "package": ""}, "args": {"attrs": {}, "selection": _json_encode(selection), "root_identity": "library", "catalog": catalog}})
    return {spec["name"]: True for spec in graph["targets"]}
left = names("selection_left")
right = names("selection_right")
result = repr([name for name in left if name in right])
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "[]");
}

#[test]
fn module_alias_plans_ignore_inactive_trait_and_platform_edges() {
    let source = package_source(
        r#"
app = {"identity": "app", "info": {"products": [{"name": "App", "targets": ["App"]}], "targets": [{"name": "App", "type": "regular", "dependencies": [{"product": ["Logging", "logging", {"Logging": "VendorLogging"}, {"traits": ["Feature"], "platformNames": ["ios"]}]}]}]}}
logging = {"identity": "logging", "info": {"products": [{"name": "Logging", "targets": ["Logging"]}], "targets": [{"name": "Logging", "type": "regular"}]}}
disabled = _swiftpm_module_alias_plan([app], resolved_traits = {"app": []}, platform = "ios")
host = _swiftpm_module_alias_plan([app, logging], resolved_traits = {"app": ["Feature"], "logging": []}, platform = "macos")
enabled = _swiftpm_module_alias_plan([app, logging], resolved_traits = {"app": ["Feature"], "logging": []}, platform = "ios")
def prepare(packages):
    for package, module in packages:
        package["path"] = package["identity"]
        package["info"]["targets"][0]["path"] = "."
        source = package["path"] + "/" + module + ".swift"
        package["files"] = [source]
        package["contents"] = {source: ""}
prepare([(app, "App"), (logging, "Logging")])
graph = _xcode_local_swift_package_specs({"label": {"package": ""}, "attr": {}}, [app, logging], "ios", "13.0", "simulator", resolved_traits = {"app": ["Feature"], "logging": []}, module_aliases = enabled, host_module_aliases = host)
names = [spec["attrs"]["module_name"] for spec in graph["specs"] if spec["name"] in ["SwiftPackage_logging_Logging", "SwiftPackage_logging_Logging_MacroHost"]]
result = repr([disabled, host, enabled[("logging", "Logging")]["Logging"], names])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[{}, {}, "VendorLogging", ["VendorLogging", "Logging"]]"#
    );
}

#[test]
fn aliased_package_tests_only_set_attributes_their_kind_declares() {
    let source = package_source(
        r#"
app = {"identity": "app", "path": "app", "files": ["app/AppTests.swift"], "contents": {"app/AppTests.swift": ""}, "info": {"products": [], "targets": [{"name": "AppTests", "type": "test", "path": ".", "dependencies": []}]}}
aliases = {("app", "AppTests"): {"Logging": "VendorLogging"}}
graph = _xcode_local_swift_package_specs({"label": {"package": ""}, "attr": {}}, [app], "ios", "13.0", "simulator", resolved_traits = {"app": []}, module_aliases = aliases, host_module_aliases = {})
tests = [spec for spec in graph["specs"] if spec["kind"] == "apple_test_bundle"][0]
declared = [attribute["name"] for attribute in apple_test_bundle["attrs"]]
result = repr([[name for name in tests["attrs"] if name not in declared], "Logging=VendorLogging" in tests["attrs"]["swift_flags"]])
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "[[], True]");
}

#[test]
fn registered_workspace_lowers_a_url_binary_target_without_native_planning() {
    let source = package_source(
        r#"
def walk_workspace_files(path):
    return ["Package.swift"]
pin = {"identity": "app", "root": True, "package_name": "App", "path": "/workspace", "manifest": {"name": "App", "products": [{"name": "Vendor", "targets": ["Vendor"]}], "targets": [{"name": "Vendor", "type": "binary", "url": "https://example.invalid/Vendor.xcframework.zip", "checksum": "a" * 64}]}}
selection = {"status": "resolved", "pins": [pin], "traits": {"app": []}, "sources": {_swiftpm_source_key(pin): {"path": "", "local": True}}}
graph = swift_package_workspace_lower({"label": {"id": "seed", "package": ""}, "args": {"attrs": {}, "selection": _json_encode(selection), "root_identity": "app", "catalog": "catalog"}})
result = repr([[spec["attrs"]["url"], spec["attrs"]["sha256"]] for spec in graph["targets"] if spec["kind"] == "archive_download"])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        format!(
            r#"[["https://example.invalid/Vendor.xcframework.zip", "{}"]]"#,
            "a".repeat(64)
        )
    );
}

#[test]
fn registered_workspace_identity_is_not_its_manifest_display_name() {
    let source = package_source(
        r#"
manifest = {"name": "Local", "toolsVersion": {"_version": "6.4.0"}, "products": [], "targets": [], "dependencies": [{"fileSystem": [{"identity": "local", "path": "/workspace/App/Packages/Local"}]}]}
state = {"attrs": {}, "absolute_path": "/workspace/App", "path": "", "manifest_producer": "./manifest", "current_tools_version": "6.4.2", "previous_lock": None, "catalog": "catalog", "selection_name": "selection"}
graph = swift_package_workspace_start({"args": state, "label": {"package": ""}, "after": ["./manifest"], "inputs": {"manifest": [{"files": {"manifest.json": _json_encode(manifest)}}]}})
state = graph["deferred"][0]["args"]
solution = _swiftpm_resolve_versions(state["roots"], state["packages"])
result = repr([state["root_identity"], state["packages"][state["root_identity"]][0]["package_name"], solution["status"], solution["requests"][0]["identity"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["app", "Local", "metadata", "local"]"#
    );
}

#[test]
fn registry_metadata_preserves_native_scope_selection_and_release_filtering() {
    let source = format!(
        r#"{}
config = _swiftpm_registry_configuration([{{"version": 1, "registries": {{"[default]": {{"url": "https://global.example"}}, "vendor": {{"url": "https://vendor.example/api"}}}}}}, {{"version": 1, "registries": {{"[default]": {{"url": "https://local.example"}}}}}}])
endpoint = _swiftpm_registry_endpoint(config, "Vendor.Logging")
page = _swiftpm_registry_versions('{{"releases":{{"1.2.0":{{}},"2.0.0":{{"problem":{{"detail":"withdrawn"}}}},"not-a-version":{{}},"1.3.0":{{}}}}}}', endpoint)
manifest = {{"dependencies": [{{"registry": [{{"identity": "vendor.logging", "requirement": {{"range": [{{"lowerBound": "1.0.0", "upperBound": "2.0.0"}}]}}}}]}}], "targets": []}}
edge = _swiftpm_resolution_manifest_edges(manifest, root = True)[0]
result = repr([endpoint, _swiftpm_registry_endpoint(config, "other.lib"), [pin["version"] for pin in page], edge["requirement"].get("kind")])
"#,
        all_prelude_source(),
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["https://vendor.example/api/vendor/logging", "https://local.example/other/lib", ["1.3.0", "1.2.0"], "registry"]"#
    );
}

#[test]
fn registry_requires_metadata_api_version_but_allows_unversioned_archives() {
    for (content_type, allowed) in [("application/json", false), ("application/zip", true)] {
        let source = format!(
            r#"{}
result = repr(_swiftpm_registry_response({{"version": 1, "status": "found", "headers": {{"content-type": ["{content_type}"]}}}}, "{content_type}"))
"#,
            all_prelude_source()
        );
        let result = eval_prelude_source_to_repr(source);
        if allowed {
            assert!(result.is_ok());
        } else {
            assert!(result.unwrap_err().contains("content-version"));
        }
    }
}

#[test]
fn native_swift_locations_share_the_selected_evaluator_environment() {
    for (python, native_swift, usable, xcrun) in [
        ("", "/selected/swift", true, "/selected/xcrun"),
        (
            "/selected/python3",
            "/selected/swift",
            true,
            "/selected/xcrun",
        ),
        (
            "/selected/python3",
            "/selected/swift",
            false,
            "/selected/xcrun",
        ),
        (
            "/selected/python3",
            "/different/swift",
            true,
            "/selected/xcrun",
        ),
        ("/selected/python3", "/selected/swift", true, ""),
    ] {
        let usable = if usable { "True" } else { "False" };
        let source = format!(
            r#"{}
def host_os():
    return "macos"
def host_env_snapshot(name, include_value = False):
    if not include_value or name == "HOME":
        fail("explicit environment must take precedence over analysis environment")
    return {{"state": {{"kind": "absent"}}, "value": None}}
launches = []
def host_which_optional(name):
    return {xcrun:?} if name == "xcrun" else {python:?}
def host_command(argv, env = None, read_only_workspace = False, max_output_bytes = None, cwd = None, check = True):
    if argv == ["/selected/xcrun", "--find", "swift"]:
        if env != {{"HOME": "/evaluator/home"}} or read_only_workspace or max_output_bytes != 4096 or check:
            fail("native interpreter discovery must preserve the selected environment")
        return {native_swift:?}
    if argv == [{python:?}, "-I", "-S", "-c", _SWIFTPM_DARWIN_CAPABILITY]:
        if env != {{"HOME": "/evaluator/home"}} or not read_only_workspace or max_output_bytes != 4096 or check or cwd != private_path("native-observation"):
            fail("optional interpreter must be checked in the same confined environment")
        return "struo-darwin-observer-v1" if {usable} else ""
    expected = [{python:?}, "-I", "-S", "-c", _SWIFTPM_DARWIN_OBSERVATION] if {python:?} and {native_swift:?} == "/selected/swift" and {usable} and {xcrun:?} else ["/selected/swift", "-module-cache-path", private_path("module-cache"), "-e", _SWIFTPM_NATIVE_OBSERVATION]
    if argv != expected or cwd != private_path("native-observation") or not read_only_workspace or max_output_bytes != 2097152 or not check:
        fail("native location probe must be confined and bounded without a SwiftPM command")
    request = json_decode(env["STRUO_SWIFT_NATIVE_OBSERVATION_REQUEST"])
    if env["HOME"] != "/evaluator/home" or request["operation"] != "registry":
        fail("probe and evaluator context differ")
    if "\x00library/org.swift.swiftpm/configuration/registries.json" not in request["library"]["files"] or "\x00home/.swiftpm/configuration/registries.json" not in request["fallback"]["files"]:
        fail("both native configuration layouts must be supplied to the same probe")
    if request["common_files"] != ["/workspace/.swiftpm/configuration/registries.json", "/workspace/.swiftpm/configuration/mirrors.json", "/workspace/.swiftpm/config"]:
        fail("package-local paths must be sent only once")
    if any([path in request[branch]["files"] for branch in ["library", "fallback"] for path in request["common_files"]]):
        fail("package-local paths must not be repeated in branch plans")
    launches.append(None)
    locations = {{"schema": 1, "home": "/foundation/home", "library": "/foundation/library" + str(len(launches)), "cache": None}}
    capture = {{kind: {{path.replace("\x00library", locations["library"]): None for path in request["library"][kind] + (request["common_files"] if kind == "files" else [])}} for kind in ["files", "directories"]}}
    return _json_encode(dict(capture, locations = locations))
context = _swiftpm_native_context("/selected/swift", {{"HOME": "/evaluator/home"}})
config = _swiftpm_registry_configuration_at("/workspace", context)
again = _swiftpm_registry_configuration_at("/workspace", context)
result = repr([context["environment"], config["native_locations"]["home"], [guard["name"] for guard in config["guards"] if guard["kind"] == "environment"], len(launches), [guard["read"]["path"] for guard in config["guards"] if guard["kind"] == "file"], again["native_locations"]["library"]])
"#,
            all_prelude_source()
        );
        assert_eq!(
            eval_prelude_source_to_repr(source).unwrap(),
            r#"[{"HOME": "/evaluator/home"}, "/foundation/home", ["XDG_CONFIG_HOME", "CFFIXED_USER_HOME", "SWIFTPM_MIRROR_CONFIG"], 2, ["foundation/library1/org.swift.swiftpm/configuration/mirrors.json", "foundation/library1/org.swift.swiftpm/configuration/registries.json", "workspace/.swiftpm/config", "workspace/.swiftpm/configuration/mirrors.json", "workspace/.swiftpm/configuration/registries.json", "foundation/library1/org.swift.swiftpm", "foundation/library1/org.swift.swiftpm/security/fingerprints", "foundation/library1/org.swift.swiftpm/security/signing-entities", "foundation/library1/org.swift.swiftpm/security/trusted-root-certs"], "/foundation/library2"]"#
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn native_configuration_directory_order_uses_canonical_unicode() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    for name in ["e\u{301}long", "f", "B", "A\u{30a}foo", "é", "Å"] {
        std::fs::write(root.join(name), "").unwrap();
    }
    let program = eval_prelude_source_to_repr(format!(
        "{}\nresult = _SWIFTPM_DARWIN_OBSERVATION\n",
        include_str!("../../prelude/swift_package_darwin.star")
    ))
    .unwrap();
    let output = std::process::Command::new("/usr/bin/python3")
        .args(["-I", "-S", "-c", &program])
        .env(
            "STRUO_SWIFT_NATIVE_OBSERVATION_REQUEST",
            serde_json::json!({"operation": "inspect", "files": [], "directories": [root]})
                .to_string(),
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let capture: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let names = capture["directories"][root.to_str().unwrap()]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["B", "f", "Å", "A\u{30a}foo", "é", "e\u{301}long"]);
}

#[test]
fn native_swift_configuration_errors_are_not_optional_probe_failures() {
    let source = format!(
        r#"{}
def host_os():
    return "macos"
def host_which_optional(name):
    return "/selected/" + name
def host_command(argv, env = None, read_only_workspace = False, max_output_bytes = None, cwd = None, check = True):
    if argv == ["/selected/xcrun", "--find", "swift"]:
        return "/selected/swift"
    if argv == ["/selected/python3", "-I", "-S", "-c", _SWIFTPM_DARWIN_CAPABILITY]:
        return "struo-darwin-observer-v1"
    if argv != ["/selected/python3", "-I", "-S", "-c", _SWIFTPM_DARWIN_OBSERVATION] or not check:
        fail("configuration errors must not invoke the fallback or become unchecked")
    fail("genuinely invalid native configuration")
result = _swiftpm_native_observation("/selected/swift", {{"HOME": "/evaluator/home"}}, {{"operation": "inspect", "files": [], "directories": []}})
"#,
        all_prelude_source()
    );
    assert!(eval_prelude_source_to_repr(source)
        .unwrap_err()
        .contains("genuinely invalid native configuration"));
}

#[test]
fn native_swift_locations_reject_non_utf8_context_before_execution() {
    let source = format!(
        r#"{}
def host_env_snapshot(name, include_value = False):
    return {{"state": {{"kind": "sha256", "digest": "a" * 64}}, "value": None}}
def host_command(argv, env = None, read_only_workspace = False, max_output_bytes = None):
    fail("non-UTF8 context must fail before executing the probe")
result = repr(_swiftpm_native_context("/selected/swift", {{"HOME": "/evaluator/home"}}))
"#,
        all_prelude_source()
    );
    assert!(eval_prelude_source_to_repr(source)
        .unwrap_err()
        .contains("requires UTF-8 environment variable `XDG_CONFIG_HOME`"));
}

#[test]
fn registry_native_security_capture_uses_xdg_and_macos_roots_without_aliases() {
    for (platform, directory, xdg) in [
        ("linux", "/native/home/.swiftpm", false),
        ("macos", "/native/library/org.swift.swiftpm", false),
        ("linux", "/native/xdg/swiftpm", true),
    ] {
        let xdg = if xdg { "True" } else { "False" };
        let source = format!(
            r#"{}
def host_os():
    return "{platform}"
def host_env(name):
    fail("selection must not infer native locations from the analysis environment")
environment = dict({{"HOME": "/unrelated/evaluator-home"}}, **({{"XDG_CONFIG_HOME": "/aliased/xdg"}} if {xdg} else {{}}))
def _swiftpm_native_observation(swift, environment, request):
    if swift != "/selected/swift" or environment != dict({{"HOME": "/unrelated/evaluator-home"}}, **({{"XDG_CONFIG_HOME": "/aliased/xdg"}} if {xdg} else {{}})):
        fail("configuration capture changed the evaluator context")
    locations = {{"schema": 1, "home": "/native/home", "library": "/native/library" if "{platform}" == "macos" else None, "cache": None, "xdg_config_home": "/native/xdg" if {xdg} else None}}
    combined = request["operation"] == "registry"
    if combined:
        plan = request["library" if locations["library"] else "fallback"]
        request = {{kind: [path.replace("\x00home", locations["home"]).replace("\x00library", locations["library"] or "").replace("\x00xdg", locations["xdg_config_home"] or "") for path in plan[kind] + (request["common_files"] if kind == "files" else [])] for kind in ["files", "directories"]}}
    files = {{path: None for path in request["files"]}}
    for path in request["files"]:
        if path == "{directory}/configuration/registries.json":
            files[path] = {{"contents": '{{"version":1,"registries":{{"[default]":{{"url":"https://registry.example"}}}},"security":{{"default":{{"signing":{{"onUnsigned":"error"}}}}}}}}', "mode": 420}}
        elif path == "{directory}/security/fingerprints/vendor.logging.json":
            files[path] = {{"contents": "native fingerprint", "mode": 420}}
    directories = {{path: None for path in request["directories"]}}
    for path in request["directories"]:
        if path in ["{directory}/security/fingerprints", "{directory}/security/signing-entities"]:
            directories[path] = {{"entries": [{{"name": "vendor.logging.json", "kind": "NSFileTypeRegular"}}], "mode": 493}}
    return {{"files": files, "directories": directories, "locations": locations if combined else None}}
context = {{"swift": "/selected/swift", "environment": environment, "guards": []}}
config = _swiftpm_registry_configuration_at("/workspace", context)
result = repr([_swiftpm_registry_endpoint(config, "vendor.logging"), _swiftpm_registry_signing(config, "vendor.logging", "https://registry.example/vendor/logging")["onUnsigned"], config["fingerprints"], config["signing_entities"]])
"#,
            all_prelude_source()
        );
        assert_eq!(
            eval_prelude_source_to_repr(source).unwrap(),
            r#"["https://registry.example/vendor/logging", "error", {"vendor.logging.json": "native fingerprint"}, ["vendor.logging.json"]]"#
        );
    }
}

#[test]
fn registry_trust_respects_case_insensitive_native_package_overrides() {
    let source = format!(
        r#"{}
config = _swiftpm_registry_configuration([{{"version": 1, "registries": {{"[default]": {{"url": "https://registry.example"}}}}, "security": {{"default": {{"signing": {{"onUnsigned": "error"}}}}, "scopeOverrides": {{"Vendor": {{"signing": {{"onUnsigned": "warn", "trustedRootCertificatesPath": "/scope"}}}}}}, "packageOverrides": {{"Vendor.Logging": {{"signing": {{"onUnsigned": "warn", "trustedRootCertificatesPath": "/package"}}}}}}}}}}])
scope = _swiftpm_registry_signing(config, "vendor.other", "https://registry.example/vendor/other")
package = _swiftpm_registry_signing(config, "vendor.logging", "https://registry.example/vendor/logging")
result = repr([scope["onUnsigned"], scope["trustedRootCertificatesPath"], package["onUnsigned"], package["trustedRootCertificatesPath"]])
"#,
        all_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["error", "/scope", "error", "/package"]"#
    );
}

#[test]
fn registry_release_honors_native_archive_fingerprints() {
    for version in [1, 2] {
        for matches in [true, false] {
            let checksum = if matches { "a" } else { "b" }.repeat(64);
            let source = format!(
                r#"{}
pin = {{"identity": "vendor.logging", "kind": "registry", "version": "1.3.0"}}
release = {{"id": "vendor.logging", "version": "1.3.0", "resources": [{{"name": "source-archive", "type": "application/zip", "checksum": "a" * 64}}]}}
entry = {{"origin": "https://registry.example", "fingerprint": "{checksum}"}}
entry = {{"sourceCode": dict(entry, contentType = {{"sourceCode": {{}}}})}} if {version} == 2 else entry
config = {{"fingerprints": {{"vendor.logging.json": _json_encode({{"version": {version}, "versionFingerprints": {{"1.3.0": {{"registry": entry}}}}}})}}}}
selected = _swiftpm_registry_release(pin, _json_encode(release), {{"onUnsigned": "warn"}}, config)
result = repr(selected["checksum"])
"#,
                all_prelude_source()
            );
            let result = eval_prelude_source_to_repr(source);
            if matches {
                assert_eq!(result.unwrap(), format!("\"{}\"", "a".repeat(64)));
            } else {
                assert!(result.unwrap_err().contains("fingerprint"));
            }
        }
    }
}

#[test]
fn registry_release_requires_matching_identity_checksum_and_supported_trust() {
    for (change, error) in [
        ("", None),
        ("release[\"id\"] = \"other.library\"", Some("identity")),
        ("release[\"version\"] = \"9.0.0\"", Some("version")),
        (
            "release[\"resources\"][0][\"checksum\"] = \"bad\"",
            Some("checksum"),
        ),
        (
            "release[\"resources\"][0][\"signing\"] = {}",
            Some("signature verification"),
        ),
        ("policy[\"onUnsigned\"] = \"error\"", Some("unsigned")),
        (
            "config[\"signing_entities\"] = [\"vendor.logging.json\"]",
            Some("signer history"),
        ),
    ] {
        let source = format!(
            r#"{}
pin = {{"identity": "vendor.logging", "kind": "registry", "version": "1.3.0", "registry_endpoint": "https://registry.example/vendor/logging"}}
release = {{"id": "vendor.logging", "version": "1.3.0", "resources": [{{"name": "source-archive", "type": "application/zip", "checksum": "a" * 64}}]}}
policy = {{"onUnsigned": "warn"}}
config = {{}}
{change}
selected = _swiftpm_registry_release(pin, _json_encode(release), policy, config)
result = repr([selected["checksum"], selected["registry_endpoint"]])
"#,
            all_prelude_source()
        );
        let result = eval_prelude_source_to_repr(source);
        if let Some(error) = error {
            assert!(result.unwrap_err().contains(error));
        } else {
            assert_eq!(
                result.unwrap(),
                format!(
                    r#"["{}", "https://registry.example/vendor/logging"]"#,
                    "a".repeat(64)
                )
            );
        }
    }
}

#[test]
fn registry_resolution_waits_for_pagination_and_validates_before_extracting() {
    let source = format!(
        r#"{}
state = {{"roots": [{{"identity": "vendor.logging", "requirement": {{"kind": "registry", "range": ["1.0.0", "3.0.0"]}}}}], "selection_name": "selection", "tools_version": "6.4.0", "current_tools_version": "6.4.2", "trust_identity": "public", "refresh_identity": "initial", "swift": "/swift", "toolchain_identity": "fixture", "registry_configuration": _swiftpm_registry_configuration([{{"version": 1, "registries": {{"[default]": {{"url": "https://registry.example"}}}}}}])}}
def advance(graph, files, entries = []):
    state = graph["deferred"][0]["args"]
    producer = state["responses"][0]["producer"][2:]
    return swift_package_resolution_round({{"label": {{"package": ""}}, "args": state, "after": ["./" + producer], "inputs": {{producer: [{{"kind": "tree", "output": "out/" + producer, "files": files, "entries": entries}}]}}}})
def response(content_type, link = []):
    return _json_encode({{"version": 1, "status": "found", "headers": {{"content-type": [content_type], "content-version": ["1"], "link": link}}}})
first = swift_package_resolution_round({{"label": {{"package": ""}}, "args": state, "after": [], "inputs": {{}}}})
second = advance(first, {{"body": '{{"releases":{{"1.0.0":{{}}}}}}', "response.json": response("application/json", ['<https://registry.example/vendor/logging?page=2>; rel="next"'])}})
third = advance(second, {{"body": '{{"releases":{{"2.0.0":{{}}}}}}', "response.json": response("application/json")}})
release = {{"id": "vendor.logging", "version": "2.0.0", "resources": [{{"name": "source-archive", "type": "application/zip", "checksum": "b" * 64}}]}}
archive = advance(third, {{"body": _json_encode(release), "response.json": response("application/json")}})
extract = advance(archive, {{"response.json": response("application/zip")}})
tools = advance(extract, {{}}, ["package/Package.swift", "package/Sources/Logging.swift"])
manifest = advance(tools, {{"tools-version.txt": "6.4.0"}})
selected = advance(manifest, {{"manifest.json": _json_encode({{"name": "Logging", "toolsVersion": {{"_version": "6.4.0"}}, "dependencies": [], "products": [], "targets": []}})}})
selection = json_decode(selected["targets"][0]["attrs"]["selection"])
result = repr([second["targets"][0]["attrs"]["location"], third["targets"][0]["attrs"]["location"], archive["targets"][0]["attrs"]["checksum"], extract["targets"][0]["attrs"]["operation"], tools["targets"][0]["attrs"]["source"].endswith("/package"), selection["pins"][0]["version"], json_decode(selection["lock"]["contents"])["pins"][0]["kind"]])
"#,
        all_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        format!(
            r#"["https://registry.example/vendor/logging?page=2", "https://registry.example/vendor/logging/2.0.0", "{}", "registry_extract", True, "2.0.0", "registry"]"#,
            "b".repeat(64)
        )
    );
}

#[test]
fn xcode_package_generated_targets_select_their_deferred_catalog() {
    let source = package_source(
        r#"
def workspace_root():
    return "/repo"
def swift_package_xcode_roots(*args):
    return [{"identity": "local", "requirement": {"unversioned": "/repo/Local"}}]
def _resolve_swiftc(*args):
    return {"swiftc_path": "/swiftc", "identity": "swift", "env": {}}
def _swiftpm_native_context(*args):
    return {"environment": {}}
def _swiftpm_compiler_tools_version(*args):
    return "6.4.0"
def _swiftpm_registry_configuration_at(*args):
    return {}
def host_file_exists(path):
    return False
def _swiftpm_metadata_contents(*args):
    return _json_encode({"sources": {}})
mode = {"discover": False}
def glob(patterns):
    return ["Local/Package.swift"] if mode["discover"] else []
def requests_for(discover):
    mode["discover"] = discover
    native = {"targets": [{"name": "App", "kind": "apple_application"}], "roots": ["App"], "attrs": {}, "package_edges": [{"name": "App", "products": [{"name": "Local"}]}]}
    ctx = {"label": {"id": "App/workspace", "name": "workspace", "package": "App"}, "attr": {}}
    seed = _xcode_package_workspace_seed(ctx, "Project.xcodeproj", [{"objects": {}, "root_project": {}, "project_dir": "", "file_paths": {}}], native)
    requests = seed["deferred"]
    state = requests[-1]["args"]
    requests += _xcode_package_workspace_requests(state)
    requests += xcode_package_workspace_selected({"args": state})["deferred"]
    return {"catalog": state["catalog"], "requests": [request for request in requests if state["catalog"] in request["promises"]]}
result = _json_encode([requests_for(False), requests_for(True)])
"#,
    );
    let results: serde_json::Value =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    let results = results.as_array().unwrap();
    assert_eq!(results.len(), 2);
    for (index, result) in results.iter().enumerate() {
        let catalog = result["catalog"].as_str().unwrap();
        let requests = result["requests"].as_array().unwrap();
        assert_eq!(
            requests
                .iter()
                .map(|request| request["key"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                format!(
                    "{catalog}_{}",
                    if index == 0 {
                        "SelectionReady"
                    } else {
                        "Discover"
                    }
                ),
                format!("{catalog}_SelectionReady"),
                format!("{catalog}_Lower"),
            ]
        );
        for request in requests {
            let expansion = struo_frontend::deferred_graph::DeferredExpansion {
                owner: struo_frontend::TargetLabel {
                    package: "App".into(),
                    name: "workspace".into(),
                    id: "App/workspace".into(),
                },
                request: serde_json::from_value(request.clone()).unwrap(),
            };
            let select = |target: &str| {
                struo_frontend::deferred_graph::selector_anchor([&expansion], target).unwrap()
            };
            assert_eq!(
                select(&format!("App/{catalog}_package_HostProbe")),
                Some(format!("App/{catalog}"))
            );
            assert_eq!(select(&format!("Other/{catalog}_package_HostProbe")), None);
            assert_eq!(select(&format!("App/{catalog}Other_HostProbe")), None);
        }
    }
}

#[test]
fn xcode_discovery_does_not_override_an_unrelated_remote_requirement() {
    let source = package_source(
        r#"
def manifest(name, product):
    return _json_encode({"name": name, "products": [{"name": product, "targets": []}], "targets": [], "dependencies": []})
state = {"catalog": "catalog", "selection_name": "selection", "promises": {}, "current_tools_version": "6.4.2", "wanted": ["Local"], "roots": [{"identity": "logging", "requirement": {"location": "https://example.invalid/logging.git", "exact": "1.0.0"}}], "native": {"package_edges": [{"products": [{"name": "Local"}]}]}, "discoveries": [{"producer": "./local", "identity": "local", "absolute": "/workspace/Local", "path": "Local"}, {"producer": "./logging", "identity": "logging", "absolute": "/workspace/examples/logging", "path": "examples/logging"}]}
state["promises"]["catalog"] = "xcode_package_catalog"
state["build_deps"] = {}
graph = xcode_package_workspace_discovered({"label": {"package": ""}, "args": state, "after": ["./local", "./logging"], "inputs": {"local": [{"files": {"manifest.json": manifest("Local", "Local")}}], "logging": [{"files": {"manifest.json": manifest("Logging", "Other")}}]}})
state = graph["deferred"][0]["args"]
solution = _swiftpm_resolve_versions(state["roots"], state["packages"])
result = repr([solution["status"], solution.get("requests", [{}])[0].get("identity"), sorted(state["packages"])])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["metadata", "logging", ["local"]]"#
    );
}

#[test]
fn xcode_discovery_preserves_the_selected_product_owner() {
    let source = package_source(
        r#"
manifest = _json_encode({"name": "Local", "products": [{"name": "Shared", "targets": []}], "targets": [], "dependencies": []})
state = {"catalog": "catalog", "selection_name": "selection", "promises": {}, "current_tools_version": "6.4.2", "wanted": ["Shared"], "roots": [], "native": {"package_edges": [{"products": [{"name": "Shared"}, {"name": "Shared", "package_identity": "remote"}]}]}, "discoveries": [{"producer": "./local", "identity": "local", "absolute": "/workspace/Local", "path": "Local"}]}
state["promises"]["catalog"] = "xcode_package_catalog"
state["build_deps"] = {}
graph = xcode_package_workspace_discovered({"label": {"package": ""}, "args": state, "after": ["./local"], "inputs": {"local": [{"files": {"manifest.json": manifest}}]}})
result = repr([product.get("package_identity") for product in graph["deferred"][0]["args"]["native"]["package_edges"][0]["products"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["local", "remote"]"#
    );
}

#[test]
fn xcode_discovery_prefers_each_projects_explicit_local_references() {
    let source = package_source(
        r#"
def manifest(name, dependencies = []):
    return _json_encode({"name": name, "products": [{"name": "Shared", "targets": []}], "targets": [], "dependencies": dependencies})
def select(consumer):
    state = {"catalog": "catalog", "selection_name": "selection", "promises": {}, "current_tools_version": "6.4.2", "wanted": ["Shared"], "roots": [{"identity": "chosen", "requirement": {"unversioned": "/workspace/Packages/Chosen"}}, {"identity": "other", "requirement": {"unversioned": "/workspace/Examples/Other"}}], "native": {"package_scopes": {"a": {"local_paths": ["/workspace/Packages/Chosen/."]}, "b": {"local_paths": ["/workspace/Examples/Other"]}}, "package_edges": [{"scope": "a", "products": [{"name": "Shared"}]}, {"scope": "b", "products": [{"name": "Shared"}]}]}, "discoveries": [{"producer": "./chosen", "identity": "chosen", "absolute": "/workspace/Packages/Chosen", "path": "Packages/Chosen"}, {"producer": "./other", "identity": "other", "absolute": "/workspace/Examples/Other", "path": "Examples/Other"}]}
    inputs = {"chosen": [{"files": {"manifest.json": manifest("Chosen")}}], "other": [{"files": {"manifest.json": manifest("Other")}}]}
    if consumer:
        state["discoveries"].append({"producer": "./consumer", "identity": "consumer", "absolute": "/workspace/Examples/Consumer", "path": "Examples/Consumer"})
        inputs["consumer"] = [{"files": {"manifest.json": manifest("Consumer", [{"fileSystem": [{"identity": "other", "path": "/workspace/Examples/Other"}]}])}}]
    state["promises"]["catalog"] = "xcode_package_catalog"
    state["build_deps"] = {}
    graph = xcode_package_workspace_discovered({"label": {"package": ""}, "args": state, "after": [], "inputs": inputs})
    return [edge["products"][0].get("package_identity") for edge in graph["deferred"][0]["args"]["native"]["package_edges"]]
result = repr([select(False), select(True)])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["chosen", "other"], ["chosen", "other"]]"#
    );
}

#[test]
fn local_metadata_normalizes_equivalent_paths_and_accepts_the_workspace_root() {
    let source = package_source(
        r#"
def workspace_root():
    return "/workspace"
def walk_workspace_files(path):
    return [(path + "/" if path else "") + "Package.swift"]
def edge(path):
    return {"identity": "local", "requirement": {"unversioned": path}}
def discover(paths):
    state = {"roots": [edge(path) for path in paths], "selection_name": "selection", "swift": "/swift", "toolchain_identity": "swift-6.4", "tools_version": "6.4.0"}
    first = swift_package_resolution_round({"args": state, "label": {"package": ""}, "after": [], "inputs": {}})
    second = swift_package_resolution_round({"args": first["deferred"][0]["args"], "label": {"package": ""}, "after": [], "inputs": {}})
    return [len(first["deferred"][0]["args"]["packages"]["local"]), second["targets"][0]["attrs"]["source"]]
result = repr([discover(["/workspace/Packages/Local", "/workspace/Packages/Local/."]), discover(["/workspace", "/workspace/."]), _swiftpm_source_key({"path": "/workspace/Packages/Local"}) == _swiftpm_source_key({"path": "/workspace/Packages/Local/."})])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[1, "Packages/Local"], [1, "."], True]"#
    );
}

#[test]
fn swift_package_settled_selection_is_relocatable() {
    let source = package_source(
        r#"
def workspace_root():
    return root[0]
def settle(checkout, dependency):
    root[0] = checkout
    app = {"path": checkout, "root": True, "package_name": "App", "manifest": {"name": "App", "packageKind": {"root": [checkout]}, "dependencies": [{"fileSystem": [{"identity": "library", "path": checkout + "/" + dependency}]}]}}
    library = {"path": checkout + "/" + dependency, "manifest": {"name": "Library", "packageKind": {"fileSystem": [checkout + "/" + dependency]}, "dependencies": [{"sourceControl": [{"identity": "unused", "location": {"local": [checkout + "/Unused"]}}]}]}}
    rejected = {"path": checkout + "/Rejected"}
    sources = {_swiftpm_source_key(app): {"path": "", "local": True}, _swiftpm_source_key(library): {"path": dependency, "local": True}, _swiftpm_source_key(rejected): {"path": "Rejected", "local": True}}
    state = {"roots": [{"identity": "app", "requirement": {"unversioned": checkout}}], "packages": {"app": [app], "library": [library], "rejected": [dict(rejected, available = False)]}, "sources": sources, "selection_name": "selection", "tools_version": "6.4.0"}
    payload = swift_package_resolution_round({"args": state, "label": {"package": ""}, "after": [], "inputs": {}})["targets"][0]["attrs"]["selection"]
    selection = json_decode(payload)
    pins = selection["pins"]
    return (payload, [pin["path"] for pin in pins], [pin["manifest"]["packageKind"] for pin in pins], pins[0]["manifest"]["dependencies"][0]["fileSystem"][0]["path"], pins[1]["manifest"]["dependencies"][0]["sourceControl"][0]["location"]["local"], [package["path"] for package in _swiftpm_selected_package_infos(selection, selection["sources"], "Fixture")], len(selection["sources"]))
root = [""]
left = settle("/first/App", "A/Library")
right = settle("/elsewhere/App", "A/Library")
other = settle("/elsewhere/App", "B/Library")
result = repr([left[0] == right[0], right[0] != other[0], left[1:], other[1:]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[True, True, ([".", "A/Library"], [{"root": ["."]}, {"fileSystem": ["A/Library"]}], "A/Library", ["Unused"], ["", "A/Library"], 2), ([".", "B/Library"], [{"root": ["."]}, {"fileSystem": ["B/Library"]}], "B/Library", ["Unused"], ["", "B/Library"], 2)]"#
    );
}

#[test]
fn registered_lowering_owns_sibling_local_targets_and_their_selected_traits() {
    let source = package_source(
        r#"
def workspace_root():
    return "/workspace"
def walk_workspace_files(path):
    return [path + "/Sources/" + ("App" if path == "Apps/App" else "Local") + "/file.swift"]
app = {"identity": "app", "root": True, "package_name": "App", "path": "/workspace/Apps/App", "manifest": {"name": "App", "products": [{"name": "App", "targets": ["App"]}], "dependencies": [{"fileSystem": [{"identity": "local", "path": "/workspace/Packages/Local"}]}], "targets": [{"name": "App", "type": "regular", "dependencies": [{"product": ["Local", "local", None, None]}]}]}}
local = {"identity": "local", "path": "/workspace/Packages/Local", "manifest": {"name": "Local", "products": [{"name": "Local", "targets": ["Local"]}], "targets": [{"name": "Local", "type": "regular"}]}}
selection = {"status": "resolved", "pins": [app, local], "traits": {"app": [], "local": ["Extra"]}, "sources": {_swiftpm_source_key(app): {"path": "Apps/App", "local": True}, _swiftpm_source_key(local): {"path": "Packages/Local", "local": True}}}
graph = swift_package_workspace_lower({"label": {"id": "Apps/App/seed", "package": "Apps/App"}, "args": {"attrs": {}, "selection": _json_encode(selection), "root_identity": "app", "catalog": "catalog"}})
name = swift_package_selected_target_name("local", "Local", "catalog")
specs = {spec["name"]: spec for spec in graph["targets"]}
result = repr([specs["catalog_App_App"]["deps"], specs[name]["srcs"], "Extra" in specs[name]["attrs"]["defines"]])
"#,
    );
    let actual = eval_prelude_source_to_repr(source).unwrap();
    assert!(actual.contains("[[\"./catalog_local_Local_"), "{actual}");
    assert!(
        actual.ends_with("[\"../../Packages/Local/Sources/Local/file.swift\"], True]"),
        "{actual}"
    );
}

#[test]
fn native_package_roots_skip_plugins_and_unsupported_implicit_executables() {
    let source = package_source(
        r#"
def walk_workspace_files(path):
    return []
def _xcode_local_swift_package_specs(ctx, packages, platform, minimum_os, variant, **kwargs):
    return {"specs": [
        {"name": "catalog_Root_SwiftTool", "kind": "apple_application", "srcs": ["main.swift"], "attrs": {}},
        {"name": "catalog_Root_CTool", "kind": "apple_application", "srcs": ["main.c"], "attrs": {}},
    ], "products": {"Root\x1fPlugin": "Plugin", "Root\x1fLibrary": "Library"}}
manifest = {"name": "Root", "products": [
    {"name": "Plugin", "type": {"plugin": None}, "targets": ["Plugin"]},
    {"name": "Library", "type": {"library": ["automatic"]}, "targets": ["Library"]},
], "targets": [
    {"name": "Plugin", "type": "plugin"},
    {"name": "Library", "type": "regular"},
    {"name": "SwiftTool", "type": "executable"},
    {"name": "CTool", "type": "executable"},
]}
pin = {"identity": "Root", "root": True, "package_name": "Root", "path": "/workspace", "manifest": manifest}
selection = {"status": "resolved", "pins": [pin], "traits": {"root": []}, "sources": {_swiftpm_source_key(pin): {"path": "", "local": True}}}
graph = swift_package_workspace_lower({"label": {"id": "root", "package": ""}, "args": {"attrs": {}, "selection": _json_encode(selection), "root_identity": "Root", "catalog": "catalog"}})
result = repr(graph["targets"][-1]["deps"])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["./catalog_Root_SwiftTool", "./Library"]"#
    );
}

#[test]
fn swift_package_implicit_executable_yields_to_a_synthesized_test_product() {
    let source = package_source(
        r#"
def walk_workspace_files(path):
    return ["packages/renamed/Fixtures/fixture.txt"]
def _xcode_local_swift_package_specs(ctx, packages, platform, minimum_os, variant, **kwargs):
    specs = [
        {"name": "catalog_renamed_DisplayPackageTests", "kind": "apple_application", "srcs": ["main.swift"], "attrs": {}},
        {"name": "catalog_renamed_renamedPackageTests", "kind": "apple_application", "srcs": ["main.swift"], "attrs": {}},
    ]
    if packages[0]["info"]["targets"][-1].get("has_sources"):
        specs.append({"name": "catalog_renamed_Checks", "kind": "apple_test_bundle", "srcs": ["Checks.swift"], "attrs": {}})
    return {"specs": specs, "products": {}}
def lower(has_sources, tools_version = "6.0", resources = []):
    manifest = {"name": "Display", "products": [], "targets": [
        {"name": "DisplayPackageTests", "type": "executable"},
        {"name": "renamedPackageTests", "type": "executable"},
        {"name": "Checks", "type": "test", "has_sources": has_sources, "path": "Checks", "resources": resources},
    ], "toolsVersion": {"_version": tools_version}}
    pin = {"identity": "renamed", "root": True, "package_name": "renamed", "path": "/workspace/packages/renamed", "manifest": manifest}
    selection = {"status": "resolved", "pins": [pin], "traits": {"renamed": []}, "sources": {_swiftpm_source_key(pin): {"path": "packages/renamed", "local": True}}}
    graph = swift_package_workspace_lower({"label": {"id": "packages/renamed/swift_package", "package": "packages/renamed"}, "args": {"attrs": {}, "selection": _json_encode(selection), "root_identity": "renamed", "catalog": "catalog"}})
    return graph["targets"][-1]["deps"]
copy = [{"path": "../Fixtures", "rule": {"copy": {}}}]
result = repr([lower(True), lower(False), lower(False, "5.9", copy), lower(False, "6.0", copy)])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["./catalog_renamed_renamedPackageTests"], ["./catalog_renamed_DisplayPackageTests", "./catalog_renamed_renamedPackageTests"], ["./catalog_renamed_DisplayPackageTests", "./catalog_renamed_renamedPackageTests"], ["./catalog_renamed_renamedPackageTests"]]"#
    );
}

#[test]
fn nested_package_source_membership_is_observed_for_graph_reuse() {
    use struo_frontend::analysis::{AnalysisEngine, CommandPolicy, UnchangedWorkspace};

    let workspace = TempDir::new().unwrap();
    let sources = workspace.path().join("Dependencies/Local/Sources/Local");
    std::fs::create_dir_all(&sources).unwrap();
    std::fs::write(sources.join("First.swift"), "public let first = 1").unwrap();
    let source = package_source(
        r#"result = repr(_xcode_swift_package_target_sources("Dependencies/Local", {"name": "Local", "type": "regular"}))"#,
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(
        result.unwrap(),
        r#"["Dependencies/Local/Sources/Local/First.swift"]"#
    );
    let observations_hold = || {
        AnalysisEngine::new().unwrap().observations_hold(
            workspace.path(),
            &store.observations,
            CommandPolicy::TrustDeclaredInputs,
            &UnchangedWorkspace::Unknown,
        )
    };
    assert!(observations_hold());
    std::fs::write(sources.join("Second.swift"), "public let second = 2").unwrap();
    assert!(!observations_hold());
}

#[test]
fn product_dependencies_expand_all_modules_even_when_a_target_has_the_same_name() {
    let source = package_source(
        r#"
targets = {"network\x1fNIO": "NIO", "network\x1fNIOCore": "Core"}
products = {"network\x1fNIO": ["NIO", "Core"], "NIO": "Unrelated"}
result = repr([
    _xcode_swift_package_dependencies({"dependencies": [{"product": ["NIO", "network"]}]}, "app", targets, products, "macos"),
    _xcode_swift_package_dependencies({"dependencies": [{"target": ["NIO"]}]}, "network", targets, products, "macos"),
    _xcode_swift_package_dependencies({"dependencies": [{"product": ["NIO", "missing"]}]}, "app", targets, products, "macos"),
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["./NIO", "./Core"], ["./NIO"], []]"#
    );
}

#[test]
fn local_package_closure_is_deduplicated_and_ignores_nested_lockfiles() {
    let source = package_source(
        r#"
def workspace_root():
    return "/workspace"
def host_file_exists(path):
    return path.endswith("/Package.swift")
def _xcode_package_resolved_pins_at(path):
    fail("nested lockfiles are not the root dependency resolution")
def _xcode_swift_package_info(ctx, path, identity = "", cache = None):
    return {"identity": identity, "path": path, "info": {"dependencies": [
        {"fileSystem": [{"identity": "shared", "path": "/workspace/shared"}]},
    ] if identity == "left" or identity == "right" else []}}
result = repr([package["identity"] for package in _xcode_expand_swift_package_infos({}, [{
    "identity": "root", "path": "", "info": {"dependencies": [
        {"fileSystem": [{"identity": "left", "path": "/workspace/left"}]},
        {"fileSystem": [{"identity": "right", "path": "/workspace/right"}]},
    ]},
}], follow_resolved = False)])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["root", "left", "right", "shared"]"#
    );
}

#[test]
fn swift_package_resolution_backtracks_without_leaking_rejected_dependencies() {
    let source = package_source(
        r#"
def edge(identity, lower, upper):
    return {"identity": identity, "requirement": {"range": [lower, upper]}}
def candidate(version, dependencies = []):
    return {"version": version, "revision": version, "dependencies": dependencies}
roots = [edge("a", "1.0.0", "3.0.0"), edge("b", "1.0.0", "3.0.0")]
packages = {
    "a": [candidate("2.0.0", [edge("c", "2.0.0", "3.0.0"), edge("e", "1.0.0", "2.0.0")]), candidate("1.0.0", [edge("d", "1.0.0", "2.0.0")])],
    "b": [candidate("2.0.0", [edge("c", "1.0.0", "2.0.0")]), candidate("1.0.0", [edge("c", "1.0.0", "2.0.0")])],
    "c": [candidate("2.0.0"), candidate("1.0.0")],
    "d": [candidate("1.0.0")],
    "e": [candidate("1.0.0")],
}
solution = _swiftpm_resolve_versions(roots, packages)
locked = _swiftpm_resolve_versions([edge("a", "1.0.0", "3.0.0")], packages, pins = [{"identity": "a", "version": "1.0.0", "revision": "1.0.0"}])
impossible = _swiftpm_resolve_versions([edge("b", "3.0.0", "4.0.0")], packages)
limited = _swiftpm_resolve_versions(roots, packages, max_decisions = 1)
result = repr([
    solution["status"], [[pin["identity"], pin["version"]] for pin in solution["pins"]],
    [[pin["identity"], pin["version"]] for pin in locked["pins"]],
    impossible["status"], impossible["conflict"]["identity"], limited["status"],
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["resolved", [["a", "1.0.0"], ["b", "2.0.0"], ["c", "1.0.0"], ["d", "1.0.0"]], [["a", "1.0.0"], ["d", "1.0.0"]], "conflict", "b", "limit"]"#
    );
}

#[test]
fn swift_package_resolution_prefers_available_locked_versions_before_package_choice() {
    let source = package_source(
        r#"
def edge(identity, lower, upper):
    return {"identity": identity, "requirement": {"range": [lower, upper]}}
def candidate(version, dependencies = [], revision = "new"):
    return {"version": version, "revision": revision, "dependencies": dependencies}
roots = [edge("a", "1.0.0", "3.0.0"), edge("b", "1.0.0", "3.0.0")]
packages = {
    "a": [candidate("2.0.0", [edge("c", "2.0.0", "3.0.0")]), candidate("1.0.0", [edge("c", "1.0.0", "2.0.0")])],
    "b": [candidate("2.0.0", [edge("c", "1.0.0", "2.0.0")]), candidate("1.1.0", [edge("c", "2.0.0", "3.0.0")]), candidate("1.0.0", [edge("c", "2.0.0", "3.0.0")])],
    "c": [candidate("1.0.0"), candidate("2.0.0")],
}
pin = {"identity": "b", "version": "2.0.0", "revision": "old"}
def solve():
    results = []
    for lock in [[], [pin]]:
        solution = _swiftpm_resolve_versions(roots, packages, pins = lock)
        reordered = _swiftpm_resolve_versions(roots[::-1], {identity: packages[identity][::-1] for identity in sorted(packages)[::-1]}, pins = lock)
        results.append([[entry["identity"], entry["version"]] for entry in solution["pins"]])
        results.append(solution == reordered)
    return results
removed = _swiftpm_resolve_versions([edge("b", "1.0.0", "3.0.0")], {"b": [candidate("1.0.0"), dict(candidate("2.0.0"), available = False)]}, pins = [pin])
result = repr([solve(), removed["pins"][0]["version"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[[["a", "2.0.0"], ["b", "1.1.0"], ["c", "2.0.0"]], True, [["a", "1.0.0"], ["b", "2.0.0"], ["c", "1.0.0"]], True], "1.0.0"]"#
    );
}

#[test]
fn swift_package_resolution_applies_overrides_without_accepting_invalid_version_edges() {
    let source = package_source(
        r#"
def edge(identity, requirement):
    return {"identity": identity, "requirement": requirement}
branch = {"branch": "main", "revision": "a" * 40, "dependencies": []}
packages = {
    "a": [
        {"version": "2.0.0", "dependencies": [edge("b", {"branch": "main"})]},
        {"version": "1.0.0", "dependencies": [edge("b", {"range": ["1.0.0", "2.0.0"]})]},
    ],
    "b": [branch],
}
roots = [edge("a", {"range": ["1.0.0", "3.0.0"]}), edge("b", {"branch": "main"})]
solution = _swiftpm_resolve_versions(roots, packages)
conflicting = _swiftpm_resolve_versions([
    edge("b", {"branch": "main"}), edge("b", {"revision": "a" * 40}),
], packages)
local = _swiftpm_resolve_versions([
    edge("a", {"exact": "1.0.0"}), edge("b", {"unversioned": "/local/b"}),
], dict(packages, b = [{"path": "/local/b", "dependencies": []}]))
result = repr([
    solution["status"], [[pin["identity"], pin.get("version"), pin.get("branch")] for pin in solution["pins"]],
    conflicting["status"], local["status"], local["pins"][1]["path"],
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["resolved", [["a", "1.0.0", None], ["b", None, "main"]], "conflict", "resolved", "/local/b"]"#
    );
}

#[test]
fn swift_package_resolution_orders_equal_precedence_versions_deterministically() {
    let source = package_source(
        r#"
roots = [{"identity": "a", "requirement": {"range": ["1.0.0", "2.0.0"]}}]
candidates = [{"version": version, "revision": "same", "dependencies": []} for version in ["1.0.0+aaa", "1.0.0+bbb"]]
result = repr([_swiftpm_resolve_versions(roots, {"a": versions})["pins"][0]["version"] for versions in [candidates, candidates[::-1]]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["1.0.0+bbb", "1.0.0+bbb"]"#
    );
}

#[test]
fn swift_package_resolution_expands_overrides_before_rejecting_version_domains() {
    let source = package_source(
        r#"
def edge(identity, requirement):
    return {"identity": identity, "requirement": requirement}
roots = [edge("b", {"range": ["1.0.0", "2.0.0"]}), edge("z", {"unversioned": "/z"})]
packages = {
    "b": [{"path": "/b", "dependencies": []}],
    "z": [{"path": "/z", "dependencies": [edge("b", {"unversioned": "/b"})]}],
}
solution = _swiftpm_resolve_versions(roots, packages)
result = repr([solution["status"], [[pin["identity"], pin["path"]] for pin in solution.get("pins") or []]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["resolved", [["b", "/b"], ["z", "/z"]]]"#
    );
}

#[test]
fn swift_package_resolution_manifest_edges_follow_native_products_tests_and_aliases() {
    let source = package_source(
        r#"
def declaration(identity, alias = None):
    return {"sourceControl": [{"identity": identity, "nameForTargetDependencyResolutionOnly": alias, "requirement": {"range": [{"lowerBound": "1.0.0", "upperBound": "2.0.0"}]}}]}
manifest = {
    "toolsVersion": {"_version": "6.4.0"},
    "dependencies": [declaration(name, {"b": "Alias", "alias_guarded": "GuardAlias"}.get(name)) for name in ["alias_guarded", "b", "c", "d", "guarded", "unused"]],
    "traits": [{"name": "Feature"}],
    "products": [{"name": "First", "targets": ["First"]}, {"name": "Second", "targets": ["Second"]}],
    "targets": [
        {"name": "First", "dependencies": [{"target": ["Shared", None]}]},
        {"name": "Shared", "dependencies": [{"product": ["BProduct", "Alias", {"B": "RenamedB"}, None]}, {"product": ["Guard", "guarded", None, {"traits": ["Feature"]}]}, {"product": ["AliasGuard", "GuardAlias", None, {"traits": ["Feature"]}]}]},
        {"name": "Second", "dependencies": [{"byName": ["c", {"platformNames": ["ios"]}]}]},
        {"name": "Tests", "type": "test", "dependencies": [{"product": ["D", "d", None, None]}]},
    ],
}
result = repr([
    [edge["identity"] for edge in _swiftpm_resolution_manifest_edges(manifest)],
    [edge["identity"] for edge in _swiftpm_resolution_manifest_edges(manifest, enabled_traits = ["Feature"])],
    [edge["identity"] for edge in _swiftpm_resolution_manifest_edges(manifest, root = True)],
    [edge["identity"] for edge in _swiftpm_resolution_manifest_edges(manifest, root = True, enabled_traits = ["Feature"])],
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["b", "c"], ["alias_guarded", "b", "c", "guarded"], ["alias_guarded", "b", "c", "d", "unused"], ["alias_guarded", "b", "c", "d", "guarded", "unused"]]"#
    );
}

#[test]
fn swift_package_resolution_revisits_traits_from_late_unused_declarations() {
    let source = package_source(
        r#"
def declaration(identity, traits = None, version = "1.0.0"):
    entry = {"identity": identity, "requirement": {"exact": [version]}}
    if traits != None:
        entry["traits"] = traits
    return {"sourceControl": [entry]}
def product(identity, condition = None):
    return {"product": [identity, identity, None, condition]}
def candidate(manifest):
    return {"version": "1.0.0", "manifest": manifest}
packages = {
    "a": [candidate({"dependencies": [declaration("b", [])], "products": [{"name": "A", "targets": ["A"]}], "targets": [{"name": "A", "dependencies": [product("b")]}]})],
    "b": [candidate({
        "traits": [{"name": "default", "enabledTraits": ["Core"]}, {"name": "Core"}, {"name": "Extra", "enabledTraits": ["Nested"]}, {"name": "Nested"}],
        "dependencies": [declaration("c"), declaration("d")],
        "products": [{"name": "B", "targets": ["B"]}],
        "targets": [{"name": "B", "dependencies": [product("c", {"traits": ["Nested"]}), product("d", {"traits": ["Core"]})]}],
    })],
    "z": [candidate({
        "traits": [{"name": "default", "enabledTraits": ["Enable"]}, {"name": "Enable"}],
        "dependencies": [declaration("b", [{"name": "default"}, {"name": "Extra", "condition": {"traits": ["Enable"]}}], version = "9.0.0")],
        "products": [{"name": "Z", "targets": ["Z"]}], "targets": [{"name": "Z"}],
    })],
    "c": [{"version": "1.0.0", "dependencies": []}],
    "d": [{"version": "1.0.0", "dependencies": []}],
}
roots = [{"identity": identity, "requirement": {"exact": "1.0.0"}} for identity in ["a", "z"]]
solution = _swiftpm_resolve_versions(roots, packages)
alternative = dict(packages,
    z = [dict(packages["z"][0], version = "2.0.0"), candidate({"products": [{"name": "Z", "targets": ["Z"]}], "targets": [{"name": "Z"}]})],
    c = [{"version": "1.0.0", "dependencies": []}, {"version": "2.0.0", "dependencies": []}],
)
backtracked = _swiftpm_resolve_versions([
    roots[0], {"identity": "z", "requirement": {"range": ["1.0.0", "3.0.0"]}}, {"identity": "c", "requirement": {"exact": "2.0.0"}},
], alternative)
result = repr([
    solution["status"], [pin["identity"] for pin in solution.get("pins") or []], solution.get("traits", {}).get("b"),
    [[pin["identity"], pin["version"]] for pin in backtracked["pins"]], backtracked["traits"]["b"],
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["resolved", ["a", "b", "c", "d", "z"], ["Core", "Extra", "Nested"], [["a", "1.0.0"], ["b", "1.0.0"], ["c", "2.0.0"], ["z", "1.0.0"]], []]"#
    );
}

#[test]
fn swift_package_resolution_does_not_request_a_stale_sibling_manifest() {
    let source = package_source(
        r#"
def edge(name):
    return {"identity": name, "requirement": {"range": ["1.0.0", "3.0.0"]}}
def candidate(name):
    return {"kind": "remoteSourceControl", "location": "https://example.org/" + name, "revision": name * 40, "version": "2.0.0"}
roots = [edge(name) for name in ["c", "b", "a", "d"]]
packages = {name: [candidate(name)] for name in ["a", "b", "c", "d"]}
pins = [dict(candidate(name), identity = name) for name in ["a", "b", "c"]]
packages["c"] = [dict(candidate("c"), revision = "e" * 40)]
batch = _swiftpm_resolve_versions(roots, packages, pins = pins)
exact = _swiftpm_resolve_versions([edge("a"), {"identity": "b", "requirement": {"exact": "2.0.0"}}], packages, pins = pins)
packages["a"] = [dict(candidate("a"), dependencies = [{"identity": "b", "requirement": {"exact": "1.0.0"}}])]
packages["b"] = [candidate("b"), dict(candidate("b"), version = "1.0.0", revision = "f" * 40)]
next = _swiftpm_resolve_versions(roots, packages, pins = pins)
result = repr([[(r["kind"], r["identity"]) for r in batch["requests"]], next["requests"][0]["identity"], next["requests"][0]["pin"]["version"], [r["identity"] for r in exact["requests"]]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[("manifest", "a")], "b", "1.0.0", ["a", "b"]]"#
    );
}

#[test]
fn swift_package_locked_probes_preserve_serial_selection_on_stale_pins() {
    let source = package_source(
        r#"
def candidate(name, version = "2.0.0"):
    return {"kind": "remoteSourceControl", "location": "https://example.org/" + name, "revision": name * 40, "version": version}
roots = [{"identity": name, "requirement": {"range": ["1.0.0", "3.0.0"]}} for name in ["a", "b", "c"]]
pins = [dict(candidate(name), identity = name) for name in ["a", "b", "c"]]
packages = {"a": [candidate("a")], "b": [candidate("b"), dict(candidate("b", "1.0.0"), revision = "d" * 40)], "c": [dict(candidate("c"), revision = "f" * 40)]}
state = {"root_identity": "root", "selection_name": "pick", "roots": roots, "pins": pins, "packages": packages, "swift": "/swift", "toolchain_identity": "fixture", "tools_version": "5.9.0", "current_tools_version": "6.4.2"}
batch = swift_package_resolution_round({"args": state, "after": []})["deferred"][0]
retry = swift_package_resolution_fallback({"args": batch["args"], "after": []})["deferred"][0]
def names(request):
    return [response["request"]["identity"] for response in request["args"]["responses"]]
def check_exact_retry():
    exact = dict(state, root_identity = "", roots = [roots[0], {"identity": "b", "requirement": {"exact": "2.0.0"}}])
    combined = swift_package_resolution_round({"args": exact, "after": []})["deferred"][0]
    if names(combined) != ["a", "b"] or combined.get("fallback") != "swift_package_resolution_fallback":
        fail("even exact siblings can exceed the combined tree limit")
    single = swift_package_resolution_fallback({"args": combined["args"], "after": []})["deferred"][0]
    if names(single) != ["a"] or single.get("fallback"):
        fail("retry must not repeat an oversized batch")
check_exact_retry()
def solve(step, newer = False, large = None, later = None):
    probe = None
    revisited = False
    for _ in range(16):
        if later and names(step) == ["c", "z"] and step["args"]["responses"][0]["request"]["kind"] == "manifest":
            if not probe or step["args"]["responses"][1]["producer"] != probe or not step.get("fallback"):
                fail("the later batch must read the completed Z probe")
            revisited = True
            if later == "fail":
                step = swift_package_resolution_fallback({"args": step["args"], "after": []})["deferred"][0]
        inputs = {}
        for response in step["args"]["responses"]:
            request = response["request"]
            name = request["identity"]
            producer = response["producer"][2:]
            sibling = large or "b"
            dep = {"sourceControl": [{"identity": sibling, "location": {"remote": [candidate(sibling)["location"]]}, "requirement": {"exact": ["1.0.0"]}}]}
            manifest = {"name": name, "toolsVersion": {"_version": "5.1.0"}, "dependencies": [dep] if name == "a" else [], "products": [], "targets": []}
            if later and name == "z" and names(step) == ["a", "z"] and request["kind"] == "manifest":
                probe = response["producer"]
            if later and name == "b":
                manifest["dependencies"] = [{"sourceControl": [{"identity": "c", "location": {"remote": [candidate("c")["location"]]}, "requirement": {"exact": ["2.0.0"]}}]}]
            if large and request["kind"] == "manifest" and name in [large, "b"]:
                count = 90000 if name == large and request["pin"]["version"] == "2.0.0" else 50000
                manifest["targets"] = [{"name": "B", "type": "regular", "exclude": [str(i) for i in range(count)]}]
            tools = "7.0.0" if newer and request["pin"]["revision"] == "b" * 40 else "5.1.0"
            inputs[producer] = [{"kind": "tree", "output": "out/" + producer, "files": {"tools-version.txt": tools, "manifest.json": _json_encode(manifest)}}]
        result = swift_package_resolution_round({"args": step["args"], "label": {"package": ""}, "after": sorted(inputs), "inputs": inputs})
        if not result.get("deferred"):
            if later and not revisited:
                fail("expected a later batch after B introduced C")
            return json_decode(result["targets"][0]["attrs"]["selection"])
        step = result["deferred"][0]
        if large and names(step) == ["c"]:
            return step["args"]
        for target in result["targets"]:
            attrs = target["attrs"]
            if attrs["operation"] == "manifest" and bool(attrs.get("speculative")) != bool(step.get("fallback")):
                fail("only speculative manifests may time out and retry serially")
    fail("resolution did not converge")
parallel = solve(batch)
def check_later_batch():
    args = dict(state, roots = [roots[0], dict(roots[0], identity = "z")], pins = [pins[0], pins[2], dict(candidate("z"), identity = "z")], packages = dict(packages, c = [candidate("c")], z = [candidate("z")]))
    first = swift_package_resolution_round({"args": args, "after": []})["deferred"][0]
    selected = solve(first, later = "success")
    if [pin["identity"] for pin in selected["pins"]] != ["a", "b", "c", "z"] or solve(first, later = "fail") != selected:
        fail("retrying C must retain Z and produce the same selection")
check_later_batch()
def resolve_lock(previous):
    root = {"name": "Root", "dependencies": [], "products": [], "targets": [], "toolsVersion": {"_version": "5.9.0"}}
    args = dict(state, previous_lock = previous, manifest_producer = "manifest", path = "", absolute_path = "/root", catalog = "root", attrs = {})
    loaded = swift_package_workspace_start({"args": args, "after": ["manifest"], "inputs": {"manifest": [{"files": {"manifest.json": _json_encode(root)}}]}})
    parsed = loaded["deferred"][0]["args"]
    available = dict(packages, c = packages["c"] + [dict(candidate("c", "1.5.0"), revision = "e" * 40)])
    step = swift_package_resolution_round({"args": dict(state, packages = available, pins = parsed["pins"], previous_lock = previous), "after": []})["deferred"][0]
    return [[pin["identity"], pin["version"]] for pin in solve(step)["pins"]]
partial = _json_encode({"version": 2, "pins": [{"identity": "c", "location": candidate("c")["location"], "kind": "remoteSourceControl", "state": {"revision": "e" * 40, "version": "1.5.0"}}]})
result = repr([batch["fallback"], names(batch), names(retry), retry.get("fallback"), parallel == solve(retry) and parallel == solve(batch, True), parallel["pins"][1]["version"], resolve_lock(None), resolve_lock(partial)])
result += "\n" + _json_encode(solve(batch, large = "b"))
intervening = dict(state, roots = roots + [dict(roots[0], identity = "z")], pins = [pins[0], dict(candidate("z"), identity = "z")], packages = dict(packages, b = [candidate("b")], z = [candidate("z"), dict(candidate("z", "1.0.0"), revision = "d" * 40)]))
step = swift_package_resolution_round({"args": intervening, "after": []})["deferred"][0]
result += "\n" + repr(names(step))
result += "\n" + _json_encode(solve(step, large = "z"))
"#,
    );
    let result = eval_prelude_source_to_repr(source).unwrap();
    let (selection, args) = result.split_once('\n').unwrap();
    let [direct, batch, intervening]: [&str; 3] =
        args.lines().collect::<Vec<_>>().try_into().unwrap();
    assert_eq!(batch, r#"["a", "z"]"#);
    for round in [direct, intervening] {
        let args: struo_frontend::deferred_graph::DeferredArgs =
            serde_json::from_str(round).unwrap();
        args.argument_bytes().unwrap();
    }
    assert_eq!(
        selection,
        r#"["swift_package_resolution_fallback", ["a", "b"], ["a"], None, True, "1.0.0", [["a", "2.0.0"], ["b", "1.0.0"], ["c", "2.0.0"]], [["a", "2.0.0"], ["b", "1.0.0"], ["c", "1.5.0"]]]"#
    );
}

#[test]
fn swift_package_resolution_requests_metadata_before_releasing_a_solution() {
    let source = package_source(
        r#"
root = {"identity": "lib", "requirement": {"range": ["1.0.0", "3.0.0"]}}
missing_versions = _swiftpm_resolve_versions([root], {})
pin = {"identity": "lib", "version": "2.0.0", "revision": "a" * 40}
missing_manifest = _swiftpm_resolve_versions([root], {"lib": [pin]})
available = dict(pin)
available["dependencies"] = []
complete = _swiftpm_resolve_versions([root], {"lib": [available]})
result = repr([
    missing_versions["status"], missing_versions["requests"][0]["kind"], missing_versions["requests"][0]["identity"],
    missing_manifest["status"], missing_manifest["requests"][0]["kind"], missing_manifest["requests"][0]["pin"]["revision"],
    complete["status"], complete["pins"][0]["version"],
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["metadata", "versions", "lib", "metadata", "manifest", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "resolved", "2.0.0"]"#
    );
}

#[test]
fn swift_package_lock_writer_preserves_accepted_bytes_and_explicitly_deletes_empty_locks() {
    let source = package_source(
        r#"
previous = '{"version":3,"originHash":"old","extra":true,"pins":[{"identity":"lib","kind":"remoteSourceControl","location":"https://example.org/Lib.git","state":{"revision":"' + "a" * 40 + '","version":"1.0.0"}}]}\n'
pin = {"identity": "lib", "kind": "remoteSourceControl", "location": "https://example.org/lib", "revision": "a" * 40, "version": "1.0.0"}
unchanged = _swiftpm_lock_update([pin], previous = previous, origin_hash = "new")
removed = _swiftpm_lock_update([{ "identity": "local", "path": "/workspace/local"}], previous = previous)
absent = _swiftpm_lock_update([])
result = repr([unchanged["state"], unchanged["contents"] == previous, removed, absent])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["file", True, {"state": "absent"}, {"state": "absent"}]"#
    );
}

#[test]
fn swift_package_lock_writer_updates_native_states_without_losing_provenance() {
    let source = package_source(
        r#"
previous = _json_encode({"version": 3, "originHash": "old", "future": {"enabled": True}, "pins": [
    {"identity": "z", "kind": "remoteSourceControl", "location": "https://example.org/Z.git", "originalLocation": "https://original.org/z", "future": 17, "state": {"version": "1.0.0", "revision": "a" * 40, "extra": "kept"}},
]})
pins = [
    {"identity": "z", "kind": "remoteSourceControl", "location": "https://mirror.org/z", "lock_location": "https://example.org/Z.git", "branch": "release", "revision": "b" * 40},
    {"identity": "scope.a", "kind": "registry", "version": "2.1.0", "location": ""},
]
update = _swiftpm_lock_update(pins, previous = previous, origin_hash = "new")
document = json_decode(update["contents"])
result = repr([
    document["version"], document["originHash"], document["future"],
    document["pins"],
    update["contents"] == _swiftpm_lock_update(pins[::-1], previous = previous, origin_hash = "new")["contents"],
    update["contents"].endswith("\n"),
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[3, "new", {"enabled": True}, [{"identity": "scope.a", "kind": "registry", "location": "", "state": {"version": "2.1.0"}}, {"future": 17, "identity": "z", "kind": "remoteSourceControl", "location": "https://example.org/Z.git", "originalLocation": "https://original.org/z", "state": {"branch": "release", "extra": "kept", "revision": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}], True, True]"#
    );
}

#[test]
fn swift_package_lock_writer_uses_native_schema_boundaries_and_legacy_nulls() {
    let source = package_source(
        r#"
pin = {"identity": "lib", "raw_identity": "Library", "kind": "localSourceControl", "location": "/repos/lib", "revision": "c" * 40}
updates = [_swiftpm_lock_update([pin], tools_version = version) for version in ["5.5.0", "5.6.0", "5.9.0", "5.9.1", "6.4.0"]]
documents = [json_decode(update["contents"]) for update in updates]
legacy = documents[0]["object"]["pins"][0]
result = repr([[document["version"] for document in documents], legacy, documents[1]["pins"][0], updates[1]["contents"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[1, 2, 2, 3, 3], {"package": "Library", "repositoryURL": "/repos/lib", "state": {"branch": None, "revision": "cccccccccccccccccccccccccccccccccccccccc", "version": None}}, {"identity": "lib", "kind": "localSourceControl", "location": "/repos/lib", "state": {"revision": "cccccccccccccccccccccccccccccccccccccccc"}}, "{\n  \"pins\" : [\n    {\n      \"identity\" : \"lib\",\n      \"kind\" : \"localSourceControl\",\n      \"location\" : \"/repos/lib\",\n      \"state\" : {\n        \"revision\" : \"cccccccccccccccccccccccccccccccccccccccc\"\n      }\n    }\n  ],\n  \"version\" : 2\n}\n"]"#
    );
}

#[test]
fn swift_package_git_metadata_prefers_native_tag_spellings_and_peeled_revisions() {
    let source = package_source(
        r#"
refs = "\n".join([
    "a" * 40 + "\trefs/tags/v1.2.0",
    "b" * 40 + "\trefs/tags/1.2",
    "c" * 40 + "\trefs/tags/1.2.0",
    "d" * 40 + "\trefs/tags/1.2.0^{}",
    "e" * 40 + "\trefs/tags/2.0.0",
    "f" * 40 + "\trefs/heads/main",
])
candidates = _swiftpm_git_candidates(refs, "https://example.org/lib", "6.4.2", [{"branch": "main"}])
reordered = _swiftpm_git_candidates("\n".join(refs.split("\n")[::-1]), "https://example.org/lib", "6.4.2", [{"branch": "main"}])
result = repr([[[pin.get("version"), pin.get("branch"), pin["revision"]] for pin in candidates], candidates == reordered])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[["2.0.0", None, "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"], ["1.2.0", None, "dddddddddddddddddddddddddddddddddddddddd"], [None, "main", "ffffffffffffffffffffffffffffffffffffffff"]], True]"#
    );
}

#[test]
fn swift_package_git_metadata_tools_specific_tags_replace_the_ordinary_universe() {
    let source = package_source(
        r#"
refs = "\n".join([
    "a" * 40 + "\trefs/tags/9.0.0",
    "b" * 40 + "\trefs/tags/1.0.0@swift-6.4",
    "c" * 40 + "\trefs/tags/2.0.0@swift-6.4.2",
    "d" * 40 + "\trefs/tags/8.0.0@swift-6.5",
])
current = _swiftpm_git_candidates(refs, "/repos/lib", "6.4.2")
older = _swiftpm_git_candidates(refs, "/repos/lib", "6.3.0")
result = repr([
    [[pin["version"], pin["revision"], pin["kind"]] for pin in current],
    [pin["version"] for pin in older],
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[["2.0.0", "cccccccccccccccccccccccccccccccccccccccc", "localSourceControl"], ["1.0.0", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "localSourceControl"]], ["9.0.0"]]"#
    );
}

#[test]
fn swift_package_lock_writer_ignores_other_schema_members_and_preserves_exact_local_paths() {
    let source = package_source(
        r#"
def record(revision, location = "https://example.org/lib", kind = "remoteSourceControl"):
    return {"identity": "lib", "kind": kind, "location": location, "state": {"revision": revision}}
previous = _json_encode({"version": 3, "pins": [record("a")], "object": {"pins": [record("b")]}})
updated = json_decode(_swiftpm_lock_update([{"identity": "lib", "revision": "b", "location": "https://example.org/lib"}], previous = previous)["contents"])
def relocated(old_path, new_path):
    previous = _json_encode({"version": 2, "pins": [record("a", old_path, "localSourceControl")]})
    update = _swiftpm_lock_update([{"identity": "lib", "kind": "localSourceControl", "revision": "a", "location": new_path}], previous = previous)
    return json_decode(update["contents"])["pins"][0]["location"]
locations = [relocated(old_path, new_path) for old_path, new_path in [["/repos/Lib", "/repos/lib"], ["/repos/lib.git", "/repos/lib"]]]
result = repr([updated["pins"][0]["state"]["revision"], locations])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["b", ["/repos/lib", "/repos/lib"]]"#
    );
}

#[test]
fn swift_package_lock_writer_matches_legacy_locations_not_display_names() {
    let source = package_source(
        r#"
previous = _json_encode({"version": 1, "object": {"pins": [
    {"package": "Shared", "repositoryURL": "https://example.org/a.git", "state": {"revision": "a", "branch": None, "version": None}},
    {"package": "Shared", "repositoryURL": "https://example.org/b.git", "state": {"revision": "b", "branch": None, "version": None}},
    {"package": "Library", "repositoryURL": "https://example.org/Library.GIT", "state": {"revision": "c", "branch": None, "version": None}},
]}})
mirrors = {"https://example.org/a.git": "https://mirror.org/renamed.git"}
pins = [
    {"identity": "renamed", "location": "https://mirror.org/renamed.git", "revision": "a"},
    {"identity": "b", "location": "https://example.org/b.git", "revision": "b"},
    {"identity": "library.git", "package_name": "Library", "location": "https://example.org/Library.GIT", "revision": "c"},
]
update = _swiftpm_lock_update(pins, previous = previous, mirrors = mirrors)
result = repr([update["contents"] == previous, [pin["identity"] for pin in _swiftpm_resolved_pins(json_decode(previous), mirrors = mirrors)]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[True, ["renamed", "b", "library.git"]]"#
    );
}

#[test]
fn swift_package_lock_writer_rejects_native_unreadable_pin_values() {
    for (pin, error) in [
        (
            r#"{"identity": "lib", "kind": "localSourceControl", "location": "relative/repo", "revision": "a"}"#,
            "absolute",
        ),
        (
            r#"{"identity": "lib", "location": "https://example.org/lib", "revision": "a", "version": "not-a-version"}"#,
            "version",
        ),
        (
            r#"{"identity": "lib", "location": "https://example.org/lib", "revision": 123}"#,
            "string",
        ),
        (
            r#"{"identity": "lib", "location": "https://example.org/lib", "revision": "a", "version": "1.0.0+foo+bar"}"#,
            "version",
        ),
    ] {
        let source = package_source(&format!("result = repr(_swiftpm_lock_update([{pin}]))"));
        let actual = eval_prelude_source_to_repr(source).unwrap_err();
        assert!(actual.contains(error), "{actual}");
    }
}

#[test]
fn swift_package_metadata_rounds_preserve_sources_and_owner_relative_inputs() {
    let source = package_source(
        r#"
pin = {"kind": "localSourceControl", "location": "/repos/lib", "version": "1.0.0", "revision": "a" * 40}
key = content_sha256(_json_encode(pin))
state = {
    "roots": [{"identity": "lib", "requirement": {"exact": "1.0.0"}}],
    "packages": {"lib": [pin]}, "tools_version": "6.4.2", "swift": "/tools/swift", "toolchain_identity": "swift-6.4.2",
    "selection_name": "selection", "sources": {key: {"path": ".struo/out/tools/source/tree", "producer": "./source"}},
}
first = swift_package_resolution_round({"args": state, "label": {"package": "tools"}, "after": ["tools/source"], "inputs": {}})
probe = first["deferred"][0]
probe_producer = "tools/" + first["targets"][0]["name"]
first = swift_package_resolution_round({"args": probe["args"], "label": {"package": "tools"}, "after": [probe_producer], "inputs": {probe_producer: [{"files": {"tools-version.txt": "6.4.0"}}]}})
request = first["deferred"][0]
producer = "tools/" + first["targets"][0]["name"]
final = swift_package_resolution_round({"args": request["args"], "label": {"package": "tools"}, "after": [producer], "inputs": {
    producer: [{"output": ".struo/out/metadata/manifest.json", "entries": ["manifest.json"], "files": {"manifest.json": '{"name":"Lib","dependencies":[],"targets":[],"products":[]}'}}],
}})
selection = json_decode(final["targets"][0]["attrs"]["selection"])
result = repr([
    first["targets"][0]["attrs"]["operation"], first["targets"][0]["deps"], request["promises"],
    selection["status"], selection["pins"][0]["identity"], json_decode(selection["lock"]["contents"])["version"],
    "tools/source" in final["targets"][0]["deps"], producer in final["targets"][0]["deps"],
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["manifest", ["./source"], {"selection": "swift_package_metadata"}, "resolved", "lib", 3, True, True]"#
    );
}

#[test]
fn swift_package_git_metadata_symbolic_revisions_feed_the_solver_as_commit_pins() {
    let source = package_source(
        r#"
refs = "\n".join(["a" * 40 + "\trefs/tags/release", "b" * 40 + "\trefs/tags/release^{}"])
def resolve(revision):
    requirement = {"revision": revision, "location": "https://example.org/lib"}
    candidates = [dict(pin, dependencies = []) for pin in _swiftpm_git_candidates(refs, requirement["location"], "6.4.2", [requirement])]
    solution = _swiftpm_resolve_versions([{"identity": "lib", "requirement": requirement}], {"lib": candidates})
    return [solution["status"], solution.get("pins", [{}])[0].get("revision")]
result = repr([resolve(revision) for revision in ["release", "refs/tags/release", "c" * 40]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["resolved", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"], ["resolved", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"], ["resolved", "cccccccccccccccccccccccccccccccccccccccc"]]"#
    );
}

#[test]
fn swift_package_metadata_groups_remote_spellings_but_not_distinct_local_sources() {
    let source = package_source(
        r#"
roots = [{"identity": "lib", "requirement": {"location": location, "exact": "1.0.0"}} for location in ["https://example.org/Lib.git", "https://example.org/lib"]]
state = {"roots": roots, "selection_name": "selection", "tools_version": "6.4.2", "trust_identity": "anonymous-v1", "refresh_identity": "generation-1"}
first = swift_package_resolution_round({"args": state, "label": {"package": ""}, "after": [], "inputs": {}})
location = first["targets"][0]["attrs"]["location"]
request = first["deferred"][0]["args"]["responses"][0]["request"]
accepted = _swiftpm_resolution_accept({}, request, "a" * 40 + "\trefs/tags/1.0.0", "6.4.2")
result = repr([location, len(accepted["lib"]), _swiftpm_pin_satisfies({"location": "/repos/Lib", "revision": "a"}, {"location": "/repos/lib", "revision": "a"})])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["https://example.org/Lib.git", 1, False]"#
    );
}

#[test]
fn swift_package_metadata_declares_authoritative_refs_and_immutable_sources() {
    let workspace = TempDir::new().unwrap();
    let source = package_source(
        r#"
def declare():
    for operation in ["git_refs", "source"]:
        _swiftpm_metadata_impl({"label": {"id": "metadata"}, "build_dir": ".struo/out/metadata", "attr": {"operation": operation, "location": "https://example.invalid/group/repository", "revision": "a" * 64, "trust_identity": "anonymous-v1", "refresh_identity": "generation-2", "cache_only": True}})
declare()
result = "done"
"#,
    );
    let (store, result) = with_active_store(store_for(workspace.path(), "metadata"), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(result.unwrap(), "done");
    assert_eq!(store.actions.len(), 2);
    let observation = serde_json::to_value(store.actions[0].operation.as_ref().unwrap()).unwrap();
    assert_eq!(observation["kind"], "fetch_response");
    assert_eq!(
        observation["url"],
        "git+https://example.invalid/group/repository"
    );
    assert_eq!(observation["trust_identity"], "anonymous-v1");
    assert_eq!(observation["refresh_identity"], "generation-2");
    assert_eq!(observation["cache_only"], true);
    assert_eq!(observation["allow_not_found"], false);
    let source = serde_json::to_value(store.actions[1].operation.as_ref().unwrap()).unwrap();
    assert_eq!(source["kind"], "git_acquire");
    assert_eq!(source["revision"], "a".repeat(64));
    assert_eq!(source["submodules"], "recursive");
    assert_eq!(source["cache_only"], true);
    assert!(store.observations.entries().is_empty());
}

#[test]
fn swift_package_git_candidates_decode_local_file_urls_without_changing_literal_paths() {
    let source = package_source(
        r#"
refs = "a" * 40 + "\trefs/tags/1.0.0\n"
result = repr([_swiftpm_git_candidates(refs, location, "6.4.2")[0]["location"] for location in ["file:///repos/with%20space/%E2%98%83.git", "/repos/literal%20space.git"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["/repos/with space/\u2603.git", "/repos/literal%20space.git"]"#
    );
}

#[test]
fn swift_package_git_candidates_keep_sha256_commit_pins() {
    let source = package_source(
        r#"
refs = "a" * 64 + "\trefs/tags/1.0.0\n" + "b" * 64 + "\trefs/tags/1.0.0^{}"
pins = _swiftpm_git_candidates(refs, "https://example.invalid/lib", "6.4.2", [{"revision": "c" * 64}])
result = repr([[pin.get("version"), pin["revision"]] for pin in pins])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        format!(
            r#"[["1.0.0", "{}"], [None, "{}"]]"#,
            "b".repeat(64),
            "c".repeat(64)
        )
    );
}

#[test]
fn swift_package_lock_writer_reverse_maps_new_mirrored_sources() {
    let source = package_source(
        r#"
pin = {"identity": "renamed", "location": "https://mirror.org/renamed.git", "revision": "a"}
mirrors = {"https://upstream.org/z.git": pin["location"], "https://upstream.org/a.git": pin["location"]}
fresh = _swiftpm_lock_update([pin], mirrors = mirrors)
existing = _json_encode({"version": 3, "pins": [{"identity": "other", "kind": "registry", "location": "", "state": {"version": "1.0.0"}}]})
added = _swiftpm_lock_update([pin], previous = existing, mirrors = mirrors)
result = repr([json_decode(update["contents"])["pins"][0]["location"] for update in [fresh, added]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["https://upstream.org/a.git", "https://upstream.org/a.git"]"#
    );
}

#[test]
fn swift_package_metadata_names_isolate_selection_environments() {
    let source = package_source(
        r#"
pin = {"kind": "localSourceControl", "location": "/repos/lib", "version": "1.0.0", "revision": "a" * 40}
state = {
    "roots": [{"identity": "lib", "requirement": {"exact": "1.0.0"}}],
    "packages": {"lib": [pin]}, "tools_version": "6.4.2", "swift": "/tools/swift", "toolchain_identity": "swift-6.4.2",
    "sources": {content_sha256(_json_encode(pin)): {"path": ".struo/out/source/tree", "producer": "./source"}},
}
def selection(name):
    return swift_package_resolution_round({"args": dict(state, selection_name = name, environment = {"FEATURE": name}), "label": {"package": ""}, "after": [], "inputs": {}})
result = repr(selection("left")["targets"][0]["name"] != selection("right")["targets"][0]["name"])
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "True");
}

#[test]
fn swift_package_metadata_separates_current_and_root_tools_versions() {
    let source = package_source(
        r#"
pin = {"kind": "remoteSourceControl", "location": "https://example.org/lib", "version": "2.0.0", "revision": "a" * 40}
state = {
    "roots": [{"identity": "lib", "requirement": {"location": pin["location"], "exact": "2.0.0"}}],
    "tools_version": "5.9.0", "current_tools_version": "6.4.2", "swift": "/tools/swift", "toolchain_identity": "swift-6.4.2",
    "selection_name": "selection", "sources": {content_sha256(_json_encode(pin)): {"path": ".struo/out/source/tree", "producer": "./source"}},
    "trust_identity": "anonymous-v1", "refresh_identity": "generation-1",
}
def resume(round, filename, content):
    request = round["deferred"][0]
    producer = request["after"][0][2:]
    files = {filename: content}
    if filename == "body":
        files["response.json"] = '{"version":1,"status":"found"}'
    return swift_package_resolution_round({"args": request["args"], "label": {"package": ""}, "after": [producer], "inputs": {producer: [{"files": files}]}})
first = swift_package_resolution_round({"args": state, "label": {"package": ""}, "after": [], "inputs": {}})
advertisement = "a" * 40 + "\trefs/tags/2.0.0@swift-6.4.2\n" + "b" * 40 + "\trefs/tags/1.0.0@swift-5.9\n"
manifest = resume(first, "body", advertisement)
manifest = resume(manifest, "tools-version.txt", "6.4.0")
final = resume(manifest, "manifest.json", '{"name":"Lib","dependencies":[],"targets":[],"products":[]}')
selection = json_decode(final["targets"][0]["attrs"]["selection"])
result = repr([selection["pins"][0]["version"], json_decode(selection["lock"]["contents"])["version"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["2.0.0", 2]"#
    );
}

#[test]
fn swift_package_git_metadata_ignores_malformed_native_versions() {
    let source = package_source(
        r#"
result = repr([_swiftpm_git_tag_version(tag) for tag in ["1.0.0+foo+bar", "1.0.0-pre/invalid", "1.0.0-é", "v1.2+build", "1.0.0-rc.1+build.2"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[None, None, None, "1.2.0+build", "1.0.0-rc.1+build.2"]"#
    );
}

#[test]
fn swift_package_metadata_retries_versions_requiring_newer_tools() {
    let source = package_source(
        r#"
older = {"kind": "remoteSourceControl", "location": "https://example.org/lib", "version": "1.0.0", "revision": "a" * 40, "dependencies": []}
newer = dict(older, version = "2.0.0", revision = "b" * 40)
newer.pop("dependencies")
state = {
    "roots": [{"identity": "lib", "requirement": {"range": ["1.0.0", "3.0.0"]}}],
    "packages": {"lib": [older, newer]}, "tools_version": "6.4.0", "current_tools_version": "6.4.2",
    "swift": "/tools/swift", "toolchain_identity": "swift-6.4.2", "selection_name": "selection",
    "sources": {content_sha256(_json_encode(newer)): {"path": ".struo/out/source/tree", "producer": "./source"}},
}
first = swift_package_resolution_round({"args": state, "label": {"package": ""}, "after": [], "inputs": {}})
request = first["deferred"][0]
producer = request["after"][0][2:]
final = swift_package_resolution_round({"args": request["args"], "label": {"package": ""}, "after": [producer], "inputs": {producer: [{"files": {"tools-version.txt": '6.5.0'}}]}})
selection = json_decode(final["targets"][0]["attrs"]["selection"])
result = repr(selection["pins"][0]["version"])
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), r#""1.0.0""#);
}

#[test]
fn swift_package_metadata_rejects_empty_tools_probe() {
    let source = package_source(
        r#"
pin = {"kind": "remoteSourceControl", "location": "https://example.org/lib", "version": "1.0.0", "revision": "a" * 40}
result = repr(_swiftpm_resolution_accept({"lib": [pin]}, {"identity": "lib", "kind": "tools", "pin": pin}, "\n", "6.4.2"))
"#,
    );
    assert!(eval_prelude_source_to_repr(source)
        .unwrap_err()
        .contains("invalid Swift package manifest tools version"));
}

#[test]
fn swift_package_acquisition_review_regressions() {
    let source = package_source(
        r#"
def selected(width, peeled, spelling):
    revision = spelling * (width // len(spelling))
    refs = "b" * width + "\trefs/tags/" + revision
    if peeled:
        refs += "\n" + "c" * width + "\trefs/tags/" + revision + "^{}"
    pins = _swiftpm_git_candidates(refs, "https://example.org/lib", "6.4.2", [{"revision": revision}])
    return pins[0]["revision"] == revision.lower() and pins[0]["requested_revision"] == revision
result = repr(all([selected(width, peeled, spelling) for width in [40, 64] for peeled in [False, True] for spelling in ["a", "A", "aB"]]))
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "True");
}

#[test]
fn swift_package_manifest_metadata_rejects_invalid_envelopes() {
    for manifest in [
        "{}",
        r#"{"name":"Lib","products":[],"targets":[]}"#,
        r#"{"name":"Lib","dependencies":{},"products":[],"targets":[]}"#,
        r#"{"name":"Lib","dependencies":[{}],"products":[],"targets":[]}"#,
        r#"{"name":"Lib","dependencies":[{"future":[]}],"products":[],"targets":[]}"#,
        r#"{"name":"Lib","dependencies":[{"sourceControl":[]}],"products":[],"targets":[]}"#,
        r#"{"name":"Lib","dependencies":[{"registry":[{"identity":"scope.lib","requirement":{}}]}],"products":[],"targets":[]}"#,
        r#"{"name":"Lib","dependencies":[{"fileSystem":[{"identity":"lib"}]}],"products":[],"targets":[]}"#,
        r#"{"name":"Lib","dependencies":[],"products":[],"targets":[3]}"#,
        r#"{"name":"Lib","dependencies":[],"products":[],"targets":[],"toolsVersion":{}}"#,
        r#"{"name":"Lib","dependencies":[],"products":[],"targets":[],"toolsVersion":{"_version":6}}"#,
        r#"{"name":"Lib","dependencies":[],"products":[],"targets":[],"toolsVersion":{"_version":""}}"#,
    ] {
        let source = package_source(&format!(
            r#"
pin = {{"kind": "remoteSourceControl", "location": "https://example.org/lib", "version": "1.0.0", "revision": "a" * 40}}
result = repr(_swiftpm_resolution_accept({{"lib": [pin]}}, {{"identity": "lib", "kind": "manifest", "pin": pin}}, {}, "6.4.2"))
"#,
            serde_json::to_string(manifest).unwrap(),
        ));
        let error = eval_prelude_source_to_repr(source).unwrap_err();
        assert!(error.contains("invalid Swift package manifest"), "{error}");
    }
    let source = package_source(
        r#"
pin = {"location": "https://example.org/lib", "version": "1.0.0", "revision": "a" * 40}
manifest = {"name": "Lib", "dependencies": [
    {"sourceControl": [{"identity": "remote", "location": {"remote": [{"urlString": "https://example.org/remote"}]}, "requirement": {"range": [{"lowerBound": "1.0.0", "upperBound": "2.0.0"}]}}]},
    {"registry": [{"identity": "scope.lib", "requirement": {"exact": ["2.0.0"]}}]},
    {"fileSystem": [{"identity": "local", "path": "/workspace/local"}]},
], "products": [], "targets": [], "toolsVersion": {"_version": "6.4.0"}}
accepted = _swiftpm_resolution_accept({"lib": [pin]}, {"identity": "lib", "kind": "manifest", "pin": pin}, _json_encode(manifest), "6.4.2")
result = repr(accepted["lib"][0]["manifest"] == manifest)
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "True");
}

#[test]
fn swift_package_resolution_only_offers_remote_pins_to_the_default_evaluator() {
    let source = package_source(
        r#"
def replay(kind, swift = "swift"):
    pin = {"kind": kind, "location": "https://example.invalid/lib" if kind == "remoteSourceControl" else "/repos/lib", "version": "1.0.0", "revision": "a" * 40}
    state = {"roots": [{"identity": "lib", "requirement": {"exact": "1.0.0"}}], "packages": {"lib": [pin]}, "tools_version": "6.4.2", "swift": "/tools/swift", "toolchain_identity": "swift-6.4.2", "selection_name": "selection"}
    state["attrs"] = {"swift": swift}
    ctx = {"args": state, "label": {"package": ""}, "after": [], "inputs": {}}
    acquire = swift_package_resolution_round(ctx)
    producer = acquire["targets"][0]["name"]
    request = acquire["deferred"][0]
    if request["read"]["./" + producer]:
        fail("eligibility must not require a deferred read of the base manifest")
    tree = {"kind": "tree", "output": ".struo/out/source/tree"}
    tools = swift_package_resolution_round(dict(ctx, args = request["args"], after = [producer], inputs = {producer: [tree]}))
    probe = tools["targets"][0]["name"]
    manifest = swift_package_resolution_round(dict(ctx, args = tools["deferred"][0]["args"], after = [probe], inputs = {probe: [{"files": {"tools-version.txt": "6.4.0"}}]}))
    return [step["targets"][0]["attrs"].get("revision") == pin["revision"] for step in [tools, manifest]]
result = repr([
    replay("remoteSourceControl"),
    replay("remoteSourceControl", "/tools/wrapper"),
    replay("localSourceControl"),
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        "[[True, True], [False, False], [False, False]]"
    );
}

#[test]
fn swift_package_manifest_actions_require_original_path_confinement() {
    let workspace = TempDir::new().unwrap();
    let source = package_source(
        r#"
def declare():
    for operation in ["tools", "manifest"]:
        _swiftpm_metadata_impl({"label": {"id": "metadata"}, "build_dir": ".struo/out/metadata", "attr": {"operation": operation, "source": ".struo/out/source/tree", "swift": "/tools/swift", "toolchain_identity": "swift-6.4.2"}})
declare()
result = "done"
"#,
    );
    let (store, result) = with_active_store(store_for(workspace.path(), "metadata"), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(result.unwrap(), "done");
    assert_eq!(store.actions.len(), 2);
    for action in store.actions {
        assert_eq!(action.sandbox.as_deref(), Some("read-only-workspace"));
        assert_eq!(action.network.as_deref(), Some("deny"));
        assert!(!action.cacheable);
        assert!(!action.inherit_parent_env);
        assert!(action.clean_paths.is_empty());
        assert!(action.create_dirs.is_empty());
        assert_eq!(
            action.outputs,
            action.stdout.into_iter().collect::<Vec<_>>()
        );
    }
}

#[test]
fn swift_package_xcode_roots_follow_project_references_and_native_requirements() {
    let source = package_source(
        r#"
objects = {
    "stale": {"isa": "XCRemoteSwiftPackageReference", "repositoryURL": "https://example.org/stale", "requirement": {"kind": "unknown"}},
    "local": {"isa": "XCLocalSwiftPackageReference", "relativePath": "Packages/Local"},
}
requirements = [
    {"kind": "exactVersion", "version": "1.2.3"},
    {"kind": "versionRange", "minimumVersion": "1.0.0", "maximumVersion": "1.8.0"},
    {"kind": "upToNextMajorVersion", "minimumVersion": "2.3.4"},
    {"kind": "upToNextMinorVersion", "minimumVersion": "3.4.5"},
    {"kind": "branch", "branch": "release"},
    {"kind": "revision", "revision": "a" * 40},
]
references = ["local"] + [str(index) for index in range(len(requirements))]
objects.update({str(index): {"isa": "XCRemoteSwiftPackageReference", "repositoryURL": "https://example.org/Package" + str(index) + ".git", "requirement": requirement} for index, requirement in enumerate(requirements)})
roots = swift_package_xcode_roots(objects, {"packageReferences": references}, "apps")
result = repr({edge["identity"]: edge["requirement"] for edge in roots})
"#,
    );
    let value = eval_prelude_source_to_repr(source).unwrap();
    for expected in [
        r#""local": {"unversioned": "apps/Packages/Local"}"#,
        r#""exact": "1.2.3""#,
        r#""range": ["1.0.0", "1.8.0"]"#,
        r#""range": ["2.3.4", "3.0.0"]"#,
        r#""range": ["3.4.5", "3.5.0"]"#,
        r#""branch": "release""#,
        r#""revision": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa""#,
    ] {
        assert!(value.contains(expected), "{value} lacks {expected}");
    }
    assert!(!value.contains("stale"));
}

#[test]
fn swift_package_selected_graph_lowers_only_its_own_producer_inventory() {
    let source = package_source(
        r#"
def host_command(argv, cwd = None, env = None):
    fail("settled graph lowering must not launch host commands")
def host_file_read(path):
    fail("settled graph lowering must use producer contents")
def workspace_root():
    return "/unrelated/workspace"
vendor = {"identity": "vendor", "path": "vendor", "manifest": {"name": "Vendor", "products": [{"name": "API", "targets": ["Core"]}], "targets": [{"name": "Core", "type": "regular"}]}}
client = {"identity": "client", "path": "client", "manifest": {
    "name": "Client", "dependencies": [{"sourceControl": [{"identity": "vendor", "nameForTargetDependencyResolutionOnly": "Renamed"}]}],
    "targets": [{"name": "Client", "type": "regular", "dependencies": [{"product": ["API", "Renamed", None, None]}]}],
}}
sources = {
    _swiftpm_source_key(vendor): {"path": ".struo/out/vendor/tree", "producer": "./vendor"},
    _swiftpm_source_key(client): {"path": ".struo/out/client/tree", "producer": "./client"},
}
graph = swift_package_lower_selected_graph({
    "label": {"package": "apps", "id": "apps/packages"},
    "args": {"identity": "client", "selection": {"status": "resolved", "pins": [vendor, client], "traits": {"client": ["Enabled"], "vendor": []}}, "sources": sources},
    "inputs": {"apps/client": [{"kind": "tree", "output": ".struo/out/client/tree", "entries": ["Sources/Client/main.swift", "Sources/Client/Guide.docc/snippet.swift"], "files": {"Sources/Client/main.swift": "import Testing"}}]},
})
target = graph["targets"][0]
result = repr([target["srcs"], target["deps"], target["attrs"]["defines"], target["attrs"]["swift_testing"], len(graph["targets"])])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[".struo/out/client/tree/Sources/Client/main.swift"], ["./SwiftPackage_vendor_Core_e0d2cf25308309cf"], ["SWIFT_PACKAGE", "DEBUG", "Enabled"], True, 2]"#
    );
}

#[test]
fn swift_package_selected_aliases_preserve_native_compile_names_and_mappings() {
    for (case, expected) in [
        (
            "direct",
            r#"[["vendor", "RenamedCore", ["Core=RenamedCore"]], ["app", "App", ["Core=RenamedCore"]]]"#,
        ),
        (
            "chain",
            r#"[["vendor", "FinalCore", ["Core=FinalCore"]], ["middle", "Wrapper", ["Core=FinalCore"]], ["app", "App", ["Core=FinalCore"]]]"#,
        ),
        (
            "competing",
            r#"[["vendor", "RenamedCore", ["Core=RenamedCore"]], ["app", "Core", []]]"#,
        ),
    ] {
        let source = package_source(&format!(
            r#"
def host_command(argv, cwd = None, env = None):
    fail("alias lowering must not launch a process")
def host_file_read(path):
    fail("alias lowering must use declared source contents")
def workspace_root():
    return "/workspace"
def package(identity, module, product, dependencies = []):
    return {{"identity": identity, "path": identity, "manifest": {{
        "products": [{{"name": product, "targets": [module]}}],
        "targets": [{{"name": module, "type": "regular", "path": ".", "dependencies": dependencies}}],
    }}}}
case = "{case}"
vendor = package("vendor", "Core", "API")
middle = package("middle", "Wrapper", "Wrapped", [{{"product": ["API", "vendor", {{"Core": "MiddleCore"}}, None]}}])
app = package("app", "Core" if case == "competing" else "App", "App", [{{"product": ["Wrapped" if case == "chain" else "API", "middle" if case == "chain" else "vendor", {{"MiddleCore": "FinalCore"}} if case == "chain" else {{"Core": "RenamedCore"}}, None]}}])
pins = [vendor, middle, app] if case == "chain" else [vendor, app]
sources = {{_swiftpm_source_key(pin): {{"path": ".struo/out/" + pin["identity"] + "/tree", "producer": "./" + pin["identity"]}} for pin in pins}}
def lower(pin, selection):
    source = sources[_swiftpm_source_key(pin)]
    graph = swift_package_lower_selected_graph({{
        "label": {{"package": "", "id": "packages"}},
        "args": {{"identity": pin["identity"], "selection": {{"status": "resolved", "pins": selection, "traits": {{pin["identity"]: [] for pin in pins}}}}, "sources": sources}},
        "inputs": {{pin["identity"]: [{{"kind": "tree", "output": source["path"], "entries": ["source.swift"], "files": {{"source.swift": ""}}}}]}},
    }})
    target = graph["targets"][0]
    flags = target["attrs"]["swift_flags"]
    return [pin["identity"], target["attrs"]["module_name"], [flags[index + 1] for index in range(len(flags)) if flags[index] == "-module-alias"]]
forward = [lower(pin, pins) for pin in pins]
backward = [lower(pin, list(reversed(pins))) for pin in pins]
result = repr(forward) if forward == backward else fail("module alias selection depends on package enumeration order")
"#
        ));
        let actual = eval_prelude_source_to_repr(source).unwrap();
        assert_eq!(actual, expected, "{case}");
    }
}

#[test]
fn swift_package_aliases_prioritize_dependency_chains_and_preserve_direct_references() {
    let source = package_source(
        r#"
def workspace_root():
    return "/workspace"
def module(name, dependencies = []):
    return {"name": name, "type": "regular", "path": name, "dependencies": dependencies}
def product(name, targets):
    return {"name": name, "targets": targets}
def dependency(identity, product, aliases = None):
    return {"product": [product, identity, aliases, None]}
def package(identity, targets, products):
    return {"identity": identity, "path": identity, "manifest": {"targets": targets, "products": products}}
def lower(pins):
    sources = {_swiftpm_source_key(pin): {"path": ".struo/out/" + pin["identity"] + "/tree", "producer": "./" + pin["identity"]} for pin in pins}
    result = []
    for pin in pins:
        files = {target["name"] + "/source.swift": "" for target in pin["manifest"]["targets"]}
        graph = swift_package_lower_selected_graph({
            "label": {"package": "", "id": "packages"},
            "args": {"identity": pin["identity"], "selection": {"status": "resolved", "pins": pins, "traits": {pin["identity"]: [] for pin in pins}}, "sources": sources},
            "inputs": {pin["identity"]: [{"kind": "tree", "output": sources[_swiftpm_source_key(pin)]["path"], "entries": sorted(files), "files": files}]},
        })
        for target in graph["targets"]:
            if target["name"].endswith("_MacroHost"):
                continue
            flags = target["attrs"]["swift_flags"]
            result.append([pin["identity"], target["attrs"]["module_name"], [flags[index + 1] for index in range(len(flags)) if flags[index] == "-module-alias"]])
    return result
vendor = package("vendor", [module("Core")], [product("API", ["Core"])])
plain = package("plain", [module("Mid")], [product("Plain", ["Mid"])])
bridge = package("bridge", [module("Bridge", [dependency("plain", "Plain")])], [product("Bridge", ["Bridge"])])
middle = package("middle", [module("Wrapper", [dependency("vendor", "API", {"Core": "Mid"}), dependency("bridge", "Bridge")])], [product("Wrapped", ["Wrapper"])])
def nearer(identity):
    app = package(identity, [module("App", [dependency("middle", "Wrapped", {"Mid": "Final"})])], [product("App", ["App"])])
    return lower([vendor, plain, bridge, middle, app])
closer = nearer("app")
renamed = nearer("zapp")
middle = package("middle", [module("Core", [dependency("vendor", "API", {"Core": "Mid"})]), module("Mid")], [product("Q", ["Core"]), product("P", ["Core", "Mid"])])
app = package("app", [module("App", [dependency("middle", "Q", {"Mid": "Final"})])], [product("App", ["App"])])
renamer = package("renamer", [module("R", [dependency("middle", "Q", {"Core": "LocalCore"})])], [product("R", ["R"])])
top = package("top", [module("Top", [dependency("middle", "Q")])], [product("Top", ["Top"])])
observed = lower([vendor, middle, app, renamer, top])
fillers = [package("f" + str(index), [module("F")], [product("F", ["F"])]) for index in range(4)]
vendor = package("vendor", [module("Core"), module("Extra", [dependency(pin["identity"], "F") for pin in fillers])], [product("Small", ["Core"]), product("Big", ["Core", "Extra"])])
middle = package("middle", [module("Wrapper", [dependency("vendor", "Small"), dependency("bridge", "Bridge")]), module("Hidden", [dependency("vendor", "Big", {"Core": "Mid"})])], [product("Wrapped", ["Wrapper"]), product("Hidden", ["Hidden"])])
app = package("app", [module("App", [dependency("middle", "Wrapped", {"Mid": "Final"}), dependency("middle", "Hidden")])], [product("App", ["App"])])
sibling = lower(fillers + [vendor, plain, bridge, middle, app])
vendor = package("vendor", [module("A")], [product("API", ["A"])])
first = package("first", [module("B", [dependency("vendor", "API", {"A": "B"})])], [product("Q", ["B"])])
renamer = package("a_rename", [module("R", [dependency("first", "Q", {"B": "LocalB"})])], [product("R", ["R"])])
second = package("second", [module("V", [dependency("first", "Q", {"B": "A"})]), module("B")], [product("Q", ["V", "B"])])
top = package("top", [module("T", [dependency("second", "Q", {"A": "C"})])], [product("T", ["T"])])
duplicates = lower([vendor, first, renamer, second, top])
result = repr([closer, renamed, [entry for entry in observed if entry[0] in ["vendor", "renamer", "top"] or (entry[0] == "middle" and entry[1] == "LocalCore")], [entry for entry in sibling if entry[0] in ["plain", "bridge", "middle", "app"] or (entry[0] == "vendor" and entry[1] != "Extra")], [entry for entry in duplicates if entry[0] == "second" and entry[1] == "V"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[["vendor", "Final", ["Core=Final"]], ["plain", "Mid", []], ["bridge", "Bridge", []], ["middle", "Wrapper", ["Core=Final"]], ["app", "App", ["Core=Final"]]], [["vendor", "Final", ["Core=Final"]], ["plain", "Mid", []], ["bridge", "Bridge", []], ["middle", "Wrapper", ["Core=Final"]], ["zapp", "App", ["Core=Final"]]], [["vendor", "Final", ["Core=Final"]], ["middle", "LocalCore", ["Core=LocalCore"]], ["renamer", "R", []], ["top", "Top", []]], [["vendor", "Final", ["Core=Final"]], ["plain", "Mid", []], ["bridge", "Bridge", []], ["middle", "Wrapper", ["Core=Final"]], ["middle", "Hidden", ["Core=Final"]], ["app", "App", ["Core=Final"]]], [["second", "V", ["A=C"]]]]"#
    );
}

#[test]
fn swift_package_selected_plugins_are_planned_without_native_resolution() {
    let source = package_source(
        r#"
def workspace_root():
    return "/workspace"
def host_command(argv, cwd = None, env = None):
    fail("unexpected native planner invocation")
pin = {"identity": "generated", "path": "generated", "manifest": {"targets": [
    {"name": "Generated", "type": "regular", "pluginUsages": [{"plugin": ["Generator", None]}]},
    {"name": "Generator", "type": "plugin", "pluginCapability": {"buildTool": None}},
]}}
files = {"Sources/Generated/main.swift": "", "Plugins/Generator/Plugin.swift": ""}
targets = swift_package_lower_selected_graph({
    "label": {"package": "", "id": "packages"},
    "args": {"identity": "generated", "selection": {"status": "resolved", "pins": [pin], "traits": {"generated": []}}, "sources": {_swiftpm_source_key(pin): {"path": ".struo/out/generated/tree", "producer": "./generated"}}},
    "inputs": {"generated": [{"kind": "tree", "output": ".struo/out/generated/tree", "entries": sorted(files.keys()), "files": files}]},
})["targets"]
plugin = [spec for spec in targets if spec["kind"] == "swift_package_plugin"][0]
tools = [spec for spec in targets if spec["attrs"].get("plugin_plan") and spec["attrs"]["build_role"] == "destination"][0]
result = repr([plugin["srcs"], tools["deps"] == ["./" + plugin["name"]], json_decode(tools["attrs"]["plugin_plan"])["missing"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[".struo/out/generated/tree/Plugins/Generator/Plugin.swift"], True, []]"#
    );
}

#[test]
fn swift_package_selected_graph_target_names_do_not_conflate_package_boundaries() {
    let source = package_source(
        r#"
def workspace_root():
    return "/different/workspace"
pins = [{"identity": identity, "path": identity, "manifest": {"targets": [{"name": name, "type": "regular", "path": "."}]}} for identity, name in [("a_b", "C"), ("a", "b_C")]]
sources = {_swiftpm_source_key(pin): {"path": ".struo/out/" + pin["identity"] + "/tree", "producer": "./" + pin["identity"]} for pin in pins}
def lower(pin, pins):
    source = sources[_swiftpm_source_key(pin)]
    graph = swift_package_lower_selected_graph({
        "label": {"package": "", "id": "packages"},
        "args": {"identity": pin["identity"], "selection": {"status": "resolved", "pins": pins, "traits": {"a_b": [], "a": []}}, "sources": sources},
        "inputs": {pin["identity"]: [{"kind": "tree", "output": source["path"], "entries": ["main.swift"], "files": {"main.swift": ""}}]},
    })
    return [target["name"] for target in graph["targets"]]
names = [name for pin in pins for name in lower(pin, pins)]
result = repr([len(names), len({name: True for name in names}), names == [name for pin in pins for name in lower(pin, list(reversed(pins)))]])
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "[4, 4, True]");
}

#[test]
fn swift_package_source_inventory_distinguishes_a_file_from_a_same_named_child() {
    let source = package_source(
        r#"
root = ".struo/out/client"
def view(kind):
    return _swiftpm_source_view({"label": {"package": ""}, "inputs": {"source": [{"kind": kind, "output": root + "/tree", "entries": ["tree"], "files": {"tree": "value"}}]}}, {"producer": "./source", "path": root})
result = repr([view("tree")["files"], view("file")["files"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[".struo/out/client/tree/tree"], [".struo/out/client/tree"]]"#
    );
}

#[test]
fn unreferenced_local_products_reuse_the_manifest_cache() {
    let source = package_source(
        r#"
def workspace_root():
    return "/workspace"
def glob(patterns):
    return ["Modules/Core/Package.swift"]
def host_command(argv, env = None):
    fail("the manifest is already parsed")
cache = {"/workspace/Modules/Core": {"info": {
    "name": "DifferentDisplayName", "products": [{"name": "Core", "targets": ["Core"]}],
}}}
result = repr(_xcode_local_package_products({}, ["Core"], cache = cache)["Core"]["identity"])
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), r#""Core""#);
}

#[test]
fn product_discovery_skips_invalid_manifests_without_weakening_explicit_loading() {
    let workspace = TempDir::new().unwrap();
    let source = package_source(
        r#"
def workspace_root():
    return "/workspace"
def glob(patterns):
    return ["bin/template/Package.swift", "Modules/Core/Package.swift"]
def host_which(name):
    return name
def host_command(argv, check = True):
    if argv == ["xcrun", "--find", "swift"]:
        return "swift"
    if "template" in argv[-1]:
        if check:
            fail("explicit invalid manifest must fail")
        return ""
    return '{"name":"Core","products":[{"name":"Core","targets":["Core"]}],"targets":[]}'
def _swift_package_metadata(argv, absolute, env = {}, check = True):
    return host_command(argv, check = check)
result = repr(_xcode_local_package_products({}, ["Core"])["Core"]["path"])
"#,
    );
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source.clone())
    });
    assert_eq!(result.unwrap(), r#""Modules/Core""#);
    let source = format!("{source}\n_xcode_swift_package_info({{}}, \"bin/template\")");
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert!(result
        .unwrap_err()
        .contains("explicit invalid manifest must fail"));
}

#[test]
fn package_destinations_include_target_overrides_and_ignore_non_native_products() {
    let source = package_source(
        r#"
project = {
    "native_targets": [
        {"productType": "com.apple.product-type.application", "buildConfigurationList": "Mac"},
        {"productType": "com.apple.product-type.application", "buildConfigurationList": "Phone"},
        {"productType": "com.apple.product-type.app-extension", "buildConfigurationList": "Phone"},
        {"productType": "unsupported", "buildConfigurationList": "Watch"},
    ],
    "objects": {"Mac": {}, "Phone": {"buildConfigurations": ["PhoneDebug"]}, "PhoneDebug": {"name": "Debug", "buildSettings": {"SDKROOT": "iphoneos"}}},
    "path_maps": {},
}
def destinations(settings):
    project["project_settings"] = {"merged": settings}
    return _xcode_package_platforms({"attr": {}}, project, "Debug")
result = repr([destinations(settings) for settings in [{"SDKROOT": "macosx"}, {"MACOSX_DEPLOYMENT_TARGET": "13.0"}, {"SUPPORTED_PLATFORMS": "macosx"}]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["macos", "ios"], ["macos", "ios"], ["macos", "ios"]]"#
    );
}

#[test]
fn framework_aliases_from_one_project_are_available_for_every_workspace_destination() {
    let source = package_source(
        r#"
def _xcode_realpath(path):
    return path
def _xcode_workspace_relative(path):
    return path
def _xcode_workspace_xcframework_specs(projects, platform, sdk_variant):
    return [{"name": "Vendor", "kind": "apple_xcframework_import", "attrs": {"bundle": "Vendor.xcframework", "platform": platform}}]
def _xcode_register_absolute_xcframework_refs(objects, specs, names, platform, sdk_variant):
    pass
graphs = _xcode_workspace_framework_graphs({"attr": {}}, [
    {"objects": {"File": {"isa": "PBXFileReference", "name": "PublicModule.xcframework"}}, "file_paths": {"File": "Vendor.xcframework"}},
    {"objects": {}, "file_paths": {}},
], ["ios", "macos"])
result = repr([[platform, graph["specs"][0]["attrs"]["platform"], graph["modules"][_xcode_product_dependency_key("PublicModule")], graph["names"]["Vendor.xcframework"]] for platform, graph in graphs.items()])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["ios", "ios", "Vendor_ios", "Vendor_ios"], ["macos", "macos", "Vendor_macos", "Vendor_macos"]]"#
    );
}

#[test]
fn shared_schemes_preserve_only_common_test_exclusions() {
    let source = package_source(
        r#"
def _xcode_scheme_paths(ctx):
    return ["first.xcscheme", "second.xcscheme"]
def _xcode_referenced_test_plan_paths(ctx):
    return []
def host_file_read(path):
    extra = '<Test Identifier="OnlyFirst"/>' if path == "first.xcscheme" else ''
    return '<TestableReference><BuildableReference BlueprintName = "Tests"/><SkippedTests><Test Identifier = "OfflineSuite"/>' + extra + '</SkippedTests></TestableReference><TestableReference><BuildableReference BlueprintName="OtherTests"/><SkippedTests><Test Identifier="OtherSuite/testCase"/></SkippedTests></TestableReference>'
settings = _xcode_test_plan_settings({})
result = repr([settings["Tests"]["skipped_tests"], settings["OtherTests"]["skipped_tests"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["OfflineSuite"], ["OtherSuite/testCase"]]"#
    );
}

#[test]
fn scheme_test_configurations_apply_only_when_every_scheme_agrees() {
    let source = package_source(
        r#"
def _xcode_scheme_paths(ctx):
    return ["app.xcscheme", "rtl.xcscheme", "other.xcscheme", "launch.xcscheme"]
def _xcode_abs(path):
    return path
def host_file_exists(path):
    return path == "Plans/App.xctestplan"
def host_file_read(path):
    if path == "Plans/App.xctestplan":
        return '{"testTargets": [{"target": {"name": "PlanTests"}}]}'
    if path == "app.xcscheme":
        return '<TestAction buildConfiguration = "Test" shouldUseLaunchSchemeArgsEnv = "YES"><TestPlans><TestPlanReference reference = "container:Plans/App.xctestplan" default = "YES"></TestPlanReference></TestPlans><Testables><TestableReference skipped = "NO"><BuildableReference BlueprintName = "AppTests"></BuildableReference></TestableReference></Testables></TestAction><LaunchAction buildConfiguration = "Debug"></LaunchAction>'
    if path == "rtl.xcscheme":
        return '<TestAction buildConfiguration = "Test"><Testables><TestableReference><BuildableReference BlueprintName = "AppTests"></BuildableReference></TestableReference><TestableReference><BuildableReference BlueprintName = "SharedTests"></BuildableReference></TestableReference></Testables></TestAction>'
    if path == "other.xcscheme":
        return '<TestAction buildConfiguration = "Debug"><Testables><TestableReference><BuildableReference BlueprintName = "SharedTests"></BuildableReference></TestableReference></Testables></TestAction>'
    return '<LaunchAction buildConfiguration = "Release"><BuildableReference BlueprintName = "LaunchOnly"></BuildableReference></LaunchAction>'
configurations = _xcode_scheme_test_configurations({})
result = repr(sorted(configurations.items()))
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[("AppTests", "Test"), ("PlanTests", "Test")]"#
    );
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "the native fixture covers map selection and action lowering together"
)]
fn xcode_reuses_extern_module_maps_only_for_the_consumers_dependencies() {
    for flag_setting in ["OTHER_CFLAGS", "OTHER_SWIFT_FLAGS", "NONE", "COMMENTED"] {
        let workspace = TempDir::new().unwrap();
        std::fs::create_dir_all(workspace.path().join("app/Headers")).unwrap();
        std::fs::write(
            workspace.path().join("LOW.c"),
            "int low_value(void) { return 41; }\n",
        )
        .unwrap();
        std::fs::write(
            workspace.path().join("app/Headers/Low.h"),
            "int low_value(void);\n",
        )
        .unwrap();
        std::fs::write(
            workspace.path().join("MID.swift"),
            "import third_party_Low\n",
        )
        .unwrap();
        let mut objects = native_target(
            "LOW",
            "third-party-Low",
            "com.apple.product-type.library.static",
            &[],
            &[],
        );
        objects.extend(native_target(
            "MID",
            "Mid",
            "com.apple.product-type.library.static",
            &["LOW"],
            &[],
        ));
        objects.extend(native_target(
            "OTHER",
            "Unrelated",
            "com.apple.product-type.library.static",
            &[],
            &[],
        ));
        objects["OTHER_DEBUG"]["buildSettings"]["PRODUCT_NAME"] = "third_party_Low".into();
        objects["OTHER_DEBUG"]["buildSettings"]["SDKROOT"] = "iphonesimulator".into();
        objects.insert("LOW_HEADER".into(), serde_json::json!({"isa": "PBXFileReference", "sourceTree": "<group>", "path": "app/Headers/Low.h"}));
        objects.insert("LOW_HEADER_BUILD".into(), serde_json::json!({"isa": "PBXBuildFile", "fileRef": "LOW_HEADER", "settings": {"ATTRIBUTES": ["Public"]}}));
        objects.insert(
            "LOW_HEADERS".into(),
            serde_json::json!({"isa": "PBXHeadersBuildPhase", "files": ["LOW_HEADER_BUILD"]}),
        );
        objects["LOW"]["buildPhases"] = serde_json::json!(["LOW_SOURCES", "LOW_HEADERS"]);
        for id in ["LOW", "MID", "OTHER"] {
            objects[&format!("{id}_FILE")]["path"] = format!("{id}.c").into();
        }
        objects["MID_FILE"]["path"] = "MID.swift".into();
        if flag_setting != "NONE" {
            let flag = r#"-fmodule-map-file="$(PROJECT_DIR)/ModuleMaps/Mid-deps.modulemap""#;
            let setting = if flag_setting == "COMMENTED" {
                "OTHER_CFLAGS"
            } else {
                flag_setting
            };
            objects["MID_DEBUG"]["buildSettings"][setting] = if flag_setting == "OTHER_SWIFT_FLAGS"
            {
                serde_json::json!(["$(inherited)", "-Xcc", flag])
            } else {
                serde_json::json!(["$(inherited)", flag])
            };
        }
        objects.insert("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["LOW", "MID", "OTHER"]}));
        objects.insert("PROJECT_CONFIGS".into(), serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG"]}));
        objects.insert("PROJECT_DEBUG".into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {"SDKROOT": "macosx"}}));
        let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
        let source = format!(
            r#"{}
def workspace_root():
    return "/repo"
def host_which(name):
    return "/tools/" + name
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return "/sdk"
def host_file_exists(path):
    return path.endswith(".c") or path.endswith(".swift") or path.endswith(".h") or path.endswith(".modulemap")
def host_file_read(path):
    if path.endswith("MID.swift"):
        return "import Unrelated\n"
    if path.endswith("/Mid-deps.modulemap"):
        declaration = 'extern /* gap */ module\nthird_party_Low "Low Maps/Low.modulemap"\n'
        return '/* extern module third_party_Low "obsolete.modulemap" */\n// extern module third_party_Low "obsolete.modulemap"\n' if {commented} else declaration
    if path.endswith("/Low Maps/Low.modulemap"):
        return 'module third_party_Low {{\nheader "../../Headers/Low.h"\nexport *\n}}\n'
    fail("unexpected read: " + path)
ctx = {{"label": {{"package": "app", "name": "xcode", "id": "app/xcode"}}, "attr": {{"project": "Repro.xcodeproj"}}}}
specs = _xcode_workspace_resolver(ctx)["targets"]
selected = {{spec["name"]: [spec["attrs"].get("modulemap"), spec["attrs"].get("modulemap_headers")] for spec in specs}}
selected["consumer_deps"] = [spec["deps"] for spec in specs if spec["name"] == "Mid"][0]
low = [spec for spec in specs if spec["name"] == "third-party-Low"][0]
low["attrs"]["xcode_developer_dir"] = "/opt/Xcode/Developer"
provider = _apple_library_impl({{"label": {{"package": "app", "name": low["name"], "id": "app/" + low["name"]}}, "attr": low["attrs"], "srcs": low["srcs"], "deps": [], "build_dir": ".struo/out/app", "verb": "build"}})
selected["compiled_map"] = provider["modulemap"]
mid = [spec for spec in specs if spec["name"] == "Mid"][0]
mid["attrs"]["xcode_developer_dir"] = "/opt/Xcode/Developer"
_apple_library_impl({{"label": {{"package": "app", "name": "Mid", "id": "app/Mid"}}, "attr": mid["attrs"], "srcs": mid["srcs"], "deps": [provider], "build_dir": ".struo/out/app/Mid", "verb": "build"}})
result = _json_encode(selected)
"#,
            xcode_prelude_source(),
            commented = if flag_setting == "COMMENTED" {
                "True"
            } else {
                "False"
            },
        );
        let (store, result) = with_active_store(store_for(workspace.path(), "app"), || {
            eval_prelude_source_to_repr(source)
        });
        let result = result.unwrap();
        let result: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            result["consumer_deps"],
            serde_json::json!(["./third-party-Low"])
        );
        assert_eq!(
            result["third-party-Low"],
            if ["NONE", "COMMENTED"].contains(&flag_setting) {
                serde_json::json!([null, null])
            } else {
                serde_json::json!(["app/ModuleMaps/Low Maps/Low.modulemap", ["Headers/Low.h"]])
            },
            "{flag_setting}: {result}"
        );
        assert!(
            result["Unrelated"] == serde_json::json!([null, null]),
            "unrelated same-name module: {result}"
        );
        assert!(
            result["Mid"] == serde_json::json!([null, null]),
            "consumer must retain its own module: {result}"
        );
        let expected_map = if ["NONE", "COMMENTED"].contains(&flag_setting) {
            ".struo/out/app/module.modulemap"
        } else {
            "app/ModuleMaps/Low Maps/Low.modulemap"
        };
        assert_eq!(result["compiled_map"], expected_map);
        let compiler = store
            .actions
            .iter()
            .find(|action| action.argv.iter().any(|arg| arg == "-c"))
            .expect("Clang action");
        assert!(compiler.inputs.contains(&"app/Headers/Low.h".to_string()));
        assert!(compiler.inputs.contains(&expected_map.to_string()));
        assert!(compiler
            .argv
            .contains(&format!("-fmodule-map-file={expected_map}")));
        assert!(!compiler
            .inputs
            .iter()
            .any(|path| path.starts_with("app/app/")));
        let swift = action_by_identifier(&store, "swift_module_compile_Mid");
        assert!(swift.inputs.contains(&expected_map.to_string()));
        assert!(swift
            .argv
            .windows(2)
            .any(|args| args == ["-Xcc", &format!("-fmodule-map-file={expected_map}")]));
        if !["NONE", "COMMENTED"].contains(&flag_setting) {
            assert!(!swift
                .argv
                .iter()
                .any(|arg| arg == "-fmodule-map-file=.struo/out/app/module.modulemap"));
        }
    }
}

#[allow(clippy::too_many_lines)]
fn build_xcode_swift_debug_actions(
    settings: &[(&str, &str)],
    extra_flags: &str,
    response: Option<&str>,
) -> AnalysisStore {
    let workspace = TempDir::new().unwrap();
    let mut objects = native_target(
        "APP",
        "App",
        "com.apple.product-type.application",
        &["SHARED", "WIDGET", "FRAMEWORK"],
        &[],
    );
    objects.extend(native_target(
        "WIDGET",
        "Widget",
        "com.apple.product-type.app-extension",
        &[],
        &[],
    ));
    objects.extend(native_target(
        "SHARED",
        "Shared",
        "com.apple.product-type.library.static",
        &[],
        &[],
    ));
    objects.extend(native_target(
        "FRAMEWORK",
        "Framework",
        "com.apple.product-type.framework",
        &[],
        &[],
    ));
    for (id, name) in [("FRAMEWORK", "Framework"), ("SHARED", "Shared")] {
        let source = format!("{name}.c");
        let file_ref = format!("{id}_C");
        let build_file = format!("{id}_C_BUILD");
        objects.insert(
            file_ref.clone(),
            serde_json::json!({"isa": "PBXFileReference", "sourceTree": "<group>", "path": source}),
        );
        objects.insert(
            build_file.clone(),
            serde_json::json!({"isa": "PBXBuildFile", "fileRef": file_ref}),
        );
        objects[&format!("{id}_SOURCES")]["files"]
            .as_array_mut()
            .unwrap()
            .push(build_file.into());
        std::fs::write(workspace.path().join(source), "").unwrap();
    }
    for name in ["App", "Widget", "Shared", "Framework"] {
        std::fs::write(workspace.path().join(format!("{name}.swift")), "").unwrap();
    }
    if let Some(response) = response {
        std::fs::write(
            workspace.path().join("SwiftFlags.rsp"),
            "@\"Debug Flags.rsp\"\n",
        )
        .unwrap();
        std::fs::write(workspace.path().join("Debug Flags.rsp"), response).unwrap();
        std::fs::write(workspace.path().join("LinkFlags.rsp"), "").unwrap();
    }
    let mut build_settings =
        serde_json::json!({"SDKROOT": "iphoneos", "IPHONEOS_DEPLOYMENT_TARGET": "18.0"});
    for (name, value) in settings {
        build_settings[*name] = (*value).into();
    }
    if !extra_flags.is_empty() {
        for id in ["APP_DEBUG", "SHARED_DEBUG", "WIDGET_DEBUG"] {
            objects[id]["buildSettings"]["OTHER_SWIFT_FLAGS"] = extra_flags.into();
        }
    }
    objects.insert("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["APP", "WIDGET", "SHARED", "FRAMEWORK"]}));
    objects.insert(
        "PROJECT_CONFIGS".into(),
        serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG"]}),
    );
    objects.insert("PROJECT_DEBUG".into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": build_settings}));
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = format!(
        r#"{}
def host_which(name):
    return "/tools/" + name
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if "xcodebuild" in argv and "-version" in argv:
        return "Xcode 27.2\nBuild version 27B52\n"
    if "--find" in argv:
        return "/tools/" + argv[-1]
    if "--show-sdk-path" in argv:
        return "/sdks/iPhoneSimulator.sdk"
    if "--version" in argv:
        return "Swift version test"
    if "-print-resource-dir" in argv:
        return "/tools/resource"
    fail("unexpected tool probe: " + str(argv))
def host_file_exists(path):
    return path == "/tools/tapi" or host_path_exists(path)
def build(spec, deps):
    name = spec["name"]
    ctx = {{"label": {{"package": "", "id": name, "name": name}}, "attr": spec["attrs"],
           "srcs": spec["srcs"], "deps": deps, "build_dir": ".struo/out/" + name, "verb": "build"}}
    if name == "Framework":
        return _apple_framework_impl(ctx)
    return _apple_library_impl(ctx) if name == "Shared" else _apple_application_impl(ctx)
seed = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Demo.xcodeproj"}}}}
targets = {{target["name"]: target for target in _xcode_workspace_resolver(seed)["targets"]}}
library = build(targets["Shared"], [])
extension = build(targets["Widget"], [])
framework = build(targets["Framework"], [])
app = build(targets["App"], [library, extension, framework])
result = repr(app["app_path"])
"#,
        xcode_prelude_source(),
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    store
}

fn assert_xcode_swift_debug_actions(
    settings: &[(&str, &str)],
    extra_flags: &str,
    expected: &[&str; 4],
) -> AnalysisStore {
    let store = build_xcode_swift_debug_actions(settings, extra_flags, None);
    for (id, debug) in [
        "swift_module_compile_Shared",
        "swift_module_compile_Framework",
        "apple_application_compile_App",
        "apple_application_compile_Widget",
    ]
    .into_iter()
    .zip(expected)
    {
        let compile = action_by_identifier(&store, id);
        let debug_flags: Vec<_> = compile
            .argv
            .iter()
            .map(String::as_str)
            .filter(|flag| matches!(*flag, "-g" | "-gnone"))
            .collect();
        assert_eq!(debug_flags.last().copied().unwrap_or(""), *debug, "{id}");
        assert!(compile.cacheable, "{id}");
        assert!(
            compile
                .argv
                .windows(2)
                .any(|args| args == ["-debug-prefix-map", "{{struo.execution_root}}=."]),
            "{id}"
        );
        if id.starts_with("apple_application") {
            if *debug == "-g" {
                assert!(
                    compile
                        .argv
                        .windows(2)
                        .any(|args| args == ["-Xfrontend", "-g"]),
                    "{id}"
                );
            }
            assert!(
                compile.argv.windows(4).any(|args| args
                    == [
                        "-Xlinker",
                        "-oso_prefix",
                        "-Xlinker",
                        "{{struo.execution_root}}/",
                    ]),
                "{id}"
            );
            if compile
                .argv
                .iter()
                .any(|flag| flag == "-whole-module-optimization")
            {
                let map_path = compile
                    .argv
                    .windows(2)
                    .find(|args| args[0] == "-output-file-map")
                    .map(|args| &args[1]);
                if *debug == "-g" {
                    let map_action =
                        action_by_identifier(&store, &format!("write_path:{}", map_path.unwrap()));
                    let Some(DeclaredActionOperation::WriteFile { bytes, .. }) =
                        &map_action.operation
                    else {
                        panic!("expected the compiler output file map");
                    };
                    let map: serde_json::Value = serde_json::from_slice(bytes).unwrap();
                    let object = map[""]["object"].as_str().unwrap();
                    let object_dir = object
                        .strip_suffix("/Module.o")
                        .unwrap_or_else(|| panic!("{id}: {map}"));
                    assert!(
                        compile.outputs.iter().any(|output| output == object_dir),
                        "{id}: output map references an undeclared output directory: {object_dir}"
                    );
                } else {
                    assert!(map_path.is_none(), "{id}");
                }
            }
        }
    }
    store
}

macro_rules! xcode_swift_debug_cases {
    ($($name:ident: $settings:expr, $extra_flags:expr, $expected:expr;)*) => {
        $(
            #[test]
            fn $name() {
                assert_xcode_swift_debug_actions(&$settings, $extra_flags, &$expected);
            }
        )*
    };
}

xcode_swift_debug_cases! {
    xcode_swift_debug_actions_dwarf:
        [("DEBUG_INFORMATION_FORMAT", "dwarf")], "", ["-g", "-g", "-g", "-g"];
    xcode_swift_debug_actions_disabled:
        [("GCC_GENERATE_DEBUGGING_SYMBOLS", "NO"),
         ("SWIFT_OPTIMIZATION_LEVEL", "-O"), ("SWIFT_COMPILATION_MODE", "wholemodule")], "", ["", "", "", ""];
    xcode_swift_debug_actions_explicit_compiler_override:
        [("DEBUG_INFORMATION_FORMAT", "dwarf")], "-gnone", ["-g", "-g", "-g", "-g"];
    xcode_swift_debug_actions_whole_module:
        [("DEBUG_INFORMATION_FORMAT", "dwarf"), ("SWIFT_COMPILATION_MODE", "wholemodule")], "", ["-g", "-g", "-g", "-g"];
    xcode_swift_debug_actions_unconfigured:
        [], "", ["-g", "-g", "-g", "-g"];
    xcode_swift_debug_actions_unconfigured_optimized:
        [("SWIFT_OPTIMIZATION_LEVEL", "-O"), ("SWIFT_COMPILATION_MODE", "wholemodule")], "", ["-g", "-g", "-g", "-g"];
    xcode_swift_debug_actions_blank_format:
        [("DEBUG_INFORMATION_FORMAT", "")], "", ["", "", "", ""];
    xcode_swift_debug_actions_explicit_swift_format:
        [("DEBUG_INFORMATION_FORMAT", "dwarf"), ("SWIFT_DEBUG_INFORMATION_FORMAT", "none")], "", ["", "", "", ""];
}

#[test]
fn xcode_swift_debug_actions_follow_nested_response_contents() {
    for (settings, response, emits_debug) in [
        (None, "-whole-module-optimization\n", true),
        (None, "-whole-module-optimization '-gnone'\n", true),
        (
            Some(("DEBUG_INFORMATION_FORMAT", "")),
            "-DRESPONSE_SWITCH\n",
            false,
        ),
        (
            Some(("GCC_GENERATE_DEBUGGING_SYMBOLS", "NO")),
            "-DRESPONSE_SWITCH\n",
            false,
        ),
    ] {
        let settings: Vec<_> = settings.into_iter().collect();
        let store = build_xcode_swift_debug_actions(&settings, "@SwiftFlags.rsp", Some(response));
        let app = action_by_identifier(&store, "apple_application_compile_App");
        assert!(app.argv.iter().any(|arg| arg.ends_with("SwiftFlags.rsp")));
        for path in ["SwiftFlags.rsp", "Debug Flags.rsp"] {
            assert!(app.inputs.iter().any(|input| input == path), "{path}");
            for id in [
                "swift_module_compile_Shared",
                "apple_application_compile_Widget",
            ] {
                let compile = action_by_identifier(&store, id);
                assert!(
                    compile.inputs.iter().any(|input| input == path),
                    "{id}: {path}"
                );
            }
        }
        assert_eq!(
            app.argv.windows(2).any(|args| args == ["-Xfrontend", "-g"]),
            emits_debug
        );
        assert_eq!(
            app.outputs
                .iter()
                .any(|path| path.ends_with("Objects/Swift")),
            emits_debug
        );
    }
}

#[test]
fn xcode_swift_debug_actions_split_link_tracks_nested_swift_response_files() {
    let store = build_xcode_swift_debug_actions(
        &[("OTHER_LDFLAGS", "@LinkFlags.rsp")],
        "@SwiftFlags.rsp",
        Some("-gnone\n"),
    );
    let link = action_by_identifier(&store, "apple_application_link_App");
    assert!(link.argv.iter().any(|arg| arg == "@SwiftFlags.rsp"));
    for path in ["SwiftFlags.rsp", "Debug Flags.rsp"] {
        assert!(link.inputs.iter().any(|input| input == path), "{path}");
    }
}

#[test]
fn xcode_swift_actions_distinguish_missing_and_empty_optimization() {
    for (settings, expected) in [
        (&[][..], vec!["-O"]),
        (&[("SWIFT_OPTIMIZATION_LEVEL", "")][..], vec![]),
        (
            &[("SWIFT_OPTIMIZATION_LEVEL", "-Onone")][..],
            vec!["-Onone"],
        ),
        (&[("OTHER_SWIFT_FLAGS", "-Onone")][..], vec!["-O", "-Onone"]),
        (
            &[
                ("SWIFT_OPTIMIZATION_LEVEL", "-Onone"),
                ("OTHER_SWIFT_FLAGS", "-O"),
            ][..],
            vec!["-Onone", "-O"],
        ),
    ] {
        for pure_framework in [false, true] {
            let mut settings = settings.to_vec();
            if pure_framework {
                settings.push(("EXCLUDED_SOURCE_FILE_NAMES", "Framework.c"));
            }
            let store = build_xcode_swift_debug_actions(&settings, "", None);
            for id in [
                "swift_module_compile_Shared",
                if pure_framework {
                    "apple_framework_compile_Framework"
                } else {
                    "swift_module_compile_Framework"
                },
                "apple_application_compile_App",
                "apple_application_compile_Widget",
            ] {
                let action = action_by_identifier(&store, id);
                let optimization: Vec<_> = action
                    .argv
                    .iter()
                    .map(String::as_str)
                    .filter(|flag| matches!(*flag, "-O" | "-Onone" | "-Osize" | "-Ounchecked"))
                    .collect();
                assert_eq!(optimization, expected, "{id}: {settings:?}");
            }
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn xcode_clang_actions_preserve_native_optimization_and_debug_settings() {
    for (settings, compile_flags, link_flags) in [
        (vec![], vec!["-Os", "-g"], vec!["-Os"]),
        (
            vec![("GCC_OPTIMIZATION_LEVEL", "")],
            vec!["-O", "-g"],
            vec![],
        ),
        (
            vec![("GCC_OPTIMIZATION_LEVEL", "0")],
            vec!["-O0", "-g"],
            vec!["-O0"],
        ),
        (
            vec![("GCC_OPTIMIZATION_LEVEL", "2")],
            vec!["-O2", "-g"],
            vec!["-O2"],
        ),
        (
            vec![("GCC_OPTIMIZATION_LEVEL", "s")],
            vec!["-Os", "-g"],
            vec!["-Os"],
        ),
        (
            vec![("GCC_GENERATE_DEBUGGING_SYMBOLS", "NO")],
            vec!["-Os", "-g0"],
            vec!["-Os"],
        ),
        (
            vec![("DEBUG_INFORMATION_FORMAT", "")],
            vec!["-Os", "-g0"],
            vec!["-Os"],
        ),
        (
            vec![("OTHER_CFLAGS", "-O1 -g0")],
            vec!["-Os", "-g", "-O1", "-g0"],
            vec!["-Os"],
        ),
    ] {
        for (product, extension) in [("tool", "c"), ("application", "c"), ("application", "cpp")] {
            let workspace = TempDir::new().unwrap();
            let mut objects = native_target(
                "TARGET",
                "Native",
                &format!("com.apple.product-type.{product}"),
                &[],
                &[],
            );
            let path = format!("Native.{extension}");
            objects["TARGET_FILE"]["path"] = path.clone().into();
            std::fs::write(workspace.path().join(path), "int main() { return 42; }").unwrap();
            let mut build_settings =
                serde_json::json!({"SDKROOT": "macosx", "MACOSX_DEPLOYMENT_TARGET": "14.0"});
            for (name, value) in &settings {
                build_settings[*name] = (*value).into();
            }
            objects.insert("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["TARGET"]}));
            objects.insert("PROJECT_CONFIGS".into(), serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG"]}));
            objects.insert("PROJECT_DEBUG".into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": build_settings}));
            let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
            let source = format!(
                r#"{}
def host_which(name):
    return "/tools/" + name
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if "xcodebuild" in argv and "-version" in argv:
        return "Xcode 27.2\nBuild version 27B52\n"
    if "--find" in argv:
        return "/tools/" + argv[-1]
    if "--show-sdk-path" in argv:
        return "/sdks/MacOSX.sdk"
    if "--version" in argv:
        return "Swift version test"
    if "-print-resource-dir" in argv:
        return "/tools/resource"
    fail("unexpected tool probe: " + str(argv))
seed = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Demo.xcodeproj"}}}}
spec = _xcode_workspace_resolver(seed)["targets"][0]
ctx = {{"label": {{"package": "", "id": spec["name"], "name": spec["name"]}}, "attr": spec["attrs"], "srcs": spec["srcs"], "deps": [], "build_dir": ".struo/out/Native", "verb": "build"}}
provider = _apple_executable_impl(ctx) if {product:?} == "tool" else _apple_application_impl(ctx)
result = repr(provider["product_name"])
"#,
                xcode_prelude_source()
            );
            let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
                eval_prelude_source_to_repr(source)
            });
            result.unwrap();
            let relevant = |argv: &[String]| {
                argv.iter()
                    .filter(|arg| arg.starts_with("-O") || matches!(arg.as_str(), "-g" | "-g0"))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let compile = store
                .actions
                .iter()
                .find(|action| action.argv.iter().any(|arg| arg == "-c"))
                .unwrap();
            let link = store
                .actions
                .iter()
                .find(|action| {
                    action.argv.iter().any(|arg| arg == "-o")
                        && !action.argv.iter().any(|arg| arg == "-c")
                })
                .unwrap();
            assert_eq!(
                relevant(&compile.argv),
                compile_flags,
                "compile {product}/{extension}: {settings:?}"
            );
            assert_eq!(
                relevant(&link.argv),
                link_flags,
                "link {product}/{extension}: {settings:?}"
            );
        }
    }
}

#[test]
fn xcode_frameworks_generate_link_stubs_unless_the_project_opts_out() {
    for (settings, stubbed) in [
        (vec![], true),
        (
            vec![("GENERATE_INTERMEDIATE_TEXT_BASED_STUBS", "NO")],
            false,
        ),
        (vec![("INLINE_PRIVATE_FRAMEWORKS", "YES")], false),
    ] {
        let store = build_xcode_swift_debug_actions(&settings, "", None);
        assert_eq!(
            store.actions.iter().any(|action| {
                action.identifier.as_deref() == Some("apple_framework_link_stub_Framework")
            }),
            stubbed,
            "{settings:?}"
        );
    }
}

#[test]
fn xcode_swift_framework_emits_debug_information_and_retains_objects() {
    for (settings, expected) in [
        (vec![], "-g"),
        (vec![("SWIFT_COMPILATION_MODE", "wholemodule")], "-g"),
        (vec![("GCC_GENERATE_DEBUGGING_SYMBOLS", "NO")], ""),
        (vec![("DEBUG_INFORMATION_FORMAT", "")], ""),
        (vec![("OTHER_SWIFT_FLAGS", "-gnone")], "-g"),
        (
            vec![("OTHER_SWIFT_FLAGS", "-Xfrontend -gline-tables-only")],
            "-g",
        ),
    ] {
        let mut settings = settings;
        settings.push(("EXCLUDED_SOURCE_FILE_NAMES", "Framework.c"));
        let store = build_xcode_swift_debug_actions(&settings, "", None);
        let action = action_by_identifier(&store, "apple_framework_compile_Framework");
        let debug = action.argv.iter().rfind(|arg| {
            matches!(
                arg.as_str(),
                "-g" | "-gnone" | "-gline-tables-only" | "-gdwarf-types"
            )
        });
        assert_eq!(debug.map_or("", String::as_str), expected, "{settings:?}");
        if !expected.is_empty() && expected != "-gnone" {
            assert!(
                action
                    .outputs
                    .iter()
                    .any(|path| path.ends_with("/Objects/Swift")),
                "debug objects must survive the compiler process: {settings:?}"
            );
        }
    }
}

#[test]
fn xcode_swift_debug_actions_library_and_framework_follow_native_opt_outs() {
    let unset = build_xcode_swift_debug_actions(&[], "", None);
    for settings in [
        [("DEBUG_INFORMATION_FORMAT", "dwarf")],
        [("DEBUG_INFORMATION_FORMAT", "")],
        [("GCC_GENERATE_DEBUGGING_SYMBOLS", "NO")],
    ] {
        let configured = build_xcode_swift_debug_actions(&settings, "", None);
        for id in [
            "swift_module_compile_Shared",
            "swift_module_compile_Framework",
        ] {
            let baseline = action_by_identifier(&unset, id);
            let action = action_by_identifier(&configured, id);
            assert!(baseline.argv.iter().any(|flag| flag == "-g"), "{id}");
            assert_eq!(
                action.argv.iter().any(|flag| flag == "-g"),
                settings[0].1 == "dwarf",
                "{id}: {settings:?}"
            );
            let expected: Vec<_> = baseline
                .argv
                .iter()
                .enumerate()
                .filter(|(index, flag)| {
                    settings[0].1 == "dwarf"
                        || (flag.as_str() != "-g"
                            && !(flag.as_str() == "-Xfrontend"
                                && baseline.argv.get(index + 1).map(String::as_str) == Some("-g")))
                })
                .map(|(_, flag)| flag)
                .collect();
            assert_eq!(
                action.argv.iter().collect::<Vec<_>>(),
                expected,
                "{id}: {settings:?}"
            );
        }
        for id in [
            "clang_compile_Shared_Shared.c",
            "clang_compile_Framework_Framework.c",
        ] {
            let action = action_by_identifier(&configured, id);
            let debug = action
                .argv
                .iter()
                .rfind(|flag| matches!(flag.as_str(), "-g" | "-g0"))
                .unwrap();
            assert_eq!(
                debug,
                if settings[0].1 == "dwarf" {
                    "-g"
                } else {
                    "-g0"
                },
                "{id}: {settings:?}"
            );
            assert!(action.argv.iter().any(|flag| flag == "-Os"), "{id}");
        }
    }
}

#[test]
fn xcode_swift_debug_actions_release_opt_outs_match() {
    let release = [
        ("SWIFT_OPTIMIZATION_LEVEL", "-O"),
        ("SWIFT_COMPILATION_MODE", "wholemodule"),
    ];
    let blank = assert_xcode_swift_debug_actions(
        &[release[0], release[1], ("DEBUG_INFORMATION_FORMAT", "")],
        "",
        &["", "", "", ""],
    );
    let disabled = assert_xcode_swift_debug_actions(
        &[
            release[0],
            release[1],
            ("DEBUG_INFORMATION_FORMAT", "dwarf"),
            ("GCC_GENERATE_DEBUGGING_SYMBOLS", "NO"),
        ],
        "",
        &["", "", "", ""],
    );
    for id in [
        "apple_application_compile_App",
        "apple_application_compile_Widget",
    ] {
        let blank = action_by_identifier(&blank, id);
        let disabled = action_by_identifier(&disabled, id);
        assert_eq!(disabled.argv, blank.argv, "{id}");
        assert_eq!(disabled.outputs, blank.outputs, "{id}");
    }
}

fn native_target(
    id: &str,
    name: &str,
    product: &str,
    deps: &[&str],
    test_settings: &[(&str, &str)],
) -> serde_json::Map<String, serde_json::Value> {
    let mut entries = serde_json::Map::new();
    let configs = format!("{id}_CONFIGS");
    let mut debug = serde_json::json!({"PRODUCT_NAME": name, "PRODUCT_BUNDLE_IDENTIFIER": format!("dev.example.{name}"), "GENERATE_INFOPLIST_FILE": "YES", "DEFINES_MODULE": "YES"});
    if name == "ReaderTests" {
        debug["TEST_HOST"] = "$(BUILT_PRODUCTS_DIR)/Reader.app/Contents/MacOS/Reader".into();
    }
    let mut test = debug.clone();
    for (key, value) in test_settings {
        test[*key] = (*value).into();
    }
    entries.insert(
        format!("{id}_DEBUG"),
        serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": debug}),
    );
    entries.insert(
        format!("{id}_TEST"),
        serde_json::json!({"isa": "XCBuildConfiguration", "name": "Test", "buildSettings": test}),
    );
    entries.insert(configs.clone(), serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": [format!("{id}_DEBUG"), format!("{id}_TEST")], "defaultConfigurationName": "Debug"}));
    entries.insert(format!("{id}_FILE"), serde_json::json!({"isa": "PBXFileReference", "sourceTree": "<group>", "path": format!("{name}.swift")}));
    entries.insert(
        format!("{id}_BUILD_FILE"),
        serde_json::json!({"isa": "PBXBuildFile", "fileRef": format!("{id}_FILE")}),
    );
    entries.insert(
        format!("{id}_SOURCES"),
        serde_json::json!({"isa": "PBXSourcesBuildPhase", "files": [format!("{id}_BUILD_FILE")]}),
    );
    let mut dependencies = Vec::new();
    for dep in deps {
        entries.insert(
            format!("{id}_DEP_{dep}"),
            serde_json::json!({"isa": "PBXTargetDependency", "target": dep}),
        );
        dependencies.push(format!("{id}_DEP_{dep}"));
    }
    entries.insert(id.to_string(), serde_json::json!({"isa": "PBXNativeTarget", "name": name, "productType": product, "buildConfigurationList": configs, "buildPhases": [format!("{id}_SOURCES")], "dependencies": dependencies}));
    entries
}

fn link_runpaths(action: &DeclaredAction) -> Vec<&str> {
    action
        .argv
        .windows(4)
        .filter(|args| args[..3] == ["-Xlinker", "-rpath", "-Xlinker"])
        .map(|args| args[3].as_str())
        .collect()
}

fn xcode_runpath_action_source(workspace_root: &str, pbxproj: &str, manual: bool) -> String {
    format!(
        r#"{}
def workspace_root():
    return {workspace_root:?}
def host_which(name):
    return "/tools/" + name
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if "--find" in argv:
        return "/tools/" + argv[-1]
    if "--show-sdk-path" in argv:
        return "/sdk"
    if argv == ["xcrun", "xcodebuild", "-version"]:
        return "Xcode 16.2\nBuild version 16C5032a"
    if "--version" in argv:
        return "Swift version test"
    if "-print-resource-dir" in argv:
        return "/tools/resource"
    fail("unexpected host_command: " + str(argv))
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Runpaths.xcodeproj"}}}}
def build(name, attrs, srcs):
    attrs["xcode_developer_dir"] = "/opt/Xcode/Developer"
    _apple_application_impl({{"label": {{"package": "", "name": name, "id": name}}, "attr": attrs, "srcs": srcs, "deps": [], "build_dir": ".struo/out/" + name, "verb": "build"}})
def build_products():
    spec = _xcode_workspace_resolver(ctx)["targets"][0]
    build("Widget", spec["attrs"], spec["srcs"])
    if {manual}:
        build("Manual", {{"platform": "ios", "bundle_id": "dev.example.Manual", "application_extension": True, "linkopts": ["-Xlinker", "-rpath", "-Xlinker", "@loader_path/Custom"]}}, ["Widget.swift"])
build_products()
result = repr(True)
"#,
        xcode_prelude_source(),
        manual = if manual { "True" } else { "False" },
    )
}

#[test]
fn xcode_extension_link_preserves_configured_runpaths() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("Widget.swift"), "").unwrap();
    let cases: [(&str, serde_json::Value, &[&str]); 3] = [
        (
            "inherited, expanded, and quoted",
            serde_json::json!([
                "$(inherited)",
                "$(PATHS)",
                "\"@loader_path/Extra Frameworks\""
            ]),
            &[
                "@loader_path/Common",
                "@loader_path/First",
                "@loader_path/Second",
                "@executable_path/../../Frameworks",
                "@loader_path/Extra Frameworks",
            ],
        ),
        (
            "single custom path",
            serde_json::json!("@loader_path/Custom"),
            &["@loader_path/Custom"],
        ),
        ("unset", serde_json::Value::Null, &[]),
    ];
    for (case, runpaths, expected) in cases {
        let mut objects = native_target(
            "WIDGET",
            "Widget",
            "com.apple.product-type.app-extension",
            &[],
            &[],
        );
        let mut project_settings = serde_json::json!({"SDKROOT": "iphoneos"});
        if runpaths.is_array() {
            project_settings["LD_RUNPATH_SEARCH_PATHS"] = "@loader_path/Common".into();
            objects["WIDGET_DEBUG"]["buildSettings"]["PATHS"] =
                "@loader_path/First @loader_path/Second @executable_path/../../Frameworks".into();
        }
        if !runpaths.is_null() {
            objects["WIDGET_DEBUG"]["buildSettings"]["LD_RUNPATH_SEARCH_PATHS"] = runpaths;
        }
        objects.insert("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["WIDGET"]}));
        objects.insert(
            "PROJECT_CONFIGS".into(),
            serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG"]}),
        );
        objects.insert("PROJECT_DEBUG".into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": project_settings}));
        let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
        let source = xcode_runpath_action_source(
            workspace.path().to_str().unwrap(),
            &pbxproj,
            case == "single custom path",
        );
        let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(source)
        });
        result.unwrap();
        assert_eq!(
            link_runpaths(action_by_identifier(
                &store,
                "apple_application_compile_Widget"
            )),
            expected,
            "{case}"
        );
        if case == "single custom path" {
            assert_eq!(
                link_runpaths(action_by_identifier(
                    &store,
                    "apple_application_compile_Manual"
                )),
                ["@executable_path/Frameworks", "@loader_path/Custom"]
            );
        }
    }
}

#[test]
fn xcode_unit_tests_preserve_the_authored_copy_in_a_mixed_framework_collision() {
    let unit_test = "com.apple.product-type.bundle.unit-test";
    let mut objects = native_target("TEST", "Tests", unit_test, &["SOURCE"], &[]);
    objects.extend(native_target(
        "LINK_ONLY",
        "LinkOnlyTests",
        unit_test,
        &["SOURCE"],
        &[],
    ));
    objects.extend(native_target(
        "SOURCE",
        "Source",
        "com.apple.product-type.framework",
        &[],
        &[],
    ));
    for id in ["TEST_DEBUG", "LINK_ONLY_DEBUG", "SOURCE_DEBUG"] {
        objects[id]["buildSettings"]["SDKROOT"] = "iphoneos".into();
    }
    objects["TEST"]["buildPhases"] = serde_json::json!(["TEST_SOURCES", "LINK", "COPY"]);
    objects["SOURCE"]["productReference"] = "PUBLIC_PRODUCT".into();
    let copy_entries = serde_json::json!({
        "ROOT": {"isa": "PBXProject", "targets": ["TEST", "LINK_ONLY", "SOURCE"]},
        "LINK": {"isa": "PBXFrameworksBuildPhase", "files": ["BINARY_LINK"]},
        "COPY": {"isa": "PBXCopyFilesBuildPhase", "dstSubfolderSpec": "10", "files": ["SOURCE_COPY", "BINARY_WATCH_COPY"]},
        "BINARY_LINK": {"isa": "PBXBuildFile", "fileRef": "BINARY"},
        "BINARY_WATCH_COPY": {"isa": "PBXBuildFile", "fileRef": "BINARY", "platformFilter": "watchos"},
        "SOURCE_COPY": {"isa": "PBXBuildFile", "fileRef": "PUBLIC_PRODUCT"},
        "BINARY": {"isa": "PBXFileReference", "path": "Vendor/Shared.xcframework", "sourceTree": "<group>"},
        "PUBLIC_PRODUCT": {"isa": "PBXFileReference", "path": "Shared.framework", "sourceTree": "BUILT_PRODUCTS_DIR"},
    });
    objects.extend(copy_entries.as_object().unwrap().clone());
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return "/Developer/SDK"
def host_file_exists(path):
    return path.endswith(".swift")
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Example.xcodeproj", "sdk_variant": "simulator"}}}}
targets = _xcode_workspace_resolver(ctx)["targets"]
prebuilt = "Vendor/Shared.xcframework/arm64/Shared.framework"
source = ".struo/out/Source/Shared.framework"
other = ".struo/out/Other/Other.framework"
bundles = [
    {{"path": prebuilt, "label_id": "Binary", "xcframework": True}},
    {{"path": source, "label_id": "Source"}},
    {{"path": other, "label_id": "Other"}},
]
def paths(name, hosted = False):
    attrs = [target["attrs"] for target in targets if target["name"] == name][0]
    bundle_ctx = {{"label": {{"package": "", "id": name}}, "attr": attrs}}
    embedded, external = _apple_test_framework_layout(bundle_ctx, [{{"transitive_framework_bundles": bundles}}], hosted)
    return [_apple_framework_bundle_paths(embedded), _apple_framework_bundle_paths(external)]
result = _json_encode([targets, [paths("Tests"), paths("LinkOnlyTests"), paths("LinkOnlyTests", hosted = True)]])
"#,
    ));
    let (targets, paths): (Vec<struo_frontend::TargetSpec>, serde_json::Value) =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    let schemas = struo_frontend::built_in_target_kind_schemas();
    for target in targets {
        let diagnostics = struo_frontend::validate_target(&target, &schemas);
        assert!(diagnostics.is_empty(), "{}: {diagnostics:?}", target.name);
    }
    let source = ".struo/out/Source/Shared.framework";
    let other = ".struo/out/Other/Other.framework";
    let prebuilt = "Vendor/Shared.xcframework/arm64/Shared.framework";
    assert_eq!(
        paths,
        serde_json::json!([
            [[source, other], []],
            [[other], [prebuilt, source]],
            [[prebuilt, source, other], []],
        ])
    );
}

#[test]
fn xcode_distinguishes_watch_embedding_from_a_build_only_dependency() {
    let application = "com.apple.product-type.application";
    let mut objects = native_target("PHONE", "Phone", application, &["WATCH"], &[]);
    objects.extend(native_target(
        "WATCH",
        "CompanionTarget",
        application,
        &[],
        &[],
    ));
    objects.extend(native_target("MAC", "Unrelated", application, &[], &[]));
    objects["PHONE_DEBUG"]["buildSettings"]["SDKROOT"] = "iphoneos".into();
    objects["WATCH_DEBUG"]["buildSettings"]["SDKROOT"] = "watchos".into();
    objects["MAC_DEBUG"]["buildSettings"]["SDKROOT"] = "macosx".into();
    objects["WATCH_DEBUG"]["buildSettings"]["PRODUCT_NAME"] = "Companion".into();
    objects["WATCH"]["productReference"] = "WATCH_PRODUCT".into();
    objects["MAC"]["productReference"] = "MAC_PRODUCT".into();
    objects.insert("WATCH_PRODUCT".into(), serde_json::json!({"isa": "PBXFileReference", "explicitFileType": "wrapper.application", "sourceTree": "BUILT_PRODUCTS_DIR", "path": "Companion.app"}));
    objects.insert("MAC_PRODUCT".into(), serde_json::json!({"isa": "PBXFileReference", "explicitFileType": "wrapper.application", "sourceTree": "BUILT_PRODUCTS_DIR", "path": "Unrelated.app"}));
    objects.insert(
        "COPY_FILE".into(),
        serde_json::json!({"isa": "PBXBuildFile", "fileRef": "WATCH_PRODUCT"}),
    );
    objects.insert(
        "COPY_MAC".into(),
        serde_json::json!({"isa": "PBXBuildFile", "fileRef": "MAC_PRODUCT"}),
    );
    objects.insert("COPY".into(), serde_json::json!({"isa": "PBXCopyFilesBuildPhase", "name": "ProductsForPairedWatch", "dstSubfolderSpec": "16", "dstPath": "$(CONTENTS_FOLDER_PATH)/Watch", "files": ["COPY_FILE", "COPY_MAC"]}));
    objects.insert(
        "ROOT".into(),
        serde_json::json!({"isa": "PBXProject", "targets": ["PHONE", "WATCH", "MAC"]}),
    );

    for (phases, explicit_deps, expected) in [
        (vec!["PHONE_SOURCES"], vec!["PHONE_DEP_WATCH"], "[]"),
        (
            vec!["PHONE_SOURCES", "COPY"],
            vec!["PHONE_DEP_WATCH"],
            r#"["./CompanionTarget"]"#,
        ),
        (
            vec!["PHONE_SOURCES", "COPY"],
            vec![],
            r#"["./CompanionTarget"]"#,
        ),
    ] {
        objects["PHONE"]["buildPhases"] = serde_json::json!(phases);
        objects["PHONE"]["dependencies"] = serde_json::json!(explicit_deps);
        let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
        let source = package_source(&format!(
            r#"
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return "/Developer/SDK"
def host_file_exists(path):
    return path.endswith(".swift")
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Pair.xcodeproj", "sdk_variant": "device"}}}}
app = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "Phone"][0]
result = repr([app["deps"], app["attrs"].get("watch_applications") or []])
"#,
        ));
        assert_eq!(
            eval_prelude_source_to_repr(source).unwrap(),
            format!(r#"[["./CompanionTarget"], {expected}]"#),
            "Phone must embed only the watch app explicitly copied to its Watch directory"
        );
    }
}

fn shared_framework_sdk_project(without_list: bool) -> serde_json::Map<String, serde_json::Value> {
    let app = "com.apple.product-type.application";
    let framework = "com.apple.product-type.framework";
    let mut objects = native_target("PHONE", "Phone", app, &["SHARED"], &[]);
    objects.extend(native_target("WATCH", "Watch", app, &["SHARED"], &[]));
    objects.extend(native_target("MIRROR", "WatchMirror", app, &[], &[]));
    objects.extend(native_target(
        "UNRELATED",
        "UnrelatedWatchApp",
        app,
        &[],
        &[],
    ));
    objects.extend(native_target("SHARED", "Shared", framework, &[], &[]));
    objects.extend(native_target("SUPPORT", "Support", framework, &[], &[]));
    objects.extend(native_target(
        "VENDOR_SOURCE",
        "Vendor",
        framework,
        &[],
        &[],
    ));
    objects["PHONE_DEBUG"]["buildSettings"]["SDKROOT"] = "iphoneos".into();
    objects["WATCH_DEBUG"]["buildSettings"]["SDKROOT"] = "watchos".into();
    objects["MIRROR_DEBUG"]["buildSettings"]["SDKROOT"] = "watchos".into();
    objects["UNRELATED_DEBUG"]["buildSettings"]["SDKROOT"] = "watchos".into();
    for id in ["SHARED_DEBUG", "SUPPORT_DEBUG", "VENDOR_SOURCE_DEBUG"] {
        let settings = &mut objects[id]["buildSettings"];
        settings["SDKROOT"] = "auto".into();
        settings["SWIFT_ACTIVE_COMPILATION_CONDITIONS[sdk=iphonesimulator*]"] = "PHONE_SDK".into();
        settings["SWIFT_ACTIVE_COMPILATION_CONDITIONS[sdk=watchsimulator*]"] = "WATCH_SDK".into();
    }
    objects["SHARED_DEBUG"]["buildSettings"]["SUPPORTED_PLATFORMS"] =
        serde_json::json!(["iphoneos", "iphonesimulator", "$(inherited)"]);
    objects["SHARED_DEBUG"]["buildSettings"]["SUPPORTED_PLATFORMS[sdk=watchsimulator*]"] =
        "$(inherited)".into();
    let support = &mut objects["SUPPORT_DEBUG"]["buildSettings"];
    support["SUPPORTED_PLATFORMS"] =
        serde_json::json!(["iphoneos", "iphonesimulator", "$(WATCH_SDKS)"]);
    support["WATCH_SDKS"] = serde_json::json!(["watchos", "watchsimulator"]);
    objects.insert(
        "PROJECT_CONFIGS".into(),
        serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG"]}),
    );
    objects.insert(
        "PROJECT_DEBUG".into(),
        serde_json::json!({
            "isa": "XCBuildConfiguration",
            "name": "Debug",
            "buildSettings": {"SUPPORTED_PLATFORMS": "watchos watchsimulator"},
        }),
    );
    objects["SHARED"]["buildPhases"] = serde_json::json!(["SHARED_SOURCES", "SHARED_LINK"]);
    objects["SUPPORT"]["buildPhases"] = serde_json::json!(["SUPPORT_SOURCES", "SUPPORT_LINK"]);
    objects.insert("SUPPORT_PRODUCT".into(), serde_json::json!({"isa": "PBXFileReference", "sourceTree": "BUILT_PRODUCTS_DIR", "path": "Support.framework"}));
    objects.insert("VENDOR".into(), serde_json::json!({"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "Vendor.xcframework"}));
    for (phase, file) in [
        ("SHARED_LINK", "SUPPORT_PRODUCT"),
        ("SUPPORT_LINK", "VENDOR"),
    ] {
        let build_file = format!("{phase}_BUILD_FILE");
        objects.insert(
            phase.into(),
            serde_json::json!({"isa": "PBXFrameworksBuildPhase", "files": [build_file]}),
        );
        objects.insert(
            build_file,
            serde_json::json!({"isa": "PBXBuildFile", "fileRef": file}),
        );
    }
    if without_list {
        for id in ["PROJECT_DEBUG", "SHARED_DEBUG", "SUPPORT_DEBUG"] {
            objects[id]["buildSettings"]
                .as_object_mut()
                .unwrap()
                .remove("SUPPORTED_PLATFORMS");
        }
        objects["SHARED_DEBUG"]["buildSettings"]
            .as_object_mut()
            .unwrap()
            .remove("SUPPORTED_PLATFORMS[sdk=watchsimulator*]");
    }
    objects
}

#[test]
fn xcode_shared_frameworks_follow_each_consumers_sdk() {
    for (app_roots, consumers, products, reachable, without_list) in [
        (
            vec!["PHONE", "WATCH", "MIRROR"],
            vec![
                ("Phone", "ios"),
                ("Watch", "watchos"),
                ("WatchMirror", "watchos"),
            ],
            2,
            2,
            false,
        ),
        (vec!["PHONE"], vec![("Phone", "ios")], 1, 1, false),
        (
            vec!["PHONE", "UNRELATED"],
            vec![("Phone", "ios")],
            1,
            1,
            false,
        ),
        (
            vec!["WATCH", "MIRROR"],
            vec![("Watch", "watchos"), ("WatchMirror", "watchos")],
            2,
            1,
            false,
        ),
        (
            vec!["PHONE", "WATCH"],
            vec![("Phone", "ios"), ("Watch", "watchos")],
            2,
            2,
            true,
        ),
    ] {
        let mut objects = shared_framework_sdk_project(without_list);
        let roots: Vec<_> = app_roots
            .into_iter()
            .chain(["SHARED", "SUPPORT", "VENDOR_SOURCE"])
            .collect();
        let names: Vec<_> = consumers.iter().map(|&(name, _)| name).collect();
        let chains: Vec<_> = consumers
            .iter()
            .map(|(_, platform)| {
                let define = if *platform == "ios" {
                    "PHONE_SDK"
                } else {
                    "WATCH_SDK"
                };
                serde_json::json!([
                    platform,
                    [define],
                    platform,
                    [define],
                    format!("{platform}-simulator")
                ])
            })
            .collect();
        objects.insert(
            "ROOT".into(),
            serde_json::json!({"isa": "PBXProject", "targets": roots, "buildConfigurationList": "PROJECT_CONFIGS"}),
        );
        let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
        assert_eq!(
            inspect_shared_framework_sdk_graph(&pbxproj, &names),
            serde_json::json!([chains, products, products, reachable, reachable])
        );
    }
}

fn inspect_shared_framework_sdk_graph(pbxproj: &str, names: &[&str]) -> serde_json::Value {
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def host_arch():
    return "arm64"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def _apple_plist_file(path):
    return json_decode(_json_encode({{"AvailableLibraries": [
        {{"SupportedPlatform": "ios", "SupportedPlatformVariant": "simulator", "SupportedArchitectures": ["arm64", "x86_64"], "LibraryIdentifier": "ios-simulator", "LibraryPath": "Vendor.framework"}},
        {{"SupportedPlatform": "watchos", "SupportedPlatformVariant": "simulator", "SupportedArchitectures": ["arm64", "x86_64"], "LibraryIdentifier": "watchos-simulator", "LibraryPath": "Vendor.framework"}},
    ]}}))
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if argv[0].endswith("find"):
        return ""
    return "/Developer/SDK"
def _xcode_xcframework_provided_modules(spec):
    return ["Vendor"]
def host_file_exists(path):
    return path.endswith(".swift") or path.endswith("Vendor.xcframework/Info.plist")
def host_path_exists(path):
    return False
def host_file_read(path):
    if path.endswith("/WatchMirror.swift"):
        return "import Shared\n"
    return "import Vendor\n" if path.endswith("/Support.swift") else ""
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Example.xcodeproj"}}}}
targets = {{spec["name"]: spec for spec in _xcode_workspace_resolver(ctx)["targets"]}}
def dep_of_kind(spec, kind):
    return [targets[ref[2:]] for ref in spec["deps"] if targets[ref[2:]]["kind"] == kind][0]
def chain(consumer):
    shared = dep_of_kind(targets[consumer], "apple_framework")
    support = dep_of_kind(shared, "apple_framework")
    vendor = dep_of_kind(support, "apple_xcframework_import")
    if any([targets[ref[2:]]["kind"] == "apple_framework" for ref in support["deps"]]):
        fail("The explicitly linked Vendor slice must take precedence over the same-named source import")
    return [
        shared["attrs"]["platform"],
        shared["attrs"]["swift_defines"],
        support["attrs"]["platform"],
        support["attrs"]["swift_defines"],
        _xcode_xcframework_selected_library(vendor)["LibraryIdentifier"],
    ]
consumers = {names:?}
shared_refs = {{dep_of_kind(targets[consumer], "apple_framework")["name"]: True for consumer in consumers}}
support_refs = {{dep_of_kind(targets[name], "apple_framework")["name"]: True for name in shared_refs}}
result = repr([
    [chain(consumer) for consumer in consumers],
    len([t for t in targets.values() if t["attrs"].get("product_name") == "Shared"]),
    len([t for t in targets.values() if t["attrs"].get("product_name") == "Support"]),
    len(shared_refs),
    len(support_refs),
])
        "#,
    ));
    let observed = eval_prelude_source_to_repr(source).unwrap();
    serde_json::from_str(&observed).unwrap()
}

#[test]
fn xcode_shared_framework_keeps_its_default_sdk() {
    let mut objects = native_target(
        "SHARED",
        "Shared",
        "com.apple.product-type.framework",
        &[],
        &[],
    );
    objects.insert(
        "ROOT".into(),
        serde_json::json!({"isa": "PBXProject", "targets": ["SHARED"]}),
    );
    for (supported, expected) in [
        (
            serde_json::json!("iphoneos iphonesimulator macosx"),
            "macos",
        ),
        (
            serde_json::json!(["iphoneos", "iphonesimulator", "macosx"]),
            "ios",
        ),
    ] {
        objects["SHARED_DEBUG"]["buildSettings"]["SUPPORTED_PLATFORMS"] = supported;
        let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
        let source = package_source(&format!(
            r#"
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return "/Developer/SDK"
def host_file_exists(path):
    return path.endswith(".swift")
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Example.xcodeproj"}}}}
result = repr([[spec["name"], spec["attrs"]["platform"]] for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["kind"] == "apple_framework"])
"#,
        ));
        assert_eq!(
            eval_prelude_source_to_repr(source).unwrap(),
            format!(r#"[["Shared", "{expected}"]]"#),
        );
    }
}

#[test]
fn xcode_inherits_project_development_language_through_target_xcconfigs() {
    let mut objects = native_target(
        "APP",
        "ReproApp",
        "com.apple.product-type.application",
        &[],
        &[],
    );
    objects.insert(
        "ROOT".into(),
        serde_json::json!({"isa": "PBXProject", "developmentRegion": "fr", "targets": ["APP"]}),
    );
    objects.insert(
        "XCCONFIG".into(),
        serde_json::json!({"isa": "PBXFileReference", "path": "Target.xcconfig"}),
    );
    objects["APP_DEBUG"]["baseConfigurationReference"] = "XCCONFIG".into();
    objects["APP_DEBUG"]["buildSettings"]["SDKROOT"] = "macosx".into();
    objects["APP_DEBUG"]["buildSettings"]["INFOPLIST_FILE"] = "Info.plist".into();
    let objects = serde_json::Value::Object(objects).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
objects = json_decode({objects:?})
def _xcode_pbxproj_source(path):
    return _json_encode({{"rootObject": "ROOT", "objects": objects}})
def host_command(argv, **kwargs):
    return _json_encode({{"rootObject": "ROOT", "objects": objects}})
def host_file_exists(path):
    return path.endswith(".swift") or path.endswith(".xcconfig") or path.endswith("/Info.plist")
def host_file_read(path):
    if path.endswith("/Target.xcconfig"):
        return '#include "Inherited.xcconfig"\n'
    if path.endswith("/Inherited.xcconfig"):
        return "DEVELOPMENT_LANGUAGE = $(inherited)\n"
    return "<plist>$(DEVELOPMENT_LANGUAGE)</plist>"
ctx = {{"label": {{"package": "app", "name": "xcode", "id": "app/xcode"}}, "attr": {{"project": "Repro.xcodeproj"}}}}
def development_language(region):
    objects["ROOT"]["developmentRegion"] = region
    app = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "ReproApp"][0]
    return [
        app["attrs"]["info_plist_substitutions"]["DEVELOPMENT_LANGUAGE"],
        json_decode(app["attrs"]["info_plist_entries"]["CFBundleDevelopmentRegion"]),
    ]
result = repr([development_language(region) for region in ["fr", "it"]])
"#,
    ));
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["fr", "fr"], ["it", "it"]]"#,
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn xcode_strip_headers_applies_only_to_the_frameworks_copy_entry() {
    let mut objects = native_target(
        "APP",
        "Embed",
        "com.apple.product-type.application",
        &["FRAMEWORK"],
        &[],
    );
    objects.extend(native_target(
        "FRAMEWORK",
        "RuntimeProducer",
        "com.apple.product-type.framework",
        &[],
        &[],
    ));
    for target in ["APP_DEBUG", "FRAMEWORK_DEBUG"] {
        objects[target]["buildSettings"]["SDKROOT"] = "iphoneos".into();
    }
    objects["FRAMEWORK_DEBUG"]["buildSettings"]["PRODUCT_NAME"] = "RuntimeKit".into();
    objects["FRAMEWORK"]["productReference"] = "PRODUCT".into();
    objects["APP"]["buildPhases"] = serde_json::json!(["APP_SOURCES", "COPY"]);
    objects.insert("PRODUCT".into(), serde_json::json!({"isa": "PBXFileReference", "explicitFileType": "wrapper.framework", "sourceTree": "BUILT_PRODUCTS_DIR", "path": "RuntimeKit.framework"}));
    objects.insert("OTHER_PRODUCT_REF".into(), objects["PRODUCT"].clone());
    objects.insert(
        "ROOT".into(),
        serde_json::json!({"isa": "PBXProject", "targets": ["APP", "FRAMEWORK"]}),
    );

    let strip = &["RemoveHeadersOnCopy"][..];
    let sign = &["CodeSignOnCopy"][..];
    let watch = &["watchos"][..];
    let producer = serde_json::json!(["./RuntimeProducer"]);
    let basename = serde_json::json!(["RuntimeKit.framework"]);
    let marked_producer = Some(&producer);
    let marked_basename = Some(&basename);
    let frameworks_path = "$(FRAMEWORKS_FOLDER_PATH)";
    let built_ref = "OTHER_PRODUCT_REF";
    let schemas = struo_frontend::built_in_target_kind_schemas();
    for (
        attributes,
        destination,
        path,
        platforms,
        product_ref,
        remove_headers,
        deployment,
        expected,
    ) in [
        (
            strip,
            "10",
            "",
            &[][..],
            "PRODUCT",
            "YES",
            None,
            marked_producer,
        ),
        (
            strip,
            "10",
            "",
            &[][..],
            built_ref,
            "YES",
            None,
            marked_basename,
        ),
        (
            strip,
            "16",
            frameworks_path,
            &[][..],
            "PRODUCT",
            "YES",
            None,
            marked_producer,
        ),
        (strip, "10", "Nested", &[][..], "PRODUCT", "YES", None, None),
        (sign, "10", "", &[][..], "PRODUCT", "YES", None, None),
        (strip, "7", "", &[][..], "PRODUCT", "YES", None, None),
        (strip, "10", "", watch, "PRODUCT", "YES", None, None),
        (strip, "10", "", &[][..], "PRODUCT", "NO", None, None),
        (strip, "10", "", &[][..], "PRODUCT", "YES", Some("NO"), None),
        (
            strip,
            "10",
            "",
            &[][..],
            "PRODUCT",
            "YES",
            Some("YES"),
            marked_producer,
        ),
    ] {
        let settings = &mut objects["APP_DEBUG"]["buildSettings"];
        settings["REMOVE_HEADERS_FROM_EMBEDDED_BUNDLES"] = remove_headers.into();
        settings["DEPLOYMENT_POSTPROCESSING"] = deployment.unwrap_or("NO").into();
        objects.insert("COPY_FILE".into(), serde_json::json!({"isa": "PBXBuildFile", "fileRef": product_ref, "platformFilters": platforms, "settings": {"ATTRIBUTES": attributes}}));
        objects.insert("COPY".into(), serde_json::json!({"isa": "PBXCopyFilesBuildPhase", "dstSubfolderSpec": destination, "dstPath": path, "runOnlyForDeploymentPostprocessing": u8::from(deployment.is_some()), "files": ["COPY_FILE"]}));
        let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
        let source = package_source(&format!(
            r#"
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return "/Developer/SDK"
def host_file_exists(path):
    return path.endswith(".swift")
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Embed.xcodeproj", "sdk_variant": "simulator"}}}}
result = _json_encode(_xcode_workspace_resolver(ctx)["targets"])
"#,
        ));
        let targets: Vec<struo_frontend::TargetSpec> =
            serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
        for target in &targets {
            let diagnostics = struo_frontend::validate_target(target, &schemas);
            assert!(diagnostics.is_empty(), "{}: {diagnostics:?}", target.name);
        }
        let app = targets
            .iter()
            .find(|target| target.name == "Embed")
            .unwrap();
        assert_eq!(
            app.attrs.get("_frameworks_without_embedded_headers"),
            expected,
            "{attributes:?}, copy destination {destination}/{path}, filters {platforms:?}, deployment {deployment:?}"
        );
    }
}

fn quoted_swift_flag_project() -> String {
    let kind = "com.apple.product-type.application";
    let mut objects = native_target("APP", "ReproApp", kind, &[], &[]);
    let macro_flag =
        r#"-enable-experimental-feature "AvailabilityMacro=ReproOS 1.0: macOS 14.0, iOS 17.0""#;
    let settings = serde_json::json!({
        "GCC_PREPROCESSOR_DEFINITIONS[sdk=macosx*]": "FIRST=1 SECOND=2",
        "INFOPLIST_KEY_CFBundleDisplayName": "$(GCC_PREPROCESSOR_DEFINITIONS)",
        "PRODUCT_NAME": "My App",
        "GCC_PREFIX_HEADER": "Support/My Header.pch",
        "MODULEMAP_FILE": "Support/My Modules/module.modulemap",
        "EXPORTED_SYMBOLS_FILE": "Support/My Symbols.txt",
        "LD_MAP_FILE_PATH": "Support/Link Map.txt",
        "MODULE_DIRECTORY": "Demo Modules",
        "TEST_HOST": "Host App.app/Contents/MacOS/Host App",
        "WORDS": "Hello World",
        "OTHER_CPLUSPLUSFLAGS": r#""-DMSG=$(WORDS)""#,
        "VENDOR_HEADERS": r#""Vendor/My Headers" "Vendor/Other Headers""#,
        "HEADER_SEARCH_PATHS": r#""Local Headers" $(VENDOR_HEADERS)"#,
        "EXTRA_FLAGS": ["-D", "FIRST", "-I", r#""Demo Modules""#],
        "UNQUOTED_DIRS": ["Vendor/My Modules"],
        "EMPTY_FLAGS": [],
        "SINGLE_DIR": ["Solo"],
        "DIRECTORIES": r#""Demo Modules" -I "Other Modules""#,
        "OTHER_SWIFT_FLAGS": [
            "$(inherited)", r#""$(inherited)""#, macro_flag,
            "$(EXTRA_FLAGS)", "$(EMPTY_FLAGS)", "-I", "$(SINGLE_DIR)", "-D", "LAST",
            "prefix_$(DIRECTORIES)_suffix", r#""$(DIRECTORIES)""#,
            "-I $(PRODUCT_NAME)/Includes", r"-I Vendor\  -D NEXT",
            "-Xcc -include -Xcc $(GCC_PREFIX_HEADER)", "$(HEADER_SEARCH_PATHS)",
            "-Xcc -fmodule-map-file=$(MODULEMAP_FILE)",
            "-Xlinker -exported_symbols_list -Xlinker $(EXPORTED_SYMBOLS_FILE)",
            "-Xlinker -map -Xlinker $(LD_MAP_FILE_PATH)",
            "-I $(MODULE_DIRS)", "-F $(FRAMEWORK_SEARCH_PATHS)", "-I $(UNQUOTED_DIRS)",
            "-Xlinker -bundle_loader -Xlinker $(TEST_HOST)", "-Xcc $(OTHER_CPLUSPLUSFLAGS)",
            r#"-Xcc "-DINHERITED_MESSAGE=$(MESSAGE)""#,
        ],
    });
    objects["APP_DEBUG"]["buildSettings"]
        .as_object_mut()
        .unwrap()
        .extend(settings.as_object().unwrap().clone());
    objects.insert("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["APP"]}));
    objects.insert(
        "PROJECT_CONFIGS".into(),
        serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG"]}),
    );
    objects.insert(
        "XCCONFIG".into(),
        serde_json::json!({"isa": "PBXFileReference", "path": "Project.xcconfig"}),
    );
    objects.insert("PROJECT_DEBUG".into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {
        "SDKROOT": "macosx", "MACOSX_DEPLOYMENT_TARGET": "14.0", "OTHER_SWIFT_FLAGS": [r#"-D PROJECT -I "Vendor/My Modules""#, "$(inherited)"],
    }, "baseConfigurationReference": "XCCONFIG"}));
    serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string()
}

#[test]
fn xcode_preserves_quoted_swift_flags_across_setting_layers() {
    let pbxproj = quoted_swift_flag_project();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
project = json_decode({pbxproj:?})
def _xcode_pbxproj_source(path):
    return _json_encode(project)
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return _json_encode(project)
def host_file_exists(path):
    return path.endswith("/ReproApp.swift") or path.endswith(".xcconfig")
def host_file_read(path):
    if path.endswith("/Flags.xcconfig"):
        return "MODULE_DIRS = \"Demo Modules\"\nFRAMEWORK_SEARCH_PATHS = \"Vendor/My Frameworks\"\nMESSAGE = One  Two\n" + "MESSAGE = $(inherited)X\n" * 15 + "MESSAGE = $(inherited)-End\n"
    return '''#include "Flags.xcconfig"
OTHER_CFLAGS = -include "Generated Header.h" -D$(GCC_PREPROCESSOR_DEFINITIONS)
GCC_PREPROCESSOR_DEFINITIONS[sdk=macosx*] = "FOO=1"
OTHER_SWIFT_FLAGS = "-I$(MODULE_DIRECTORY)"
''' if path.endswith("/Project.xcconfig") else ""
ctx = {{"label": {{"package": "app", "name": "xcode", "id": "app/xcode"}}, "attr": {{"project": "Repro.xcodeproj"}}}}
app = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "ReproApp"][0]
flags = app["attrs"]["swift_flags"]
target_settings = project["objects"]["APP_DEBUG"]["buildSettings"]
target_settings.pop("GCC_PREPROCESSOR_DEFINITIONS[sdk=macosx*]")
target_settings.pop("OTHER_CPLUSPLUSFLAGS")
target_settings.pop("HEADER_SEARCH_PATHS")
xcconfig_app = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "ReproApp"][0]
settings = {{"OTHER_SWIFT_FLAGS": ["-Xcc -D$(GCC_PREPROCESSOR_DEFINITIONS)"]}}
_xcode_apply_ordered_setting(settings, {{"name": "GCC_PREPROCESSOR_DEFINITIONS", "conditions": []}}, '"MESSAGE=hello world"')
list_settings = {{}}
subs = _xcode_setting_subs(ctx, "ReproApp", "ReproApp", "macosx", settings, swift_list_settings = list_settings)
result = repr([
    flags[:flags.index("-enable-bare-slash-regex")],
    app["attrs"]["clang_flags"][:4],
    app["attrs"]["clang_defines"],
    json_decode(app["attrs"]["info_plist_entries"]["CFBundleDisplayName"]),
    xcconfig_app["attrs"]["clang_flags"],
    xcconfig_app["attrs"]["clang_defines"],
    json_decode(xcconfig_app["attrs"]["info_plist_entries"]["CFBundleDisplayName"]),
    _xcode_swift_flags(settings, subs, list_settings),
    _xcode_clang_defines(settings, subs),
])
"#,
    ));
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        concat!(
            r#"[["-O", "-j1", "-enable-batch-mode", "-D", "PROJECT", "-I", "Vendor/My Modules", "-IDemo Modules", "-D PROJECT -I \"Vendor/My Modules\" \"-IDemo Modules\"", "#,
            r#""-enable-experimental-feature", "AvailabilityMacro=ReproOS 1.0: macOS 14.0, iOS 17.0", "#,
            r#""-D", "FIRST", "-I", "Demo Modules", "-I", "Solo", "-D", "LAST", "#,
            r#""prefix_Demo Modules", "-I", "Other Modules_suffix", "\"Demo Modules\" -I \"Other Modules\"", "#,
            r#""-I", "My App/Includes", "-I", "Vendor ", "-D", "NEXT", "#,
            r#""-Xcc", "-include", "-Xcc", "Support/My Header.pch", "Local Headers", "Vendor/My Headers", "Vendor/Other Headers", "#,
            r#""-Xcc", "-fmodule-map-file=Support/My Modules/module.modulemap", "#,
            r#""-Xlinker", "-exported_symbols_list", "-Xlinker", "Support/My Symbols.txt", "#,
            r#""-Xlinker", "-map", "-Xlinker", "Support/Link Map.txt", "#,
            r#""-I", "Demo Modules", "-F", "Vendor/My Frameworks", "-I", "Vendor/My", "Modules", "#,
            r#""-Xlinker", "-bundle_loader", "-Xlinker", "Host App.app/Contents/MacOS/Host App", "-Xcc", "-DMSG=Hello World", "-Xcc", "-DINHERITED_MESSAGE=One  TwoXXXXXXXXXXXXXXX-End"], "#,
            r#"["-Os", "-g", "-include", "Generated Header.h"], ["FIRST=1", "SECOND=2"], "FIRST=1 SECOND=2", "#,
            r#"["-Os", "-g", "-include", "Generated Header.h", "-DFOO=1"], ["FOO=1"], "FOO=1", ["-Xcc", "-DMESSAGE=hello world"], ["MESSAGE=hello world"]]"#,
        )
    );
}

#[test]
fn xcode_referenced_swift_list_keeps_empty_reference_boundaries() {
    let source = package_source(
        r#"
settings = {"EMPTY_FLAGS": "", "LEFT": "$(EMPTY_FLAGS) -I./foo", "RIGHT": "-Xcc $(EMPTY_FLAGS)", "EXPLICIT_EMPTY": '\"\" -I./Vendor'}
flags = ["-Xcc$(LEFT)", "$(RIGHT)-I./foo", "-DDEBUG$(EXPLICIT_EMPTY)"]
result = repr(_xcode_swift_flags({"OTHER_SWIFT_FLAGS": flags}, {}, settings))
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["-Xcc-I./foo", "-Xcc-I./foo", "-DDEBUG", "-I./Vendor"]"#
    );
}

#[test]
fn xcode_included_swift_list_keeps_parent_custom_assignment() {
    let source = package_source(
        r#"
def workspace_root():
    return "/repo"
def host_file_exists(path):
    return path.endswith(".xcconfig")
def host_file_read(path):
    if path.endswith("/Child.xcconfig"):
        return "EXTRA_FLAGS = $(inherited) -DCHILD\n"
    return 'EXTRA_FLAGS = -DPARENT\n#include "Child.xcconfig"\nEXTRA_FLAGS = $(EXTRA_FLAGS) -DNEXT\nOTHER_SWIFT_FLAGS = $(EXTRA_FLAGS)\n'
settings = _xcode_read_xcconfig({}, "Parent.xcconfig")["settings"]
result = repr(_xcode_swift_flags(settings, {}, settings))
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["-DPARENT", "-DCHILD", "-DNEXT"]"#
    );
}

#[test]
fn xcode_inherited_swift_list_appends_named_settings_in_order() {
    let source = package_source(
        r#"
def workspace_root():
    return "/repo"
def host_file_exists(path):
    return path.endswith(".xcconfig")
def host_file_read(path):
    return "MODE = DEBUG\nOTHER_SWIFT_FLAGS_DEBUG = -DREPEATED\nOTHER_SWIFT_FLAGS = -DBASE\n" + "OTHER_SWIFT_FLAGS = $(inherited) $(OTHER_SWIFT_FLAGS_$(MODE))\n" * 19
settings = _xcode_read_xcconfig({}, "Flags.xcconfig")["settings"]
result = repr(_xcode_swift_flags(settings, {"MODE": "DEBUG"}, settings) == ["-DBASE"] + ["-DREPEATED"] * 19)
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "True");
}

#[test]
fn xcode_swift_flag_inheritance_keeps_deep_path_suffixes() {
    let source = package_source(
        r#"
def workspace_root():
    return "/repo"
def host_file_exists(path):
    return path.endswith(".xcconfig")
def host_file_read(path):
    return "SUFFIX = /Headers\nEXTRA_FLAGS = -I./Vendor\n" + "EXTRA_FLAGS = $(inherited)/Headers\nEXTRA_FLAGS = $(inherited)$(SUFFIX)\n" * 32 + "OTHER_SWIFT_FLAGS = $(EXTRA_FLAGS)\n"
settings = _xcode_read_xcconfig({}, "Flags.xcconfig")["settings"]
result = repr(_xcode_swift_flags(settings, {}, settings) == ["-I./Vendor" + "/Headers" * 64])
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "True");
}

#[test]
fn xcode_quoted_swift_list_preserves_empty_inherited_array_elements() {
    let source = package_source(
        r#"
def flags(parts):
    settings = _xcode_merge_setting_layers({}, [{"EXTRA_FLAGS": []}, {"EXTRA_FLAGS": parts, "OTHER_SWIFT_FLAGS": '\"$(EXTRA_FLAGS)\"'}])
    return _xcode_swift_flags(settings, {}, settings)
result = repr([flags(["-DLEFT", "$(inherited)", "-DRIGHT"]), flags(["-DLEFT", "$(inherited) -DRIGHT"])])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["-DLEFT  -DRIGHT"], ["-DLEFT  -DRIGHT"]]"#
    );
}

#[test]
fn xcode_swift_inheritance_uses_the_resolved_setting_name() {
    let source = package_source(
        r#"
def flags(value, lower):
    settings = _xcode_merge_setting_layers({}, [lower, {"OTHER_SWIFT_FLAGS": value}])
    return _xcode_swift_flags(settings, {"SUFFIX": "ited"}, settings)
base = {"OTHER_SWIFT_FLAGS": "-DBASE"}
result = repr([
    flags("$(inher$(SUFFIX)) -DNEXT", base),
    flags("$(OTHER_SWIFT_FLAGS) -DNEXT", base),
    flags("-I$(inherited)/foo $(inherited)-DZERO", {}),
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["-DBASE", "-DNEXT"], ["-DBASE", "-DNEXT"], ["-I/foo", "-DZERO"]]"#
    );
}

#[test]
fn xcode_preserves_swift_flag_quotes_in_clang_definition_references() {
    let kind = "com.apple.product-type.application";
    let mut objects = native_target("APP", "ReproApp", kind, &[], &[]);
    objects["APP_DEBUG"]["buildSettings"]["SDKROOT"] = serde_json::json!("macosx");
    objects["APP_DEBUG"]["buildSettings"]["OTHER_SWIFT_FLAGS"] = serde_json::json!("$(inherited)");
    objects["APP_DEBUG"]["buildSettings"]["GCC_PREPROCESSOR_DEFINITIONS[sdk=macosx*]"] =
        serde_json::json!("SWIFT_INCLUDE_FLAG=$(OTHER_SWIFT_FLAGS)");
    objects.insert(
        "ROOT".into(),
        serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["APP"]}),
    );
    objects.insert(
        "PROJECT_CONFIGS".into(),
        serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG"]}),
    );
    objects.insert(
        "PROJECT_DEBUG".into(),
        serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {
            "OTHER_SWIFT_FLAGS": r#""-IVendor Modules""#,
        }}),
    );
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return {pbxproj:?}
def host_file_exists(path):
    return path.endswith("/ReproApp.swift")
ctx = {{"label": {{"package": "app", "name": "xcode", "id": "app/xcode"}}, "attr": {{"project": "Repro.xcodeproj"}}}}
attrs = _xcode_workspace_resolver(ctx)["targets"][0]["attrs"]
result = repr([[flag for flag in attrs["swift_flags"] if flag.startswith("-I")], attrs["clang_defines"]])
"#,
    ));
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["-IVendor Modules"], ["SWIFT_INCLUDE_FLAG=\"-IVendor Modules\""]]"#,
    );
}

#[test]
fn xcode_preserves_xcconfig_swift_flag_quotes_in_scalar_references() {
    let source = package_source(
        r#"
def workspace_root():
    return "/repo"
def host_file_exists(path):
    return path.endswith(".xcconfig")
def host_file_read(path):
    return 'OTHER_SWIFT_FLAGS = "-IVendor Modules"\n'
settings = _xcode_read_xcconfig({}, "Project.xcconfig")["settings"]
ctx = {"label": {"package": "", "name": "xcode", "id": "xcode"}, "attr": {}}
subs = _xcode_setting_subs(ctx, "Repro", "Repro", "macosx", settings)
result = repr(_xcode_resolve_vars("$(OTHER_SWIFT_FLAGS)", subs))
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#""\"-IVendor Modules\"""#
    );
}

#[test]
fn package_discovery_filters_swift_text_without_filtering_module_maps() {
    let source = package_source(
        r#"
def _swiftpm_metadata_contents(*args):
    return _json_encode({"sources": {"library": {"producer": "./source"}}})
request = swift_package_workspace_selected({"args": {"catalog": "catalog", "selection_name": "selected"}})["deferred"][0]
result = _json_encode(request)
"#,
    );
    let request: struo_frontend::deferred_graph::DeferredGraph =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    assert_eq!(request.read_if_contains["*.swift"], ["XCTest", "Testing"]);
    assert!(request.follow_directory_links);
    assert!(request.read["./source"]
        .iter()
        .any(|p| p.ends_with(".modulemap")));
    assert!(!request.read_if_contains.contains_key("*.modulemap"));
}

#[test]
fn xcode_testing_support_requires_exact_swift_imports() {
    let source = package_source(
        r#"
def workspace_root():
    return "/repo"
def host_file_read(path):
    return {
        "/repo/Overlay.swift": "import XCTestDynamicOverlay\nimport TestingSupport\n",
        "/repo/Unrelated.swift": '// import XCTest\n/* import Testing */\nlet message = "please import Testing first"\n',
        "/repo/Assertions.swift": "@preconcurrency import XCTest; // keep the real XCTest import\n",
        "/repo/Expectations.swift": "import struct Testing.Test\n",
        "/repo/SplitAssertions.swift": "import\nXCTest\n",
        "/repo/QuotedAssertions.swift": "import `XCTest`\n",
        "/repo/SplitExpectations.swift": "import\nTesting\n",
        "/repo/QuotedExpectations.swift": "import `Testing`\n",
    }[path]
result = repr([_xcode_detect_xctest_usage([source]) for source in ["Overlay.swift", "Unrelated.swift", "Assertions.swift", "Expectations.swift", "SplitAssertions.swift", "QuotedAssertions.swift", "SplitExpectations.swift", "QuotedExpectations.swift"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[{"xctest": False, "swift_testing": False}, {"xctest": False, "swift_testing": False}, {"xctest": True, "swift_testing": False}, {"xctest": False, "swift_testing": True}, {"xctest": True, "swift_testing": False}, {"xctest": True, "swift_testing": False}, {"xctest": False, "swift_testing": True}, {"xctest": False, "swift_testing": True}]"#,
    );
}

#[test]
fn xcode_host_tool_expands_list_valued_macro_modules() {
    let mut objects = native_target(
        "TOOL",
        "MacroTool",
        "com.apple.product-type.tool.host-build",
        &[],
        &[],
    );
    let settings = &mut objects["TOOL_DEBUG"]["buildSettings"];
    settings["SDKROOT"] = "macosx".into();
    settings["SWIFT_ACTIVE_COMPILATION_CONDITIONS"] =
        serde_json::json!(["DemoMacros", "AnotherModule"]);
    settings["SWIFT_IMPLEMENTS_MACROS_FOR_MODULE_NAMES"] =
        "$(SWIFT_ACTIVE_COMPILATION_CONDITIONS)".into();
    objects.insert(
        "ROOT".into(),
        serde_json::json!({"isa": "PBXProject", "targets": ["TOOL"]}),
    );
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return {pbxproj:?}
def host_file_exists(path):
    return path.endswith("/MacroTool.swift")
ctx = {{"label": {{"package": "app", "name": "xcode", "id": "app/xcode"}}, "attr": {{"project": "Repro.xcodeproj"}}}}
tool = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "MacroTool"][0]
result = repr(tool["attrs"]["_xcode_macro_modules"])
"#,
    ));
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["DemoMacros", "AnotherModule"]"#,
    );
}

#[test]
fn xcode_resolves_sdk_qualified_defines_at_their_own_layer() {
    let mut objects = native_target(
        "LIB",
        "Library",
        "com.apple.product-type.library.static",
        &[],
        &[],
    );
    objects.insert("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["LIB"]}));
    objects.insert(
        "PROJECT_CONFIGS".into(),
        serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG"]}),
    );
    objects.insert("PROJECT_DEBUG".into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {"SDKROOT": "iphoneos", "IPHONEOS_DEPLOYMENT_TARGET": "17.0"}}));
    objects.insert(
        "XCCONFIG".into(),
        serde_json::json!({"isa": "PBXFileReference", "path": "Target.xcconfig"}),
    );
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def host_which(name):
    return name
def _xcode_pbxproj_source(path):
    return _json_encode({{"rootObject": "ROOT", "objects": objects}})
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if argv[-1].endswith("/SDKSettings.plist"):
        return _json_encode({{"CanonicalName": "iphonesimulator27.2", "IsBaseSDK": True, "PropertyConditionFallbackNames": ["embeddedsimulator"]}})
    if argv[-1] == "--show-sdk-path" and argv[2] == "iphonesimulator":
        return "/Developer/SDKs/iPhoneSimulator.sdk"
    return ""
def host_file_exists(path):
    return path.endswith("/Library.swift") or path.endswith(".xcconfig") or path.endswith("/SDKSettings.plist")
def host_file_read(path):
    if path.endswith("/Target.xcconfig"):
        return 'SWIFT_ACTIVE_COMPILATION_CONDITIONS[sdk=iphonesimulator*] = $(inherited) BEFORE_INCLUDE\nGCC_PREPROCESSOR_DEFINITIONS[sdk=iphonesimulator*] = $(inherited) CLANG_BEFORE_INCLUDE\n#include "Included.xcconfig"\nSWIFT_ACTIVE_COMPILATION_CONDITIONS[sdk=iphonesimulator*] = $(inherited) AFTER_INCLUDE\nGCC_PREPROCESSOR_DEFINITIONS[sdk=iphonesimulator*] = $(inherited) CLANG_AFTER_INCLUDE\n'
    if path.endswith("/Included.xcconfig"):
        return 'SWIFT_ACTIVE_COMPILATION_CONDITIONS = $(inherited) INCLUDED\nGCC_PREPROCESSOR_DEFINITIONS = $(inherited) CLANG_INCLUDED\n'
    return ""
objects = json_decode({objects:?})
def defines(sdk_variant, project_qualifier, target_qualifier, inherited, target_base = False, xcconfig = False, override = None):
    project = objects["PROJECT_DEBUG"]["buildSettings"]
    config = objects["LIB_DEBUG"]
    config["baseConfigurationReference"] = "XCCONFIG" if xcconfig else ""
    target = config["buildSettings"]
    overrides = {{}}
    for key, base, extra in [
        ("SWIFT_ACTIVE_COMPILATION_CONDITIONS", "BASE_FEATURE", "SIMULATOR_FEATURE"),
        ("GCC_PREPROCESSOR_DEFINITIONS", "CLANG_BASE", "CLANG_SIMULATOR"),
    ]:
        for settings in [project, target]:
            for previous in settings.keys():
                if previous.split("[", 1)[0] == key:
                    settings.pop(previous)
        project[key + project_qualifier] = [base]
        target[key + target_qualifier] = (["$(inherited)"] if inherited else []) + [extra]
        if target_base:
            target[key] = ["$(inherited)", "TARGET_" + base]
        if target_qualifier == "[sdk=iphonesimulator27.2]":
            target[key + "[sdk=embeddedsimulator]"] = ["WRONG_FALLBACK"]
        if override != None:
            overrides[key] = override
    ctx = {{"label": {{"package": "app", "name": "xcode", "id": "app/xcode"}}, "attr": {{"project": "Repro.xcodeproj", "configuration": "Debug", "sdk_variant": sdk_variant, "build_settings": overrides}}}}
    attrs = _xcode_workspace_resolver(ctx)["targets"][0]["attrs"]
    return [attrs.get("swift_defines"), attrs.get("clang_defines")]
sdk = "[sdk=iphonesimulator*]"
result = _json_encode({{
    "simulator inherits": defines("simulator", "", sdk, True),
    "device ignores qualifier": defines("device", "", sdk, True),
    "simulator replaces": defines("simulator", "", sdk, False),
    "target overrides qualified project": defines("simulator", sdk, "", False),
    "qualified target inherits same-layer fallback": defines("simulator", "", sdk, True, target_base = True),
    "override inherits qualified settings": defines("simulator", sdk, sdk, True, override = "$(inherited) COMMAND"),
    "empty override replaces qualified settings": defines("simulator", sdk, sdk, True, override = ""),
    "exact SDK wins over fallback": defines("simulator", sdk, "[sdk=iphonesimulator27.2]", True),
    "fallback-only assignment": defines("simulator", sdk, "[sdk=embeddedsimulator]", True),
    "xcconfig preserves include order": defines("simulator", "", "", True, xcconfig = True),
}})
"#,
        objects = serde_json::Value::Object(objects).to_string(),
    ));
    let result = eval_prelude_source_to_repr(source).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result).unwrap(),
        serde_json::json!({
            "simulator inherits": [["BASE_FEATURE", "SIMULATOR_FEATURE"], ["CLANG_BASE", "CLANG_SIMULATOR"]],
            "device ignores qualifier": [["BASE_FEATURE"], ["CLANG_BASE"]],
            "simulator replaces": [["SIMULATOR_FEATURE"], ["CLANG_SIMULATOR"]],
            "target overrides qualified project": [["SIMULATOR_FEATURE"], ["CLANG_SIMULATOR"]],
            "qualified target inherits same-layer fallback": [["BASE_FEATURE", "TARGET_BASE_FEATURE", "SIMULATOR_FEATURE"], ["CLANG_BASE", "TARGET_CLANG_BASE", "CLANG_SIMULATOR"]],
            "override inherits qualified settings": [["BASE_FEATURE", "SIMULATOR_FEATURE", "COMMAND"], ["CLANG_BASE", "CLANG_SIMULATOR", "COMMAND"]],
            "empty override replaces qualified settings": [null, null],
            "exact SDK wins over fallback": [["BASE_FEATURE", "SIMULATOR_FEATURE"], ["CLANG_BASE", "CLANG_SIMULATOR"]],
            "fallback-only assignment": [["BASE_FEATURE", "SIMULATOR_FEATURE"], ["CLANG_BASE", "CLANG_SIMULATOR"]],
            "xcconfig preserves include order": [["BASE_FEATURE", "BEFORE_INCLUDE", "INCLUDED", "AFTER_INCLUDE", "SIMULATOR_FEATURE"], ["CLANG_BASE", "CLANG_BEFORE_INCLUDE", "CLANG_INCLUDED", "CLANG_AFTER_INCLUDE", "CLANG_SIMULATOR"]],
        })
    );
}

#[test]
fn xcode_json_project_keeps_qualified_and_unqualified_definitions() {
    let source = package_source(
        r#"
def workspace_root():
    return "/repo"
def host_which(name):
    return name
def host_command(argv, env = None, **kwargs):
    return "/sdk" if argv[-1] == "--show-sdk-path" else ""
def host_file_exists(path):
    return path.endswith("/project.xcproj") or path.endswith("/Library.swift")
def host_file_read(path):
    if not path.endswith("/project.xcproj"):
        return ""
    return _json_encode({
        "configurations": ["Debug", "Release"],
        "build-settings": {
            "SDKROOT": "iphoneos",
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS": "SWIFT_BASE",
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS[config=Debug]": "$(inherited) SWIFT_DEBUG",
            "GCC_PREPROCESSOR_DEFINITIONS[config=Debug]": "$(inherited) CLANG_DEBUG",
            "GCC_PREPROCESSOR_DEFINITIONS": "CLANG_BASE",
        },
        "files": [{"path": "Library.swift", "target-membership": ["Library/compile-sources"]}],
        "targets": [{"name": "Library", "product-type": "com.apple.product-type.library.static", "build-phases": ["compile-sources"]}],
    })
def defines(config):
    ctx = {"label": {"package": "app", "name": "xcode", "id": "app/xcode"}, "attr": {"project": "Repro.xcodeproj", "configuration": config}}
    attrs = _xcode_workspace_resolver(ctx)["targets"][0]["attrs"]
    return [attrs["swift_defines"], attrs["clang_defines"]]
result = repr([defines("Debug"), defines("Release")])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[["SWIFT_BASE", "SWIFT_DEBUG"], ["CLANG_BASE", "CLANG_DEBUG"]], [["SWIFT_BASE"], ["CLANG_BASE"]]]"#
    );
}

#[test]
fn xcode_preserves_quoted_list_settings_across_layers() {
    let source = package_source(
        r#"
def workspace_root():
    return "/repo"
def host_file_exists(path):
    return path == "/repo/Project.xcconfig"
def host_file_read(path):
    return """GCC_PREPROCESSOR_DEFINITIONS = 'LABEL="Demo SDK"' PLAIN=1
HEADER_SEARCH_PATHS = "Success Headers"
OTHER_CFLAGS = -Wextra ""
"""
xcconfig = _xcode_read_xcconfig({"attr": {}}, "Project.xcconfig")
project = {"GCC_PREPROCESSOR_DEFINITIONS": ["$(inherited)", "PROJECT=3"]}
target = {
    "GCC_PREPROCESSOR_DEFINITIONS": ["$(inherited)", "USER=5"],
    "HEADER_SEARCH_PATHS": ["$(inherited)", "Unquoted"],
    "OTHER_CFLAGS": ["$(inherited)", '-include "Vendor/My Header.h"'],
}
settings = _xcode_merge_setting_layers({}, [xcconfig["settings"], project, target])
_xcode_resolve_ordered_settings(settings, [xcconfig["ordered"], _xcode_ordered_assignments(project), _xcode_ordered_assignments(target)], {}, [], {})
result = repr([
    _xcode_clang_defines(settings),
    _xcode_clang_flags(settings, {}),
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["LABEL=\"Demo SDK\"", "PLAIN=1", "PROJECT=3", "USER=5"], ["-Os", "-g", "-Wextra", "-include", "Vendor/My Header.h", "-I", "Success Headers", "-I", "Unquoted"]]"#
    );
}

#[test]
fn xcode_uses_build_setting_defaults_for_missing_and_empty_values() {
    let source = package_source(
        r#"
subs = {
    "PLATFORM_NAME": "macosx",
    "EMPTY": "",
    "PRESENT": "YES",
    "FALLBACK": "kind:value",
    "VALUE_macosx_NO": "fallback",
    "VALUE_macosx_YES": "selected",
}
result = repr([
    _xcode_resolve_vars("$(VALUE_$(PLATFORM_NAME)_$(MISSING:default=NO))", subs),
    _xcode_resolve_vars("$(VALUE_$(PLATFORM_NAME)_$(EMPTY:default=NO))", subs),
    _xcode_resolve_vars("$(VALUE_$(PLATFORM_NAME)_$(PRESENT:default=NO))", subs),
    _xcode_resolve_vars("${MISSING:default=Demo Name:c99extidentifier}", subs),
    _xcode_resolve_vars("$(MISSING:default=${FALLBACK})", subs),
    _xcode_resolve_vars("$(MISSING:default=)", subs),
    _xcode_resolve_vars("$(MISSING)", subs),
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["fallback", "fallback", "selected", "Demo_Name", "kind:value", "", "$(MISSING)"]"#
    );
}

#[test]
fn xcode_expands_authored_references_without_reparsing_rendered_fragments() {
    let source = package_source(
        r#"
subs = {"VALUE": "A B", "MODIFIER": "c99extidentifier", "DOLLAR": "$", "OPERATOR": ":default=Generated", "CYCLE": "$(CYCLE)$(CYCLE)"}
subs.update({"ALIAS_" + str(i): "$ALIAS_" + str(i + 1) for i in range(40)})
subs["ALIAS_40"] = ""
result = repr([
    _xcode_resolve_vars("$(not closed ${VALUE}", subs),
    _xcode_resolve_vars("$(VALUE:$MODIFIER)", subs),
    _xcode_resolve_vars("$(ALIAS_0:default=Fallback)", subs),
    _xcode_resolve_vars("$(UNSET$(OPERATOR))", subs),
    _xcode_resolve_vars("$(DOLLAR)(VALUE)", subs),
    _xcode_resolve_vars("$(CYCLE)", subs),
    _xcode_resolve_vars("$(LOOP:c99extidentifier)", {"LOOP": "$LOOP"}),
])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["$(not closed A B", "A_B", "Fallback", "$(UNSET$(OPERATOR))", "$(VALUE)", "$(CYCLE)$(CYCLE)", "_LOOP"]"#
    );
}

#[test]
fn prelude_xcode_lowers_list_valued_swift_conditions_after_inheritance() {
    let mut objects = native_target(
        "APP",
        "ReproApp",
        "com.apple.product-type.application",
        &[],
        &[],
    );
    objects.insert("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["APP"], "mainGroup": "GROUP"}));
    objects.insert("GROUP".into(), serde_json::json!({"isa": "PBXGroup", "sourceTree": "<group>", "children": ["APP_FILE", "XCCONFIG"]}));
    objects.insert("XCCONFIG".into(), serde_json::json!({"isa": "PBXFileReference", "sourceTree": "<group>", "path": "Project.xcconfig"}));
    objects.insert("PROJECT_CONFIGS".into(), serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG", "PROJECT_RELEASE"], "defaultConfigurationName": "Debug"}));
    for (id, name) in [("PROJECT_DEBUG", "Debug"), ("PROJECT_RELEASE", "Release")] {
        objects.insert(id.into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": name, "baseConfigurationReference": "XCCONFIG", "buildSettings": {"SDKROOT": "macosx", "MACOSX_DEPLOYMENT_TARGET": "14.0"}}));
    }
    objects.get_mut("APP_TEST").unwrap()["name"] = "Release".into();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return _json_encode({{"rootObject": "ROOT", "objects": objects}})
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return _json_encode({{"rootObject": "ROOT", "objects": objects}})
def host_file_exists(path):
    return path in ["/repo/app/Project.xcconfig", "/repo/app/ReproApp.swift"]
def host_file_read(path):
    if path.endswith(".xcconfig"):
        return "SWIFT_ACTIVE_COMPILATION_CONDITIONS[config=Debug]=DEBUG\n"
    return ""
objects = json_decode({objects:?})
def conditions(configuration, value):
    config = "APP_DEBUG" if configuration == "Debug" else "APP_TEST"
    objects[config]["buildSettings"]["SWIFT_ACTIVE_COMPILATION_CONDITIONS"] = value
    ctx = {{"label": {{"package": "app", "name": "xcode", "id": "app/xcode"}}, "attr": {{"project": "Repro.xcodeproj", "configuration": configuration}}}}
    return _xcode_workspace_resolver(ctx)["targets"][0]["attrs"]["swift_defines"]
result = repr([
    conditions("Debug", ["$(inherited) FEATURE_X", "DEBUG"]),
    conditions("Debug", ['"QUOTED CONDITION" $(inherited) FEATURE_X']),
    conditions("Debug", ["OVERRIDE_ONLY"]),
    conditions("Release", ["$(inherited) FEATURE_X"]),
])
"#,
        objects = serde_json::Value::Object(objects).to_string(),
    ));
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["DEBUG", "FEATURE_X"], ["QUOTED CONDITION", "DEBUG", "FEATURE_X"], ["OVERRIDE_ONLY"], ["FEATURE_X"]]"#
    );
}

fn test_configuration_objects(linked_import: bool) -> serde_json::Map<String, serde_json::Value> {
    let mut objects = serde_json::Map::new();
    objects.insert("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["APP", "UTIL", "STORE", "OTHER", "OTHER_VARIANT", "TESTS", "OTHER_TESTS"], "mainGroup": "GROUP"}));
    objects.insert("GROUP".into(), serde_json::json!({"isa": "PBXGroup", "sourceTree": "<group>", "children": ["APP_FILE", "UTIL_FILE", "STORE_FILE", "OTHER_FILE", "OTHER_VARIANT_FILE", "TESTS_FILE", "OTHER_TESTS_FILE"]}));
    objects.insert("PROJECT_CONFIGS".into(), serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG", "PROJECT_TEST"], "defaultConfigurationName": "Debug"}));
    objects.insert("PROJECT_DEBUG".into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {"SDKROOT": "macosx", "MACOSX_DEPLOYMENT_TARGET": "14.0"}}));
    objects.insert("PROJECT_TEST".into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": "Test", "buildSettings": {"SDKROOT": "macosx", "MACOSX_DEPLOYMENT_TARGET": "14.0"}}));
    let framework = "com.apple.product-type.framework";
    // The test reaches its host only through TEST_HOST, the host reaches Util
    // only through an import, and only Store's settings differ under Test.
    // OtherTests has no sources under Test, so it keeps the project
    // configuration without holding ReaderTests back.
    objects.extend(native_target(
        "APP",
        "Reader",
        "com.apple.product-type.application",
        &["STORE"],
        &[],
    ));
    objects.extend(native_target("UTIL", "Util", framework, &["STORE"], &[]));
    objects.extend(native_target(
        "STORE",
        "Store",
        framework,
        &[],
        &[("SWIFT_ACTIVE_COMPILATION_CONDITIONS", "TEST")],
    ));
    objects.extend(native_target(
        "OTHER",
        "Other",
        framework,
        &[],
        &[("OTHER_SWIFT_FLAGS", "-Xcc -fmodule-map-file=$(BUILT_PRODUCTS_DIR)/Authored.framework/Modules/module.modulemap")],
    ));
    objects.get_mut("OTHER_DEBUG").unwrap()["buildSettings"]["OTHER_SWIFT_FLAGS"] =
        "-Xcc -fmodule-map-file=$(TARGET_BUILD_DIR)/Authored.framework/Modules/module.modulemap"
            .into();
    objects.extend(native_target(
        "OTHER_VARIANT",
        "Other_Test",
        framework,
        &[],
        &[],
    ));
    objects.extend(native_target(
        "TESTS",
        "ReaderTests",
        "com.apple.product-type.bundle.unit-test",
        &["OTHER"],
        &[],
    ));
    objects.extend(native_target(
        "OTHER_TESTS",
        "OtherTests",
        "com.apple.product-type.bundle.unit-test",
        &["OTHER"],
        &[("EXCLUDED_SOURCE_FILE_NAMES", "OtherTests.swift")],
    ));
    if linked_import {
        objects.get_mut("ROOT").unwrap()["targets"] = serde_json::json!([
            "APP",
            "UTIL",
            "STORE",
            "OTHER",
            "TESTS",
            "OTHER_TESTS",
            "SHADOW"
        ]);
        objects.insert("SHADOW".into(), serde_json::json!({"isa": "PBXNativeTarget", "name": "XCFramework_Vendor.xcframework", "productType": framework, "buildConfigurationList": "OTHER_CONFIGS"}));
        objects.extend(native_target(
            "TOOL",
            "Authored",
            "com.apple.product-type.tool.host-build",
            &[],
            &[],
        ));
        objects.get_mut("ROOT").unwrap()["targets"]
            .as_array_mut()
            .unwrap()
            .push("TOOL".into());
        objects.get_mut("GROUP").unwrap()["children"]
            .as_array_mut()
            .unwrap()
            .push("VENDOR".into());
        objects.get_mut("OTHER").unwrap()["buildPhases"] =
            serde_json::json!(["OTHER_SOURCES", "OTHER_LINK"]);
        objects.insert("VENDOR".into(), serde_json::json!({"isa": "PBXFileReference", "sourceTree": "<group>", "name": "Vendor SDK", "path": "Vendor.xcframework"}));
        objects.insert(
            "VENDOR_BUILD".into(),
            serde_json::json!({"isa": "PBXBuildFile", "fileRef": "VENDOR"}),
        );
        objects.insert(
            "OTHER_LINK".into(),
            serde_json::json!({"isa": "PBXFrameworksBuildPhase", "files": ["VENDOR_BUILD"]}),
        );
    }
    objects
}

fn test_configuration_project(
    explicit_configuration: Option<&str>,
    linked_import: bool,
    archive: Option<(&str, &str)>,
) -> String {
    let mut objects = test_configuration_objects(linked_import);
    if linked_import {
        objects["OTHER_TEST"]["baseConfigurationReference"] = "MAP_CONFIG".into();
        objects["OTHER_TEST"]["buildSettings"]["EXTRA_FLAGS"] =
            serde_json::json!(["-DDEBUG", "-Onone"]);
        for target in ["Other", "Other_Test"] {
            objects["OTHER_TEST"]["buildSettings"][format!("FLAG__struo_out_{target}")] =
                "-DCOMPUTED".into();
        }
        objects["OTHER_TEST"]["buildSettings"]["OTHER_SWIFT_FLAGS"] =
            "$(EXTRA_FLAGS) $(FLAG_$(BUILT_PRODUCTS_DIR:c99extidentifier)) -Xcc -fmodule-map-file=$(MAP_PATH) $(inherited)ored.framework/Modules/module.modulemap -Xcc -DMSG=$$(inherited)".into();
        objects.insert(
            "MAP_CONFIG".into(),
            serde_json::json!({"isa": "PBXFileReference", "path": "ModuleMap.xcconfig", "sourceTree": "SOURCE_ROOT"}),
        );
    }
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let (archive_map, archive_import) = archive.unwrap_or_default();
    let attrs = match explicit_configuration {
        Some(configuration) => {
            format!(r#"{{"project": "Reader.xcodeproj", "configuration": "{configuration}"}}"#)
        }
        None => r#"{"project": "Reader.xcodeproj"}"#.to_string(),
    };
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def host_which(name):
    return name
def host_arch():
    return "arm64"
ARCHIVE_MAP = {archive_map:?}
ARCHIVE_MAP_PATH = "/repo/Vendor.xcframework/macos/Headers/module.modulemap"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def _apple_plist_file(path):
    return json_decode(_json_encode({{"AvailableLibraries": [{{"SupportedPlatform": "macos", "SupportedArchitectures": ["arm64", "x86_64"], "LibraryIdentifier": "macos", "LibraryPath": "libVendor.a" if ARCHIVE_MAP else "Authored.framework", "HeadersPath": "Headers" if ARCHIVE_MAP else ""}}]}}))
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if argv[0] == "find":
        return ARCHIVE_MAP_PATH if ARCHIVE_MAP else ""
    return {pbxproj:?}
def _xcode_scheme_paths(ctx):
    return ["Reader.xcscheme"]
SOURCES = {{
    "/repo/Reader.swift": "import Util\n",
    "/repo/ReaderTests.swift": "import XCTest\n@testable import Reader\n",
    "/repo/Other.swift": {archive_import:?} if ARCHIVE_MAP else ("import Authored\n" if {linked} else ""),
    ARCHIVE_MAP_PATH: ARCHIVE_MAP,
    "/repo/ModuleMap.xcconfig": 'MAP_PATH = "$(BUILT_PRODUCTS_DIR)"\nMAP_PATH = $(inherited)/Authored.framework/Modules/module.modulemap\nFRAMEWORK_STEM = Auth\nOTHER_SWIFT_FLAGS = -DPARENT\nOTHER_CFLAGS = -DC_PARENT\n#include "Child.xcconfig"\n',
    "/repo/Child.xcconfig": 'OTHER_SWIFT_FLAGS = $(inherited) -DCHILD\n' * 19 + 'OTHER_SWIFT_FLAGS = $(inherited) -DFIRST\nOTHER_SWIFT_FLAGS = $(inherited) -Xcc -fmodule-map-file=$(BUILT_PRODUCTS_DIR)/$FRAMEWORK_STEM\n' + 'OTHER_CFLAGS = $(inherited) -DC_CHILD\n' * 51,
}}
def host_file_exists(path):
    return path in SOURCES or path.endswith(".swift") or path in ["/repo/Vendor.xcframework/Info.plist", "/repo/Vendor.xcframework/macos/Authored.framework/Modules/module.modulemap"]
def host_path_exists(path):
    return False
def host_symlink_target(path):
    return None
def host_path_is_within(path, parent):
    return path.startswith(parent + "/")
def host_file_read(path):
    if path == "Reader.xcscheme":
        return '<TestAction buildConfiguration = "Test"><Testables><TestableReference><BuildableReference BlueprintName = "ReaderTests"></BuildableReference></TestableReference><TestableReference><BuildableReference BlueprintName = "OtherTests"></BuildableReference></TestableReference></Testables></TestAction>'
    return SOURCES.get(path, "")
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {attrs}}}
def inspect(resolved):
    if not {linked}:
        return [resolved["roots"], resolved["attrs"]["_default_test_roots"], [[spec["name"], sorted(spec["deps"]), spec["attrs"].get("module_name")] for spec in resolved["targets"]]]
    targets = {{spec["name"]: spec for spec in resolved["targets"]}}
    if ARCHIVE_MAP:
        return [targets[dep[2:]]["kind"] for dep in targets["Other"]["attrs"].get("exported_deps", [])]
    flags = targets["Other_Test"]["attrs"]["swift_flags"]
    authored = flags[flags.index("-DDEBUG"):flags.index("-DMSG=$(inherited)") + 1]
    return [
        "./Other_Test" in targets["ReaderTests"]["deps"],
        [flag for flag in targets["Other"]["attrs"]["swift_flags"] if flag.startswith("-fmodule-map-file=")],
        [flag for flag in authored if flag != "-DCHILD"],
        [targets[dep[2:]]["kind"] for dep in targets["Other"]["deps"]],
        targets["Other"].get("dependencies", {{}}).get("build_tools"),
        [targets[dep[2:]]["kind"] for dep in targets["Other"]["attrs"].get("exported_deps", [])],
        authored[authored.index("-DPARENT") + 1:authored.index("-DFIRST")] == ["-DCHILD"] * 19,
    ]
result = repr(inspect(_xcode_workspace_resolver(ctx)))
"#,
        linked = if linked_import { "True" } else { "False" },
    ));
    eval_prelude_source_to_repr(source).unwrap()
}

#[test]
fn xcode_prerequisite_tests_keep_their_own_link_dependencies() {
    let mut objects = test_configuration_objects(false);
    objects["OTHER_TESTS_TEST"]["buildSettings"] =
        serde_json::json!({"SWIFT_ACTIVE_COMPILATION_CONDITIONS": "STANDALONE"});
    objects["TESTS"]["dependencies"] = serde_json::json!(["ORDER", "APP_DEP_STORE"]);
    objects.insert(
        "ORDER".into(),
        serde_json::json!({"isa": "PBXTargetDependency", "target": "OTHER_TESTS"}),
    );
    let project = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def host_which(name):
    return name
def _xcode_pbxproj_source(path):
    return {project:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return {project:?}
def host_file_exists(path):
    return False
def _xcode_scheme_paths(ctx):
    return ["Other.xcscheme"]
def host_file_read(path):
    return '<TestAction buildConfiguration = "Test"><Testables><TestableReference><BuildableReference BlueprintName = "OtherTests"></BuildableReference></TestableReference></Testables></TestAction>'
ctx = {{"label": {{"package": "", "name": "reader", "id": "reader"}}, "attr": {{"project": "Reader.xcodeproj", "dependency_check": "error"}}}}
resolved = _xcode_workspace_resolver(ctx)
targets = {{t["name"]: t for t in resolved["targets"]}}
tests = targets["ReaderTests"]
prerequisite = targets[tests["dependencies"]["build_order"][0][2:]]
result = repr([tests["deps"], tests["attrs"]["_declared_deps"], prerequisite["deps"], prerequisite["attrs"].get("swift_defines", []), targets["OtherTests"]["attrs"]["swift_defines"], resolved["attrs"]["_default_test_roots"]])
"#
    ));
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["./Store", "./Reader"], ["./Store", "./Reader"], ["./Other"], [], ["STANDALONE"], ["ReaderTests", "OtherTests"]]"#
    );
}

#[test]
fn tests_build_with_their_scheme_test_configuration() {
    assert_eq!(
        test_configuration_project(None, false, None),
        r#"[["Reader"], ["ReaderTests", "OtherTests"], [["Reader_Test", ["./Store_Test", "./Util_Test"], None], ["Store_Test", [], "Store"], ["Util_Test", ["./Store_Test"], "Util"], ["Reader", ["./Store", "./Util"], None], ["Util", ["./Store"], None], ["Store", [], None], ["Other", [], None], ["Other_Test", [], None], ["ReaderTests", ["./Other", "./Reader_Test"], None], ["OtherTests", ["./Other"], None]]]"#
    );
}

#[test]
fn an_explicit_configuration_applies_to_tests() {
    assert_eq!(
        test_configuration_project(Some("Debug"), false, None),
        r#"[["Reader"], ["ReaderTests", "OtherTests"], [["Reader", ["./Store", "./Util"], None], ["Util", ["./Store"], None], ["Store", [], None], ["Other", [], None], ["Other_Test", [], None], ["ReaderTests", ["./Other", "./Reader"], None], ["OtherTests", ["./Other"], None]]]"#
    );
}

fn shared_framework_configurations(target_fallback: bool, watch_helper: bool) -> String {
    let mut objects = test_configuration_objects(false);
    objects["ROOT"]["targets"] = serde_json::json!(["APP", "STORE", "OTHER_TESTS"]);
    objects["OTHER_TESTS"]["dependencies"] = serde_json::json!(["APP_DEP_STORE"]);
    for config in ["DEBUG", "TEST"] {
        objects[&format!("APP_{config}")]["buildSettings"]["SDKROOT"] = "iphonesimulator".into();
        objects[&format!("OTHER_TESTS_{config}")]["buildSettings"] =
            serde_json::json!({"SDKROOT": "watchsimulator", "PRODUCT_NAME": "OtherTests"});
        objects[&format!("STORE_{config}")]["buildSettings"] = serde_json::json!({
            "SDKROOT": "auto", "SUPPORTED_PLATFORMS": "iphonesimulator watchsimulator",
            "PRODUCT_NAME": "Store", "GENERATE_INFOPLIST_FILE": "YES",
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS[sdk=watchsimulator*]": format!("$(inherited) WATCH_{config}"),
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS[sdk=iphonesimulator*]": "$(inherited) IOS"
        });
        objects[&format!("PROJECT_{config}")]["buildSettings"] = if target_fallback {
            serde_json::json!({"SWIFT_ACTIVE_COMPILATION_CONDITIONS": format!("PROJECT_{config}")})
        } else {
            serde_json::json!({})
        };
    }
    if target_fallback {
        objects["STORE_CONFIGS"]["buildConfigurations"] = serde_json::json!(["STORE_DEBUG"]);
    }
    if watch_helper {
        objects["OTHER_TESTS"]["dependencies"] = serde_json::json!([]);
        objects.extend(native_target(
            "HELPER",
            "Helper",
            "com.apple.product-type.framework",
            &[],
            &[],
        ));
        objects["ROOT"]["targets"]
            .as_array_mut()
            .unwrap()
            .push("HELPER".into());
        for config in ["DEBUG", "TEST"] {
            objects[&format!("HELPER_{config}")]["buildSettings"] = serde_json::json!({"SDKROOT": "watchsimulator", "SWIFT_ACTIVE_COMPILATION_CONDITIONS": format!("HELPER_{config}")});
        }
        objects["STORE"]["buildPhases"]
            .as_array_mut()
            .unwrap()
            .push("STORE_LINK".into());
        objects.insert(
            "STORE_LINK".into(),
            serde_json::json!({"isa": "PBXFrameworksBuildPhase", "files": ["HELPER_LINK"]}),
        );
        objects.insert("HELPER_LINK".into(), serde_json::json!({"isa": "PBXBuildFile", "fileRef": "HELPER_PRODUCT", "platformFilter": "watchos"}));
        objects.insert("HELPER_PRODUCT".into(), serde_json::json!({"isa": "PBXFileReference", "path": "Helper.framework", "sourceTree": "BUILT_PRODUCTS_DIR"}));
    }
    let project = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let attrs = if target_fallback {
        r#"{"project": "Reader.xcodeproj", "configuration": "Test"}"#
    } else {
        r#"{"project": "Reader.xcodeproj"}"#
    };
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def host_which(name):
    return name
def host_arch():
    return "arm64"
def _xcode_pbxproj_source(path):
    return {project:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return {project:?}
def host_file_exists(path):
    return path.endswith(".swift")
def host_path_exists(path):
    return False
def host_path_is_within(path, parent):
    return path.startswith(parent + "/")
def host_file_read(path):
    if path == "Reader.xcscheme":
        return '<TestAction buildConfiguration="Test"><Testables><TestableReference><BuildableReference BlueprintName="OtherTests"></BuildableReference></TestableReference></Testables></TestAction>'
    if {watch_helper} and path.endswith("/OtherTests.swift"):
        return "import Store"
    return ""
def _xcode_scheme_paths(ctx):
    return ["Reader.xcscheme"]
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {attrs}}}
targets = {{spec["name"]: spec for spec in _xcode_workspace_resolver(ctx)["targets"]}}
def inspect():
    if {watch_helper}:
        store = targets[targets["OtherTests"]["deps"][0][2:]]
        return [[targets[dep[2:]]["attrs"]["platform"], targets[dep[2:]]["attrs"]["swift_defines"]] for dep in store["deps"]]
    return [[targets[dep[2:]]["attrs"]["platform"], targets[dep[2:]]["attrs"]["swift_defines"]] for name in ["Reader", "OtherTests"] for dep in targets[name]["deps"]]
result = repr(inspect())
"#,
        watch_helper = if watch_helper { "True" } else { "False" }
    ));
    eval_prelude_source_to_repr(source).unwrap()
}

#[test]
fn xcode_test_configuration_preserves_watch_only_framework_settings() {
    assert_eq!(
        shared_framework_configurations(false, false),
        r#"[["ios", ["IOS"]], ["watchos", ["WATCH_TEST"]]]"#
    );
}

#[test]
fn xcode_platform_copy_preserves_project_configuration_during_target_fallback() {
    assert_eq!(
        shared_framework_configurations(true, false),
        r#"[["ios", ["PROJECT_TEST", "IOS"]], ["watchos", ["PROJECT_TEST", "WATCH_DEBUG"]]]"#
    );
}

#[test]
fn xcode_test_configuration_follows_watch_only_framework_dependencies() {
    assert_eq!(
        shared_framework_configurations(false, true),
        r#"[["watchos", ["HELPER_TEST"]]]"#
    );
}

#[test]
fn scheme_configuration_copies_targets_with_different_resolved_module_maps() {
    assert_eq!(
        test_configuration_project(None, true, None),
        r#"[True, ["-fmodule-map-file=.struo/out/Other/Authored.framework/Modules/module.modulemap"], ["-DDEBUG", "-Onone", "-DCOMPUTED", "-Xcc", "-fmodule-map-file=Vendor.xcframework/macos/Authored.framework/Modules/module.modulemap", "-DPARENT", "-DFIRST", "-Xcc", "-fmodule-map-file=Vendor.xcframework/macos/Authored.framework/Modules/module.modulemap", "-Xcc", "-DMSG=$(inherited)"], ["apple_xcframework_import"], ["./Authored"], ["apple_xcframework_import"], True]"#
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn xcode_searches_selected_xcframeworks_by_staged_product_path() {
    let mut objects = test_configuration_objects(true);
    let framework = "com.apple.product-type.framework";
    let local = native_target("LOCAL", "BuildCore", framework, &["STORE"], &[]);
    objects.extend(local);
    objects.extend(native_target(
        "FORWARDER",
        "Forwarder",
        framework,
        &["LOCAL"],
        &[],
    ));
    objects["LOCAL_DEBUG"]["buildSettings"]["PRODUCT_NAME"] = "Authored".into();
    objects["ROOT"]["targets"]
        .as_array_mut()
        .unwrap()
        .extend(["LOCAL".into(), "FORWARDER".into()]);
    objects.insert(
        "STORE_FORWARDER".into(),
        serde_json::json!({"isa": "PBXTargetDependency", "target": "FORWARDER"}),
    );
    objects["STORE_DEBUG"]["buildSettings"]["HEADER_SEARCH_PATHS"] = serde_json::json!([
        "$(BUILT_PRODUCTS_DIR)/Authored.framework/PrivateHeaders/Includes",
        "$(TARGET_BUILD_DIR)/Authored.framework/Headers",
        "$(BUILT_PRODUCTS_DIR)/Generated.framework/Headers",
    ]);
    objects["STORE_DEBUG"]["buildSettings"]["FRAMEWORK_SEARCH_PATHS"] =
        "$(BUILT_PRODUCTS_DIR)/Authored.framework/Frameworks".into();
    objects["STORE_DEBUG"]["buildSettings"]["OTHER_SWIFT_FLAGS"] =
        "-Xcc -fmodule-map-file=$(BUILT_PRODUCTS_DIR)/Authored.framework/Modules/module.modulemap"
            .into();
    objects["STORE_DEBUG"]["buildSettings"]["OTHER_CFLAGS"] = serde_json::json!([
        "-fmodule-map-file=\"$(BUILT_PRODUCTS_DIR)/Authored.framework/Modules/module.modulemap\"",
        "-fmodule-map-file=$(TARGET_BUILD_DIR)/Authored.framework/Modules/module.modulemap",
    ]);
    objects["STORE_DEBUG"]["buildSettings"]["OTHER_CPLUSPLUSFLAGS"] = serde_json::json!(
        r#"-fmodule-map-file="$(BUILT_PRODUCTS_DIR)/Authored.framework/Modules/module.modulemap""#
    );
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def host_arch():
    return "arm64"
def host_which(name):
    return name
def _xcode_pbxproj_source(path):
    return _json_encode({{"rootObject": "ROOT", "objects": objects}})
def _apple_plist_file(path):
    return json_decode(_json_encode({{"AvailableLibraries": [{{"SupportedPlatform": "macos", "SupportedArchitectures": ["arm64", "x86_64"], "LibraryIdentifier": "macos", "LibraryPath": "Authored.framework"}}]}}))
def host_command(argv, **kwargs):
    if argv[0] == "find":
        return "\n".join([path for path in SLICE_FILES if path == argv[2] or path.startswith(argv[2] + "/")])
    return _json_encode({{"rootObject": "ROOT", "objects": objects}})
def host_file_exists(path):
    return path.endswith(".swift") or path.endswith("Vendor.xcframework/Info.plist") or path == SLICE + "/Modules/module.modulemap"
def host_path_exists(path):
    return path in [SLICE + "/PrivateHeaders/Includes", SLICE + "/Frameworks"]
def host_symlink_target(path):
    return None
def host_path_is_within(path, parent):
    return path.startswith(parent + "/")
def host_file_read(path):
    return ""
SLICE = "/repo/Vendor.xcframework/macos/Authored.framework"
SLICE_FILES = [SLICE + path for path in ["/Authored", "/Headers/Public.h", "/Frameworks/Child.framework/Headers/Child.h", "/Modules/module.modulemap", "/PrivateHeaders/Includes/Needed.h"]]
NATIVE = ".struo/out/BuildCore/module.modulemap"
objects = json_decode({pbxproj:?})["objects"]
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Reader.xcodeproj", "configuration": "Debug"}}}}
resolved_targets = []
def inspect(use_native, unlinked = False, cycle = False, host_tool = False):
    objects["STORE"]["dependencies"] = ["STORE_FORWARDER"] if use_native else []
    if unlinked:
        objects["LOCAL_DEBUG"]["buildSettings"]["PRODUCT_NAME"] = "SourceOnly"
        objects["STORE_DEBUG"]["buildSettings"]["OTHER_SWIFT_FLAGS"] = "-Xcc -fmodule-map-file=$(BUILT_PRODUCTS_DIR)/SourceOnly.framework/Modules/module.modulemap"
    objects["LOCAL"]["dependencies"] = ["LOCAL_DEP_STORE"] if cycle else []
    if host_tool:
        objects["STORE"]["productType"] = "com.apple.product-type.tool.host-build"
    targets = _xcode_workspace_resolver(ctx)["targets"]
    resolved_targets.extend(targets)
    store = [target for target in targets if target["name"] == "Store"][0]
    source = [target for target in targets if target["name"] == "BuildCore"][0]
    attrs = store["attrs"]
    refs = store.get("dependencies", {{}}).get("modulemap_products", [])
    modulemap_products = [{{"label_id": "BuildCore", "_xcode_clang_interface": {{"modulemap": NATIVE, "files": [NATIVE], "search_dirs": [], "overlays": []}}}}] if "./BuildCore" in refs and source["attrs"].get("_xcode_provides_product_modulemap") else []
    compile_ctx = dict(ctx, attr = attrs, deps = [], deps_by_role = {{"modulemap_products": modulemap_products}})
    swift = _apple_xcode_compiler_flags(compile_ctx, attrs, "swift_flags")
    clang = _apple_xcode_compiler_flags(compile_ctx, attrs, "clang_flags")
    deps = _apple_native_deps(compile_ctx)
    if host_tool:
        return [source["dependencies"]["build_tools"], [flag for flag in swift if flag.startswith("-fmodule-map-file=")]]
    return [store["deps"], attrs["private_header_dirs"], [f for f in swift if f.startswith("-fmodule-map-file=") or f.endswith("/Frameworks")], [f for f in clang if f.startswith("-fmodule-map-file=")], sorted([file for dep in deps for file in dep.get("transitive_framework_files", [])])]
result = repr([inspect(False), inspect(True), inspect(False, unlinked = True)[2], inspect(False, unlinked = True, cycle = True)[2], inspect(False, unlinked = True, cycle = True, host_tool = True)])
"#,
    ));
    assert_eq!(
        eval_prelude_source_to_repr(source.clone()).unwrap(),
        concat!(
            r#"[[[], ["Vendor.xcframework/macos/Authored.framework/PrivateHeaders/Includes", ".struo/out/Store/Authored.framework/Headers", ".struo/out/Store/Generated.framework/Headers"], ["-fmodule-map-file=Vendor.xcframework/macos/Authored.framework/Modules/module.modulemap", "Vendor.xcframework/macos/Authored.framework/Frameworks"], ["-fmodule-map-file=Vendor.xcframework/macos/Authored.framework/Modules/module.modulemap", "-fmodule-map-file=.struo/out/Store/Authored.framework/Modules/module.modulemap", "-fmodule-map-file=Vendor.xcframework/macos/Authored.framework/Modules/module.modulemap"], ["Vendor.xcframework/macos/Authored.framework/Frameworks/Child.framework/Headers/Child.h", "Vendor.xcframework/macos/Authored.framework/Modules/module.modulemap", "Vendor.xcframework/macos/Authored.framework/PrivateHeaders/Includes/Needed.h"]], "#,
            r#"[["./Forwarder"], [".struo/out/Store/Authored.framework/PrivateHeaders/Includes", ".struo/out/Store/Authored.framework/Headers", ".struo/out/Store/Generated.framework/Headers"], ["-fmodule-map-file=.struo/out/BuildCore/module.modulemap"], ["-fmodule-map-file=.struo/out/BuildCore/module.modulemap", "-fmodule-map-file=.struo/out/Store/Authored.framework/Modules/module.modulemap", "-fmodule-map-file=.struo/out/BuildCore/module.modulemap"], [".struo/out/BuildCore/module.modulemap"]], "#,
            r#"["-fmodule-map-file=.struo/out/BuildCore/module.modulemap", "Vendor.xcframework/macos/Authored.framework/Frameworks"], ["-fmodule-map-file=.struo/out/Store/SourceOnly.framework/Modules/module.modulemap", "Vendor.xcframework/macos/Authored.framework/Frameworks"], [["./Store"], ["-fmodule-map-file=.struo/out/Store/SourceOnly.framework/Modules/module.modulemap"]]]"#
        )
    );
    let targets: Vec<struo_frontend::TargetSpec> = serde_json::from_str(
        &eval_prelude_source_to_repr(format!(
            "{source}\nresult = _json_encode(resolved_targets)\n"
        ))
        .unwrap(),
    )
    .unwrap();
    let schemas = struo_frontend::built_in_target_kind_schemas();
    for target in targets {
        let diagnostics = struo_frontend::validate_target(&target, &schemas);
        assert!(diagnostics.is_empty(), "{}: {diagnostics:?}", target.name);
    }
}

fn binary_precedence_configuration_project(excluded_source: bool, explicit_source: bool) -> String {
    let mut objects = test_configuration_objects(true);
    objects["OTHER_TEST"]["buildSettings"]["SWIFT_ACTIVE_COMPILATION_CONDITIONS"] = "TEST".into();
    objects.extend(native_target(
        "SHARED",
        "Shared",
        "com.apple.product-type.framework",
        &[],
        &[("PRODUCT_MODULE_NAME", "Shared")],
    ));
    objects["SHARED_DEBUG"]["buildSettings"]["PRODUCT_NAME"] = "OtherModule".into();
    if excluded_source {
        objects["SHARED_TEST"]["buildSettings"]["EXCLUDED_SOURCE_FILE_NAMES"] =
            "Shared.swift".into();
    }
    if explicit_source {
        objects.insert(
            "OTHER_DEP_SHARED".into(),
            serde_json::json!({"isa": "PBXTargetDependency", "target": "SHARED"}),
        );
        objects["OTHER"]["dependencies"] = serde_json::json!(["OTHER_DEP_SHARED"]);
    }
    objects["ROOT"]["targets"]
        .as_array_mut()
        .unwrap()
        .push("SHARED".into());
    objects["GROUP"]["children"]
        .as_array_mut()
        .unwrap()
        .push("SHARED_FILE".into());
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def host_arch():
    return "arm64"
def host_which(name):
    return name
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def _apple_plist_file(path):
    return json_decode(_json_encode({{"AvailableLibraries": [{{"SupportedPlatform": "macos", "SupportedArchitectures": ["arm64"], "LibraryIdentifier": "macos", "LibraryPath": "libVendor.a", "HeadersPath": "Headers"}}]}}))
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return {pbxproj:?}
def _xcode_scheme_paths(ctx):
    return ["Reader.xcscheme"]
def _xcode_xcframework_provided_modules(spec):
    return ["Shared"]
def host_file_exists(path):
    return path.endswith(".swift") or path.endswith("Vendor.xcframework/Info.plist")
def host_file_read(path):
    if path == "Reader.xcscheme":
        return '<TestAction buildConfiguration="Test"><Testables><TestableReference><BuildableReference BlueprintName="ReaderTests"/></TestableReference></Testables></TestAction>'
    if path.endswith("/Reader.swift"):
        return "import Util\n"
    return "import Shared\n" if path.endswith("/Other.swift") else ""
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Reader.xcodeproj"}}}}
graph = _xcode_workspace_resolver(ctx)
targets = {{spec["name"]: spec for spec in graph["targets"]}}
result = repr([sorted([targets[dep[2:]]["kind"] for dep in targets["Other_Test"]["deps"]]), "Shared_Test" in targets, "./Other_Test" in targets["ReaderTests"]["deps"]])
"#,
    ));
    eval_prelude_source_to_repr(source).unwrap()
}

#[test]
fn scheme_configuration_keeps_binary_precedence_after_filtering_reachability() {
    for excluded_source in [false, true] {
        assert_eq!(
            binary_precedence_configuration_project(excluded_source, false),
            r#"[["apple_xcframework_import"], False, True]"#,
        );
    }
}

#[test]
fn binary_precedence_preserves_explicit_native_dependencies() {
    assert_eq!(
        binary_precedence_configuration_project(false, true),
        r#"[["apple_framework", "apple_xcframework_import"], True, True]"#,
    );
}

#[test]
#[cfg(unix)]
fn xcframework_alias_resolution_tracks_retargeting_without_realpath() {
    use std::os::unix::fs::symlink;

    use struo_frontend::analysis::{AnalysisEngine, CommandPolicy, UnchangedWorkspace};

    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    let alias = workspace.path().join("Vendor.xcframework");
    let first = external.path().join("First.xcframework");
    let second = external.path().join("Second.xcframework");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    std::fs::create_dir(workspace.path().join("Nested")).unwrap();
    let resolve_path = |path: &str| {
        let source = package_source(&format!(
            r#"
def host_which(name):
    fail("no external path resolver available: " + name)

result = _xcode_realpath({path:?})
"#,
        ));
        with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(source)
        })
    };
    let resolve = || resolve_path("Vendor.xcframework");
    let engine = AnalysisEngine::new().unwrap();
    let holds = |store: &struo_frontend::analysis::AnalysisStore| {
        engine.observations_hold(
            workspace.path(),
            &store.observations,
            CommandPolicy::TrustDeclaredInputs,
            &UnchangedWorkspace::Unknown,
        )
    };

    let (missing, result) = resolve();
    assert_eq!(result.unwrap(), "");
    symlink(&first, &alias).unwrap();
    assert!(!holds(&missing));

    let (resolved, result) = resolve();
    assert_eq!(
        result.unwrap(),
        first.canonicalize().unwrap().to_str().unwrap()
    );
    assert!(holds(&resolved));
    assert_eq!(
        resolve_path("Nested/../Vendor.xcframework").1.unwrap(),
        first.canonicalize().unwrap().to_str().unwrap()
    );
    std::fs::remove_file(&alias).unwrap();
    symlink(&second, &alias).unwrap();
    assert!(!holds(&resolved));
    let (retargeted, result) = resolve();
    assert_eq!(
        result.unwrap(),
        second.canonicalize().unwrap().to_str().unwrap()
    );

    std::fs::remove_dir(&second).unwrap();
    assert!(!holds(&retargeted));
    let (dangling, result) = resolve();
    assert_eq!(result.unwrap(), "");
    assert!(holds(&dangling));
}

#[test]
#[cfg(unix)]
fn xcframework_discovery_observes_an_existing_file_becoming_a_directory() {
    use struo_frontend::analysis::{AnalysisEngine, CommandPolicy, UnchangedWorkspace};

    let workspace = TempDir::new().unwrap();
    let generated = workspace
        .path()
        .join("Vendor.xcframework/macos/Headers/Generated");
    std::fs::create_dir_all(generated.parent().unwrap()).unwrap();
    std::fs::write(&generated, "not a module directory").unwrap();
    let source = package_source(
        r#"
def _xcode_xcframework_selected_library(spec):
    return {"LibraryIdentifier": "macos", "LibraryPath": "libVendor.a", "HeadersPath": "Headers"}
result = repr(_xcode_xcframework_provided_modules({"attrs": {"bundle": "Vendor.xcframework"}}))
"#,
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(result.unwrap(), "[]");
    let observations_hold = || {
        AnalysisEngine::new().unwrap().observations_hold(
            workspace.path(),
            &store.observations,
            CommandPolicy::TrustDeclaredInputs,
            &UnchangedWorkspace::Unknown,
        )
    };
    assert!(observations_hold());
    std::fs::remove_file(&generated).unwrap();
    std::fs::create_dir(&generated).unwrap();
    std::fs::write(generated.join("module.modulemap"), "module Shared {}").unwrap();
    assert!(!observations_hold());
}

#[test]
fn framework_exports_a_linked_archive_that_declares_its_import_after_another_module() {
    for modulemap in [
        "module VendorCore { module Nested {} }\nmodule VendorUI { export * }",
        "module VendorUI { export * }\nmodule VendorCore { module Nested {} }",
        "module VendorCore{header \"{\"} /* { */ module\n\"VendorUI\"[system]{ export * }",
    ] {
        for (import, expected) in [
            ("import VendorUI", r#"["apple_xcframework_import"]"#),
            (
                "@preconcurrency public import VendorUI",
                r#"["apple_xcframework_import"]"#,
            ),
            (
                "@preconcurrency\npublic\nimport\n`VendorUI`",
                r#"["apple_xcframework_import"]"#,
            ),
            (
                "let marker = \"\\(\"/*\")\"\npublic import VendorUI",
                r#"["apple_xcframework_import"]"#,
            ),
            (
                "let marker = \"\\(#/[(]/#)\" // Match an opening parenthesis.\npublic import VendorUI",
                r#"["apple_xcframework_import"]"#,
            ),
            (
                "let marker = \"\\(/[(]/) \\(6 / 2)\" // Regex and division.\npublic import VendorUI",
                r#"["apple_xcframework_import"]"#,
            ),
            (
                "let marker = /[\"]/ // Match a quote.\npublic import VendorUI",
                r#"["apple_xcframework_import"]"#,
            ),
            (
                "func makeMarker() -> Regex<Substring> {\n    return /[\"]/ // Match a quote.\n}\npublic import VendorUI",
                r#"["apple_xcframework_import"]"#,
            ),
            (
                "func containsQuote(_ text: String) -> Bool {\n    if /[\"]/.firstMatch(in: text) != nil { return true } // Match a quote.\n    return false\n}\npublic import VendorUI",
                r#"["apple_xcframework_import"]"#,
            ),
            ("@preconcurrency internal import VendorUI", "[]"),
        ] {
            assert_eq!(
                test_configuration_project(None, true, Some((modulemap, import))),
                expected,
                "{import} in {modulemap}",
            );
        }
    }
    for source in [
        "@preconcurrency internal import VendorUI\n/* outer\n/* inner */\n@preconcurrency public import VendorUI\n*/",
        "@preconcurrency internal import VendorUI\nlet note = #\"\"\"\n@preconcurrency public import VendorUI\n\"\"\"#",
        "internal /* visibility */ import VendorUI",
        "internal /* visibility\n*/ import VendorUI",
        "@preconcurrency\ninternal\nimport\n`VendorUI`",
    ] {
        assert_eq!(
            test_configuration_project(None, true, Some(("module VendorUI {}", source))),
            "[]",
        );
    }
    assert_eq!(
        test_configuration_project(
            None,
            true,
            Some((
                "/* module VendorUI {} */ module VendorCore {\nmodule VendorUI {}\n}",
                "import VendorUI",
            )),
        ),
        "[]",
    );
}

#[test]
fn swift_framework_imports_survive_long_unicode_block_comments() {
    let comment = format!(
        "/* café 🦉 {}\n/*/ nested 🐢 */\npublic import VendorUI\n*/",
        "é🦉".repeat(4096)
    );
    let modulemap = "module VendorUI {}";
    for (import, expected) in [
        ("public import VendorUI", r#"["apple_xcframework_import"]"#),
        ("import VendorUI", r#"["apple_xcframework_import"]"#),
        ("private import VendorUI", "[]"),
    ] {
        let source = format!(
            "let 🐢 = \"/* not a comment */\"\n{comment}\nlet note = #\"\"\"\npublic import VendorUI\n\"\"\"#\n{import}"
        );
        assert_eq!(
            test_configuration_project(None, true, Some((modulemap, &source))),
            expected,
            "{import}"
        );
    }
}

#[test]
fn swift_framework_imports_survive_long_unicode_strings() {
    let prefix = format!(
        r##"let hint = #"""
{}
public import VendorUI
\#("🦉")
"""#
let pattern = /é+/
"##,
        "é🦉".repeat(4096)
    );
    for (import, expected) in [
        (
            "public import VendorUI // 🐢",
            r#"["apple_xcframework_import"]"#,
        ),
        ("private import VendorUI // 🐢", "[]"),
    ] {
        let source = format!("{prefix}{import}");
        assert_eq!(
            test_configuration_project(None, true, Some(("module VendorUI {}", &source))),
            expected,
            "{import}"
        );
    }
}

#[test]
fn swift_framework_imports_survive_multibyte_module_names() {
    let source = package_source(
        r#"
def workspace_root():
    return "/repo"
def host_file_exists(path):
    return path == "/repo/Source.swift"
def host_file_read(path):
    return '/* 🦉 */ public import Café // 🐢\n@_exported import 子猫'
result = "\n".join(_xcode_swift_imports(["Source.swift"], public_only = True))
"#,
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "Café\n子猫");
}

#[test]
fn scheme_configuration_keeps_the_declared_swift_module_instead_of_its_namesake() {
    let mut objects = serde_json::Map::new();
    objects.insert("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "CONFIGS", "targets": ["KIT", "MODELS", "SHADOW", "TESTS"], "mainGroup": "GROUP"}));
    objects.insert("GROUP".into(), serde_json::json!({"isa": "PBXGroup", "sourceTree": "<group>", "children": ["KIT_FILE", "MODELS_FILE", "SHADOW_FILE", "TESTS_FILE"]}));
    objects.insert("CONFIGS".into(), serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["DEBUG", "TEST"], "defaultConfigurationName": "Debug"}));
    for (id, name) in [("DEBUG", "Debug"), ("TEST", "Test")] {
        objects.insert(id.into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": name, "buildSettings": {"SDKROOT": "macosx"}}));
    }
    let framework = "com.apple.product-type.framework";
    let library = "com.apple.product-type.library.static";
    let condition = ("SWIFT_ACTIVE_COMPILATION_CONDITIONS", "TEST");
    objects.extend(native_target(
        "KIT",
        "Kit",
        framework,
        &["MODELS"],
        &[condition],
    ));
    objects.extend(native_target(
        "MODELS",
        "ModelsTarget",
        library,
        &[],
        &[("PRODUCT_NAME", "Models")],
    ));
    objects["MODELS_DEBUG"]["buildSettings"]["PRODUCT_NAME"] = "Models".into();
    objects.extend(native_target(
        "SHADOW",
        "Models",
        library,
        &[],
        &[("PRODUCT_NAME", "Unrelated"), condition],
    ));
    objects["SHADOW_DEBUG"]["buildSettings"]["PRODUCT_NAME"] = "Unrelated".into();
    objects.extend(native_target(
        "TESTS",
        "KitTests",
        "com.apple.product-type.bundle.unit-test",
        &["KIT"],
        &[],
    ));
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return {pbxproj:?}
def _xcode_scheme_paths(ctx):
    return ["Kit.xcscheme"]
def host_file_exists(path):
    return path.endswith(".swift")
def host_file_read(path):
    if path == "Kit.xcscheme":
        return '<TestAction buildConfiguration="Test"><Testables><TestableReference><BuildableReference BlueprintName="KitTests"/></TestableReference></Testables></TestAction>'
    return "import Models\n" if path.endswith("/Kit.swift") else ""
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "Kit.xcodeproj"}}}}
graph = _xcode_workspace_resolver(ctx)
result = repr([[spec["deps"], spec["attrs"].get("exported_deps")] for spec in graph["targets"] if spec["name"] == "Kit_Test"])
"#
    ));
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[["./ModelsTarget"], ["./ModelsTarget"]]]"#
    );
}

#[test]
fn xcode_linked_xcframework_displaces_only_the_consumers_inferred_package_module() {
    let framework = "com.apple.product-type.framework";
    let mut objects = native_target("LINKED", "Linked", framework, &[], &[]);
    objects.extend(native_target("NEIGHBOR", "Neighbor", framework, &[], &[]));
    objects.extend(serde_json::Map::from_iter([
        ("ROOT".into(), serde_json::json!({"isa": "PBXProject", "buildConfigurationList": "CONFIGS", "targets": ["LINKED", "NEIGHBOR"], "mainGroup": "GROUP", "packageReferences": ["PACKAGE"]})),
        ("CONFIGS".into(), serde_json::json!({"isa": "XCConfigurationList", "buildConfigurations": ["DEBUG"], "defaultConfigurationName": "Debug"})),
        ("DEBUG".into(), serde_json::json!({"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {"SDKROOT": "macosx"}})),
        ("GROUP".into(), serde_json::json!({"isa": "PBXGroup", "sourceTree": "<group>", "children": ["LINKED_FILE", "NEIGHBOR_FILE", "BINARY"]})),
        ("PACKAGE".into(), serde_json::json!({"isa": "XCLocalSwiftPackageReference", "relativePath": "Package"})),
        ("BINARY".into(), serde_json::json!({"isa": "PBXFileReference", "sourceTree": "<group>", "path": "Shared.xcframework"})),
        ("BINARY_FILE".into(), serde_json::json!({"isa": "PBXBuildFile", "fileRef": "BINARY"})),
        ("LINK".into(), serde_json::json!({"isa": "PBXFrameworksBuildPhase", "files": ["BINARY_FILE"]})),
        ("COPY".into(), serde_json::json!({"isa": "PBXCopyFilesBuildPhase", "files": ["BINARY_FILE"]})),
    ]));
    objects["LINKED"]["buildPhases"] = serde_json::json!(["LINKED_SOURCES", "LINK"]);
    objects["NEIGHBOR"]["buildPhases"] = serde_json::json!(["NEIGHBOR_SOURCES", "COPY"]);
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
slice = {{"library": "", "deferred": False}}
def host_arch():
    return "arm64"
def host_which(name):
    return name
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def _apple_plist_file(path):
    return json_decode(_json_encode({{"AvailableLibraries": [{{"SupportedPlatform": "macos", "SupportedArchitectures": ["arm64"], "LibraryIdentifier": "macos", "LibraryPath": slice["library"], "HeadersPath": "Headers"}}]}}))
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if slice["deferred"]:
        fail("deferred graph callbacks cannot run host processes: " + repr(argv))
    if argv[0] == "find":
        return "/repo/Shared.xcframework/macos/Headers/module.modulemap"
    if argv[-1] == "--version":
        return "Swift version 6.2"
    return {pbxproj:?}
def _resolve_swiftc(*args):
    return {{"swiftc_path": "swiftc", "identity": "swift", "env": {{}}}}
def _swiftpm_native_context(*args):
    return {{"environment": {{}}}}
def _swiftpm_registry_configuration_at(*args):
    return {{}}
def _xcode_scheme_paths(ctx):
    return []
def host_file_exists(path):
    return any([path.endswith(suffix) for suffix in [".swift", ".modulemap", ".a", ".dylib", "Shared.framework/Shared", "Shared.xcframework/Info.plist"]])
def host_path_exists(path):
    return path == "/repo/Shared.xcframework/macos" or host_file_exists(path)
def host_file_sha256(path):
    return "a" * 64
def host_file_read(path):
    if path.endswith(".modulemap"):
        return "framework module Shared {{}}"
    if path.endswith("Linked.swift"):
        return "public import Shared\n"
    if path.endswith("Neighbor.swift"):
        return "public import Shared\npublic import LocalShared\n"
    return ""
def walk_workspace_files(path):
    return ["Package/Sources/Shared/Shared.swift", "Package/Sources/LocalShared/LocalShared.swift"]
def resolve(module, library):
    slice["library"] = library
    slice["deferred"] = False
    label = {{"package": "", "id": "xcode", "name": "xcode"}}
    seed = _xcode_workspace_resolver({{"label": label, "attr": {{"project": "Example.xcodeproj"}}}})
    request = [request for request in seed["deferred"] if request["implementation"] == "xcode_package_workspace_selected"][0]
    state = request["args"]
    pin = {{"identity": "package", "path": "Package", "manifest": {{"name": "Package", "targets": [{{"name": module, "type": "regular"}}]}}}}
    selection = {{"status": "resolved", "pins": [pin], "traits": {{"package": []}}, "sources": {{_swiftpm_source_key(pin): {{"local": True, "path": "Package"}}}}}}
    selected = xcode_package_workspace_selected({{"label": label, "args": state, "inputs": {{state["selection_name"]: [{{"files": {{"selection.json": _json_encode(selection)}}}}]}}}})
    slice["deferred"] = True
    expanded = xcode_package_workspace_lower({{"label": label, "args": selected["deferred"][0]["args"]}})
    specs = {{"./" + spec["name"]: spec for spec in seed["targets"] + expanded["targets"]}}
    def deps(name, field):
        spec = specs["./" + name]
        refs = spec["deps"] if field == "deps" else spec["attrs"].get(field) or []
        return sorted([specs[ref]["attrs"].get("module_name") if specs[ref]["kind"] == "apple_library" else specs[ref]["kind"] for ref in refs])
    return [deps(name, field) for name in ["Linked", "Neighbor"] for field in ["deps", "exported_deps"]] + [
        sorted(specs["./" + state["catalog"]]["deps"]),
        sorted([spec["attrs"]["module_name"] for spec in expanded["targets"] if spec["kind"] == "apple_library"]),
    ]
result = repr([resolve(module, library) for module, library in [
    ("Shared", "Shared.framework"),
    ("Shared", "libShared.a"),
    ("Shared", "libShared.dylib"),
    ("LocalShared", "libShared.dylib"),
]])
"#
    ));
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        concat!(
            r#"[[["apple_xcframework_import"], ["apple_xcframework_import"], ["Shared", "apple_xcframework_import"], ["Shared", "apple_xcframework_import"], ["./Linked", "./Neighbor"], ["Shared", "Shared"]], "#,
            r#"[["apple_xcframework_import"], ["apple_xcframework_import"], ["Shared", "apple_xcframework_import"], ["Shared", "apple_xcframework_import"], ["./Linked", "./Neighbor"], ["Shared", "Shared"]], "#,
            r#"[["Shared", "apple_xcframework_import"], ["Shared", "apple_xcframework_import"], ["Shared", "apple_xcframework_import"], ["Shared", "apple_xcframework_import"], ["./Linked", "./Neighbor"], ["Shared", "Shared"]], "#,
            r#"[["apple_xcframework_import"], ["apple_xcframework_import"], ["LocalShared", "apple_xcframework_import"], ["LocalShared", "apple_xcframework_import"], ["./Linked", "./Neighbor"], ["LocalShared", "LocalShared"]]]"#
        ),
    );
}

#[test]
fn xcode_settled_package_module_replaces_a_native_target_name_fallback() {
    let source = package_source(
        r#"
def _swiftpm_selected_package_infos(selection, sources, prefix):
    return []
def _xcode_local_swift_package_specs(ctx, packages, platform, minimum_os, sdk_variant, **kwargs):
    spec = {"name": "PackageModels", "kind": "apple_library", "attrs": {"module_name": "Models_Core"}}
    return {"specs": [spec], "products": {"pkg\x1fModelsProduct": "PackageModels", "Models_Core": "UnrelatedProduct"}, "modules": {"Models-Core": "PackageModels"}}
def resolve(fallback, imports):
    kit = {"name": "Kit", "kind": "apple_framework", "deps": list(fallback.values()), "attrs": {}}
    edge = {"name": "Kit", "scope": "mac", "products": [{"package_identity": "pkg", "name": "ModelsProduct"}], "imports": imports, "public_imports": ["Models_Core"], "public_name_fallbacks": fallback}
    state = {"selection": _json_encode({"sources": {}, "traits": {}}), "catalog": "Xcode", "attrs": {}, "early_names": [], "native": {"targets": [kit], "roots": ["Kit"], "attrs": {}, "package_edges": [edge], "package_scopes": {"mac": {"platform": "macos", "minimum_os": "13.0"}}}}
    resolved = xcode_package_workspace_lower({"args": state, "label": {}})["targets"][0]
    return [resolved["deps"], resolved["attrs"].get("exported_deps")]
result = repr([resolve({"Models_Core": "./Models_Core_Test"}, []), resolve({}, ["Models_Core"])])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[["./PackageModels"], ["./PackageModels"]], [["./PackageModels"], ["./PackageModels"]]]"#
    );
}

#[test]
fn generated_only_package_targets_keep_their_build_tool_dependency() {
    let source = package_source(
        r#"
graph = _xcode_local_swift_package_specs({"label": {"package": ""}}, [{"identity": "app", "path": "", "info": {"targets": [
    {"name": "App", "type": "regular", "pluginUsages": [{"plugin": ["Generator", None]}]},
]}}], "macos", "13.0", "simulator")
result = repr([[spec["kind"], spec["deps"]] for spec in graph["specs"]])
"#,
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["swift_package_build_tools", []], ["apple_library", ["./SwiftPackage_app_App_BuildTools"]], ["swift_package_build_tools", []], ["apple_library", ["./SwiftPackage_app_App_MacroHost_BuildTools"]]]"#
    );
}

#[test]
fn xcode_paths_outside_the_project_package_resolve_against_the_project_directory() {
    let pbxproj = serde_json::json!({
        "rootObject": "ROOT",
        "objects": {
            "ROOT": {"isa": "PBXProject", "buildConfigurationList": "CONFIGS", "targets": ["APP"], "mainGroup": "GROUP"},
            "GROUP": {"isa": "PBXGroup", "sourceTree": "<group>", "children": ["SOURCES_GROUP", "SHARED_GROUP"]},
            "SOURCES_GROUP": {"isa": "PBXGroup", "sourceTree": "<group>", "path": "Sources", "children": ["APP_FILE"]},
            "SHARED_GROUP": {"isa": "PBXGroup", "sourceTree": "<group>", "name": "shared", "path": "../shared", "children": ["SHARED_FILE"]},
            "APP_FILE": {"isa": "PBXFileReference", "sourceTree": "<group>", "path": "App.swift"},
            "SHARED_FILE": {"isa": "PBXFileReference", "sourceTree": "<group>", "path": "Shared.swift"},
            "APP_SOURCE": {"isa": "PBXBuildFile", "fileRef": "APP_FILE"},
            "SHARED_SOURCE": {"isa": "PBXBuildFile", "fileRef": "SHARED_FILE"},
            "SOURCES": {"isa": "PBXSourcesBuildPhase", "files": ["APP_SOURCE", "SHARED_SOURCE"]},
            "CONFIGS": {"isa": "XCConfigurationList", "buildConfigurations": ["DEBUG"], "defaultConfigurationName": "Debug"},
            "DEBUG": {"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {
                "SDKROOT": "macosx",
                "MACOSX_DEPLOYMENT_TARGET": "14.0",
                "PRODUCT_NAME": "$(TARGET_NAME)",
                "PRODUCT_BUNDLE_IDENTIFIER": "dev.example.repro",
                "INFOPLIST_FILE": "../shared/Info.plist",
                "SWIFT_OBJC_BRIDGING_HEADER": "Sources/Bridge.h",
            }},
            "APP": {"isa": "PBXNativeTarget", "name": "ReproApp", "productType": "com.apple.product-type.application", "buildConfigurationList": "CONFIGS", "buildPhases": ["SOURCES"], "dependencies": []},
        },
    })
    .to_string();
    let source = format!(
        r#"{}
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}.replace("Sources/Bridge.h", bridge[0])
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return {pbxproj:?}.replace("Sources/Bridge.h", bridge[0])
def host_file_exists(path):
    return path == "/repo/shared/Info.plist"
def host_file_read(path):
    if path != "/repo/shared/Info.plist":
        fail("read unexpected host file " + path)
    return "<plist><dict/></plist>"
ctx = {{"label": {{"package": "app", "name": "xcode", "id": "app/xcode"}}, "attr": {{"project": "Repro.xcodeproj"}}}}
target = {{"label": {{"package": "app", "name": "ReproApp", "id": "app/ReproApp"}}}}
bridge = ["Sources/Bridge.h"]
def resolve():
    return [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "ReproApp"][0]
app = resolve()
def header(path):
    bridge[0] = path
    return _package_relative(target, resolve()["attrs"]["bridging_header"])
bridging_headers = [header(path) for path in ["Sources/Bridge.h", "$(PROJECT_DIR)/Sources/Bridge.h", "$(DERIVED_FILE_DIR)/Bridge.h"]]
result = repr([app["srcs"], _package_relative(target, app["attrs"]["info_plist"]), bridging_headers])
"#,
        xcode_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["Sources/App.swift", "../shared/Shared.swift"], "shared/Info.plist", ["app/Sources/Bridge.h", "app/Sources/Bridge.h", ".struo/out/app/ReproApp/Bridge.h"]]"#
    );
}

const UNGROUPED_SOURCE_ROOT_PBXPROJ: &str = r#"{
        "rootObject": "PROJECT",
        "objects": {
            "PROJECT": {"isa": "PBXProject", "mainGroup": "MAIN", "buildConfigurationList": "CONFIGS", "targets": ["DEMO", "OTHER", "ASSETS"]},
            "MAIN": {"isa": "PBXGroup", "sourceTree": "<group>", "children": ["GROUPED"]},
            "GROUPED": {"isa": "PBXGroup", "sourceTree": "<group>", "path": "Grouped", "children": ["ORDINARY", "GROUPED_ROOT", "PUBLIC_HEADER"]},
            "ORDINARY": {"isa": "PBXFileReference", "sourceTree": "<group>", "path": "ordinary.c"},
            "GROUPED_ROOT": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "grouped_root.c"},
            "DETACHED": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "Ignored/../detached.c"},
            "DETACHED_ALIAS": {"isa": "PBXFileReference", "sourceTree": "SRCROOT", "path": "alias.c"},
            "VARIABLE_ROOT": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(PROJECT_DIR)/../Sibling/a.c", "explicitFileType": "sourcecode.c.objc"},
            "GENERATED": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(GEN_DIR)/Generated.c"},
            "GENERATED_DOT": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(DOT_DIR)/Demo/FromDot.c"},
            "GENERATED_LITERAL": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": ".struo/out/Demo/Generated.swift"},
            "COMPOSED": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(SRCROOT)/$(DOT_DIR)/Composed.c"},
            "SKIP_SOURCE": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "Sources/Skip.c"},
            "KEEP_SOURCE": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "Sources/Keep.c"},
            "GROUP_FALLBACK": {"isa": "PBXFileReference", "sourceTree": "<group>", "path": "unanchored.c"},
            "MAC_HEADER": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(SRCROOT)/Mac/Flags.h"},
            "PRIVATE_HEADER": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "Grouped/Shadow.h"},
            "PUBLIC_HEADER": {"isa": "PBXFileReference", "sourceTree": "<group>", "path": "Shadow.h"},
            "ARCHIVE": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "Vendor/libFoo.a"},
            "IOS_HEADER": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "Extra/Flags.h"},
            "EXTERNAL": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(SRCROOT)/../../Shared/icon.png"},
            "EXCLUDED": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(SRCROOT)/Assets/Skip.bundle"},
            "REENTERED": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(ASSET_DIR)/icon.png"},
            "LINKED": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "/workspace/nested/Link/../Foo.bundle"},
            "CATALOG": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(CATALOG_PATH)"},
            "ICON": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "AppIcon.icon"},
            "FOLDER": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "$(PAYLOAD)", "explicitFileType": "folder"},
            "ORDINARY_BUILD": {"isa": "PBXBuildFile", "fileRef": "ORDINARY"},
            "DETACHED_BUILD": {"isa": "PBXBuildFile", "fileRef": "DETACHED"},
            "GROUPED_ROOT_BUILD": {"isa": "PBXBuildFile", "fileRef": "GROUPED_ROOT"},
            "DETACHED_ALIAS_BUILD": {"isa": "PBXBuildFile", "fileRef": "DETACHED_ALIAS"},
            "VARIABLE_BUILD": {"isa": "PBXBuildFile", "fileRef": "VARIABLE_ROOT", "settings": {"COMPILER_FLAGS": "-DLOCAL"}},
            "GENERATED_BUILD": {"isa": "PBXBuildFile", "fileRef": "GENERATED"},
            "GENERATED_DOT_BUILD": {"isa": "PBXBuildFile", "fileRef": "GENERATED_DOT"},
            "GENERATED_LITERAL_BUILD": {"isa": "PBXBuildFile", "fileRef": "GENERATED_LITERAL"},
            "COMPOSED_BUILD": {"isa": "PBXBuildFile", "fileRef": "COMPOSED"},
            "SKIP_SOURCE_BUILD": {"isa": "PBXBuildFile", "fileRef": "SKIP_SOURCE"},
            "KEEP_SOURCE_BUILD": {"isa": "PBXBuildFile", "fileRef": "KEEP_SOURCE"},
            "FALLBACK_BUILD": {"isa": "PBXBuildFile", "fileRef": "GROUP_FALLBACK"},
            "MAC_HEADER_BUILD": {"isa": "PBXBuildFile", "fileRef": "MAC_HEADER", "platformFilters": ["macos"]},
            "PRIVATE_HEADER_BUILD": {"isa": "PBXBuildFile", "fileRef": "PRIVATE_HEADER", "settings": {"ATTRIBUTES": ["Private"]}},
            "PUBLIC_HEADER_BUILD": {"isa": "PBXBuildFile", "fileRef": "PUBLIC_HEADER", "settings": {"ATTRIBUTES": ["Public"]}},
            "ARCHIVE_BUILD": {"isa": "PBXBuildFile", "fileRef": "ARCHIVE"},
            "IOS_HEADER_BUILD": {"isa": "PBXBuildFile", "fileRef": "IOS_HEADER", "platformFilters": ["ios"]},
            "EXTERNAL_BUILD": {"isa": "PBXBuildFile", "fileRef": "EXTERNAL"},
            "EXCLUDED_BUILD": {"isa": "PBXBuildFile", "fileRef": "EXCLUDED"},
            "REENTERED_BUILD": {"isa": "PBXBuildFile", "fileRef": "REENTERED"},
            "LINKED_BUILD": {"isa": "PBXBuildFile", "fileRef": "LINKED"},
            "CATALOG_BUILD": {"isa": "PBXBuildFile", "fileRef": "CATALOG"},
            "ICON_BUILD": {"isa": "PBXBuildFile", "fileRef": "ICON"},
            "FOLDER_BUILD": {"isa": "PBXBuildFile", "fileRef": "FOLDER"},
            "GENERATOR": {"isa": "PBXShellScriptBuildPhase", "shellScript": "generate", "outputPaths": ["$(DERIVED_FILE_DIR)/Generated.swift", "$(SRCROOT)/$(DOT_DIR)/Composed.c"]},
            "SOURCES": {"isa": "PBXSourcesBuildPhase", "files": ["DETACHED_BUILD", "ORDINARY_BUILD", "GROUPED_ROOT_BUILD", "DETACHED_ALIAS_BUILD", "VARIABLE_BUILD", "GENERATED_BUILD", "GENERATED_DOT_BUILD", "GENERATED_LITERAL_BUILD", "COMPOSED_BUILD", "FALLBACK_BUILD", "SKIP_SOURCE_BUILD", "KEEP_SOURCE_BUILD"]},
            "OTHER_SOURCES": {"isa": "PBXSourcesBuildPhase", "files": ["ORDINARY_BUILD"]},
            "HEADERS": {"isa": "PBXHeadersBuildPhase", "files": ["IOS_HEADER_BUILD", "MAC_HEADER_BUILD", "PRIVATE_HEADER_BUILD", "PUBLIC_HEADER_BUILD"]},
            "FRAMEWORKS": {"isa": "PBXFrameworksBuildPhase", "files": ["ARCHIVE_BUILD"]},
            "RESOURCES": {"isa": "PBXResourcesBuildPhase", "files": ["EXTERNAL_BUILD", "EXCLUDED_BUILD", "REENTERED_BUILD", "LINKED_BUILD", "CATALOG_BUILD", "ICON_BUILD", "FOLDER_BUILD"]},
            "CONFIGS": {"isa": "XCConfigurationList", "buildConfigurations": ["DEBUG"], "defaultConfigurationName": "Debug"},
            "DEBUG": {"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {"SDKROOT": "macosx", "GEN_DIR": "$(DERIVED_FILE_DIR)", "DOT_DIR": "./.struo/out", "ASSET_DIR": "/workspace/nested/../../workspace/Assets", "CATALOG_PATH": "$(SRCROOT)/Assets.xcassets", "PAYLOAD": "$(SRCROOT)/Payload.xcassets", "EXCLUDED_SOURCE_FILE_NAMES": "nested/Assets/Skip.bundle Assets/icon.png Sources/Skip.c Keep.c nested/Grouped/Shadow.h", "INCLUDED_SOURCE_FILE_NAMES": "Sources/Keep.c"}},
            "DEMO": {"isa": "PBXNativeTarget", "name": "Demo", "productType": "com.apple.product-type.library.static", "buildConfigurationList": "CONFIGS", "buildPhases": ["GENERATOR", "SOURCES", "HEADERS", "FRAMEWORKS"]},
            "OTHER": {"isa": "PBXNativeTarget", "name": "Other", "productType": "com.apple.product-type.library.static", "buildConfigurationList": "CONFIGS", "buildPhases": ["OTHER_SOURCES"]},
            "ASSETS": {"isa": "PBXNativeTarget", "name": "Assets", "productType": "com.apple.product-type.bundle", "buildConfigurationList": "CONFIGS", "buildPhases": ["RESOURCES"]}
        }
    }"#;

#[test]
fn xcode_resolves_ungrouped_source_root_build_files() {
    let prelude = xcode_prelude_source();
    let source = format!(
        r#"{prelude}
project = json_decode({UNGROUPED_SOURCE_ROOT_PBXPROJ:?})
def workspace_root():
    return "/workspace"
def host_which(name):
    return name
def _xcode_pbxproj_source(path):
    if path != "/workspace/nested/Demo.xcodeproj/project.pbxproj":
        fail("unexpected project file: " + path)
    return _json_encode(project)
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if argv == ["xcrun", "--sdk", "macosx", "--show-sdk-path"]:
        return "/SDK"
    if argv == ["xcrun", "xcodebuild", "-version"]:
        return "Xcode 16.0"
    fail("unexpected host command: " + repr(argv))
def host_path_exists(path):
    return path == "/workspace/nested/Link/../Foo.bundle"
def host_file_exists(path):
    return path in ["/workspace/Vendor/libFoo.a", "/workspace/nested/Vendor/libFoo.a"]
def host_path_canonicalize(path):
    if path == "/workspace/nested/Link/../Foo.bundle":
        return "/workspace/real/Foo.bundle"
    return path
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "nested/Demo.xcodeproj"}}}}
specs = {{spec["name"]: spec for spec in _xcode_workspace_resolver(ctx)["targets"]}}
demo = specs["Demo"]
attrs = demo["attrs"]
flags = {{path: json_decode(value) for path, value in attrs["per_source_clang_flags"].items()}}
generated = json_decode(attrs["prebuild_actions"][0])["outputs"]
bundle = specs["Assets"]["attrs"]
ctx["attr"]["dependency_check"] = "error"
checked = sorted([spec["name"] for spec in _xcode_workspace_resolver(ctx)["targets"] if "_declared_deps" in spec["attrs"]])
ctx["attr"].pop("dependency_check")
project["objects"]["PROJECT"]["targets"] = ["ASSETS"]
project["objects"]["RESOURCES"]["files"] = ["CATALOG_BUILD"]
project["objects"]["DEBUG"]["buildSettings"].update({{"SRCROOT": "/", "CATALOG_PATH": "workspace/Shared/Assets.xcassets"}})
overridden = _xcode_workspace_resolver(ctx)["targets"][0]["attrs"]["resources"]
result = repr([sorted(demo["srcs"] + generated), sorted(attrs["private_headers"]), sorted(attrs["private_header_dirs"]), flags, attrs["per_source_language"], specs["Other"]["attrs"]["private_header_dirs"], sorted(bundle["resources"]), attrs.get("exported_headers"), attrs["linkopts"], generated, bundle["structured_resources"], overridden, checked])
"#
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[[".struo/out/Demo/FromDot.c", ".struo/out/Demo/Generated.c", ".struo/out/Demo/Generated.swift", "Sibling/a.c", "nested/.struo/out/Composed.c", "nested/Grouped/ordinary.c", "nested/Sources/Keep.c", "nested/alias.c", "nested/detached.c", "nested/grouped_root.c", "unanchored.c"], ["nested/Grouped/Shadow.h", "nested/Mac/Flags.h"], [".struo/out/Demo", "Sibling", "nested", "nested/.struo/out", "nested/Grouped", "nested/Mac", "nested/Sources"], {"Sibling/a.c": ["-DLOCAL"]}, {"Sibling/a.c": "objective-c"}, ["nested/Grouped"], ["../Shared/icon.png", "nested/Assets.xcassets", "nested/Payload.xcassets", "real/Foo.bundle"], None, ["Vendor/libFoo.a"], [".struo/out/Demo/Generated.swift", "nested/.struo/out/Composed.c"], ["nested/Payload.xcassets"], ["Shared/Assets.xcassets"], ["Demo", "Other"]]"#
    );
}

#[test]
fn xcode_detached_external_resources_keep_legacy_package_relative_lookup() {
    let root = TempDir::new().unwrap();
    let workspace = root.path().join("repo");
    let index = workspace.join("App/Demo.xcworkspace");
    std::fs::create_dir_all(&index).unwrap();
    std::fs::write(
        index.join("contents.xcworkspacedata"),
        format!(
            "<Workspace>\n<FileRef location=\"absolute:{}/App/Demo.xcodeproj\"/>\n</Workspace>\n",
            workspace.display()
        ),
    )
    .unwrap();
    for (dir, contents) in [
        (root.path().join("Shared"), "external"),
        (workspace.join("Shared"), "in-workspace"),
    ] {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("icon.png"), contents).unwrap();
    }
    let pbxproj = serde_json::json!({
        "rootObject": "PROJECT",
        "objects": {
            "PROJECT": {"isa": "PBXProject", "buildConfigurationList": "CONFIGS", "targets": ["BUNDLE"]},
            "BUNDLE": {"isa": "PBXNativeTarget", "name": "Assets", "productType": "com.apple.product-type.bundle", "buildConfigurationList": "CONFIGS", "buildPhases": ["RESOURCES"]},
            "CONFIGS": {"isa": "XCConfigurationList", "buildConfigurations": ["DEBUG"], "defaultConfigurationName": "Debug"},
            "DEBUG": {"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {"SDKROOT": "macosx"}},
            "RESOURCES": {"isa": "PBXResourcesBuildPhase", "files": ["BUILD_FILE"]},
            "BUILD_FILE": {"isa": "PBXBuildFile", "fileRef": "ICON"},
            "ICON": {"isa": "PBXFileReference", "sourceTree": "SOURCE_ROOT", "path": "../../Shared/icon.png"},
        },
    })
    .to_string();
    let project = workspace.join("App/Demo.xcodeproj");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("project.pbxproj"), &pbxproj).unwrap();
    let prelude = xcode_prelude_source();
    let source = format!(
        r#"{prelude}
def host_which(name):
    return name
def _xcode_pbxproj_source(path):
    if path != workspace_root() + "/App/Demo.xcodeproj/project.pbxproj":
        fail("unexpected project file: " + path)
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if argv == ["xcrun", "--sdk", "macosx", "--show-sdk-path"]:
        return "/SDK"
    if argv == ["xcrun", "xcodebuild", "-version"]:
        return "Xcode 16.0"
    fail("unexpected host command: " + repr(argv))
def resolve(project):
    ctx = {{"label": {{"package": "App", "name": "xcode", "id": "App/xcode"}}, "attr": {{"project": project}}}}
    bundle = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "Assets"][0]
    resources = bundle["attrs"]["resources"]
    return [resources, [host_file_read(_apple_workspace_absolute(_apple_resource_path(ctx, path))) for path in resources if path]]
result = repr([resolve("Demo.xcodeproj"), resolve("Demo.xcworkspace")])
"#
    );
    let (_, result) = with_active_store(store_for(&workspace, ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(
        result.unwrap(),
        r#"[[["../../Shared/icon.png"], ["external"]], [["../../Shared/icon.png"], ["external"]]]"#
    );
}

#[test]
fn xcode_remote_package_header_search_paths_follow_srcroot() {
    let project_dir = "app/Tuist/.build/tuist-derived/Projects/CLib";
    let checkout_dir = "app/Tuist/.build/checkouts/CLib";
    for (srcroot, header_root) in [
        (None, project_dir),
        (Some("../../../checkouts/CLib"), checkout_dir),
        (Some("$(PROJECT_DIR)/../../../checkouts/CLib"), checkout_dir),
        (Some("/repo/app/Tuist/.build/checkouts/CLib"), checkout_dir),
    ] {
        let mut pbxproj = serde_json::json!({
            "rootObject": "ROOT",
            "objects": {
                "ROOT": {"isa": "PBXProject", "buildConfigurationList": "PROJECT_CONFIGS", "targets": ["LIB"], "mainGroup": "GROUP"},
                "GROUP": {"isa": "PBXGroup", "sourceTree": "<group>", "children": ["FILE"]},
                "FILE": {"isa": "PBXFileReference", "sourceTree": "<group>", "path": "../../../checkouts/CLib/Sources/CLib/clib.c"},
                "BUILD_FILE": {"isa": "PBXBuildFile", "fileRef": "FILE"},
                "SOURCES": {"isa": "PBXSourcesBuildPhase", "files": ["BUILD_FILE"]},
                "PROJECT_CONFIGS": {"isa": "XCConfigurationList", "buildConfigurations": ["PROJECT_DEBUG"], "defaultConfigurationName": "Debug"},
                "PROJECT_DEBUG": {"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {"SDKROOT": "iphonesimulator"}},
                "TARGET_CONFIGS": {"isa": "XCConfigurationList", "buildConfigurations": ["TARGET_DEBUG"], "defaultConfigurationName": "Debug"},
                "TARGET_DEBUG": {"isa": "XCBuildConfiguration", "name": "Debug", "buildSettings": {
                    "HEADER_SEARCH_PATHS": ["$(inherited)", "$(SRCROOT)/Sources/CLib/include", "$(PROJECT_DIR)/OtherHeaders", "LocalHeaders"],
                }},
                "LIB": {"isa": "PBXNativeTarget", "name": "CLib", "productType": "com.apple.product-type.library.static", "buildConfigurationList": "TARGET_CONFIGS", "buildPhases": ["SOURCES"], "dependencies": []},
            },
        });
        if let Some(srcroot) = srcroot {
            pbxproj["objects"]["PROJECT_DEBUG"]["buildSettings"]["SRCROOT"] = srcroot.into();
        }
        let pbxproj = pbxproj.to_string();
        let source = format!(
            r#"{}
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return "/sdk"
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "{project_dir}/CLib.xcodeproj"}}}}
lib = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "CLib"][0]
result = _json_encode([lib["srcs"], lib["attrs"]["clang_flags"], lib["attrs"]["private_header_dirs"]])
"#,
            xcode_prelude_source()
        );
        let result = eval_prelude_source_to_repr(source).unwrap();
        let result: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            result,
            serde_json::json!([
                [format!("{checkout_dir}/Sources/CLib/clib.c")],
                [
                    "-Os",
                    "-g",
                    "-I",
                    &format!("{header_root}/Sources/CLib/include"),
                    "-I",
                    &format!("{project_dir}/OtherHeaders"),
                    "-I",
                    &format!("{project_dir}/LocalHeaders")
                ],
                [
                    format!("{checkout_dir}/Sources/CLib"),
                    format!("{header_root}/Sources/CLib/include"),
                    format!("{project_dir}/OtherHeaders"),
                    format!("{project_dir}/LocalHeaders")
                ],
            ]),
            "SRCROOT = {srcroot:?}"
        );
    }
}

#[test]
fn xcode_does_not_infer_header_search_directories_from_swift_sources() {
    let result = eval_prelude_source_to_repr(format!(
        r#"{}
def workspace_root():
    return "/repo"
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    return "/sdk"
def host_path_exists(path):
    return True
files = {{
    "sources": ["Garden/Balance/Balance.swift", "Garden/Words/Words.swift", "Garden/Clang/Value.m", "main.c"],
    "headers": ["Garden/Headers/Value.h"],
    "project_header_dirs": ["Shared"],
    "frameworks": [], "sdk_dylibs": [], "source_flags": {{}},
}}
attrs = _xcode_common_attrs(
    {{"attr": {{}}, "label": {{"package": "", "id": "Garden"}}}},
    {{"name": "Garden", "productType": "com.apple.product-type.application"}},
    {{"HEADER_SEARCH_PATHS": ["Garden/Balance"]}},
    {{"PROJECT_DIR": ".", "SRCROOT": "."}},
    "macos",
    files,
)
result = repr([attrs["private_header_dirs"], attrs["_xcode_header_input_dirs"]])
"#,
        xcode_prelude_source()
    ))
    .unwrap();
    assert_eq!(
        result,
        r#"[["Garden/Clang", "Garden/Headers", "Shared", "Garden/Balance"], ["Garden/Words", "."]]"#
    );
}

fn xcode_setting_path_fixture(
    product_type: &str,
    settings: serde_json::Value,
    script_phase: Option<serde_json::Value>,
    observation: &str,
) -> String {
    let mut objects = native_target("APP", "ReproApp", product_type, &[], &[]);
    let debug = objects["APP_DEBUG"]["buildSettings"]
        .as_object_mut()
        .unwrap();
    debug.insert("SDKROOT".into(), "macosx".into());
    let serde_json::Value::Object(settings) = settings else {
        unreachable!("fixture settings must be an object");
    };
    debug.extend(settings);
    objects.insert(
        "ROOT".into(),
        serde_json::json!({"isa": "PBXProject", "targets": ["APP"]}),
    );
    if let Some(script_phase) = script_phase {
        objects.insert("STAMP".into(), script_phase);
        objects["APP"]["buildPhases"] = serde_json::json!(["STAMP", "APP_SOURCES"]);
    }
    let pbxproj = serde_json::json!({"rootObject": "ROOT", "objects": objects}).to_string();
    let source = package_source(&format!(
        r#"
def workspace_root():
    return "/repo"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, **kwargs):
    return "/sdk" if argv[-1] == "--show-sdk-path" else ""
def host_which(name):
    return name
def host_file_exists(path):
    return path == "/repo/app/ReproApp.swift"
ctx = {{"label": {{"package": "app", "name": "xcode", "id": "app/xcode"}}, "attr": {{"project": "Repro.xcodeproj"}}}}
attrs = _xcode_workspace_resolver(ctx)["targets"][0]["attrs"]
def bridging_header():
    path = attrs.get("bridging_header")
    return _package_relative(ctx, path) if path else None
result = repr({observation})
"#,
    ));
    eval_prelude_source_to_repr(source).unwrap()
}

fn xcode_application_setting_path_fixture(
    settings: serde_json::Value,
    observation: &str,
) -> String {
    xcode_setting_path_fixture(
        "com.apple.product-type.application",
        settings,
        None,
        observation,
    )
}

#[test]
fn xcode_header_search_paths_require_a_resolved_srcroot() {
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "SRCROOT": "$(UNSET$(OPERATOR))",
                "OPERATOR": ":default=Generated",
                "HEADER_SEARCH_PATHS": ["$(SRCROOT)/include", "LocalHeaders"],
            }),
            "attrs.get(\"clang_flags\")",
        ),
        r#"["-Os", "-g", "-I", "app/LocalHeaders"]"#
    );
}

#[test]
fn xcode_bridging_header_requires_a_resolved_wrapper_name() {
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "PRODUCT_NAME": "Real$(UNSET$(OPERATOR))",
                "OPERATOR": ":default=Generated",
                "SWIFT_OBJC_BRIDGING_HEADER": "$(WRAPPER_NAME)/Bridge.h",
            }),
            "bridging_header()",
        ),
        "None"
    );
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "PRODUCT_NAME": "Real$(DOLLAR)(UNSET:default=Generated)",
                "DOLLAR": "$",
                "SWIFT_OBJC_BRIDGING_HEADER": "$(WRAPPER_NAME)/Bridge.h",
            }),
            "bridging_header()",
        ),
        "None"
    );
}

#[test]
fn xcode_product_paths_use_the_same_resolved_product_as_the_target() {
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "PRODUCT_NAME": "$(PRODUCT_$(FLAG:default=NO))",
                "PRODUCT_NO": "Real",
                "SRCROOT": "$(PRODUCT_NAME)",
                "SWIFT_OBJC_BRIDGING_HEADER": "$(SRCROOT)/$(WRAPPER_NAME)/Bridge.h",
            }),
            "[attrs[\"product_name\"], bridging_header()]",
        ),
        r#"["Real", "app/Real/Real.app/Bridge.h"]"#
    );
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "PRODUCT_NAME": "$(BRAND:$(MODIFIER))", "BRAND": "Real",
                "MODIFIER": "$(PRODUCT_NAME)", "SRCROOT": "$(PRODUCT_NAME)/Sources",
                "SWIFT_OBJC_BRIDGING_HEADER": "$(SRCROOT)/Bridge.h",
            }),
            "[attrs[\"product_name\"], bridging_header()]",
        ),
        r#"["Real", "app/Real/Sources/Bridge.h"]"#
    );
}

#[test]
fn xcode_does_not_accept_a_partial_script_path_contract_for_caching() {
    assert_eq!(
        xcode_setting_path_fixture(
            "com.apple.product-type.application",
            serde_json::json!({"PRODUCT_NAME": "$(BRAND)", "BRAND": "Real$(DOLLAR)(CHANNEL:default=Debug)", "DOLLAR": "$"}),
            Some(serde_json::json!({
                "isa": "PBXShellScriptBuildPhase", "shellScript": "touch \"$SCRIPT_OUTPUT_FILE_0\"",
                "inputPaths": ["$(PROJECT_DIR)/seed"],
                "outputPaths": ["$(WRAPPER_NAME)/config", "$(DERIVED_FILE_DIR)/stamp"],
            })),
            "[json_decode(attrs[\"prebuild_actions\"][0])[name] for name in [\"cacheable\", \"unresolved_paths\"]]",
        ),
        r#"[False, ["$(WRAPPER_NAME)/config"]]"#
    );
}

#[test]
fn xcode_mutual_product_name_and_srcroot_references() {
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "PRODUCT_NAME": "$(SRCROOT)",
                "SRCROOT": "$(PRODUCT_NAME)",
                "SWIFT_OBJC_BRIDGING_HEADER": "$(SRCROOT)/Bridge.h",
            }),
            "[attrs[\"product_name\"], bridging_header()]",
        ),
        r#"["app/ReproApp", "app/ReproApp/Bridge.h"]"#
    );
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "PRODUCT_NAME": "$(SRCROOT:c99extidentifier)",
                "SRCROOT": "$(PRODUCT_MODULE_NAME)/Nested",
                "SWIFT_OBJC_BRIDGING_HEADER": "$(SRCROOT)/Bridge.h",
            }),
            "[attrs[\"product_name\"], bridging_header()]",
        ),
        r#"["app_ReproApp_Nested", "app/ReproApp/Nested/Bridge.h"]"#
    );
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "PRODUCT_NAME": "$(EXECUTABLE_PATH:rfc1034identifier)",
                "SWIFT_OBJC_BRIDGING_HEADER": "$(WRAPPER_NAME)/Bridge.h",
            }),
            "[attrs[\"product_name\"], bridging_header()]",
        ),
        r#"["ReproApp.app-Contents-MacOS-ReproApp", "app/ReproApp.app-Contents-MacOS-ReproApp.app/Bridge.h"]"#
    );
}

#[test]
fn xcode_does_not_reparse_a_rendered_swift_module_name_as_a_header_expression() {
    assert_eq!(
        xcode_setting_path_fixture(
            "com.apple.product-type.framework",
            serde_json::json!({
                "SWIFT_MODULE_NAME": "Core$(DOLLAR)(CHANNEL:default=Debug)",
                "DOLLAR": "$",
            }),
            None,
            "attrs.get(\"swift_objc_header_name\")",
        ),
        r#""""#
    );
}

#[test]
fn xcode_self_referencing_srcroot() {
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "SRCROOT": "$(SRCROOT)/Nested",
                "SWIFT_OBJC_BRIDGING_HEADER": "$(SRCROOT)/Bridge.h",
            }),
            "bridging_header()",
        ),
        r#""app/Nested/Bridge.h""#
    );
}

#[test]
fn xcode_product_name_uses_the_resolved_srcroot() {
    assert_eq!(
        xcode_application_setting_path_fixture(
            serde_json::json!({
                "PRODUCT_NAME": "$(SRCROOT$(IDENTIFIER_MODIFIER))",
                "IDENTIFIER_MODIFIER": ":c99extidentifier",
                "SRCROOT": "Nested",
            }),
            "attrs[\"product_name\"]",
        ),
        r#""app_Nested""#
    );
}

#[test]
fn xcode_tool_script_output_uses_authored_executable_folder_path() {
    assert_eq!(
        xcode_setting_path_fixture(
            "com.apple.product-type.tool",
            serde_json::json!({
                "EXECUTABLE_FOLDER_PATH": "$(TARGET_BUILD_DIR)/Generated",
            }),
            Some(serde_json::json!({
                "isa": "PBXShellScriptBuildPhase",
                "shellScript": "touch \"$SCRIPT_OUTPUT_FILE_0\"",
                "outputPaths": ["$(EXECUTABLE_FOLDER_PATH)/stamp.txt"],
            })),
            "json_decode(attrs[\"prebuild_actions\"][0])[\"outputs\"]",
        ),
        r#"[".struo/out/app/ReproApp/Generated/stamp.txt"]"#
    );
}

#[test]
fn apple_inputs_outside_the_workspace_are_snapshotted_into_the_build_directory() {
    let root = TempDir::new().unwrap();
    let workspace = root.path().join("app");
    std::fs::create_dir_all(workspace.join("Sources")).unwrap();
    std::fs::create_dir_all(root.path().join("shared")).unwrap();
    std::fs::write(
        workspace.join("Sources/main.swift"),
        "print(sharedGreeting)\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("shared/Shared.swift"),
        "let sharedGreeting = \"\"\n",
    )
    .unwrap();
    std::fs::write(root.path().join("shared/Shared.h"), "\n").unwrap();
    let source = format!(
        r#"{}
ctx = {{"label": {{"package": "", "name": "ReproApp", "id": "ReproApp"}}, "attr": {{}}, "srcs": ["Sources/main.swift", "../shared/Shared.swift"], "build_dir": ".struo/out/ReproApp"}}
result = repr([_apple_declared_source_paths(ctx), _apple_header_inputs(ctx, ctx["attr"], ["../shared"])])
"#,
        apple_prelude_source()
    );
    let (store, result) = with_active_store(store_for(&workspace, ""), || {
        eval_prelude_source_to_repr(source)
    });
    let result = result.unwrap();
    assert!(!result.contains(".."), "{result}");
    let shared = std::fs::canonicalize(root.path().join("shared")).unwrap();
    let sources = store
        .actions
        .iter()
        .filter_map(|action| match &action.operation {
            Some(
                DeclaredActionOperation::MaterializeHostFile {
                    source,
                    destination,
                    ..
                }
                | DeclaredActionOperation::MaterializeHostTree {
                    source,
                    destination,
                    ..
                },
            ) => {
                assert!(
                    struo_foundation::WorkspacePath::try_from(destination.as_str()).is_ok(),
                    "{destination}"
                );
                assert!(
                    result.contains(destination.as_str()),
                    "{result} lacks {destination}"
                );
                Some(std::fs::canonicalize(source).unwrap())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        sources,
        vec![shared.join("Shared.swift"), shared.join("Shared.h")]
    );
}

#[test]
fn apple_resources_and_asset_catalogs_outside_the_workspace_are_snapshotted() {
    let root = TempDir::new().unwrap();
    let workspace = root.path().join("app");
    let shared = root.path().join("shared");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(shared.join("Folder/Nested")).unwrap();
    std::fs::create_dir_all(shared.join("Assets.xcassets")).unwrap();
    std::fs::write(shared.join("greeting.txt"), "hello\n").unwrap();
    std::fs::write(shared.join("Folder/Nested/one.txt"), "one\n").unwrap();
    std::fs::write(shared.join("Assets.xcassets/Contents.json"), "{}\n").unwrap();
    let source = format!(
        r#"{}
ctx = {{"label": {{"package": "", "name": "ReproApp", "id": "ReproApp"}}, "attr": {{}}, "build_dir": ".struo/out/ReproApp"}}
files = _apple_materialize_resources(ctx, ["../shared/greeting.txt", "../shared/Folder"], "ReproApp.app/Contents/Resources", "macos", "14.0", "", "ReproApp", "apple_app_ReproApp")
catalog = _apple_external_input(ctx, _apple_resource_path(ctx, "../shared/Assets.xcassets"))
result = repr([sorted(files), catalog, _apple_is_directory(catalog)])
"#,
        apple_prelude_source()
    );
    let (store, result) = with_active_store(store_for(&workspace, ""), || {
        eval_prelude_source_to_repr(source)
    });
    let result = result.unwrap();
    assert_eq!(
        result,
        r#"[[".struo/out//ReproApp.app/Contents/Resources/Nested/one.txt", ".struo/out//ReproApp.app/Contents/Resources/greeting.txt"], ".struo/out//external-inputs/__parent__/shared/Assets.xcassets", True]"#
    );
    for action in &store.actions {
        for path in action.inputs.iter().chain(action.outputs.iter()) {
            assert!(
                struo_foundation::WorkspacePath::try_from(path.as_str()).is_ok(),
                "{path}"
            );
        }
    }
    let mut snapshots = store
        .actions
        .iter()
        .filter_map(|action| match &action.operation {
            Some(
                DeclaredActionOperation::MaterializeHostFile { source, .. }
                | DeclaredActionOperation::MaterializeHostTree { source, .. },
            ) => Some(std::fs::canonicalize(source).unwrap()),
            _ => None,
        })
        .collect::<Vec<_>>();
    snapshots.sort();
    let shared = std::fs::canonicalize(shared).unwrap();
    assert_eq!(
        snapshots,
        vec![
            shared.join("Assets.xcassets"),
            shared.join("Folder"),
            shared.join("greeting.txt"),
        ]
    );
}

#[test]
fn snapshot_paths_map_back_only_their_leading_parent_segments() {
    let source = format!(
        r#"{}
def workspace_root():
    return "/repo/app"
result = repr([
    _apple_host_path(".struo/out/App/external-inputs/__parent__/__parent__/shared/__parent__/a.png"),
    _apple_host_path(".struo/out/App/external-inputs/shared/a.png"),
    _apple_host_path("Sources/external-inputs/__parent__/a.png"),
])
"#,
        apple_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"["/repo/app/../../shared/__parent__/a.png", "/repo/app/.struo/out/App/external-inputs/shared/a.png", "/repo/app/Sources/external-inputs/__parent__/a.png"]"#
    );
}

#[test]
fn xcode_application_links_only_the_frameworks_in_its_link_phase() {
    let workspace = TempDir::new().unwrap();
    for name in ["main.swift", "BridgeKit.swift", "LeafKit.swift"] {
        std::fs::write(workspace.path().join(name), "").unwrap();
    }
    let source = format!(
        r#"{}
def workspace_root():
    return {workspace_root:?}
def host_which(name):
    return "/tools/" + name
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if "--find" in argv:
        return "/tools/" + argv[-1]
    if "--show-sdk-path" in argv:
        return "/sdk"
    if argv == ["xcrun", "xcodebuild", "-version"]:
        return "Xcode 16.2\nBuild version 16C5032a"
    if "--version" in argv:
        return "Swift version test"
    if "-print-resource-dir" in argv:
        return "/tools/resource"
    fail("unexpected host_command: " + str(argv))
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "App.xcodeproj"}}}}
def framework(name):
    path = ".struo/out/" + name + "/" + name + ".framework"
    bundle = _apple_framework_bundle(path, name, [path + "/" + name], name)
    return {{"label_id": name, "transitive_link_framework_bundles": [bundle], "transitive_framework_bundles": [bundle]}}
app = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "App"][0]
app["attrs"]["xcode_developer_dir"] = "/opt/Xcode/Developer"
_apple_application_impl({{"label": {{"package": "", "name": "App", "id": "App"}}, "attr": app["attrs"], "srcs": app["srcs"], "deps": [framework("BridgeKit"), framework("LeafKit")], "build_dir": ".struo/out/App", "verb": "build"}})
result = _json_encode([app["deps"], app["attrs"].get("_xcode_unlinked_frameworks")])
"#,
        xcode_prelude_source(),
        workspace_root = workspace.path().to_str().unwrap(),
        pbxproj = include_str!(
            "../../../../fixtures/xcode_embed_only_frameworks/App.xcodeproj/project.pbxproj"
        ),
    );
    let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    let result: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
    assert_eq!(
        result,
        serde_json::json!([["./BridgeKit", "./LeafKit"], ["./LeafKit"]])
    );
    let argv = &action_by_identifier(&store, "apple_application_compile_App").argv;
    let linked: Vec<&str> = argv
        .windows(2)
        .filter(|pair| pair[0] == "-framework")
        .map(|pair| pair[1].as_str())
        .collect();
    assert!(linked.contains(&"BridgeKit"), "{argv:?}");
    assert!(!linked.contains(&"LeafKit"), "{argv:?}");
}

#[test]
fn xcode_application_compiles_its_alternate_app_icons() {
    let project = include_str!(
        "../../../../fixtures/xcode_alternate_app_icons/App.xcodeproj/project.pbxproj"
    );
    let include_all = project.replace(
        "ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES = (AmberIcon);",
        "ASSETCATALOG_COMPILER_INCLUDE_ALL_APPICON_ASSETS = \"$(ALL_ICONS)\"; ALL_ICONS = YES;",
    );
    let selected = project.replace(
        "ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES = (AmberIcon);",
        "ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES = (\"$(EXTRA_ICONS)\", AmberIcon); EXTRA_ICONS = \"TealIcon MissingIcon\";",
    );
    assert_ne!(include_all, project);
    assert_ne!(selected, project);
    for (pbxproj, expected) in [
        (
            project,
            serde_json::json!(["--alternate-app-icon", "AmberIcon"]),
        ),
        (
            selected.as_str(),
            serde_json::json!([
                "--alternate-app-icon",
                "TealIcon",
                "--alternate-app-icon",
                "AmberIcon"
            ]),
        ),
        (
            include_all.as_str(),
            serde_json::json!(["--include-all-app-icons"]),
        ),
    ] {
        let workspace = TempDir::new().unwrap();
        std::fs::write(workspace.path().join("main.swift"), "").unwrap();
        for icon in ["AppIcon", "AmberIcon", "TealIcon"] {
            let set = workspace
                .path()
                .join(format!("Assets.xcassets/{icon}.appiconset"));
            std::fs::create_dir_all(&set).unwrap();
            std::fs::write(set.join("Contents.json"), "{}").unwrap();
        }
        let source = format!(
            r#"{}
def workspace_root():
    return {workspace_root:?}
def host_which(name):
    return "/tools/" + name
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if "--find" in argv:
        return "/tools/" + argv[-1]
    if "--show-sdk-path" in argv:
        return "/sdk"
    if argv == ["xcrun", "xcodebuild", "-version"]:
        return "Xcode 16.2\nBuild version 16C5032a"
    if "--version" in argv:
        return "Swift version test"
    if "-print-resource-dir" in argv:
        return "/tools/resource"
    fail("unexpected host_command: " + str(argv))
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "App.xcodeproj"}}}}
app = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "App"][0]
app["attrs"]["xcode_developer_dir"] = "/opt/Xcode/Developer"
_apple_application_impl({{"label": {{"package": "", "name": "App", "id": "App"}}, "attr": app["attrs"], "srcs": app["srcs"], "deps": [], "build_dir": ".struo/out/App", "verb": "build"}})
result = repr(True)
"#,
            xcode_prelude_source(),
            workspace_root = workspace.path().to_str().unwrap(),
        );
        let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(source)
        });
        result.unwrap();
        let argv = &action_by_identifier(&store, "apple_application_assets_App").argv;
        let alternates: Vec<&str> = argv
            .iter()
            .enumerate()
            .filter(|(index, arg)| {
                *arg == "--include-all-app-icons"
                    || *arg == "--alternate-app-icon"
                    || (*index > 0 && argv[index - 1] == "--alternate-app-icon")
            })
            .map(|(_, arg)| arg.as_str())
            .collect();
        assert_eq!(serde_json::json!(alternates), expected, "{argv:?}");
    }
}

#[test]
fn xcode_graph_reproductions_keep_only_the_swift_imports_the_resolver_reads() {
    let sources = [
        "// import Commented\n@testable import Tested\ninternal import Hidden\nimport struct Shapes.Circle\npublic import Exposed\n@_exported import Reexported\nimport Plain\nlet text = \"import Quoted\"\nfunc work() {}\n",
        "/// We import data from Plaid\nprint(\"Could not import \\(path): \\(error)\")\n// we import\nlet password = \"hunter2\"\nimport Foo;print(x)\n",
        "import XCTest; import Testing\n/* import Ghost */ import Real\n",
        "import  Testing\nimport struct Testing.Test\n",
        "let marker = \"import Testing\"\nimport UIKit\n",
    ];
    let package = "// swift-tools-version: 6.0\nimport PackageDescription\nlet package = Package(name: \"Demo\")\n";
    let source = format!(
        r#"{}
def scan(text, public_only = False, compiled = False):
    modules = []
    if compiled:
        text = _xcode_swift_import_source(text, strip_inline_strings = True).replace(";", "\n")
    elif public_only:
        text = _xcode_swift_import_source(text)
    _xcode_collect_swift_source_imports(text, modules, public_only = public_only)
    return modules
def reads(text):
    modules = lambda found: [module for module in found if _xcode_swift_identifier(module)]
    return [modules(scan(text)), sorted(modules(scan(text, public_only = True))), sorted(modules(scan(text, compiled = True))), "import Testing" in text]
def export(text):
    exported = xcode_export_manifest("App/Sources/App.swift", text, [], None)
    return {{"exported": exported, "original": reads(text), "export": reads(exported)}}
exports = [export(text) for text in {sources:?}]
result = _json_encode({{
    "exports": exports,
    "packages": [xcode_export_manifest(name, {package:?}, [], None) == {package:?} for name in ["Package.swift", "Pkg/Package@swift-5.9.swift"]],
    "empty": xcode_export_manifest("App/Sources/Model.swift", "struct Model {{}}\n", [], None),
    "outside": xcode_export_manifest("App/Sources/Linked.swift", None, [], None),
}})
"#,
        xcode_prelude_source(),
    );
    let result: serde_json::Value =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    for export in result["exports"].as_array().unwrap() {
        let exported = export["exported"].as_str().unwrap();
        for leaked in ["work", "Quoted", "Plaid", "path", "print", "hunter2"] {
            assert!(!exported.contains(leaked), "{leaked} leaked: {exported}");
        }
        assert_eq!(export["original"], export["export"], "{exported}");
    }
    assert_eq!(result["packages"], serde_json::json!([true, true]));
    assert_eq!(result["empty"], "");
    assert_eq!(result["outside"], serde_json::Value::Null);
}

#[test]
#[allow(clippy::too_many_lines)]
fn xcode_application_keeps_metal_sources_with_their_compiler_flags() {
    let project =
        include_str!("../../../../fixtures/xcode_metal_shaders/App.xcodeproj/project.pbxproj");
    let configured = project.replace(
        "MTL_ENABLE_DEBUG_INFO = YES;",
        "MTL_ENABLE_DEBUG_INFO = INCLUDE_SOURCE; MTL_FAST_MATH = NO; MTL_LANGUAGE_REVISION = Metal31; MTL_PREPROCESSOR_DEFINITIONS = (\"LEVEL=2\"); MTL_HEADER_SEARCH_PATHS = ShaderInclude; MTL_COMPILER_FLAGS = \"-Wno-unused\"; METAL_LIBRARY_FILE_BASE = Effects;",
    );
    let without_debug = project.replace(
        "MTL_ENABLE_DEBUG_INFO = YES;",
        "MTL_ENABLE_DEBUG_INFO = NO; MTL_COMPILER_FLAGS = \"-gline-tables-only -g0\";",
    );
    assert_ne!(configured, project);
    assert_ne!(without_debug, project);
    for (pbxproj, flags, library, header_dirs) in [
        (
            project,
            serde_json::json!([
                "-gline-tables-only",
                "-fmetal-math-mode=fast",
                "-fmetal-math-fp32-functions=fast"
            ]),
            serde_json::Value::Null,
            serde_json::Value::Null,
        ),
        (
            configured.as_str(),
            serde_json::json!([
                "-gline-tables-only",
                "-frecord-sources",
                "-IShaderInclude",
                "-DLEVEL=2",
                "-fmetal-math-mode=safe",
                "-fmetal-math-fp32-functions=precise",
                "-std=metal3.1",
                "-Wno-unused"
            ]),
            serde_json::json!("Effects"),
            serde_json::json!(["ShaderInclude"]),
        ),
        (
            without_debug.as_str(),
            serde_json::json!([
                "-fmetal-math-mode=fast",
                "-fmetal-math-fp32-functions=fast",
                "-gline-tables-only",
                "-g0"
            ]),
            serde_json::Value::Null,
            serde_json::Value::Null,
        ),
    ] {
        let workspace = TempDir::new().unwrap();
        std::fs::write(workspace.path().join("main.swift"), "").unwrap();
        for name in [
            "Shaders/Shaders.metal",
            "Shaders/ShaderNames.h",
            "ShaderInclude/Common.h",
        ] {
            let path = workspace.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let source = format!(
            r#"{}
def workspace_root():
    return {workspace_root:?}
def host_which(name):
    return "/tools/" + name
def _apple_execution_os():
    return "macos"
def _xcode_pbxproj_source(path):
    return {pbxproj:?}
def host_command(argv, env = None, cwd = None, merge_stderr = None, check = True):
    if argv[-2:] == ["--find", "metal"]:
        return "/var/run/mnt/MetalToolchain-v1.Ab12Cd/Metal.xctoolchain/usr/bin/metal"
    if "--find" in argv:
        return "/tools/" + argv[-1]
    if "--show-sdk-path" in argv:
        return "/sdk"
    if argv == ["xcrun", "xcodebuild", "-version"]:
        return "Xcode 16.2\nBuild version 16C5032a"
    if "--version" in argv:
        return "Apple metal version test"
    if "-print-resource-dir" in argv:
        return "/tools/resource"
    fail("unexpected host_command: " + str(argv))
ctx = {{"label": {{"package": "", "name": "xcode", "id": "xcode"}}, "attr": {{"project": "App.xcodeproj"}}}}
app = [spec for spec in _xcode_workspace_resolver(ctx)["targets"] if spec["name"] == "App"][0]
attrs = dict(app["attrs"], xcode_developer_dir = "/opt/Xcode/Developer")
_apple_application_impl({{"label": {{"package": "", "name": "App", "id": "App"}}, "attr": attrs, "srcs": app["srcs"], "deps": [], "build_dir": ".struo/out/App", "verb": "build"}})
_apple_compile_metal_library({{"label": {{"package": "", "name": "Lib", "id": "Lib"}}}}, attrs, ["Shaders/Shaders.metal"], "ios", "simulator", "17.0", "/opt/Xcode/Developer", "Lib.framework", [], "lib_metal")
result = _json_encode([app["srcs"], app["attrs"].get("metal_flags"), app["attrs"].get("metal_library_name"), app["attrs"].get("metal_header_dirs")])
"#,
            xcode_prelude_source(),
            workspace_root = workspace.path().to_str().unwrap(),
        );
        let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(source)
        });
        let result: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
        assert_eq!(
            result,
            serde_json::json!([
                ["main.swift", "Shaders/Shaders.metal"],
                flags,
                library,
                header_dirs
            ])
        );
        let argv = &action_by_identifier(&store, "apple_application_metal_App_compile_0").argv;
        // Debug info names the checkout and the toolchain's random mount;
        // both map to fixed paths so the metallib is the same everywhere.
        // Without debug info the key leaves the mount out.
        let debug = flags
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|flag| flag.as_str().unwrap().starts_with("-g"))
            != Some(&serde_json::json!("-g0"));
        assert_eq!(
            argv.iter().any(|arg| arg.contains("MetalToolchain")),
            debug,
            "{argv:?}"
        );
        for mapping in [
            "/var/run/mnt/MetalToolchain-v1.Ab12Cd/Metal.xctoolchain=/Metal.xctoolchain",
            "/private/var/run/mnt/MetalToolchain-v1.Ab12Cd/Metal.xctoolchain=/Metal.xctoolchain",
        ] {
            assert_eq!(
                argv.contains(&format!("-fdebug-prefix-map={mapping}")),
                debug,
                "{argv:?}"
            );
        }
        assert!(
            argv.iter()
                .any(|arg| arg.starts_with("-fdebug-prefix-map={{struo.execution_root}}")),
            "{argv:?}"
        );
        let compile = action_by_identifier(&store, "lib_metal_compile_0");
        assert!(action_has_input_suffix(compile, "Shaders/ShaderNames.h"));
        assert_eq!(
            action_has_input_suffix(compile, "ShaderInclude/Common.h"),
            !header_dirs.is_null(),
            "{:?}",
            compile.inputs
        );
    }
}
