use super::*;

#[allow(clippy::needless_pass_by_value)]
fn compile(
    root: &Path,
    enabled: bool,
    attrs: serde_json::Value,
    variant: &str,
) -> Result<DeclaredAction, String> {
    let attrs = serde_json::to_string(&attrs).unwrap();
    let source = format!(
        r#"{prelude}
def host_os():
    return {os:?}
def _rustc_toolchain(target):
    return ("/toolchain/bin/rustc", {identity:?}, "x86_64-unknown-linux-gnu")
def _rust_forge_plugin(ctx, rustc):
    return {plugin}
def host_env(name, default = ""):
    return {threads:?} if name == "FORGE_CODEGEN_THREADS" else default
def host_file_sha256(path):
    return {compiler:?}
def host_tree_sha256(path):
    fail("local state must not hash a sysroot tree")
def host_environment_sha256():
    fail("local state must not hash unrelated inherited environment")
def _rust_build_script(ctx, *args, **kwargs):
    if {build_script}:
        return ("generated", ["generated", "own-build.stdout"], {{"OUT_DIR": "generated"}}, "own-build.stdout")
    return (None, [], {{}}, None)
ctx = {{
    "label": {{"package": "", "name": "app", "id": "app"}},
    "attr": json_decode({attrs:?}),
    "deps": [{{"label_id": "dep", "crate_name": "dep", "rlib": {dep_path:?}, "version": {dep_version:?}, "build_script_stdout": {dep_stdout:?}, "proc_macro": {proc_macro:?}}}],
    "srcs": ["*.rs"],
    "configuration": {{"tokens": []}},
    "build_dir": ".struo/out/app",
}}
provider = _rust_compile(ctx, {crate_type:?}, "lib.rs", "app.exe" if {crate_type:?} == "bin" else "libapp.rlib", test = {test})
result = "ok"
"#,
        prelude = all_prelude_source(),
        os = if variant == "windows" {
            "windows"
        } else {
            "linux"
        },
        compiler = if variant == "compiler" {
            "compiler-v2"
        } else {
            "compiler-v1"
        },
        identity = match variant {
            "rustc-1.100-stable" =>
                "rustc 1.100.1\nrelease: 1.100.1\nhost: x86_64-unknown-linux-gnu",
            "rustc-1.103-nightly" => {
                "rustc 1.103.0-nightly\nrelease: 1.103.0-nightly\nhost: x86_64-unknown-linux-gnu"
            }
            "rustc-1.97-stable" => "rustc 1.97.1\nrelease: 1.97.1\nhost: x86_64-unknown-linux-gnu",
            _ => "rustc verbose identity",
        },
        plugin = serde_json::to_string(&root.join("forge.so")).unwrap(),
        threads = match variant {
            "parallel" => "4",
            "invalid-threads" => "0",
            _ => "",
        },
        crate_type = if variant == "bin" {
            "bin"
        } else if variant == "proc-macro" {
            "proc-macro"
        } else {
            "rlib"
        },
        test = if variant == "test" { "True" } else { "False" },
        build_script = if variant == "build-script" {
            "True"
        } else {
            "False"
        },
        dep_stdout = if variant == "build-script" {
            "dep-build.stdout"
        } else {
            ""
        },
        proc_macro = if variant == "proc-macro-dep" {
            ".struo/out/macro/libderive.so"
        } else {
            ""
        },
        dep_path = if variant == "dependency-path" {
            ".struo/out/dep-v2/libdep.rlib"
        } else {
            ".struo/out/dep/libdep.rlib"
        },
        dep_version = if variant == "dependency-version" {
            "2.0"
        } else {
            "1.0"
        },
    );
    let mut store = AnalysisStore::new(root.into(), String::new(), ".struo/out/app".into());
    store.local_execution_state = enabled;
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result?;
    Ok(action_by_identifier(&store, "app:rustc").clone())
}

#[test]
fn msvc_binary_declares_the_default_pdb_only_when_the_linker_writes_it() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "fn main() {}\n").unwrap();
    for (flag, expected) in [
        ("/PDB:custom.pdb", false),
        ("/DEBUG:NONE", false),
        ("/PDBALTPATH:%_PDB%", true),
    ] {
        let mut attrs = serde_json::json!({
            "target": "x86_64-pc-windows-msvc",
            "rustc_flags": ["-C", "link-arg=/DEBUG:FULL", "-C", format!("link-arg={flag}")],
        });
        if expected {
            attrs["msvc_pdb"] = true.into();
        }
        let action = compile(workspace.path(), false, attrs, "bin").unwrap();
        assert_eq!(
            action.outputs.iter().any(|p| p.ends_with("/app.pdb")),
            expected,
            "{flag}"
        );
    }
}

#[test]
fn rust_local_state_defaults_unchanged_and_response_file_contains_incremental() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    let attrs = serde_json::json!({"crate_root": "lib.rs", "target": "wasm32-unknown-unknown"});
    let plain = compile(workspace.path(), false, attrs.clone(), "rlib").unwrap();
    assert!(plain.local_state.is_none());
    assert!(!plain.argv.iter().any(|arg| arg.contains("incremental=")));
    let managed = compile(workspace.path(), true, attrs.clone(), "rlib").unwrap();
    let state = managed.local_state.as_ref().unwrap();
    assert!(managed.cacheable);
    let mut expected = plain.argv.to_vec();
    expected.extend(["-C".into(), format!("incremental={}", state.path)]);
    assert_eq!(managed.argv.to_vec(), expected);
    assert_eq!(managed.inputs, plain.inputs);
    assert_eq!(managed.outputs, plain.outputs);
    let response = compile(workspace.path(), true, attrs.clone(), "windows").unwrap();
    assert_eq!(response.arg_files.len(), 1);
    assert!(response.arg_files[0].args.iter().any(|arg| arg
        == &format!(
            "incremental={}",
            response.local_state.as_ref().unwrap().path
        )));
    assert!(compile(workspace.path(), true, attrs, "bin")
        .unwrap()
        .local_state
        .is_some());
}

#[test]
fn rust_local_state_survives_source_and_dependency_content_edits_but_not_configuration() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    let attrs = serde_json::json!({"crate_root": "lib.rs", "target": "wasm32-unknown-unknown"});
    let before = compile(workspace.path(), true, attrs.clone(), "rlib")
        .unwrap()
        .local_state
        .unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn renamed() {}\n").unwrap();
    std::fs::create_dir_all(workspace.path().join(".struo/out/dep")).unwrap();
    std::fs::write(
        workspace.path().join(".struo/out/dep/libdep.rlib"),
        "new dependency bytes",
    )
    .unwrap();
    assert_eq!(
        before,
        compile(workspace.path(), true, attrs.clone(), "rlib")
            .unwrap()
            .local_state
            .unwrap()
    );
    for (key, value) in [
        ("features", serde_json::json!(["extra"])),
        ("rustc_flags", serde_json::json!(["-Cdebuginfo=2"])),
        ("rustc_env", serde_json::json!({"OPTION": "changed"})),
        (
            "_cargo_profile_flags",
            serde_json::json!(["-Ccodegen-units=64"]),
        ),
    ] {
        let mut changed = attrs.clone();
        changed[key] = value;
        let after = compile(workspace.path(), true, changed, "rlib")
            .unwrap()
            .local_state
            .unwrap();
        assert_eq!(before.path, after.path, "{key}");
        assert_ne!(before.compatibility, after.compatibility, "{key}");
    }
    for variant in ["compiler", "dependency-path", "dependency-version"] {
        let changed = compile(workspace.path(), true, attrs.clone(), variant)
            .unwrap()
            .local_state
            .unwrap();
        assert_eq!(before.path, changed.path);
        assert_ne!(before.compatibility, changed.compatibility, "{variant}");
    }
}

#[test]
fn rust_local_state_supports_large_compiler_configurations_without_truncation() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    let flags = (0..2048)
        .map(|index| format!("--cfg=long_feature_gate_{index:04}_enabled"))
        .collect::<Vec<_>>();
    let mut attrs = serde_json::json!({"crate_root": "lib.rs", "rustc_flags": flags});
    let before = compile(workspace.path(), true, attrs.clone(), "rlib")
        .unwrap()
        .local_state
        .unwrap();
    attrs["rustc_flags"][2047] = serde_json::json!("--cfg=last_feature_changed");
    let after = compile(workspace.path(), true, attrs, "rlib")
        .unwrap()
        .local_state
        .unwrap();
    assert_eq!(before.path, after.path);
    assert_ne!(before.compatibility, after.compatibility);
}

#[test]
fn rust_local_state_covers_optimized_development_profiles() {
    // Cargo keeps incremental state for a dev profile at any opt-level, as
    // in workspaces that set `[profile.dev] opt-level = 3`.
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    for (key, flags) in [
        (
            "_cargo_profile_flags",
            vec!["-Copt-level=3", "-Cdebuginfo=2"],
        ),
        ("rustc_flags", vec!["-O"]),
    ] {
        let mut attrs =
            serde_json::json!({"crate_root": "lib.rs", "target": "wasm32-unknown-unknown"});
        attrs[key] = serde_json::json!(flags);
        let action = compile(workspace.path(), true, attrs, "rlib").unwrap();
        let state = action
            .local_state
            .as_ref()
            .unwrap_or_else(|| panic!("{flags:?}"));
        assert!(
            action
                .argv
                .iter()
                .any(|arg| arg == &format!("incremental={}", state.path)),
            "{flags:?}"
        );
    }
}

#[test]
fn rust_local_state_keeps_known_unstable_options_in_its_compatibility() {
    // A nightly workspace that sets `-Znext-solver=no` in its rustflags still
    // edits incrementally, but never resumes state from another solver mode.
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    let state = |flags: &[&str]| {
        let mut attrs =
            serde_json::json!({"crate_root": "lib.rs", "target": "wasm32-unknown-unknown"});
        attrs["rustc_flags"] = serde_json::json!(flags);
        compile(workspace.path(), true, attrs, "rlib")
            .unwrap()
            .local_state
            .unwrap_or_else(|| panic!("{flags:?}"))
            .compatibility
    };
    let old_solver = state(&["-Znext-solver=no"]);
    assert_ne!(old_solver, state(&["-Znext-solver=globally"]));
    assert_ne!(old_solver, state(&[]));
    state(&["-Z", "threads=8", "-Zshare-generics=y", "-Zmacro-backtrace"]);
}

#[test]
fn rust_local_state_supports_forge_without_reusing_llvm_configuration() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    std::fs::write(workspace.path().join("forge.so"), "test backend").unwrap();
    let attrs = serde_json::json!({"crate_root": "lib.rs", "codegen_backend": "forge"});
    let disabled = compile(workspace.path(), false, attrs.clone(), "rlib").unwrap();
    assert!(disabled.local_state.is_none());
    assert_eq!(disabled.env["FORGE_CODEGEN_THREADS"], "1");
    let parallel = compile(workspace.path(), true, attrs.clone(), "parallel").unwrap();
    assert_eq!(parallel.env["FORGE_CODEGEN_THREADS"], "4");
    assert!(!parallel.argv.iter().any(|arg| arg == "-Zthreads=4"));
    let mut explicit = attrs.clone();
    explicit["rustc_flags"] = serde_json::json!(["-Copt-level=3"]);
    let optimized = compile(workspace.path(), true, explicit.clone(), "parallel").unwrap();
    assert!(optimized.argv.iter().any(|arg| arg == "-Zthreads=4"));
    explicit["rustc_flags"] = serde_json::json!(["-Copt-level=3", "-Zthreads=2"]);
    let explicit = compile(workspace.path(), true, explicit, "parallel").unwrap();
    assert!(explicit.argv.iter().any(|arg| arg == "-Zthreads=2"));
    assert!(!explicit.argv.iter().any(|arg| arg == "-Zthreads=4"));
    assert_eq!(parallel.resources.cpu_slots, 4);
    assert_eq!(parallel.resources.memory_bytes, 2 * 1024 * 1024 * 1024);
    assert!(
        compile(workspace.path(), true, attrs.clone(), "invalid-threads")
            .unwrap_err()
            .contains("FORGE_CODEGEN_THREADS")
    );
    let mut dependency = attrs.clone();
    dependency["source"] = "registry+https://example.org/index".into();
    let dependency = compile(workspace.path(), true, dependency, "parallel").unwrap();
    assert_eq!(dependency.env["FORGE_CODEGEN_THREADS"], "1");
    assert_eq!(dependency.resources.cpu_slots, 1);
    let managed = compile(workspace.path(), true, attrs, "rlib").unwrap();
    let state = managed.local_state.as_ref().unwrap();
    assert!(managed
        .argv
        .iter()
        .any(|arg| arg == &format!("incremental={}", state.path)));

    let llvm = compile(
        workspace.path(),
        true,
        serde_json::json!({"crate_root": "lib.rs"}),
        "rlib",
    )
    .unwrap();
    assert_ne!(state.compatibility, llvm.local_state.unwrap().compatibility);
}

#[test]
fn rust_local_state_excludes_unsupported_variants() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    let attrs = serde_json::json!({"crate_root": "lib.rs", "target": "wasm32-unknown-unknown"});
    for variant in ["test", "proc-macro"] {
        assert!(
            compile(workspace.path(), true, attrs.clone(), variant)
                .unwrap()
                .local_state
                .is_none(),
            "{variant}"
        );
    }
    for flags in [
        vec!["-Clto=thin"],
        vec!["--codegen", "lto"],
        vec!["-C=lto=fat"],
        vec!["-Zincremental-ignore-spans"],
        vec!["-Znext-solver=no", "-Z", "query-dep-graph"],
        vec!["-Z"],
    ] {
        let mut attrs = attrs.clone();
        attrs["rustc_flags"] = serde_json::json!(flags);
        assert!(
            compile(workspace.path(), true, attrs, "rlib")
                .unwrap()
                .local_state
                .is_none(),
            "{flags:?}"
        );
    }
    let mut external = attrs.clone();
    external["_cargo_source_root"] = serde_json::json!("/downloaded/source");
    assert!(compile(workspace.path(), true, external, "rlib")
        .unwrap()
        .local_state
        .is_none());
    let mut vendor = attrs.clone();
    vendor["source"] = serde_json::json!("registry+https://github.com/rust-lang/crates.io-index");
    assert!(compile(workspace.path(), true, vendor, "rlib")
        .unwrap()
        .local_state
        .is_none());
    let mut lto = attrs;
    lto["_cargo_local_state_supported"] = serde_json::json!(false);
    assert!(compile(workspace.path(), true, lto, "rlib")
        .unwrap()
        .local_state
        .is_none());
}

#[test]
fn rust_local_state_tracks_dynamic_configuration_without_excluding_consumers() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    let attrs = serde_json::json!({"crate_root": "lib.rs", "target": "wasm32-unknown-unknown"});
    let action = compile(workspace.path(), true, attrs.clone(), "build-script").unwrap();
    let state = action.local_state.unwrap();
    assert_eq!(
        state.compatibility_inputs,
        ["own-build.stdout", "dep-build.stdout"]
    );
    assert!(state
        .compatibility_inputs
        .iter()
        .all(|input| action.inputs.iter().any(|declared| declared == input)));
    assert!(compile(workspace.path(), true, attrs, "proc-macro-dep")
        .unwrap()
        .local_state
        .is_some());
}

#[test]
fn rust_local_state_rejects_all_unmanaged_incremental_spellings() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    for flags in [
        vec!["-C", "incremental=custom"],
        vec!["-Cincremental=custom"],
        vec!["--codegen", "incremental=custom"],
        vec!["--codegen=incremental=custom"],
        vec!["-C=incremental=custom"],
        vec!["-Cincremental="],
        vec!["-C", "incremental"],
        vec!["@opaque.rsp"],
    ] {
        let attrs = serde_json::json!({"crate_root": "lib.rs", "target": "wasm32-unknown-unknown", "rustc_flags": flags});
        let error = compile(workspace.path(), true, attrs.clone(), "rlib").unwrap_err();
        assert!(
            error.contains("unmanaged rustc incremental"),
            "{flags:?}: {error}"
        );
        assert!(compile(workspace.path(), false, attrs, "rlib")
            .unwrap()
            .local_state
            .is_none());
    }
}

#[test]
fn rust_local_state_uses_portable_cwd_remapping_on_rustc_1_98_and_later() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    let attrs = serde_json::json!({"crate_root": "lib.rs", "target": "wasm32-unknown-unknown"});

    let stable = compile(workspace.path(), true, attrs.clone(), "rustc-1.100-stable").unwrap();
    assert!(stable.local_state.as_ref().unwrap().portable);
    assert!(stable.argv.iter().any(|arg| arg == "remap-cwd-prefix=."));
    assert!(stable.argv.iter().any(|arg| arg == "allow-features="));
    assert!(!stable
        .argv
        .iter()
        .any(|arg| arg.starts_with("--remap-path-prefix=")));
    assert_eq!(
        stable.env.get("RUSTC_BOOTSTRAP").map(String::as_str),
        Some("app")
    );

    let nightly = compile(workspace.path(), true, attrs.clone(), "rustc-1.103-nightly").unwrap();
    assert!(nightly.local_state.as_ref().unwrap().portable);
    assert!(nightly.argv.iter().any(|arg| arg == "remap-cwd-prefix=."));
    assert!(!nightly.argv.iter().any(|arg| arg == "allow-features="));
    assert!(!nightly.env.contains_key("RUSTC_BOOTSTRAP"));

    let older = compile(workspace.path(), true, attrs.clone(), "rustc-1.97-stable").unwrap();
    assert!(!older.local_state.as_ref().unwrap().portable);
    assert!(older
        .argv
        .iter()
        .any(|arg| arg == "--remap-path-prefix={{struo.execution_root}}=."));
    assert!(!older.env.contains_key("RUSTC_BOOTSTRAP"));

    let mut opted_out = attrs;
    opted_out["rustc_env"] = serde_json::json!({"RUSTC_BOOTSTRAP": "-1"});
    let opted_out = compile(workspace.path(), true, opted_out, "rustc-1.100-stable").unwrap();
    assert!(!opted_out.local_state.as_ref().unwrap().portable);
    assert!(opted_out
        .argv
        .iter()
        .any(|arg| arg == "--remap-path-prefix={{struo.execution_root}}=."));
    assert_eq!(
        opted_out.env.get("RUSTC_BOOTSTRAP").map(String::as_str),
        Some("-1")
    );
}

#[test]
fn rust_frontend_threads_reach_rustc_without_opening_unstable_features() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "pub fn value() {}\n").unwrap();
    let build = |extra: serde_json::Value, variant: &str| {
        let mut attrs = serde_json::json!({"crate_root": "lib.rs"});
        attrs
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        compile(workspace.path(), false, attrs, variant).unwrap()
    };
    let options = |action: &DeclaredAction| {
        action
            .argv
            .iter()
            .filter(|arg| arg.starts_with("-Z"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let bootstrap = |action: &DeclaredAction| action.env.get("RUSTC_BOOTSTRAP").cloned();
    let four = serde_json::json!({"frontend_threads": 4});

    let default = build(serde_json::json!({}), "rustc-1.100-stable");
    assert_eq!((options(&default), bootstrap(&default)), (vec![], None));

    let stable = build(four.clone(), "rustc-1.100-stable");
    assert_eq!(options(&stable), ["-Zthreads=4", "-Zallow-features="]);
    assert_eq!(bootstrap(&stable).as_deref(), Some("app"));

    let nightly = build(four, "rustc-1.103-nightly");
    assert_eq!(options(&nightly), ["-Zthreads=4"]);
    assert_eq!(bootstrap(&nightly), None);

    let explicit = build(
        serde_json::json!({"frontend_threads": 4, "rustc_flags": ["-Zthreads=2"]}),
        "rustc-1.103-nightly",
    );
    assert_eq!(options(&explicit), ["-Zthreads=2"]);

    let opted_out = build(
        serde_json::json!({"frontend_threads": 4, "rustc_env": {"RUSTC_BOOTSTRAP": "-1"}}),
        "rustc-1.100-stable",
    );
    assert_eq!(options(&opted_out), Vec::<String>::new());
}
