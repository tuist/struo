use super::*;

#[test]
fn cargo_implicit_strip_preserves_requested_debug_information() {
    for (profile, dep_debug, user_flags, stripped) in [
        ("debug = false", "false", "[]", true),
        ("debug = 0", "0", "[]", true),
        ("debug = 'none'", "'none'", "[]", true),
        ("debug = false", "true", "[]", false),
        ("debug = false", "'line-tables-only'", "[]", false),
        ("debug = true", "false", "[]", false),
        ("debug = false\nstrip = false", "false", "[]", false),
        ("debug = false\nstrip = 'none'", "false", "[]", false),
        ("debug = false", "false", "['-C', 'debuginfo=2']", false),
        ("debug = false", "false", "['--codegen=strip=none']", false),
    ] {
        let workspace = TempDir::new().unwrap();
        let root = workspace.path();
        std::fs::write(root.join("lib.rs"), "pub fn value() -> u32 { 42 }\n").unwrap();
        std::fs::write(
            root.join("main.rs"),
            "fn main() { println!(\"{}\", dep::value()); }\n",
        )
        .unwrap();
        let source = format!(
            r#"{prelude}
def compile(name, settings, deps, flags):
    attrs = {{"crate_name": name, "crate_root": "lib.rs" if name == "dep" else "main.rs", "rustc_flags": flags}}
    _cargo_profile_debug_attrs(attrs, settings)
    attrs["_cargo_profile_flags"] = _cargo_profile_rustc_flags(settings)
    ctx = {{"label": {{"package": "", "name": name, "id": name}}, "attr": attrs, "deps": deps, "srcs": ["*.rs"]}}
    return _rust_compile(ctx, "rlib" if name == "dep" else "bin", attrs["crate_root"], "libdep.rlib" if name == "dep" else "app")
dep = compile("dep", toml_decode({dep_profile:?}), [], [])
app = compile("app", toml_decode({profile:?}), [dep], {user_flags})
result = "ok"
"#,
            prelude = all_prelude_source(),
            dep_profile = format!("debug = {dep_debug}"),
        );
        let (store, result) =
            with_active_store(store_for(root, ""), || eval_prelude_source_to_repr(source));
        result.unwrap();
        let app = action_by_identifier(&store, "app:rustc");
        assert_eq!(
            app.argv.iter().any(|arg| arg == "-Cstrip=debuginfo"),
            stripped,
            "profile={profile}, dep_debug={dep_debug}, flags={user_flags}: {:?}",
            app.argv
        );
        let resolve = |value: &str| struo_foundation::resolve_execution_value(value, root);
        for action in &store.actions {
            for path in &action.outputs {
                std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            }
            assert!(action.operation.is_none(), "{action:?}");
            assert!(action.arg_files.is_empty(), "{action:?}");
            let output = Command::new(resolve(&action.argv[0]))
                .args(action.argv[1..].iter().map(|arg| resolve(arg)))
                .envs(action.env.iter().map(|(key, value)| (key, resolve(value))))
                .current_dir(root)
                .output()
                .unwrap();
            assert!(output.status.success(), "{action:?}: {output:?}");
        }
        let binary = root.join(&app.outputs[0]);
        let output = Command::new(&binary).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"42\n");
        if cfg!(target_os = "linux") {
            if let Ok(sections) = Command::new("readelf").arg("-SW").arg(binary).output() {
                assert!(sections.status.success(), "{sections:?}");
                assert_eq!(
                    String::from_utf8(sections.stdout)
                        .unwrap()
                        .split_whitespace()
                        .any(|part| part == ".debug_info"),
                    !stripped,
                    "profile={profile}, dep_debug={dep_debug}, flags={user_flags}"
                );
            }
        }
    }
}

#[test]
fn build_script_generated_output_matches_crate_debug_assertions() {
    let cases: &[(&[&str], bool)] = &[
        (&[], true),
        (&["-C", "opt-level=0", "-Cdebuginfo=0"], true),
        (&["-C", "opt-level=3", "-C", "debuginfo=0"], false),
        (&["-Copt-level=1"], false),
        (&["--codegen", "opt-level=2"], false),
        (&["--codegen=opt-level=s"], false),
        (&["-Copt-level=z"], false),
        (&["-O"], false),
        (&["-O", "-Copt-level=0"], true),
        (&["-Copt-level=0", "-O"], false),
        (&["-Copt-level=3", "-C", "debug-assertions=yes"], true),
        (&["-Cdebug-assertions=no", "-Copt-level=0"], false),
        (&["-O", "-Cdebug-assertions"], true),
        (
            &[
                "-Cdebug-assertions=yes",
                "--codegen",
                "debug-assertions=off",
            ],
            false,
        ),
        (
            &[
                "-Cdebug-assertions=no",
                "--codegen=debug_assertions=on",
                "-O",
            ],
            true,
        ),
    ];
    for (flags, expected) in cases {
        assert_eq!(
            build_generated_crate(flags),
            expected.to_string(),
            "{flags:?}"
        );
    }
}

fn build_generated_crate(flags: &[&str]) -> String {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::write(
            root.join("build.rs"),
            r#"
#[cfg(not(struo_config_flag))]
compile_error!("Cargo configuration flags must reach build script compilation");
fn main() {
    assert!(cfg!(panic = "unwind"), "build scripts must retain host panic semantics");
    let name = if cfg!(debug_assertions) { "debug.rs" } else { "release.rs" };
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join(name), format!("const SCRIPT_DEBUG: bool = {};", cfg!(debug_assertions))).unwrap();
}
"#,
        )
        .unwrap();
    std::fs::write(
        root.join("main.rs"),
        r#"
#[cfg(debug_assertions)]
include!(concat!(env!("OUT_DIR"), "/debug.rs"));
#[cfg(not(debug_assertions))]
include!(concat!(env!("OUT_DIR"), "/release.rs"));
fn main() {
    assert_eq!(SCRIPT_DEBUG, cfg!(debug_assertions));
    println!("{SCRIPT_DEBUG}");
}
"#,
    )
    .unwrap();
    let source = format!(
        r#"{prelude}
ctx = {{
    "label": {{"package": "", "name": "app", "id": "app"}},
    "attr": {{
        "crate_root": "main.rs",
        "build_script": "build.rs",
        "rustc_flags": {flags:?} + ["-Cpanic=abort"],
        "_cargo_build_script_flags": ["--cfg", "struo_config_flag"],
    }},
    "deps": [],
    "srcs": ["*.rs"],
}}
_rust_compile(ctx, "bin", "main.rs", "app")
result = repr("ok")
"#,
        prelude = all_prelude_source(),
    );
    let store = store_for(root, "app");
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    run_declared_actions(root, &store, &format!("flags={flags:?}"));
    let output = Command::new(root.join(".struo/out/app/app"))
        .output()
        .unwrap();
    assert!(output.status.success(), "flags={flags:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn run_declared_actions(root: &Path, store: &AnalysisStore, context: &str) {
    for action in &store.actions {
        // An output inside another one is restored on every unchanged build.
        for output in &action.outputs {
            assert!(
                !action
                    .outputs
                    .iter()
                    .any(|other| output.starts_with(&format!("{other}/"))),
                "{context}: {output} is inside another output: {action:?}"
            );
        }
        if let Some(output) = run_declared_action(root, action) {
            assert!(output.status.success(), "{context}: {action:?}: {output:?}");
        }
    }
}

// Runs a command action; a file action is applied without a process.
fn run_declared_action(root: &Path, action: &DeclaredAction) -> Option<std::process::Output> {
    let resolve = |value: &str| struo_foundation::resolve_execution_value(value, root);
    for output in &action.outputs {
        std::fs::create_dir_all(root.join(output).parent().unwrap()).unwrap();
    }
    for directory in &action.create_dirs {
        std::fs::create_dir_all(root.join(directory)).unwrap();
    }
    if let Some(DeclaredActionOperation::WriteFile { path, bytes }) = &action.operation {
        std::fs::write(root.join(path), bytes).unwrap();
        return None;
    }
    assert!(action.operation.is_none(), "{action:?}");
    assert!(action.arg_files.is_empty(), "{action:?}");
    Some(
        Command::new(resolve(&action.argv[0]))
            .args(action.argv[1..].iter().map(|arg| resolve(arg)))
            .envs(action.env.iter().map(|(key, value)| (key, resolve(value))))
            .current_dir(root)
            .output()
            .unwrap(),
    )
}

// Expected names come from native Cargo, which uppercases the `links` name and
// metadata key and turns only `-` into `_`, so `:` and `.` stay in the name.
#[cfg(unix)]
#[test]
fn build_script_receives_links_metadata_under_cargo_variable_names() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    let store = links_metadata_actions(root);
    run_declared_actions(root, &store, "links metadata");
    let out_dir = &action_by_identifier(&store, "app:build-script").env["OUT_DIR"];
    let out_dir = out_dir.replace("{{struo.execution_root}}", root.to_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(Path::new(&out_dir).join("dep-env")).unwrap(),
        "DEP_MY_LIB.X_A:B=c\nDEP_MY_LIB.X_FOO.BAR_BAZ=one=two\nDEP_MY_LIB.X_ROOT=with space $HOME\n"
    );
}

// `env` would read a runner path with `=` as one more assignment, print the
// environment, and exit 0 without running the build script.
#[cfg(unix)]
#[test]
fn build_script_with_links_metadata_fails_when_its_path_contains_equals() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path().join("a=b");
    std::fs::create_dir(&root).unwrap();
    let store = links_metadata_actions(&root);
    for action in &store.actions {
        let Some(output) = run_declared_action(&root, action) else {
            continue;
        };
        if action.identifier.as_deref() == Some("app:build-script") {
            assert!(!output.status.success(), "{output:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("its path contains \"=\""), "{stderr}");
            return;
        }
        assert!(output.status.success(), "{action:?}: {output:?}");
    }
    panic!("missing app:build-script action");
}

fn links_metadata_actions(root: &Path) -> AnalysisStore {
    std::fs::write(
        root.join("native_build.rs"),
        r#"fn main() {
    println!("cargo::metadata=a:b=c");
    println!("cargo:Foo.Bar-baz=one=two");
    println!("cargo:root=with space $HOME");
}
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("app_build.rs"),
        r#"fn main() {
    let mut vars: Vec<String> = std::env::vars()
        .filter(|(key, _)| key.starts_with("DEP_"))
        .map(|(key, value)| format!("{key}={value}\n"))
        .collect();
    vars.sort();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("dep-env"), vars.concat()).unwrap();
}
"#,
    )
    .unwrap();
    std::fs::write(root.join("lib.rs"), "").unwrap();
    let source = format!(
        r#"{prelude}
def compile(name, attrs, deps):
    attrs["crate_root"] = "lib.rs"
    attrs["_output_prefix"] = name + "/"
    ctx = {{"label": {{"package": "", "name": name, "id": name}}, "attr": attrs, "deps": deps, "srcs": ["*.rs"]}}
    return _rust_compile(ctx, "rlib", "lib.rs", name + "/lib" + name + ".rlib")
native = compile("native", {{"build_script": "native_build.rs", "env": {{"CARGO_MANIFEST_LINKS": "my-lib.x"}}}}, [])
def check_early_outputs():
    if native["action_completion_outputs"] != native["transitive_build_script_inputs"] + native["transitive_build_script_outputs"]:
        fail("dependents wait for the whole crate to read its build script's outputs: " + repr(native))
check_early_outputs()
compile("app", {{"build_script": "app_build.rs"}}, [native])
result = "ok"
"#,
        prelude = all_prelude_source(),
    );
    let (store, result) =
        with_active_store(store_for(root, ""), || eval_prelude_source_to_repr(source));
    result.unwrap();
    store
}

#[test]
fn build_script_keeps_host_flags_when_crate_targets_windows() {
    let source = format!(
        r#"{prelude}
ctx = {{
    "label": {{"package": "", "name": "app", "id": "app"}},
    "attr": {{
        "target": "aarch64-pc-windows-msvc",
        "crate_root": "lib.rs",
        "build_script": "build.rs",
        "rustc_flags": ["-Copt-level=3", "-Cpanic=abort", "-Ctarget-cpu=cortex-a76"],
    }},
    "deps": [],
    "srcs": ["*.rs"],
}}
_rust_compile(ctx, "rlib", "lib.rs", "libapp.rlib")
result = repr("ok")
"#,
        prelude = all_prelude_source(),
    );
    let workspace = TempDir::new().unwrap();
    let store = store_for(workspace.path(), "app");
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    let compile = action_by_identifier(&store, "app:build-script-rustc");
    for flag in ["--target", "-Cpanic=abort", "-Ctarget-cpu=cortex-a76"] {
        assert!(!compile.argv.iter().any(|arg| arg == flag), "{compile:?}");
    }
    let run = action_by_identifier(&store, "app:build-script");
    assert_eq!(run.env["TARGET"], "aarch64-pc-windows-msvc");
    assert_ne!(run.env["HOST"], run.env["TARGET"]);
    let target = action_by_identifier(&store, "app:rustc");
    assert!(target
        .argv
        .iter()
        .any(|arg| arg == "aarch64-pc-windows-msvc"));
    assert!(target.argv.iter().any(|arg| arg == "-Cpanic=abort"));
    assert!(target
        .argv
        .iter()
        .any(|arg| arg == "-Ctarget-cpu=cortex-a76"));
}

#[test]
fn processes_launched_from_rust_artifacts_keep_windows_system_root() {
    let env = |os: &str| {
        let source = format!(
            r#"{prelude}
def host_os():
    return {os:?}
def host_env(name):
    return {{"Path": "C:\\Windows\\system32", "SystemRoot": "C:\\Windows", "INCLUDE": "C:\\sdk\\include"}}.get(name, "")
ctx = {{
    "label": {{"package": "", "name": "app", "id": "app"}},
    "attr": {{"crate_root": "main.rs"}},
    "deps": [],
    "srcs": ["*.rs"],
}}
result = repr([
    {{key: value for key, value in env.items() if key in ["PATH", "SystemRoot", "INCLUDE"]}}
    for env in [_rust_test_env(ctx, ""), _rust_binary_run_env(ctx, ".struo/run")]
])
"#,
            prelude = all_prelude_source(),
        );
        let workspace = TempDir::new().unwrap();
        let store = store_for(workspace.path(), "");
        with_active_store(store, || eval_prelude_source_to_repr(source))
            .1
            .unwrap()
    };
    let windows = r#"{"PATH": "C:\\Windows\\system32", "SystemRoot": "C:\\Windows"}"#;
    assert_eq!(env("windows"), format!("[{windows}, {windows}]"));
    let linux = r#"{"PATH": "/usr/bin:/bin:/usr/sbin:/sbin"}"#;
    assert_eq!(env("linux"), format!("[{linux}, {linux}]"));
}

#[test]
fn rustc_on_macos_finds_toolchain_libraries_after_shell_wrapper_drops_dyld_variables() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    let sysroot = root.join("toolchain");
    let rustc = sysroot.join("bin/rustc");
    let seen = root.join("dyld-fallback");
    std::fs::create_dir_all(rustc.parent().unwrap()).unwrap();
    // A compiled probe, like the real rustc: a shell script would be started
    // through /bin/sh, which on macOS drops DYLD_* variables once more.
    let probe = root.join("probe.c");
    std::fs::write(
        &probe,
        format!(
            r#"#include <stdio.h>
#include <stdlib.h>
int main(void) {{
    const char *value = getenv("DYLD_FALLBACK_LIBRARY_PATH");
    FILE *out = fopen({seen:?}, "w");
    if (!out) return 1;
    fputs(value ? value : "", out);
    return fclose(out);
}}
"#,
            seen = seen.to_str().unwrap()
        ),
    )
    .unwrap();
    let compiled = Command::new("cc")
        .arg(&probe)
        .arg("-o")
        .arg(&rustc)
        .output()
        .unwrap();
    assert!(compiled.status.success(), "{compiled:?}");
    std::fs::create_dir_all(root.join(".struo/out/bindgen")).unwrap();
    std::fs::write(root.join(".struo/out/bindgen/build-script.stdout"), "").unwrap();
    let source = format!(
        r#"{prelude}
def host_os():
    return "macos"

def _rustc_toolchain(target):
    return ({rustc:?}, "fake-rustc", "aarch64-apple-darwin")

ctx = {{
    "label": {{"package": "", "name": "web", "id": "web"}},
    "attr": {{"target": "wasm32-unknown-unknown", "crate_type": "cdylib", "crate_root": "lib.rs"}},
    "deps": [{{
        "crate_name": "wasm_bindgen",
        "rlib": ".struo/out/bindgen/libwasm_bindgen.rlib",
        "build_script_stdout": ".struo/out/bindgen/build-script.stdout",
    }}],
    "srcs": ["*.rs"],
}}
_rust_compile(ctx, "cdylib", "lib.rs", "web.wasm")
result = repr("ok")
"#,
        prelude = all_prelude_source(),
        rustc = rustc.to_str().unwrap(),
    );
    let store = store_for(root, "web");
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    let compile = action_by_identifier(&store, "web:rustc");
    let expected = format!("{}/lib:/usr/local/lib:/usr/lib", sysroot.display());
    assert_eq!(compile.env["DYLD_FALLBACK_LIBRARY_PATH"], expected);
    assert_ne!(compile.argv[0], rustc.to_str().unwrap(), "{compile:?}");
    let resolve = |value: &str| struo_foundation::resolve_execution_value(value, root);
    // Launch the action the way macOS launches a SIP-protected /bin/sh: with
    // every DYLD_* variable removed from its environment.
    let output = Command::new(resolve(&compile.argv[0]))
        .args(compile.argv[1..].iter().map(|arg| resolve(arg)))
        .env_clear()
        .envs(
            compile
                .env
                .iter()
                .filter(|(key, _)| !key.starts_with("DYLD_"))
                .map(|(key, value)| (key, resolve(value))),
        )
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{compile:?}: {output:?}");
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), expected);
}

#[test]
fn only_native_build_scripts_reserve_extra_jobs() {
    let source = format!(
        r#"{prelude}
def jobs(build_deps, attrs = {{}}):
    attr = {{"build_script": "build.rs"}}
    attr.update(attrs)
    ctx = {{
        "label": {{"package": "", "name": "app", "id": "app"}},
        "attr": attr,
        "deps_by_role": {{"build_deps": [{{"label_id": name, "package_name": name}} for name in build_deps]}},
    }}
    return _rust_build_script_jobs(ctx)
result = repr([
    jobs([]),
    jobs(["serde", "version_check"]),
    jobs(["cc"]),
    jobs(["cmake"]),
    jobs(["autotools"]),
    jobs(["cc"], {{"build_script_jobs": 2}}),
    jobs(["serde"], {{"build_script_jobs": 2}}),
])
"#,
        prelude = all_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        "[1, 1, 4, 4, 4, 2, 1]"
    );
}

#[test]
fn native_build_scripts_remap_the_checkout_through_target_flag_variables() {
    let source = format!(
        r#"{prelude}
def _rust_native_prefix_map_supported(compiler, language):
    return compiler != "old"
def remap(build_deps = ["cc"], env = {{}}, os = "linux"):
    def host_os():
        return os
    ctx = {{
        "label": {{"package": "", "name": "app", "id": "app"}},
        "attr": {{"build_script": "build.rs"}},
        "deps_by_role": {{"build_deps": [{{"label_id": name, "package_name": name}} for name in build_deps]}},
    }}
    script = {{"HOST": "x86_64-unknown-linux-gnu", "TARGET": "x86_64-unknown-linux-gnu", "CC": "cc", "CXX": "c++"}}
    script.update(env)
    return sorted(_rust_native_prefix_map_env(ctx, script).items())
flag = "-ffile-prefix-map=" + execution_path(".") + "=."
c = ("CFLAGS_x86_64_unknown_linux_gnu", flag)
cxx = ("CXXFLAGS_x86_64_unknown_linux_gnu", flag)
result = repr([
    remap() == [c, cxx],
    remap(["cmake"]) == [c, cxx],
    remap(["serde"]),
    remap(env = {{"TARGET": "aarch64-unknown-linux-gnu"}}),
    remap(env = {{"CC": "old"}}) == [cxx],
    remap(env = {{"CXX": "old"}}) == [c],
    remap(env = {{"CFLAGS": "-O2"}}) == [cxx],
    remap(env = {{"TARGET_CXXFLAGS": "-O2"}}) == [c],
    remap(env = {{"HOST_CFLAGS": "-O2", "CXXFLAGS_x86_64-unknown-linux-gnu": "-O2"}}),
    remap(env = {{"CFLAGS_x86_64_unknown_linux_gnu": "-O2"}}) == [cxx],
])
"#,
        prelude = all_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        "[True, True, [], [], True, True, True, True, [], True]"
    );
}

#[test]
fn rust_action_estimates_scale_with_native_build_jobs() {
    for (execution, build_deps, jobs, expected_jobs, (compiler_mib, script_mib)) in [
        ("None", "[]", 4, 1, (512, 512)),
        ("None", "[cc]", 4, 1, (512, 512)),
        ("None", "[cc]", 2, 1, (512, 512)),
        ("{'provider': 'local'}", "[]", 4, 1, (512, 512)),
        (
            "{'provider': 'workers', 'executor': 'local'}",
            "[]",
            4,
            1,
            (512, 512),
        ),
        (
            "{'provider': 'workers', 'executor': 'docker'}",
            "[]",
            4,
            1,
            (2048, 2048),
        ),
        ("{'provider': 'e2b'}", "[cc]", 2, 2, (2048, 2048)),
    ] {
        let workspace = TempDir::new().unwrap();
        let source = format!(
            r#"{prelude}
def execution_context():
    return {execution}
cc = {{"label_id": "cc", "package_name": "cc"}}
ctx = {{
    "label": {{"package": "", "name": "app", "id": "app"}},
    "attr": {{"crate_root": "lib.rs", "build_script": "build.rs", "build_script_jobs": {jobs}}},
    "deps": [],
    "deps_by_role": {{"build_deps": {build_deps}}},
    "srcs": ["*.rs"],
}}
_rust_compile(ctx, "rlib", "lib.rs", "libapp.rlib")
result = repr("ok")
"#,
            prelude = all_prelude_source(),
        );
        let (store, result) = with_active_store(store_for(workspace.path(), "app"), || {
            eval_prelude_source_to_repr(source)
        });
        result.unwrap();
        for identifier in ["app:rustc", "app:build-script-rustc", "app:build-script"] {
            let action = action_by_identifier(&store, identifier);
            let slots = if identifier == "app:build-script" {
                expected_jobs
            } else {
                1
            };
            assert_eq!(action.resources.cpu_slots, slots, "{identifier}");
            let memory_mib = if identifier == "app:build-script" {
                script_mib
            } else {
                compiler_mib
            };
            assert_eq!(
                action.resources.memory_bytes,
                memory_mib * 1024 * 1024,
                "{identifier}"
            );
        }
        let run_action = action_by_identifier(&store, "app:build-script");
        assert!(
            run_action
                .argv
                .iter()
                .any(|arg| arg.contains("CARGO_MAKEFLAGS")),
            "Unix build script runner should forward MAKEFLAGS to CARGO_MAKEFLAGS: {:?}",
            run_action.argv
        );
    }

    // Windows has no POSIX FIFO jobserver, so native build scripts keep
    // reserving `build_script_jobs` CPU slots locally.
    let windows_source = format!(
        r#"{prelude}
def execution_context():
    return None
def host_os():
    return "windows"
cc = {{"label_id": "cc", "package_name": "cc"}}
ctx4 = {{"label": {{"package": "", "name": "app", "id": "app"}}, "attr": {{"build_script_jobs": 4}}, "deps_by_role": {{"build_deps": [cc]}}}}
ctx2 = {{"label": {{"package": "", "name": "app", "id": "app"}}, "attr": {{"build_script_jobs": 2}}, "deps_by_role": {{"build_deps": [cc]}}}}
result = repr([_rust_build_script_resources(ctx4), _rust_build_script_resources(ctx2)])
"#,
        prelude = all_prelude_source(),
    );
    let rendered = eval_prelude_source_to_repr(windows_source).unwrap();
    assert!(rendered.contains("\"cpu_slots\": 4"), "{rendered}");
    assert!(rendered.contains("\"cpu_slots\": 2"), "{rendered}");
}

// Cargo compiles a build script from its build-dependencies alone and runs it
// once the build scripts of its `links` dependencies have run, so the lowered
// script target must not wait for the package's other normal dependencies.
#[test]
fn build_scripts_compile_in_their_own_target_from_build_dependencies_alone() {
    let source = format!(
        r#"{prelude}
crate = {{
    "name": "app-1.0.0",
    "kind": "rust_crate",
    "deps": ["./normal-1.0.0", "./native-1.0.0", "./sys-1.0.0-host"],
    "srcs": ["src/**"],
    "attrs": {{"package_name": "app", "version": "1.0.0", "crate_name": "app", "build_script": "build.rs", "features": ["std"], "cap_lints": "allow", "checksum": "abc"}},
    "dependencies": {{"build_deps": ["./helper-1.0.0"], "source_deps": ["./app-source"], "readiness_deps": ["./ready"], "resolution_deps": ["./definitions"]}},
}}
native = {{"name": "native-1.0.0", "kind": "rust_crate", "deps": [], "srcs": [], "attrs": {{"package_name": "native", "version": "1.0.0", "build_script": "build.rs", "rustc_env": {{"CARGO_MANIFEST_LINKS": "native"}}}}}}
normal = {{"name": "normal-1.0.0", "kind": "rust_crate", "deps": [], "srcs": [], "attrs": {{"package_name": "normal", "version": "1.0.0"}}}}
result = _json_encode([
    _cargo_split_build_scripts([crate, native, normal]),
    _cargo_split_build_scripts([dict(crate, dependencies = {{}})], {{"sys-1.0.0": True}})[1]["dependencies"]["links_deps"],
])
"#,
        prelude = all_prelude_source(),
    );
    let (_, result) = with_active_store(store_for(Path::new("/"), ""), || {
        eval_prelude_source_to_repr(source)
    });
    let targets: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
    assert_eq!(
        targets,
        serde_json::json!([[
            {
                "name": "app-1.0.0",
                "kind": "rust_crate",
                "deps": ["./normal-1.0.0", "./native-1.0.0", "./sys-1.0.0-host"],
                "srcs": ["src/**"],
                "attrs": {"package_name": "app", "version": "1.0.0", "crate_name": "app", "build_script": "build.rs", "features": ["std"], "cap_lints": "allow", "checksum": "abc"},
                "dependencies": {"build_deps": ["./helper-1.0.0"], "source_deps": ["./app-source"], "readiness_deps": ["./ready"], "resolution_deps": ["./definitions"], "build_script_deps": ["./app-1.0.0-build-script"]},
            },
            {
                "name": "app-1.0.0-build-script",
                "kind": "rust_build_script",
                "srcs": ["src/**"],
                "attrs": {"package_name": "app", "version": "1.0.0", "crate_name": "app", "build_script": "build.rs", "features": ["std"], "cap_lints": "allow", "checksum": "abc"},
                "dependencies": {"build_deps": ["./helper-1.0.0"], "source_deps": ["./app-source"], "links_deps": ["./native-1.0.0-build-script"]},
            },
            {
                "name": "native-1.0.0",
                "kind": "rust_crate",
                "deps": [],
                "srcs": [],
                "attrs": {"package_name": "native", "version": "1.0.0", "build_script": "build.rs", "rustc_env": {"CARGO_MANIFEST_LINKS": "native"}},
                "dependencies": {"build_script_deps": ["./native-1.0.0-build-script"]},
            },
            {
                "name": "native-1.0.0-build-script",
                "kind": "rust_build_script",
                "srcs": [],
                "attrs": {"package_name": "native", "version": "1.0.0", "build_script": "build.rs", "rustc_env": {"CARGO_MANIFEST_LINKS": "native"}},
            },
            {"name": "normal-1.0.0", "kind": "rust_crate", "deps": [], "srcs": [], "attrs": {"package_name": "normal", "version": "1.0.0"}},
        ], ["./sys-1.0.0-host-build-script"]])
    );
}

#[test]
fn a_crate_runs_the_build_script_its_build_script_target_compiled() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::write(
        root.join("helper.rs"),
        "pub const CFG: &str = \"from_helper\";\n",
    )
    .unwrap();
    std::fs::write(root.join("normal.rs"), "pub fn value() -> u32 { 7 }\n").unwrap();
    std::fs::write(root.join("native.rs"), "").unwrap();
    std::fs::write(
        root.join("native_build.rs"),
        "fn main() { println!(\"cargo:root=native-root\"); }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("build.rs"),
        "fn main() { assert_eq!(std::env::var(\"DEP_NATIVE_ROOT\").unwrap(), \"native-root\"); println!(\"cargo:rustc-cfg={}\", helper::CFG); }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("main.rs"),
        "#[cfg(from_helper)]\nfn main() { println!(\"{}\", normal::value()); }\n",
    )
    .unwrap();
    let source = format!(
        r#"{prelude}
def ctx(name, attrs, deps = [], roles = {{}}):
    attrs["_output_prefix"] = name + "/"
    return {{"label": {{"package": "", "name": name, "id": name}}, "attr": attrs, "deps": deps, "deps_by_role": roles, "srcs": ["*.rs"]}}
native_attrs = {{"crate_root": "native.rs", "build_script": "native_build.rs", "env": {{"CARGO_MANIFEST_LINKS": "native"}}}}
native_script = _rust_build_script_impl(ctx("native-build-script", dict(native_attrs)))
native = _rust_compile(ctx("native", dict(native_attrs), roles = {{"build_script_deps": [native_script]}}), "rlib", "native.rs", "native/libnative.rlib")
helper = _rust_compile(ctx("helper", {{"crate_root": "helper.rs"}}), "rlib", "helper.rs", "helper/libhelper.rlib")
bindings = _rust_compile(ctx("bindings", {{"crate_root": "native.rs"}}, [native]), "rlib", "native.rs", "bindings/libbindings.rlib")
normal = _rust_compile(ctx("normal", {{"crate_root": "normal.rs"}}, [bindings]), "rlib", "normal.rs", "normal/libnormal.rlib")
script = _rust_build_script_impl(ctx("app-build-script", {{"crate_root": "main.rs", "build_script": "build.rs"}}, roles = {{"build_deps": [helper], "links_deps": [native_script]}}))
_rust_compile(ctx("app", {{"crate_root": "main.rs", "build_script": "build.rs"}}, [normal], {{"build_deps": [helper], "build_script_deps": [script]}}), "bin", "main.rs", "app/app")
result = "ok"
"#,
        prelude = all_prelude_source(),
    );
    let (store, result) =
        with_active_store(store_for(root, ""), || eval_prelude_source_to_repr(source));
    result.unwrap();
    let native_dir = &action_by_identifier(&store, "native-build-script:build-script").outputs[0];
    for (name, needs_native) in [
        ("native:rustc", true),
        ("bindings:rustc", true),
        ("normal:rustc", false),
        ("app:rustc", true),
    ] {
        assert_eq!(
            action_by_identifier(&store, name)
                .inputs
                .contains(native_dir),
            needs_native,
            "{name}"
        );
    }
    for identifier in [
        "app-build-script:build-script-rustc",
        "app-build-script:build-script",
    ] {
        let action = action_by_identifier(&store, identifier);
        assert!(
            action
                .inputs
                .iter()
                .all(|input| !input.starts_with(".struo/")
                    || input.contains("/helper/")
                    || input.contains("/app-build-script/")
                    || input.contains("/native-build-script/")),
            "{identifier}: {:?}",
            action.inputs
        );
    }
    assert!(
        store.actions.iter().all(|action| {
            !action
                .identifier
                .as_deref()
                .is_some_and(|id| id.starts_with("app:build-script"))
        }),
        "the crate compiled or ran its build script again"
    );
    run_declared_actions(root, &store, "split build script");
    let binary = root.join(&action_by_identifier(&store, "app:rustc").outputs[0]);
    let output = Command::new(binary).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"7\n");
}

/// A path that starts with a drive letter names the same file from any
/// directory, so it must not be looked up below the package.
#[cfg(unix)]
#[test]
fn build_script_reads_keep_windows_absolute_paths() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("directives"),
        "cargo:rerun-if-changed=build.rs\ncargo:rerun-if-changed=D:\\ws\\pkg\\prelude\\a.star\ncargo::rerun-if-changed=D:/ws/b.star\n",
    )
    .unwrap();
    let source = format!(
        "{}\ndef host_os():\n    return \"windows\"\nresult = _rust_build_script_depfile(\"directives\", \"D:/ws/pkg\", \"reads.d\")\n",
        all_prelude_source(),
    );
    let (_, script) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    let script = script.unwrap().replace(
        "{{struo.execution_root}}",
        workspace.path().to_str().unwrap(),
    );
    let status = Command::new("/bin/sh")
        .args(["-c", &format!("code=0\n{script}")])
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("reads.d")).unwrap(),
        "build-script: D:/ws/pkg/build.rs D:\\ws\\pkg\\prelude\\a.star D:/ws/b.star\n"
    );
}
