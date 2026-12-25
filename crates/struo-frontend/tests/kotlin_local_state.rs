use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use struo_frontend::analysis::{
    globals_for_prelude, with_active_store, AnalysisStore, DeclaredAction,
};
use tempfile::TempDir;

#[allow(clippy::too_many_lines)]
fn declare(enabled: bool, attrs: &serde_json::Value, variant: &str) -> AnalysisStore {
    let workspace = TempDir::new().unwrap();
    let source = format!(
        r#"{common}
{test_coverage}
{runner}
{coverage}
{kotlin}
def host_os():
    return {os:?}
def host_env(name):
    return "-javaagent:unsupported.jar" if {environment} and name == "JAVA_TOOL_OPTIONS" else ""
def host_file_exists(path):
    return True
def host_which_optional(name):
    return None if {jre} and name == "javac" else "/jdk/bin/" + name
def host_which(name):
    return "/jdk/bin/" + name
def host_file_sha256(path):
    return "dependency-v2" if {dependency} and path == "/external.jar" else "content-v1"
def host_command(argv, env = None, merge_stderr = False):
    if argv[0].endswith("kotlinc"):
        return {version:?}
    if argv[0].endswith("javac"):
        return "javac 17.0.21"
    return {java_version:?}
def host_cached_command(argv, inputs, env = None, merge_stderr = False):
    return host_command(argv, env = env, merge_stderr = merge_stderr)
def _kotlin_jvm_tools(ctx, include_java, include_javac = False, include_kotlinc = True):
    return {{"kotlinc": "/kotlin/bin/kotlinc", "kotlin_stdlib": "/kotlin/lib/kotlin-stdlib.jar", "java": "/jdk/bin/java", "javac": "/jdk/bin/javac", "identity": "compiler-v1"}}
def _kotlin_jvm_sources(ctx):
    return ([{source_file:?}], {fragments})
def _kotlin_jvm_java_sources(ctx):
    return {java_sources}
ctx = {{
    "label": {{"package": "", "name": "app", "id": "app"}},
    "attr": json_decode({attrs:?}),
    "deps": [{{"label_id": "dep", "compile_jar": "dependency.jar"}}, {{"compile_jar": "/external.jar"}}],
    "srcs": ["*.kt"],
    "build_dir": ".struo/out/app",
    "configuration": {{"tokens": []}},
    "verb": {verb:?},
    "deps_by_role": {{"associates": {associates}}},
}}
provider = _kotlin_jvm_compile(ctx, "kotlin_jvm_library")
"#,
        common = include_str!("../prelude/common.star"),
        test_coverage = include_str!("../prelude/test_coverage.star"),
        runner = include_str!("../prelude/jvm_test_runner.star"),
        coverage = include_str!("../prelude/jvm_coverage.star"),
        kotlin = include_str!("../prelude/kotlin.star"),
        os = if variant == "macos" { "macos" } else { "linux" },
        jre = if variant == "jre" { "True" } else { "False" },
        environment = if variant == "environment" {
            "True"
        } else {
            "False"
        },
        dependency = if variant == "dependency" {
            "True"
        } else {
            "False"
        },
        version = if variant == "compiler" {
            "info: kotlinc-jvm 2.4.0 (JRE 17)"
        } else {
            "info: kotlinc-jvm 2.4.21 (JRE 17)"
        },
        java_version = if variant == "jdk" {
            "openjdk version \"21.0.1\""
        } else {
            "openjdk version \"17.0.21\""
        },
        source_file = if variant == "script" {
            "Main.kts"
        } else {
            "Main.kt"
        },
        fragments = if variant == "fragments" {
            "[\"-Xmulti-platform\"]"
        } else {
            "[]"
        },
        java_sources = if variant == "mixed" {
            "[\"Main.java\"]"
        } else {
            "[]"
        },
        attrs = serde_json::to_string(&attrs).unwrap(),
        verb = if variant == "test" { "test" } else { "build" },
        associates = if variant == "friends" {
            "[{\"compile_jar\": \"friend.jar\"}]"
        } else {
            "[]"
        },
    );
    let mut store = AnalysisStore::new(
        workspace.path().into(),
        String::new(),
        ".struo/out/app".into(),
    );
    if enabled {
        store.local_execution_state = struo_frontend::analysis::LocalStateUse::Always;
    }
    let (store, result) = with_active_store(store, || {
        Module::with_temp_heap(|module| {
            let ast = AstModule::parse("kotlin-test.star", source, &Dialect::Standard)
                .map_err(|error| error.to_string())?;
            Evaluator::new(&module)
                .eval_module(ast, &globals_for_prelude())
                .map_err(|error| error.to_string())?;
            Ok::<_, String>(())
        })
    });
    result.unwrap();
    store
}

fn compile_action(store: &AnalysisStore) -> &DeclaredAction {
    store
        .actions
        .iter()
        .find(|action| action.identifier.as_deref() == Some("kotlin_jvm_compile:app"))
        .unwrap()
}

#[test]
fn kotlin_managed_state_is_opt_in_and_publishes_only_the_private_result_jar() {
    let plain = declare(false, &serde_json::json!({}), "");
    assert!(compile_action(&plain).local_state.is_none());
    assert_eq!(compile_action(&plain).argv[0], "/kotlin/bin/kotlinc");
    assert_eq!(plain.actions.len(), 1);
    let managed = declare(true, &serde_json::json!({}), "");
    let action = compile_action(&managed);
    assert!(action.cacheable);
    assert_eq!(action.outputs, [".struo/out/app/app.jar"]);
    assert!(action.clean_paths.is_empty());
    assert!(action.create_dirs.is_empty());
    let state = action.local_state.as_ref().unwrap();
    assert_eq!(state.compatibility_inputs, ["dependency.jar"]);
    let json = serde_json::to_value(state).unwrap();
    assert_eq!(json["outputs"][".struo/out/app/app.jar"], "result.jar");
    assert!(!action
        .inputs
        .iter()
        .any(|input| input.starts_with(&state.path)));
    assert!(action.argv.iter().any(|arg| arg == &state.path));
    let adapter = managed
        .actions
        .iter()
        .find(|action| action.identifier.as_deref() == Some("kotlin_jvm_bta_adapter:app"))
        .unwrap();
    let root = ".struo/out/app/incremental";
    let classes = [
        format!("{root}/StruoKotlinIncremental.class"),
        format!("{root}/StruoKotlinIncremental$Logger.class"),
    ];
    assert_eq!(adapter.outputs, classes);
    assert!(adapter.argv.iter().any(|arg| arg == "-proc:none"));
    let archive = managed
        .actions
        .iter()
        .find(|action| action.identifier.as_deref() == Some("kotlin_jvm_bta_adapter_jar:app"))
        .unwrap();
    assert_eq!(archive.inputs.len(), classes.len());
    assert!(classes.iter().all(|class| archive.inputs.contains(class)));
    let jar = format!("{root}/helper.jar");
    assert_eq!(archive.outputs.as_slice(), std::slice::from_ref(&jar));
    assert!(action.inputs.contains(&jar));
    assert!(!action.inputs.iter().any(|input| input == root));
    assert!(action.argv[4].starts_with(&format!("{jar}:")));
}

#[test]
fn kotlin_custom_output_does_not_collide_with_managed_helpers() {
    let store = declare(
        true,
        &serde_json::json!({"output": "./incremental/helper.jar"}),
        "",
    );
    assert_eq!(store.actions.len(), 1);
    let action = compile_action(&store);
    assert!(action.local_state.is_none());
    assert_eq!(action.outputs, [".struo/out/app/./incremental/helper.jar"]);
}

#[test]
fn kotlin_unsupported_modes_keep_the_stateless_contract() {
    for variant in [
        "macos",
        "compiler",
        "jdk",
        "jre",
        "environment",
        "script",
        "fragments",
        "mixed",
        "friends",
        "test",
    ] {
        let store = declare(true, &serde_json::json!({}), variant);
        assert!(compile_action(&store).local_state.is_none(), "{variant}");
        assert_eq!(compile_action(&store).argv[0], "/kotlin/bin/kotlinc");
        assert!(!store.actions.iter().any(|a| {
            a.identifier
                .as_deref()
                .is_some_and(|id| id.starts_with("kotlin_jvm_bta:"))
        }));
    }
    for attrs in [
        serde_json::json!({"kotlinc": "/custom/kotlinc"}),
        serde_json::json!({"kotlin_home": "/custom/kotlin"}),
        serde_json::json!({"kotlin_stdlib": "/custom/stdlib.jar"}),
        serde_json::json!({"output": "classes"}),
        serde_json::json!({"kotlinc_opts": ["@opaque.args"]}),
        serde_json::json!({"compiler_plugin_jars": ["plugin.jar"]}),
        serde_json::json!({"compiler_plugin_options": ["plugin:unsafe=true"]}),
        serde_json::json!({"source_sets": {"commonMain": ["*.kt"]}}),
        serde_json::json!({"language_version": "2.4"}),
        serde_json::json!({"api_version": "2.4"}),
        serde_json::json!({"jvm_target": "21"}),
    ] {
        let store = declare(true, &attrs, "");
        assert!(compile_action(&store).local_state.is_none(), "{attrs}");
    }
}

#[test]
fn kotlin_configuration_and_external_dependency_content_partition_compatibility() {
    let original = declare(true, &serde_json::json!({}), "");
    let options = declare(true, &serde_json::json!({"jvm_target": "11"}), "");
    let dependency = declare(true, &serde_json::json!({}), "dependency");
    let before = compile_action(&original).local_state.as_ref().unwrap();
    for store in [&options, &dependency] {
        let after = compile_action(store).local_state.as_ref().unwrap();
        assert_eq!(before.path, after.path);
        assert_ne!(before.compatibility, after.compatibility);
    }
    assert_ne!(
        compile_action(&original).toolchain_identity,
        compile_action(&dependency).toolchain_identity
    );
}

#[cfg(unix)]
#[test]
fn kotlin_version_discovery_tracks_compiler_and_runtime_payloads() {
    use std::os::unix::fs::PermissionsExt;

    let workspace = TempDir::new().unwrap();
    let kotlin = workspace.path().join("kotlin");
    let jdk = workspace.path().join("jdk");
    for directory in [
        kotlin.join("bin"),
        kotlin.join("lib"),
        jdk.join("bin"),
        jdk.join("lib"),
    ] {
        std::fs::create_dir_all(directory).unwrap();
    }
    let compiler = kotlin.join("lib/kotlin-compiler.jar");
    let runtime = jdk.join("lib/modules");
    std::fs::write(&compiler, "compiler-one").unwrap();
    std::fs::write(&runtime, "runtime-one").unwrap();
    std::fs::write(jdk.join("release"), "17").unwrap();
    let launcher = kotlin.join("bin/kotlinc");
    let invocations = workspace.path().join("invocations");
    std::fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nset -eu\nprintf 'probe\\n' >>'{}'\nprintf '%s:%s' \"$(cat '{}')\" \"$(cat \"$JAVA_HOME/lib/modules\")\" >&2\n",
            invocations.display(),
            compiler.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
    let discover = || {
        let source = format!(
            r#"{common}
{test_coverage}
{runner}
{coverage}
{kotlin_source}
def host_env(name):
    return {jdk:?} if name == "JAVA_HOME" else ""
def host_which_optional(name):
    return {jdk:?} + "/bin/" + name
def host_which(name):
    return {jdk:?} + "/bin/" + name
result = _kotlin_jvm_version({{"attr": {{}}}}, {tool:?}, {home:?})
"#,
            common = include_str!("../prelude/common.star"),
            test_coverage = include_str!("../prelude/test_coverage.star"),
            runner = include_str!("../prelude/jvm_test_runner.star"),
            coverage = include_str!("../prelude/jvm_coverage.star"),
            kotlin_source = include_str!("../prelude/kotlin.star"),
            jdk = jdk.to_str().unwrap(),
            tool = launcher.to_str().unwrap(),
            home = kotlin.to_str().unwrap(),
        );
        let store = AnalysisStore::new(workspace.path().into(), String::new(), ".struo/out".into());
        let (_, result) = with_active_store(store, || {
            Module::with_temp_heap(|module| {
                let ast = AstModule::parse("version.star", source, &Dialect::Standard).unwrap();
                Evaluator::new(&module)
                    .eval_module(ast, &globals_for_prelude())
                    .unwrap();
                module
                    .get("result")
                    .unwrap()
                    .unpack_str()
                    .unwrap()
                    .to_owned()
            })
        });
        result
    };
    assert_eq!(discover(), "compiler-one:runtime-one");
    assert_eq!(discover(), "compiler-one:runtime-one");
    assert_eq!(std::fs::read_to_string(&invocations).unwrap(), "probe\n");
    let metadata = std::fs::metadata(&compiler).unwrap();
    std::fs::write(&compiler, "compiler-two").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&compiler)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(metadata.modified().unwrap()))
        .unwrap();
    assert_eq!(discover(), "compiler-two:runtime-one");
    std::fs::write(&runtime, "runtime-two").unwrap();
    assert_eq!(discover(), "compiler-two:runtime-two");
    assert_eq!(
        std::fs::read_to_string(&invocations).unwrap(),
        "probe\nprobe\nprobe\n"
    );
}
