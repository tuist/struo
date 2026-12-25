use super::*;

fn compile(enabled: bool, flags: &[&str], compiler: &str, sources: &[&str]) -> DeclaredAction {
    compile_on("linux", enabled, flags, compiler, sources)
}

fn compile_on(
    host: &str,
    enabled: bool,
    flags: &[&str],
    compiler: &str,
    sources: &[&str],
) -> DeclaredAction {
    let root = TempDir::new().unwrap();
    let source = format!(
        r#"{prelude}
def host_os():
    return {host:?}
def _apple_module_toolchain_identity(swiftc):
    return {compiler:?}
sources = json_decode({sources:?})
flags = json_decode({flags:?})
ctx = {{"label": {{"id": "app"}}, "configuration": {{"tokens": []}}}}
outputs = ["out/Demo.swiftmodule", "out/Demo.swiftdoc", "out/Demo.abi.json"] + ["out/" + src + ".o" for src in sources]
_apple_swift_action(ctx, {{"explicit_modules": False}}, {{}}, [],
    argv = ["swiftc", "-c", "-output-file-map", "map.json", "-emit-module-path", outputs[0]] + sources + flags,
    inputs = sources + ["map.json", "dependency.swiftmodule"], outputs = outputs,
    identifier = "swift_module_compile_Demo", source_files = _action_source_files(sources))
result = "ok"
"#,
        prelude = all_prelude_source(),
        sources = serde_json::to_string(sources).unwrap(),
        flags = serde_json::to_string(flags).unwrap()
    );
    let mut store = AnalysisStore::new(root.path().into(), String::new(), "out".into());
    if enabled {
        store.local_execution_state = struo_frontend::analysis::LocalStateUse::Always;
    }
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    action_by_identifier(&store, "swift_module_compile_Demo").clone()
}

#[test]
fn swift_local_state_is_opt_in_and_keeps_compiler_outputs_private() {
    let plain = compile(false, &[], "v1", &["A.swift", "B.swift"]);
    assert!(plain.local_state.is_none());
    assert!(!plain.argv.iter().any(|arg| arg == "-incremental"));
    let managed = compile(true, &[], "v1", &["A.swift", "B.swift"]);
    assert!(
        compile_on("macos", true, &[], "v1", &["A.swift", "B.swift"])
            .local_state
            .is_none()
    );
    let state = managed.local_state.as_ref().unwrap();
    assert_eq!(state.timestamp_inputs, ["A.swift", "B.swift"]);
    assert_eq!(
        state.compatibility_inputs,
        ["map.json", "dependency.swiftmodule"]
    );
    assert_eq!(state.outputs["out/A.swift.o"], "A.swift.o");
    assert!(managed.argv.iter().any(|arg| arg == "-incremental"));
    assert!(managed
        .argv
        .iter()
        .any(|arg| arg == &format!("{}/Demo.swiftmodule", state.path)));
    for (flags, compiler, sources) in [
        (vec!["-DCHANGED"], "v1", vec!["A.swift", "B.swift"]),
        (vec![], "v2", vec!["A.swift", "B.swift"]),
        (vec![], "v1", vec!["A.swift"]),
    ] {
        let changed = compile(true, &flags, compiler, &sources);
        let changed = changed.local_state.as_ref().unwrap();
        assert_eq!(state.path, changed.path);
        assert_ne!(state.compatibility, changed.compatibility);
    }
    for flags in [
        vec!["-O"],
        vec!["-whole-module-optimization"],
        vec!["-import-objc-header", "bridge.h"],
        vec!["-load-plugin-library", "plugin.so"],
    ] {
        assert!(compile(true, &flags, "v1", &["A.swift"])
            .local_state
            .is_none());
    }
}
