use super::globals::{expand_globs, walk_package_files};
#[cfg(windows)]
use super::store::which_candidate_names;
use super::store::{which_candidate_names_for, HostCache};
use super::*;
use crate::graph::GraphTarget;
use crate::target::AttrValue;
use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tempfile::TempDir;

#[path = "tests/action_history.rs"]
mod action_history;
#[path = "tests/deferred_arguments.rs"]
mod deferred_arguments;
#[path = "tests/expansion.rs"]
mod expansion;
#[path = "tests/local_state.rs"]
mod local_state;
#[path = "tests/metadata.rs"]
mod metadata;
#[cfg(unix)]
#[path = "tests/package_reuse.rs"]
mod package_reuse;
#[path = "tests/producer_history.rs"]
mod producer_history;
#[path = "tests/provider_materialization.rs"]
mod provider_materialization;
#[path = "tests/read_only_workspace.rs"]
mod read_only_workspace;

fn run(source: &str) -> starlark::Result<()> {
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse("test.star", source.to_string(), &Dialect::Standard)?;
        let globals = globals_for_prelude();
        let mut evaluator = Evaluator::new(&module);
        evaluator.eval_module(ast, &globals)?;
        starlark::Result::Ok(())
    })
}

fn eval_string(source: &str) -> starlark::Result<String> {
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse("test.star", source.to_string(), &Dialect::Standard)?;
        let globals = globals_for_prelude();
        let mut evaluator = Evaluator::new(&module);
        evaluator.eval_module(ast, &globals)?;
        let value = module
            .get("value")
            .expect("test module should bind `value`");
        Ok(value.unpack_str().unwrap().to_string())
    })
}

fn eval_bool(source: &str) -> starlark::Result<bool> {
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse("test.star", source.to_string(), &Dialect::Standard)?;
        let globals = globals_for_prelude();
        let mut evaluator = Evaluator::new(&module);
        evaluator.eval_module(ast, &globals)?;
        let value = module
            .get("value")
            .expect("test module should bind `value`");
        Ok(value.unpack_bool().unwrap())
    })
}

fn store_for(workspace: &Path, package: &str) -> AnalysisStore {
    AnalysisStore::new(
        workspace.to_path_buf(),
        package.to_string(),
        format!(".struo/out/{package}"),
    )
}

#[test]
fn declared_tool_paths_take_precedence_over_host_path() {
    let cache = HostCache::with_tool_paths(BTreeMap::from([(
        "rustc".to_string(),
        "/managed/rustc".to_string(),
    )]));

    assert_eq!(
        cache.which("rustc").unwrap().as_deref(),
        Some("/managed/rustc")
    );
}

#[test]
fn schema_parse_path_resolves_native_globals_without_calling_them() {
    run("def _impl():\n    return run_action\n").unwrap();
}

#[test]
fn declare_output_outside_analysis_returns_bare_name() {
    run(r#"x = declare_output("AppCore.a")"#).unwrap();
}

#[test]
fn execution_env_keeps_the_value_out_of_the_action() {
    assert_eq!(
        eval_string(r#"value = execution_env("PATH")"#).unwrap(),
        "{{struo.path}}"
    );
    assert!(run(r#"value = execution_env("TOKEN")"#).is_err());
}

#[test]
fn execution_path_is_stable_and_rejects_workspace_escapes() {
    assert_eq!(
        eval_string(r#"value = execution_path("./.struo/cache")"#).unwrap(),
        "{{struo.execution_root}}/.struo/cache"
    );
    assert!(run(r#"value = execution_path("../cache")"#).is_err());
    assert!(run(r#"value = execution_path("/cache")"#).is_err());
}

#[test]
fn portable_tool_paths_leave_the_home_directory_out_and_record_it() {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = std::env::var(name).unwrap();
    let tool = format!("{home}/.tools/bin/compiler");
    let tmp = TempDir::new().unwrap();
    let (store, value) = with_active_store(store_for(tmp.path(), ""), || {
        eval_string(&format!(
            "value = portable_tool_path({})",
            serde_json::to_string(&tool).unwrap()
        ))
        .unwrap()
    });
    assert_eq!(value, "{{struo.home}}/.tools/bin/compiler");
    assert_eq!(
        struo_foundation::resolve_execution_value(&value, tmp.path()),
        tool
    );
    assert_eq!(
        store.host_cache.observed_environment().get(name),
        Some(&Some(home))
    );
}

#[test]
fn execution_tools_bind_prepared_workers_without_changing_local_actions() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("compiler");
    std::fs::write(&path, "compiler-one").unwrap();
    let source = format!(
        "value = execution_tool({}, resolve = ['compiler', '--root'], suffix = 'bin/compiler')",
        serde_json::to_string(&path.to_string_lossy()).unwrap()
    );
    assert_eq!(eval_string(&source).unwrap(), path.to_string_lossy());
    let mut store = store_for(tmp.path(), "");
    store.execution = Some(struo_foundation::RemoteExecution {
        provider: "workers".into(),
        properties: BTreeMap::from([("worker_pool".into(), serde_json::json!({}))]),
        ..struo_foundation::RemoteExecution::provider("workers")
    });
    let (_, first) = with_active_store(store, || eval_string(&source).unwrap());
    let (_, tool) = struo_foundation::execution_tool::ExecutionTool::find(&first)
        .unwrap()
        .remove(0);
    assert_eq!(tool.resolve, ["compiler", "--root"]);
    assert_eq!(
        struo_foundation::resolve_execution_value(&first, tmp.path()),
        path.to_string_lossy()
    );
    std::fs::write(&path, "compiler-two").unwrap();
    let mut store = store_for(tmp.path(), "");
    store.execution = Some(struo_foundation::RemoteExecution {
        provider: "workers".into(),
        properties: BTreeMap::from([("worker_pool".into(), serde_json::json!({}))]),
        ..struo_foundation::RemoteExecution::provider("workers")
    });
    let (_, second) = with_active_store(store, || eval_string(&source).unwrap());
    assert_ne!(first, second);
}

#[cfg(unix)]
#[test]
fn isolated_actions_keep_worker_bindings_for_entry_and_runtime_files() {
    let tmp = TempDir::new().unwrap();
    let compiler = tmp.path().join("compiler");
    let library = tmp.path().join("library");
    std::fs::write(&compiler, "compiler").unwrap();
    std::fs::write(&library, "runtime").unwrap();
    let mut store = store_for(tmp.path(), "");
    store.execution = Some(struo_foundation::RemoteExecution {
        properties: BTreeMap::from([("worker_pool".into(), serde_json::json!({}))]),
        ..struo_foundation::RemoteExecution::provider("sprites")
    });
    let source = format!(
        r#"
value = execution_tool({compiler:?}, resolve = ["compiler", "--root"], suffix = "bin/compiler")
lib = execution_tool({library:?}, resolve = ["compiler", "--root"], suffix = "lib/library")
run_action([value], env = {{"STRUO_TOOL_SANDBOX_V3": '{{"' + lib + '":""}}'}})
"#
    );
    let (store, entry) = with_active_store(store, || eval_string(&source).unwrap());
    let policy = &store.actions[0].env[struo_foundation::TOOL_SANDBOX_POLICY];
    let mut relocated = policy.clone();
    for (marker, tool) in struo_foundation::execution_tool::ExecutionTool::find(policy).unwrap() {
        relocated = relocated.replace(&marker, &format!("/worker/{}", tool.suffix));
    }
    assert_eq!(store.actions[0].argv[0], entry);
    let files: BTreeMap<String, String> = serde_json::from_str(&relocated).unwrap();
    assert_eq!(
        files["/worker/bin/compiler"],
        struo_foundation::file_sha256_hex(&compiler).unwrap()
    );
    assert_eq!(
        files["/worker/lib/library"],
        struo_foundation::file_sha256_hex(&library).unwrap()
    );
}

#[test]
fn host_env_reads_active_analysis_environment_only() {
    let name = "STRUO_HOST_ENV_TEST";
    let source = format!(
        "value = host_env({})",
        serde_json::to_string(&name).unwrap()
    );

    assert_eq!(eval_string(&source).unwrap(), "");

    let tmp = TempDir::new().unwrap();
    let host_cache = HostCache::with_env(BTreeMap::from([(name.to_string(), "present".into())]));
    let observations = host_cache.clone();
    let store = AnalysisStore::with_host_cache(
        tmp.path().to_path_buf(),
        "apps/android/App".to_string(),
        ".struo/out/apps/android/App".to_string(),
        host_cache,
    );
    let (_, value) = with_active_store(store, || eval_string(&source).unwrap());
    assert_eq!(value, "present");
    assert_eq!(
        observations.observed_environment(),
        BTreeMap::from([(name.to_string(), Some("present".to_string()))])
    );
}

#[test]
fn host_env_can_preserve_absence_without_changing_empty_values() {
    let name = "STRUO_HOST_ENV_PRESENCE_TEST";
    assert!(eval_bool(&format!(
        "value = host_env({name:?}) == '' and host_env({name:?}, preserve_absence = True) == None"
    ))
    .unwrap());
    let tmp = TempDir::new().unwrap();
    for value in [None, Some(""), Some("present")] {
        let environment = value
            .map(|value| (name.to_string(), value.to_string()))
            .into_iter()
            .collect();
        let host_cache = HostCache::with_env(environment);
        let observed = host_cache.clone();
        let store = AnalysisStore::with_host_cache(
            tmp.path().to_path_buf(),
            String::new(),
            ".struo/out".into(),
            host_cache,
        );
        let exact = value.map_or_else(|| "None".to_string(), |value| format!("{value:?}"));
        let regular = value.unwrap_or_default();
        let source = format!(
            "value = host_env({name:?}) == {regular:?} and host_env({name:?}, preserve_absence = True) == {exact}"
        );
        let (record, matches) = with_active_store(store, || eval_bool(&source).unwrap());
        assert!(matches);
        assert_eq!(
            observed.observed_environment()[name],
            value.map(ToOwned::to_owned)
        );
        assert_eq!(
            record.observations.entries(),
            &[Observation::Env {
                name: name.into(),
                value: value.map(ToOwned::to_owned),
            }]
        );
        for current in [None, Some(""), Some("present")] {
            let environment = current
                .map(|value| (name.to_string(), value.to_string()))
                .into_iter()
                .collect();
            assert_eq!(
                super::globals::validate_observations(
                    tmp.path(),
                    &HostCache::with_env(environment),
                    &record.observations,
                    CommandPolicy::Rerun,
                    &UnchangedWorkspace::Unknown,
                )
                .is_ok(),
                current == value
            );
        }
    }
}

#[test]
fn named_environment_snapshot_preserves_state_and_optional_text() {
    let name = "STRUO_NAMED_ENV_SNAPSHOT";
    for (text, state) in [
        (None, serde_json::json!({"kind": "absent"})),
        (
            Some(""),
            serde_json::json!({"kind": "sha256", "digest": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}),
        ),
        (
            Some("hello"),
            serde_json::json!({"kind": "sha256", "digest": "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"}),
        ),
    ] {
        let root = TempDir::new().unwrap();
        let host_cache = HostCache::with_env(
            text.map(|text| (name.into(), text.into()))
                .into_iter()
                .collect(),
        );
        let store = AnalysisStore::with_host_cache(
            root.path().into(),
            String::new(),
            ".struo/out".into(),
            host_cache,
        );
        let expected = serde_json::json!({"state": state, "value": text});
        let (record, matches) = with_active_store(store, || {
            eval_bool(&format!(
            "value = host_env_snapshot({name:?}, include_value = True) == json_decode({:?}) and host_env_snapshot({name:?})['value'] == None",
            expected.to_string(),
        )).unwrap()
        });
        assert!(matches);
        assert!(!serde_json::to_string(&record.observations)
            .unwrap()
            .contains("hello"));
        let observations: AnalysisObservations =
            serde_json::from_str(&serde_json::to_string(&record.observations).unwrap()).unwrap();
        for current in [None, Some(""), Some("hello"), Some("different")] {
            let cache = HostCache::with_env(
                current
                    .map(|text| (name.into(), text.into()))
                    .into_iter()
                    .collect(),
            );
            assert_eq!(
                super::globals::validate_observations(
                    root.path(),
                    &cache,
                    &observations,
                    CommandPolicy::Rerun,
                    &UnchangedWorkspace::Unknown
                )
                .is_ok(),
                current == text
            );
        }
    }
    assert!(eval_bool("value = host_env_snapshot('HOME', include_value = True) == {'state': {'kind': 'absent'}, 'value': None}").unwrap());
    let count = std::sync::atomic::AtomicUsize::new(0);
    let cache = HostCache::with_env_lookup(move |_| {
        Ok(Some(
            if count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                "hello"
            } else {
                "different"
            }
            .into(),
        ))
    });
    let root = TempDir::new().unwrap();
    let store = AnalysisStore::with_host_cache(
        root.path().into(),
        String::new(),
        ".struo/out".into(),
        cache,
    );
    let (_, valid) = with_active_store(store, || {
        eval_bool(&format!("value = host_env_snapshot({name:?}, include_value = True) == {{'state': {{'kind': 'sha256', 'digest': '2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824'}}, 'value': 'hello'}}")).unwrap()
    });
    assert!(valid);
}

#[test]
#[cfg(unix)]
fn host_env_rejects_non_utf8_instead_of_recording_absence() {
    use std::os::unix::ffi::OsStringExt as _;

    const CHILD: &str = "STRUO_HOST_ENV_INVALID_CHILD";
    const NAME: &str = "STRUO_HOST_ENV_INVALID_VALUE";
    if std::env::var_os(CHILD).is_some() {
        let root = TempDir::new().unwrap();
        for suffix in ["", ", preserve_absence = True"] {
            let (_, error) = with_active_store(store_for(root.path(), ""), || {
                run(&format!("host_env({NAME:?}{suffix})")).unwrap_err()
            });
            assert!(error.to_string().contains("not UTF-8"), "{error}");
            assert!(!error.to_string().contains("private-prefix"));
        }
        let mut observations = AnalysisObservations::default();
        observations.push_for_test(Observation::Env {
            name: NAME.into(),
            value: None,
        });
        assert!(!AnalysisEngine::from_source("").unwrap().observations_hold(
            root.path(),
            &observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown
        ));
        let (record, valid) = with_active_store(store_for(root.path(), ""), || {
            eval_bool(&format!("value = host_env_snapshot({NAME:?}, include_value = True) == {{'state': {{'kind': 'sha256', 'digest': '913d24332956d9d91df23b88c7939a6dc15158e753ec8ea41f34a037113a9d7c'}}, 'value': None}}")).unwrap()
        });
        assert!(valid);
        let encoded = serde_json::to_string(&record.observations).unwrap();
        assert!(!encoded.contains("private-prefix"));
        assert!(AnalysisEngine::from_source("").unwrap().observations_hold(
            root.path(),
            &record.observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown
        ));
        assert!(super::globals::validate_observations(
            root.path(),
            &HostCache::with_env(BTreeMap::new()),
            &record.observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown
        )
        .is_err());
        let changed = HostCache::with_env_lookup(|_| {
            Ok(Some(std::ffi::OsString::from_vec(
                b"private-prefix-\xfe".to_vec(),
            )))
        });
        assert!(super::globals::validate_observations(
            root.path(),
            &changed,
            &record.observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown
        )
        .is_err());
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "analysis::tests::host_env_rejects_non_utf8_instead_of_recording_absence",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env(
            NAME,
            std::ffi::OsString::from_vec(b"private-prefix-\xff".to_vec()),
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn host_env_default_distinguishes_missing_empty_and_present_values() {
    let source = r#"value = repr([
    host_env("MISSING"), host_env("MISSING", default = None),
    host_env("MISSING", default = "fallback"),
    host_env("EMPTY", default = None), host_env("PRESENT", default = None),
])"#;
    assert_eq!(
        eval_string(source).unwrap(),
        r#"["", None, "fallback", None, None]"#
    );
    let tmp = TempDir::new().unwrap();
    let host_cache = HostCache::with_env(BTreeMap::from([
        ("EMPTY".to_string(), String::new()),
        ("PRESENT".to_string(), "value".to_string()),
    ]));
    let observations = host_cache.clone();
    let store = AnalysisStore::with_host_cache(
        tmp.path().to_path_buf(),
        String::new(),
        ".struo/out".to_string(),
        host_cache,
    );
    let (_, value) = with_active_store(store, || eval_string(source).unwrap());
    assert_eq!(value, r#"["", None, "fallback", "", "value"]"#);
    assert_eq!(
        observations.observed_environment(),
        BTreeMap::from([
            ("MISSING".to_string(), None),
            ("EMPTY".to_string(), Some(String::new())),
            ("PRESENT".to_string(), Some("value".to_string())),
        ])
    );
}

#[test]
fn replay_validation_retains_the_first_stale_answer_and_rejects_incomplete_ledgers() {
    let workspace = TempDir::new().unwrap();
    let engine = AnalysisEngine::from_source("").unwrap();
    for policy in [CommandPolicy::Rerun, CommandPolicy::TrustDeclaredInputs] {
        let root = workspace.path();
        let path = root.join("answer");
        std::fs::write(&path, b"valid").unwrap();
        let path = path.to_str().unwrap().to_string();
        let mut observations = AnalysisObservations::default();
        assert!(engine
            .validate_observations(root, &observations, policy, &UnchangedWorkspace::Unknown)
            .is_ok());
        observations.push_for_test(Observation::FileSize {
            path: path.clone(),
            bytes: 5,
        });
        assert!(engine
            .validate_observations(root, &observations, policy, &UnchangedWorkspace::Unknown)
            .is_ok());
        observations.push_for_test(Observation::FileSize {
            path: path.clone(),
            bytes: 3,
        });
        observations.push_for_test(Observation::FileSize {
            path: path.clone(),
            bytes: 7,
        });
        let stale = engine
            .validate_observations(root, &observations, policy, &UnchangedWorkspace::Unknown)
            .unwrap_err();
        assert!(matches!(
            &stale,
            StaleObservation::Changed(observation) if **observation == observations.entries()[1]
        ));
        std::fs::write(&path, b"new").unwrap();
        assert_eq!(
            stale.to_string(),
            format!("{:?}", observations.entries()[1])
        );
        assert!(!engine.observations_hold(
            root,
            &observations,
            policy,
            &UnchangedWorkspace::Unknown
        ));
        assert_eq!(
            engine.first_stale_observation(
                root,
                &observations,
                policy,
                &UnchangedWorkspace::Unknown
            ),
            Some(format!("{:?}", observations.entries()[0]))
        );
        observations.mark_incomplete_for_test();
        let stale = engine
            .validate_observations(root, &observations, policy, &UnchangedWorkspace::Unknown)
            .unwrap_err();
        assert!(matches!(stale, StaleObservation::Incomplete));
        assert_eq!(
            stale.to_string(),
            "analysis read something the ledger cannot describe"
        );
        assert!(!engine.observations_hold(
            root,
            &observations,
            policy,
            &UnchangedWorkspace::Unknown
        ));
        assert_eq!(
            engine.first_stale_observation(
                root,
                &observations,
                policy,
                &UnchangedWorkspace::Unknown
            ),
            Some(stale.to_string())
        );
    }
}

#[test]
fn replayed_host_reads_remain_visible_to_build_receipts() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    let path = external.path().join("answer");
    std::fs::write(&path, "present").unwrap();
    for expression in [
        "host_file_read({path})",
        "host_file_size({path})",
        "host_file_exists({path})",
        "host_path_exists({path})",
        "host_file_sha256({path})",
        "host_file_contains({path}, 'sent')",
        "host_path_is_within({path}, {root})",
    ] {
        let source = format!(
            "value = repr({})",
            expression
                .replace(
                    "{path}",
                    &serde_json::to_string(path.to_str().unwrap()).unwrap()
                )
                .replace(
                    "{root}",
                    &serde_json::to_string(external.path().to_str().unwrap()).unwrap()
                )
        );
        let (store, _) = with_active_store(store_for(workspace.path(), ""), || {
            eval_string(&source).unwrap()
        });
        let engine = AnalysisEngine::from_source("").unwrap();
        assert!(engine.observed_host_paths().is_empty());
        assert!(engine.observations_hold(
            workspace.path(),
            &store.observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown,
        ));
        assert!(
            engine.observed_host_paths().contains(path.as_os_str()),
            "replay omitted host path for {expression}"
        );
        if expression.contains("is_within") {
            assert!(engine
                .observed_host_paths()
                .contains(external.path().as_os_str()));
        }
    }
}

#[test]
fn host_observations_keep_distinct_path_spellings() {
    let workspace = TempDir::new().unwrap();
    let file = workspace.path().join("entry");
    std::fs::write(&file, "payload").unwrap();
    let directory_probe = file.join(".");
    let source = format!(
        "exists = host_path_exists({})\ncontent = host_file_read({})",
        serde_json::to_string(directory_probe.to_str().unwrap()).unwrap(),
        serde_json::to_string(file.to_str().unwrap()).unwrap(),
    );
    let (store, ()) = with_active_store(store_for(workspace.path(), ""), || run(&source).unwrap());
    let paths = store.host_cache.observed_paths();
    assert!(paths.contains(directory_probe.as_os_str()));
    assert!(paths.contains(file.as_os_str()));

    let engine = AnalysisEngine::from_source("").unwrap();
    assert!(engine.observations_hold(
        workspace.path(),
        &store.observations,
        CommandPolicy::Rerun,
        &UnchangedWorkspace::Unknown,
    ));
    let paths = engine.observed_host_paths();
    assert!(paths.contains(directory_probe.as_os_str()));
    assert!(paths.contains(file.as_os_str()));
}

#[test]
fn inherited_environment_invalidates_observations() {
    if let Some(path) = std::env::var_os("STRUO_ENV_OBSERVATION_PATH") {
        let path = std::path::PathBuf::from(path);
        if path.exists() {
            let observations = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let matches = AnalysisEngine::new().unwrap().observations_hold(
                path.parent().unwrap(),
                &observations,
                CommandPolicy::TrustDeclaredInputs,
                &UnchangedWorkspace::Unknown,
            );
            println!("environment_matches:{matches}");
        } else {
            let (store, ()) = with_active_store(store_for(path.parent().unwrap(), ""), || {
                run("host_environment_sha256()").unwrap();
            });
            std::fs::write(path, serde_json::to_vec(&store.observations).unwrap()).unwrap();
        }
        return;
    }
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("observations.json");
    for (value, expected) in [
        (Some("private-original"), None),
        (Some("private-original"), Some(true)),
        (Some("private-changed"), Some(false)),
        (None, Some(false)),
    ] {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "analysis::tests::inherited_environment_invalidates_observations",
                "--nocapture",
            ])
            .env("STRUO_ENV_OBSERVATION_PATH", &path);
        if let Some(value) = value {
            command.env("STRUO_ENV_VALUE", value);
        } else {
            command.env_remove("STRUO_ENV_VALUE");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if let Some(expected) = expected {
            assert!(
                String::from_utf8_lossy(&output.stdout)
                    .contains(&format!("environment_matches:{expected}")),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
        }
    }
    let recorded = std::fs::read_to_string(path).unwrap();
    assert!(!recorded.contains("private-original"));
    assert!(!recorded.contains("STRUO_ENV_VALUE"));
}

#[test]
fn host_file_contains_matches_binary_host_files() {
    let tmp = TempDir::new().unwrap();
    let blob = tmp.path().join("blob.bin");
    std::fs::write(&blob, [0xff, b'a', b'b', b'c', 0x00]).unwrap();
    let source = format!(
        "value = host_file_contains({}, \"abc\")",
        serde_json::to_string(blob.to_str().unwrap()).unwrap()
    );

    let store = store_for(tmp.path(), "pkg");
    let (_, contains) = with_active_store(store, || eval_bool(&source).unwrap());
    assert!(contains);
}

#[test]
#[cfg(unix)]
fn host_file_mode_revalidates_permissions_without_a_content_change() {
    use std::os::unix::fs::PermissionsExt;
    let root = TempDir::new().unwrap();
    let path = root.path().join("metadata");
    std::fs::write(&path, "unchanged").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let (store, value) = with_active_store(store_for(root.path(), ""), || {
        eval_string(&format!(
            "value = str(host_file_mode({:?}))",
            path.to_str().unwrap()
        ))
    });
    assert_eq!(value.unwrap(), "416");
    let holds = || {
        AnalysisEngine::from_source("").unwrap().observations_hold(
            root.path(),
            &store.observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown,
        )
    };
    assert!(holds());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert!(!holds());
    assert_eq!(std::fs::read(path).unwrap(), b"unchanged");
}

#[test]
#[cfg(unix)]
fn host_path_mode_revalidates_directory_permissions_and_type() {
    use std::os::unix::fs::PermissionsExt;
    let root = TempDir::new().unwrap();
    let path = root.path().join("directory");
    std::fs::create_dir(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
    let (store, value) = with_active_store(store_for(root.path(), ""), || {
        eval_string(&format!(
            "value = str(host_path_mode({:?}))",
            path.to_str().unwrap()
        ))
    });
    assert_eq!(value.unwrap(), "488");
    let holds = || {
        AnalysisEngine::from_source("").unwrap().observations_hold(
            root.path(),
            &store.observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown,
        )
    };
    assert!(holds());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!holds());
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, "file").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert!(
        !holds(),
        "replayed a directory mode after replacement by a file"
    );
    let (_, value) = with_active_store(store_for(root.path(), ""), || {
        eval_string(&format!(
            "value = str(host_path_mode({:?}))",
            path.to_str().unwrap()
        ))
    });
    assert_eq!(value.unwrap(), "488");
}

#[test]
fn host_file_read_returns_host_file_text() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("metadata.tsv");
    std::fs::write(&path, "version\t1\n").unwrap();
    let source = format!(
        "value = host_file_read({})",
        serde_json::to_string(path.to_str().unwrap()).unwrap()
    );

    let store = store_for(tmp.path(), "pkg");
    let (_, content) = with_active_store(store, || eval_string(&source).unwrap());
    assert_eq!(content, "version\t1\n");
}

#[test]
fn host_file_read_captures_only_utf8_errors_and_observes_raw_bytes() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("source");
    std::fs::write(&path, [0xff, b'a']).unwrap();
    let expression = format!("host_file_read({path:?}, capture_errors = True)");
    let (store, content) = with_active_store(store_for(tmp.path(), ""), || {
        eval_string(&format!(
            "read = {expression}\nvalue = str(read['value'] == None and bool(read['error']))"
        ))
    });
    assert_eq!(content.unwrap(), "True");
    let engine = AnalysisEngine::from_source("").unwrap();
    let holds = || {
        engine.observations_hold(
            tmp.path(),
            &store.observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown,
        )
    };
    assert!(holds());
    std::fs::write(&path, [0xff, b'b']).unwrap();
    assert!(
        !holds(),
        "changing undecodable bytes must invalidate replay"
    );
    let (_, error) = with_active_store(store_for(tmp.path(), ""), || {
        eval_string(&format!("value = host_file_read({path:?})"))
    });
    assert!(format!("{:#}", error.unwrap_err()).contains("not UTF-8"));
    std::fs::write(&path, "valid").unwrap();
    let (_, content) = with_active_store(store_for(tmp.path(), ""), || {
        eval_bool(&format!(
            "value = {expression} == {{'value': 'valid', 'error': None}}"
        ))
    });
    assert!(content.unwrap());
    std::fs::remove_file(&path).unwrap();
    let (_, error) = with_active_store(store_for(tmp.path(), ""), || {
        eval_string(&format!("value = str({expression})"))
    });
    assert!(error.is_err(), "I/O errors must remain fatal");
    assert!(eval_bool(&format!(
        "value = {expression} == {{'value': '', 'error': None}}"
    ))
    .unwrap());
}

#[test]
fn host_path_exists_recognizes_directories() {
    let tmp = TempDir::new().unwrap();
    let directory = tmp.path().join("checkout");
    std::fs::create_dir(&directory).unwrap();
    let source = format!(
        "value = host_path_exists({})",
        serde_json::to_string(directory.to_str().unwrap()).unwrap()
    );

    let store = store_for(tmp.path(), "pkg");
    let (_, exists) = with_active_store(store, || eval_bool(&source).unwrap());
    assert!(exists);
}

#[cfg(unix)]
#[test]
fn host_path_is_within_resolves_symbolic_links() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    let nested = workspace.path().join("nested");
    let external_link = workspace.path().join("external-link");
    std::fs::create_dir(&nested).unwrap();
    std::os::unix::fs::symlink(external.path(), &external_link).unwrap();

    for (path, expected) in [(&nested, true), (&external_link, false)] {
        let source = format!(
            "value = host_path_is_within({}, {})",
            serde_json::to_string(path.to_str().unwrap()).unwrap(),
            serde_json::to_string(workspace.path().to_str().unwrap()).unwrap(),
        );
        let store = store_for(workspace.path(), "pkg");
        let (_, within) = with_active_store(store, || eval_bool(&source).unwrap());
        assert_eq!(within, expected);
    }
}

#[cfg(unix)]
#[test]
fn host_path_canonicalize_uses_filesystem_order_and_revalidates_aliases() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    for branch in ["a", "b"] {
        std::fs::create_dir_all(external.path().join(branch).join("nested")).unwrap();
        std::fs::write(external.path().join(branch).join("manifest"), "same bytes").unwrap();
    }
    let link = workspace.path().join("alias");
    std::os::unix::fs::symlink(external.path().join("a/nested"), &link).unwrap();
    let path = link.join("../manifest");
    let source = format!(
        "value = host_path_canonicalize({:?})",
        path.to_str().unwrap()
    );
    let (store, value) =
        with_active_store(store_for(workspace.path(), ""), || eval_string(&source));
    assert_eq!(
        value.unwrap(),
        external
            .path()
            .join("a/manifest")
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
    );
    let observations = store.observations.clone();
    let engine = AnalysisEngine::from_source("").unwrap();
    assert!(engine.observations_hold(
        workspace.path(),
        &observations,
        CommandPolicy::Rerun,
        &UnchangedWorkspace::Unknown
    ));
    assert!(engine.observed_host_paths().contains(path.as_os_str()));
    let (_, same) = with_active_store(store_for(workspace.path(), ""), || {
        eval_string(&format!(
            "value = host_path_canonicalize({:?})",
            external.path().join("a/manifest").to_str().unwrap()
        ))
    });
    assert_eq!(
        same.unwrap(),
        external
            .path()
            .join("a/manifest")
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
    );
    let (_, directory) = with_active_store(store_for(workspace.path(), ""), || {
        eval_string(&format!(
            "value = host_path_canonicalize({:?})",
            link.join("..").to_str().unwrap()
        ))
    });
    assert_eq!(
        directory.unwrap(),
        external
            .path()
            .join("a")
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
    );
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(external.path().join("b/nested"), &link).unwrap();
    assert!(!engine.observations_hold(
        workspace.path(),
        &observations,
        CommandPolicy::Rerun,
        &UnchangedWorkspace::Unknown
    ));
    for invalid in [
        "relative",
        workspace.path().join("missing").to_str().unwrap(),
    ] {
        let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_string(&format!("value = host_path_canonicalize({invalid:?})"))
        });
        assert!(result.is_err());
    }
}

#[test]
fn host_file_read_rejects_files_above_the_analysis_limit() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("large.txt");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(16 * 1024 * 1024).unwrap();
    for expression in [
        format!("host_file_read({path:?})"),
        format!("host_file_read({path:?}, capture_errors = True)['value']"),
    ] {
        let (_, length) = with_active_store(store_for(tmp.path(), "pkg"), || {
            eval_string(&format!("value = str(len({expression}))"))
        });
        assert_eq!(length.unwrap(), "16777216");
    }
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    for capture in ["False", "True"] {
        let source = format!(
            "value = str(host_file_read({}, capture_errors = {capture}))",
            serde_json::to_string(path.to_str().unwrap()).unwrap()
        );
        let store = store_for(tmp.path(), "pkg");
        let (_, error) = with_active_store(store, || eval_string(&source).unwrap_err());
        assert!(format!("{error:#}").contains("exceeds the 16 mebibyte analysis limit"));
    }
}

#[cfg(unix)]
#[test]
fn host_file_read_bounds_streams_even_when_metadata_reports_zero_length() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("stream");
    assert!(std::process::Command::new("mkfifo")
        .args(["-m", "600"])
        .arg(&path)
        .status()
        .unwrap()
        .success());
    let writer_path = path.clone();
    let writer = std::thread::spawn(move || {
        use std::io::Read;
        let mut file = std::fs::File::create(writer_path).unwrap();
        let _ = std::io::copy(&mut std::io::repeat(b'x').take(17 * 1024 * 1024), &mut file);
    });
    let (_, result) = with_active_store(store_for(tmp.path(), ""), || {
        eval_string(&format!(
            "value = host_file_read({path:?}, capture_errors = True)['value']"
        ))
    });
    writer.join().unwrap();
    assert!(result.is_err(), "stream exceeded the host-file read budget");
}

#[test]
fn windows_host_which_candidates_skip_extensionless_names() {
    assert_eq!(
        which_candidate_names_for("tool", true, Some(".COM;.EXE;.CMD")),
        vec![
            "tool.COM".to_string(),
            "tool.com".to_string(),
            "tool.EXE".to_string(),
            "tool.exe".to_string(),
            "tool.CMD".to_string(),
            "tool.cmd".to_string(),
        ]
    );
}

#[test]
fn windows_host_which_candidates_keep_explicit_extensions() {
    assert_eq!(
        which_candidate_names_for("tool.exe", true, Some(".COM;.EXE;.CMD")),
        vec!["tool.exe".to_string()]
    );
}

#[test]
fn unix_host_which_candidates_keep_name_verbatim() {
    assert_eq!(
        which_candidate_names_for("tool", false, Some(".COM;.EXE;.CMD")),
        vec!["tool".to_string()]
    );
}

#[cfg(windows)]
#[test]
fn windows_host_which_candidates_use_live_pathext() {
    assert_eq!(
        which_candidate_names("tool"),
        which_candidate_names_for(
            "tool",
            true,
            std::env::var_os("PATHEXT")
                .map(|value| value.to_string_lossy().into_owned())
                .as_deref()
        )
    );
}

#[test]
fn run_action_records_declarations_when_analysis_is_active() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/ios/AppCore");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["tool", "-o", "output.bin"],
    inputs = ["pkg/Sources/main.src"],
    outputs = ["AppCore.a"],
    toolchain_identity = "id-1",
    identifier = "compile",
    display_name = "Compile main.src",
    source_files = ["pkg/Sources/main.src", "pkg/Sources/other.src", "pkg/Sources/main.src"],
)
"#)
        .unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    assert_eq!(store.actions[0].argv[0], "tool");
    assert_eq!(store.actions[0].outputs, vec!["AppCore.a".to_string()]);
    assert_eq!(store.actions[0].identifier.as_deref(), Some("compile"));
    assert_eq!(
        store.actions[0].display_name.as_deref(),
        Some("Compile main.src")
    );
    assert_eq!(
        store.actions[0].source_files,
        ["pkg/Sources/main.src", "pkg/Sources/other.src"]
    );
    assert_eq!(store.actions[0].inputs, ["pkg/Sources/main.src"]);
    assert!(store.actions[0].cacheable);
    assert_eq!(store.actions[0].success_exit_codes, vec![0]);
}

#[test]
fn action_presentation_is_optional_and_legacy_declarations_still_load() {
    let tmp = TempDir::new().unwrap();
    let (store, ()) = with_active_store(store_for(tmp.path(), "pkg"), || {
        run(r#"run_action(argv = ["tool"])
run_action(argv = ["tool"], source_files = None)
write_path("generated.txt", "content", display_name = "Generate configuration", source_files = ["config.toml"])
copy_path("a.txt", "b.txt", display_name = "Stage resource", source_files = ["a.txt"])
"#).unwrap();
    });
    assert_eq!(store.actions[0].display_name, None);
    assert!(store.actions[0].source_files.is_empty());
    assert!(store.actions[1].source_files.is_empty());
    assert_eq!(
        store.actions[2].display_name.as_deref(),
        Some("Generate configuration")
    );
    assert_eq!(store.actions[2].source_files, ["config.toml"]);
    assert_eq!(
        store.actions[3].display_name.as_deref(),
        Some("Stage resource")
    );
    assert_eq!(store.actions[3].source_files, ["a.txt"]);
    let legacy: super::DeclaredAction =
        serde_json::from_value(serde_json::json!({"outputs": []})).unwrap();
    assert_eq!(legacy.display_name, None);
    assert!(legacy.source_files.is_empty());
}

#[test]
fn bundled_source_links_are_repository_relative_and_exclude_generated_files() {
    for git_marker_is_file in [false, true] {
        let repo = TempDir::new().unwrap();
        if git_marker_is_file {
            std::fs::write(repo.path().join(".git"), "gitdir: unused").unwrap();
        } else {
            std::fs::create_dir(repo.path().join(".git")).unwrap();
        }
        let workspace = repo.path().join("projects/app");
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        std::fs::create_dir_all(workspace.join(".struo/out")).unwrap();
        std::fs::write(workspace.join("src/main.c"), "source").unwrap();
        std::fs::write(workspace.join(".struo/out/main.o"), "generated").unwrap();
        let source = format!(
            "{}\nrun_action(argv = [\"tool\"], source_files = _action_source_files([\"src/main.c\", \"./src/main.c\", \".struo/out/main.o\", \"missing.c\", \"src\", \"../outside.c\", \"/host/file\"]))",
            include_str!("../../prelude/common.star")
        );
        let (store, ()) = with_active_store(store_for(&workspace, ""), || run(&source).unwrap());
        assert_eq!(store.actions[0].source_files, ["projects/app/src/main.c"]);
        assert!(store.observations.entries().is_empty());
        assert!(store.host_cache.observed_paths().is_empty());
    }
}

#[test]
fn bundled_source_descriptors_reject_nested_lists() {
    let tmp = TempDir::new().unwrap();
    let source = format!(
        "{}\nrun_action(argv = [\"tool\"], source_files = _action_source_files([[\"src/main.c\"]]))",
        include_str!("../../prelude/common.star")
    );
    let (_, error) = with_active_store(store_for(tmp.path(), ""), || run(&source));
    assert!(error.unwrap_err().to_string().contains("source_files"));
}

#[test]
fn action_source_files_reject_unsafe_and_nonportable_paths() {
    for path in [
        "",
        "/tmp/secret",
        "../secret",
        "src/../../secret",
        "./src/a.c",
        "src//a.c",
        "C:/secret",
        "src\\a.c",
        "src/a\nc",
    ] {
        let source = format!(
            "run_action(argv = [\"tool\"], source_files = [{}])",
            serde_json::to_string(path).unwrap()
        );
        let error = run(&source).unwrap_err().to_string();
        assert!(
            error.contains("repository-relative file paths"),
            "{path:?}: {error}"
        );
    }
    let error = run("run_action(argv = [\"tool\"], source_files = [42])")
        .unwrap_err()
        .to_string();
    assert!(error.contains("source_files"));
}

#[test]
fn run_action_rejects_nonpositive_deadlines_and_retains_positive_values() {
    let tmp = TempDir::new().unwrap();
    for value in ["0", "-1"] {
        let (store, error) = with_active_store(store_for(tmp.path(), "p"), || {
            run(&format!(
                "run_action(argv = ['tool'], timeout_ms = {value})"
            ))
            .unwrap_err()
        });
        assert!(format!("{error:?}").contains("timeout_ms must be a positive integer"));
        assert!(store.actions.is_empty());
    }
    let (store, ()) = with_active_store(store_for(tmp.path(), "p"), || {
        run("run_action(argv = ['tool'], timeout_ms = 1)").unwrap();
    });
    assert_eq!(store.actions[0].timeout_ms, Some(1));
}

#[test]
fn run_action_records_success_exit_codes() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "quality/python");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["ruff", "check"],
    outputs = [".struo/out/quality/python/report.sarif"],
    success_exit_codes = [0, 1],
)
"#)
        .unwrap();
    });
    assert_eq!(store.actions[0].success_exit_codes, vec![0, 1]);
}

#[test]
fn run_action_rejects_empty_success_exit_codes() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "quality/python");
    let (_, error) = with_active_store(store, || {
        run(r#"run_action(argv = ["ruff"], success_exit_codes = [])"#).unwrap_err()
    });
    assert!(format!("{error:?}").contains("must contain at least one exit code"));
}

#[test]
fn run_action_can_mark_declarations_uncacheable() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/ios/App");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["open", ".struo/out/apps/ios/App/App.app"],
    outputs = [".struo/out/apps/ios/App/run/run.json"],
    cacheable = False,
)
"#)
        .unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    assert!(!store.actions[0].cacheable);
}

#[test]
fn run_action_can_inherit_parent_environment_only_when_unsandboxed() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/service");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["tool"],
    cacheable = False,
    inherit_parent_env = True,
)
"#)
        .unwrap();
    });
    assert!(store.actions[0].inherit_parent_env);

    let store = store_for(tmp.path(), "apps/service");
    let (store, ()) = with_active_store(store, || {
        run(r#"run_action(argv = ["tool"], inherit_parent_env = True, sandbox = "off")"#).unwrap();
    });
    assert!(store.actions[0].cacheable);
    assert!(store.actions[0].inherit_parent_env);

    let message = format!(
        "{:#}",
        run(
            r#"run_action(argv = ["tool"], cacheable = False, inherit_parent_env = True, sandbox = "inputs")"#
        )
        .unwrap_err()
    );
    assert!(
        message.contains("inherit_parent_env requires sandbox = \"off\""),
        "{message}"
    );
}

#[test]
fn run_action_records_sandbox_policy() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/ios/App");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["tool", "input"],
    inputs = ["apps/ios/App/input"],
    outputs = [".struo/out/apps/ios/App/output"],
    sandbox = "inputs",
)
"#)
        .unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    assert_eq!(store.actions[0].sandbox.as_deref(), Some("inputs"));
}

#[test]
fn run_action_records_copied_input_sandbox_policy() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "containers/service");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["tool", "input"],
    inputs = ["containers/service/input"],
    outputs = [".struo/out/containers/service/output"],
    sandbox = "copied-inputs",
)
"#)
        .unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    assert_eq!(store.actions[0].sandbox.as_deref(), Some("copied-inputs"));
}

#[test]
fn run_action_rejects_invalid_sandbox_policy() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/ios/App");
    let (_, err) = with_active_store(store, || {
        run(r#"run_action(argv = ["tool"], sandbox = "strict")"#).unwrap_err()
    });
    let message = format!("{err:?}");
    assert!(message.contains("expected `sandbox`"), "{message}");
}

#[test]
fn run_action_records_network_policy() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/ios/App");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["tool", "input"],
    inputs = ["apps/ios/App/input"],
    outputs = [".struo/out/apps/ios/App/output"],
    network = "deny",
)
"#)
        .unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    assert_eq!(store.actions[0].network.as_deref(), Some("deny"));
}

#[test]
fn run_action_defaults_network_to_unrestricted() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/ios/App");
    let (store, ()) = with_active_store(store, || {
        run(r#"run_action(argv = ["tool"])"#).unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    assert_eq!(store.actions[0].network, None);
}

#[test]
fn run_action_rejects_invalid_network_policy() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/ios/App");
    let (_, err) = with_active_store(store, || {
        run(r#"run_action(argv = ["tool"], network = "open")"#).unwrap_err()
    });
    let message = format!("{err:?}");
    assert!(message.contains("expected `network`"), "{message}");
}

#[test]
fn run_action_can_skip_prior_action_dependencies() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "tools/split");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["tool", "--emit", ".struo/out/tools/split/second.txt"],
    inputs = ["tools/split/input.txt"],
    outputs = [".struo/out/tools/split/second.txt"],
    depends_on_prior_actions = False,
)
"#)
        .unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    assert!(!store.actions[0].depends_on_prior_actions);
}

#[test]
fn declared_action_defaults_cacheable_when_omitted() {
    let action: DeclaredAction = serde_json::from_value(serde_json::json!({
        "argv": ["tool", "input.src"],
        "outputs": [".struo/out/App.o"]
    }))
    .unwrap();

    assert!(action.cacheable);
    assert!(!action.inherit_parent_env);
    assert!(action.depends_on_prior_actions);
    assert_eq!(
        serde_json::to_value(&action).unwrap(),
        serde_json::json!({
            "argv": ["tool", "input.src"],
            "outputs": [".struo/out/App.o"]
        })
    );
}

#[test]
fn declare_output_attaches_active_build_dir() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/ios/AppCore");
    let (store, ()) = with_active_store(store, || {
        run(r#"x = declare_output("AppCore.a")"#).unwrap();
    });
    assert_eq!(
        store.declared_outputs,
        vec![".struo/out/apps/ios/AppCore/AppCore.a".to_string()]
    );
}

#[test]
fn run_action_rejects_non_string_argv_entries() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (_, err) = with_active_store(store, || {
        run(r#"run_action(argv = [1, "tool"])"#).unwrap_err()
    });
    let message = format!("{err:?}");
    assert!(message.contains("strings or cmd_args values"), "{message}");
}

#[test]
fn run_action_flattens_cmd_args_with_arg_file() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = [
        "tool",
        cmd_args(
            args = ["--flag", "value with spaces"],
            use_arg_file = {
                "path": ".struo/out/p/args.txt",
                "format": "line-delimited",
                "arg_format": "@{}",
            },
        ),
    ],
    outputs = [".struo/out/p/out.bin"],
)
"#)
        .unwrap();
    });

    assert_eq!(store.actions.len(), 1);
    let action = &store.actions[0];
    assert_eq!(
        action.argv,
        vec!["tool".to_string(), "@.struo/out/p/args.txt".to_string()]
    );
    assert_eq!(action.arg_files.len(), 1);
    let arg_file = &action.arg_files[0];
    assert_eq!(arg_file.path, ".struo/out/p/args.txt");
    assert_eq!(arg_file.format, DeclaredArgFileFormat::LineDelimited);
    assert_eq!(
        arg_file.args,
        vec!["--flag".to_string(), "value with spaces".to_string()]
    );
}

#[test]
fn run_action_rejects_unknown_arg_file_format() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (_, err) = with_active_store(store, || {
        run(r#"
run_action(
    argv = [
        "tool",
        cmd_args(
            args = ["--flag", "value"],
            use_arg_file = {
                "path": ".struo/out/p/args.txt",
                "format": "custom",
                "arg_format": "@{}",
            },
        ),
    ],
    outputs = [".struo/out/p/out.bin"],
)
"#)
        .unwrap_err()
    });

    let message = format!("{err:?}");
    assert!(
        message.contains("expected `cmd_args.use_arg_file.format` to be `line-delimited`"),
        "{message}"
    );
}

#[test]
fn run_action_rejects_line_delimited_arg_file_newlines() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (_, err) = with_active_store(store, || {
        run(r#"
run_action(
    argv = [
        cmd_args(
            args = ["--flag", "value\n--other"],
            use_arg_file = {"path": ".struo/out/p/args.txt"},
        ),
    ],
)
"#)
        .unwrap_err()
    });
    let message = format!("{err:?}");
    assert!(
        message.contains("contains an argument with a newline"),
        "{message}"
    );
}

#[cfg(unix)]
#[test]
fn host_command_cache_reuses_identical_argv_results() {
    let tmp = TempDir::new().unwrap();
    let counter = tmp.path().join("counter");
    let cache = HostCache::default();
    let argv = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "printf x >> \"$1\"; printf done".to_string(),
        "sh".to_string(),
        counter.display().to_string(),
    ];

    let env = BTreeMap::new();
    assert_eq!(cache.command(&argv, &env, None, false).unwrap(), "done");
    assert_eq!(cache.command(&argv, &env, None, false).unwrap(), "done");

    assert_eq!(std::fs::read_to_string(counter).unwrap(), "x");
}

#[cfg(unix)]
#[test]
fn host_command_rejects_output_above_the_analysis_limit() {
    let cache = HostCache::default();
    let argv = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "dd if=/dev/zero bs=1048576 count=17 2>/dev/null".to_string(),
    ];

    let error = cache
        .command(&argv, &BTreeMap::new(), None, false)
        .unwrap_err();

    // Starlark diagnostics render the plain message, so the cause must be in it.
    assert!(error
        .to_string()
        .contains("exceeds the 16 mebibyte analysis limit"));
}

#[cfg(unix)]
#[test]
fn tool_version_commands_can_seed_a_later_analysis_engine() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let tool = tmp.path().join("demo-tool");
    std::fs::write(&tool, "#!/bin/sh\nprintf 'demo 1.0'\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let paths = BTreeMap::from([("demo".to_string(), tool.display().to_string())]);
    let argv = vec!["demo".to_string(), "--version".to_string()];
    let env = BTreeMap::new();
    let first = HostCache::with_tool_cache(
        paths.clone(),
        vec![CachedToolCommand {
            argv: vec!["demo".to_string(), "discover".to_string()],
            env: BTreeMap::new(),
            cwd: None,
            merge_stderr: false,
            output: "discovery output".repeat(100_000),
        }],
    );

    assert_eq!(first.command(&argv, &env, None, false).unwrap(), "demo 1.0");
    let commands = first.cacheable_tool_commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].argv, argv);
    assert_eq!(commands[0].output, "demo 1.0");

    let seeded = HostCache::with_tool_cache(paths, commands);
    assert_eq!(
        seeded.command(&argv, &env, None, false).unwrap(),
        "demo 1.0"
    );
}

#[cfg(unix)]
#[test]
fn installing_tool_cache_retains_only_compatible_invocation_commands() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let counter = tmp.path().join("counter");
    let tool = tmp.path().join("first");
    let other = tmp.path().join("second");
    for (path, value) in [(&tool, "first"), (&other, "second")] {
        std::fs::write(
            path,
            format!(
                "#!/bin/sh\nprintf x >> '{}'; printf {value}\n",
                counter.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let source = r#"
def _impl(ctx):
    return {"value": host_command(["demo", "discover"])}
custom = {"_struo_target_kind": True, "kind": "custom", "impl": _impl}
"#;
    let paths = BTreeMap::from([("demo".to_string(), tool.display().to_string())]);
    let analyze = |engine: &AnalysisEngine| {
        engine
            .analyze_target(&target("custom"), tmp.path(), &[])
            .unwrap()
            .provider
    };
    let engine = AnalysisEngine::from_source(source)
        .unwrap()
        .with_tool_paths(paths.clone());
    assert_eq!(analyze(&engine), serde_json::json!({"value": "first"}));
    let engine = engine.with_tool_cache(paths.clone(), vec![]);
    assert_eq!(analyze(&engine), serde_json::json!({"value": "first"}));
    let engine = engine.with_tool_paths(paths.clone());
    assert_eq!(analyze(&engine), serde_json::json!({"value": "first"}));
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "x");

    let engine = engine.with_tool_cache(
        paths.clone(),
        vec![CachedToolCommand {
            argv: vec!["demo".into(), "discover".into()],
            env: BTreeMap::new(),
            cwd: None,
            merge_stderr: false,
            output: "authoritative".into(),
        }],
    );
    assert_eq!(
        analyze(&engine),
        serde_json::json!({"value": "authoritative"})
    );
    let engine = engine.with_tool_paths(BTreeMap::from([(
        "demo".into(),
        other.display().to_string(),
    )]));
    assert_eq!(analyze(&engine), serde_json::json!({"value": "second"}));
    let fresh = AnalysisEngine::from_source(source)
        .unwrap()
        .with_tool_paths(paths);
    assert_eq!(analyze(&fresh), serde_json::json!({"value": "first"}));
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "xxx");
}

#[cfg(unix)]
#[test]
fn resolver_commands_are_shared_with_analysis_but_not_fresh_engines() {
    use sha2::{Digest as _, Sha256};
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let counter = tmp.path().join("counter");
    let input = tmp.path().join("input");
    std::fs::write(&input, "before metadata").unwrap();
    let tool = tmp.path().join("probe");
    let other = tmp.path().join("other");
    for (path, value) in [(&tool, "first"), (&other, "second")] {
        std::fs::write(
            path,
            format!(
                "#!/bin/sh\nprintf x >> '{}'; printf {value}\n",
                counter.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"load("local.star", "custom")

modules(
    paths = ["local.star"],
)

custom(
    name = "root",
)
"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("local.star"),
        format!(
            r#"
def _resolve(ctx):
    host_command([{tool:?}])
    host_file_sha256({input:?})
    return {{"targets": []}}
def _impl(ctx):
    return {{"value": host_command([{tool:?}]), "input": host_file_sha256({input:?})}}
custom = target_kind(resolver = _resolve, impl = _impl)
"#,
            tool = tool.display().to_string(),
            input = input.display().to_string(),
        ),
    )
    .unwrap();
    let engine = AnalysisEngine::for_workspace(tmp.path()).unwrap();
    let graph = engine.load_graph_workspace(tmp.path()).unwrap();
    std::fs::write(&input, "after metadata").unwrap();
    let digest = hex::encode(Sha256::digest(b"after metadata"));
    let analyze = |engine: &AnalysisEngine| {
        engine
            .analyze_target(&graph[0], tmp.path(), &[])
            .unwrap()
            .provider
    };
    assert_eq!(
        analyze(&engine),
        serde_json::json!({"value": "first", "input": digest})
    );
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "x");

    let engine = engine.with_tool_cache(BTreeMap::new(), vec![]);
    let engine = engine.with_tool_paths(BTreeMap::from([(
        tool.display().to_string(),
        other.display().to_string(),
    )]));
    let mut loading = crate::LoadingInputs::default();
    let targets = crate::load_workspace_with_configuration_recorded(
        tmp.path(),
        &crate::BuildConfiguration::default(),
        &mut loading,
    )
    .unwrap();
    let engine = engine.with_loading_inputs(Some(loading));
    let (_, record) = engine
        .load_graph_workspace_from_targets_recorded(tmp.path(), targets)
        .unwrap();
    assert!(!record.observations.entries().is_empty());
    record.loading.unwrap().validate_current().unwrap();
    assert_eq!(
        analyze(&engine),
        serde_json::json!({"value": "second", "input": digest})
    );
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "xx");

    let fresh = AnalysisEngine::for_workspace(tmp.path()).unwrap();
    assert_eq!(
        analyze(&fresh),
        serde_json::json!({"value": "first", "input": digest})
    );
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "xxx");
}

/// `merge_stderr` folds stderr into the returned output so version probes
/// for tools that print to stderr (kotlinc, older javac) need no host
/// shell `2>&1`. The merged and unmerged results occupy distinct cache
/// slots.
#[cfg(unix)]
#[test]
fn host_command_can_merge_stderr() {
    let cache = HostCache::default();
    let argv = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "printf on-stdout; printf on-stderr >&2".to_string(),
    ];
    let env = BTreeMap::new();

    let stdout_only = cache.command(&argv, &env, None, false).unwrap();
    assert_eq!(stdout_only, "on-stdout");

    let merged = cache.command(&argv, &env, None, true).unwrap();
    assert!(merged.contains("on-stdout"), "{merged:?}");
    assert!(merged.contains("on-stderr"), "{merged:?}");
}

/// With `check` false a failing command still returns its output, and the
/// checked and unchecked answers never share a cache slot.
#[cfg(unix)]
#[test]
fn host_command_can_tolerate_a_failing_exit_status() {
    let cache = HostCache::default();
    let argv = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "printf partial; exit 3".to_string(),
    ];
    let env = BTreeMap::new();

    assert!(cache.command(&argv, &env, None, false).is_err());
    let tolerated = cache
        .command_checked(
            &argv,
            &env,
            None,
            false,
            false,
            super::store::HOST_COMMAND_OUTPUT_LIMIT,
        )
        .unwrap();
    assert_eq!(tolerated, "partial");
    assert!(cache.command(&argv, &env, None, false).is_err());
}

/// A caller can raise the per-stream bound when a command's answer is
/// inherently larger than the default discovery limit. A later caller that
/// keeps the default must not inherit the larger answer through the cache.
#[cfg(unix)]
#[test]
fn host_command_can_raise_the_output_limit() {
    let cache = HostCache::default();
    let argv = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "dd if=/dev/zero bs=1048576 count=17 2>/dev/null".to_string(),
    ];
    let env = BTreeMap::new();

    let output = cache
        .command_checked(&argv, &env, None, false, true, 32 * 1024 * 1024)
        .unwrap();
    assert_eq!(output.len(), 17 * 1024 * 1024);
    assert!(cache.command(&argv, &env, None, false).is_err());
}

#[cfg(unix)]
#[test]
fn host_command_cache_enforces_the_stderr_limit_for_each_caller() {
    let cache = HostCache::default();
    let argv = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "printf done; printf 123456789 >&2".to_string(),
    ];
    let env = BTreeMap::new();

    assert_eq!(
        cache
            .command_checked(&argv, &env, None, false, true, 16)
            .unwrap(),
        "done"
    );
    assert!(cache
        .command_checked(&argv, &env, None, false, true, 8)
        .is_err());
}

#[cfg(unix)]
#[test]
fn host_command_replays_private_files_and_validates_recorded_paths() {
    let workspace = TempDir::new().unwrap();
    let source = r#"
argv = ["/bin/sh", "-c", 'cat "$INPUT"; : > "$MARKER"']
env = {"INPUT": "{{struo.command_files}}/input", "MARKER": "ran"}
first = host_command(argv, env = env, cwd = workspace_root(), files = {"input": "first"})
second = host_command(argv, env = env, cwd = workspace_root(), files = {"input": "second"})
value = first + ":" + second
"#;
    let (store, output) = with_active_store(store_for(workspace.path(), ""), || {
        eval_string(source).unwrap()
    });
    assert_eq!(output, "first:second");
    let mut saved = serde_json::to_value(&store.observations).unwrap();
    let holds = |saved| {
        AnalysisEngine::from_source("").unwrap().observations_hold(
            workspace.path(),
            &serde_json::from_value(saved).unwrap(),
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown,
        )
    };
    assert!(holds(saved.clone()));
    let marker = workspace.path().join("ran");
    std::fs::remove_file(&marker).unwrap();
    let entries = saved["entries"].as_array_mut().unwrap();
    entries.retain(|entry| entry.get("files").is_some());
    assert_eq!(entries.len(), 2);
    for entry in entries {
        entry["files"]["../outside"] = serde_json::json!("bad");
    }
    assert!(!holds(saved));
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn tool_command_cache_does_not_persist_answers_with_custom_output_limits() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let tool = tmp.path().join("demo-tool");
    std::fs::write(&tool, "#!/bin/sh\nprintf done; printf 123456789 >&2\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cache = HostCache::with_tool_paths(BTreeMap::from([(
        "demo".to_string(),
        tool.display().to_string(),
    )]));
    let argv = vec!["demo".to_string(), "--version".to_string()];

    assert_eq!(
        cache
            .command_checked(&argv, &BTreeMap::new(), None, false, true, 16)
            .unwrap(),
        "done"
    );
    assert!(cache.cacheable_tool_commands().is_empty());
}

/// Two calls with the same argv but different `env` must spawn the
/// process twice, with no shared cache slot. This keeps host
/// discovery probes partitioned by their environment overrides.
#[cfg(unix)]
#[test]
fn host_command_cache_keys_on_env() {
    let tmp = TempDir::new().unwrap();
    let counter = tmp.path().join("counter");
    let cache = HostCache::default();
    let argv = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "printf x >> \"$1\"; printf \"$STRUO_TEST_PIN\"".to_string(),
        "sh".to_string(),
        counter.display().to_string(),
    ];
    let mut env_a = BTreeMap::new();
    env_a.insert("STRUO_TEST_PIN".to_string(), "a".to_string());
    let mut env_b = BTreeMap::new();
    env_b.insert("STRUO_TEST_PIN".to_string(), "b".to_string());

    // Distinct env values land in distinct cache slots and the
    // process is re-spawned for each, so the script's stdout
    // reflects each env's pin value.
    assert_eq!(cache.command(&argv, &env_a, None, false).unwrap(), "a");
    assert_eq!(cache.command(&argv, &env_b, None, false).unwrap(), "b");
    // Repeat the first call: the env_a slot is now warm and
    // reuses the cached stdout without spawning the process.
    assert_eq!(cache.command(&argv, &env_a, None, false).unwrap(), "a");

    // Counter increments once per spawn: env_a (cold), env_b
    // (cold), env_a (warm, no spawn) -> two ticks total.
    assert_eq!(std::fs::read_to_string(counter).unwrap(), "xx");
}

#[cfg(unix)]
#[test]
fn host_command_cache_keys_on_working_directory() {
    let first = TempDir::new().unwrap();
    let second = TempDir::new().unwrap();
    let cache = HostCache::default();
    let argv = vec!["/bin/pwd".to_string()];
    let env = BTreeMap::new();

    let first_output = cache
        .command(&argv, &env, Some(first.path()), false)
        .unwrap();
    let second_output = cache
        .command(&argv, &env, Some(second.path()), false)
        .unwrap();

    assert_eq!(
        first_output.trim(),
        first.path().canonicalize().unwrap().to_string_lossy()
    );
    assert_eq!(
        second_output.trim(),
        second.path().canonicalize().unwrap().to_string_lossy()
    );
}

#[test]
fn host_command_rejects_a_relative_working_directory() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "pkg");
    let (_, result) = with_active_store(store, || {
        run(r#"host_command(["unused"], cwd = "relative")"#)
    });

    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("host_command cwd must be absolute"),
        "{error}"
    );
}

#[test]
fn write_path_records_text_operation() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "apps/ios/Mixed");
    let (store, ()) = with_active_store(store, || {
        run(r#"write_path(".struo/out/apps/ios/Mixed/module.modulemap", "module Mixed { export * }\n")"#).unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    let action = &store.actions[0];
    assert_eq!(
        action.outputs,
        vec![".struo/out/apps/ios/Mixed/module.modulemap".to_string()]
    );
    assert!(action.argv.is_empty());
    assert!(!action.depends_on_prior_actions);
    assert_eq!(
        action.operation,
        Some(DeclaredActionOperation::WriteFile {
            path: ".struo/out/apps/ios/Mixed/module.modulemap".to_string(),
            bytes: b"module Mixed { export * }\n".to_vec(),
        })
    );
}

#[test]
fn write_path_records_byte_operation() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"write_path(".struo/out/p/blob.bin", [0, 1, 2, 254, 255])"#).unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    let action = &store.actions[0];
    assert_eq!(action.outputs, vec![".struo/out/p/blob.bin".to_string()]);
    assert!(action.argv.is_empty());
    assert_eq!(
        action.operation,
        Some(DeclaredActionOperation::WriteFile {
            path: ".struo/out/p/blob.bin".to_string(),
            bytes: vec![0, 1, 2, 254, 255],
        })
    );
}

#[test]
fn link_path_records_an_uncached_portable_operation() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(
            r#"link_path(".struo/out/deps/node_modules", ".struo/out/app/node_modules", identifier = "link-dependencies")"#,
        )
        .unwrap();
    });

    assert_eq!(store.actions.len(), 1);
    let action = &store.actions[0];
    assert_eq!(
        action.operation,
        Some(DeclaredActionOperation::LinkPath {
            source: ".struo/out/deps/node_modules".to_string(),
            destination: ".struo/out/app/node_modules".to_string(),
        })
    );
    assert_eq!(
        action.outputs,
        vec![".struo/out/app/node_modules".to_string()]
    );
    assert_eq!(action.identifier.as_deref(), Some("link-dependencies"));
    assert_eq!(
        action.inputs,
        vec![".struo/out/deps/node_modules".to_string()]
    );
    assert!(!action.cacheable);
}

#[test]
fn file_action_globals_record_portable_operations() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(
            r#"
copy_path("src/a.txt", ".struo/out/p/a.txt", inputs = ["src/a.txt"], identifier = "copy-a")
copy_path(["src/res", "src/assets"], ".struo/out/p/staged", kind = "tree", inputs = ["src/res/v.txt", "src/assets/a.txt"])
prepare_path(".struo/out/p/staged", kind = "remove", identifier = "clean-staged")
prepare_path(".struo/out/p/staged", kind = "directory")
write_tree_digest(".struo/out/p/staged", ".struo/out/p/staged.sha256", include_suffixes = [".txt"])
"#,
        )
        .unwrap();
    });

    assert_eq!(store.actions.len(), 5);
    assert!(store
        .actions
        .iter()
        .all(|action| !action.depends_on_prior_actions));
    assert_eq!(
        store.actions[0].operation,
        Some(DeclaredActionOperation::CopyPath {
            sources: vec!["src/a.txt".to_string()],
            destination: ".struo/out/p/a.txt".to_string(),
            mode: DeclaredCopyPathMode::File,
        })
    );
    assert_eq!(store.actions[0].identifier.as_deref(), Some("copy-a"));
    assert_eq!(store.actions[0].inputs, vec!["src/a.txt".to_string()]);
    assert_eq!(
        store.actions[1].operation,
        Some(DeclaredActionOperation::CopyPath {
            sources: vec!["src/res".to_string(), "src/assets".to_string()],
            destination: ".struo/out/p/staged".to_string(),
            mode: DeclaredCopyPathMode::Tree,
        })
    );
    assert_eq!(
        store.actions[1].inputs,
        vec![
            "src/assets".to_string(),
            "src/assets/a.txt".to_string(),
            "src/res".to_string(),
            "src/res/v.txt".to_string(),
        ]
    );
    assert_eq!(
        store.actions[2].operation,
        Some(DeclaredActionOperation::PreparePath {
            path: ".struo/out/p/staged".to_string(),
            mode: DeclaredPreparePathMode::Remove,
        })
    );
    assert!(!store.actions[2].cacheable);
    assert_eq!(
        store.actions[3].operation,
        Some(DeclaredActionOperation::PreparePath {
            path: ".struo/out/p/staged".to_string(),
            mode: DeclaredPreparePathMode::Directory,
        })
    );
    assert!(!store.actions[3].cacheable);
    assert_eq!(
        store.actions[4].operation,
        Some(DeclaredActionOperation::WriteTreeDigest {
            root: ".struo/out/p/staged".to_string(),
            output: ".struo/out/p/staged.sha256".to_string(),
            include_suffixes: vec![".txt".to_string()],
        })
    );
    assert_eq!(
        store.actions[4].inputs,
        vec![".struo/out/p/staged".to_string()]
    );
}

#[test]
fn copy_path_files_declares_each_copied_file_as_an_output() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"
copy_path(["p/priv/a.txt", "p/priv/static/b.css"], ".struo/out/p/priv", kind = "files", strip_prefix = "p/priv")
"#)
        .unwrap();
    });

    let action = &store.actions[0];
    assert_eq!(
        action.operation,
        Some(DeclaredActionOperation::CopyPath {
            sources: vec![
                "p/priv/a.txt".to_string(),
                "p/priv/static/b.css".to_string()
            ],
            destination: ".struo/out/p/priv".to_string(),
            mode: DeclaredCopyPathMode::Files {
                strip_prefix: "p/priv".to_string(),
            },
        })
    );
    assert_eq!(
        action.outputs,
        vec![
            ".struo/out/p/priv/a.txt".to_string(),
            ".struo/out/p/priv/static/b.css".to_string(),
        ]
    );

    let store = store_for(tmp.path(), "p");
    let (_, error) = with_active_store(store, || {
        run(r#"copy_path(["p/other/a.txt"], ".struo/out/p/priv", kind = "files", strip_prefix = "p/priv")"#)
            .unwrap_err()
            .to_string()
    });
    assert!(error.contains("not inside strip_prefix"), "{error}");
}

#[test]
fn copy_path_declares_a_repeated_copy_once() {
    let tmp = TempDir::new().unwrap();
    let (store, ()) = with_active_store(store_for(tmp.path(), "p"), || {
        run(r#"
copy_path("p/a.rs", ".struo/out/p/srcs/p/a.rs")
copy_path("p/a.rs", ".struo/out/p/srcs/p/a.rs")
copy_path("p/b.rs", ".struo/out/p/srcs/p/a.rs")
"#)
        .unwrap();
    });
    let sources = store
        .actions
        .iter()
        .map(|action| match &action.operation {
            Some(DeclaredActionOperation::CopyPath { sources, .. }) => sources.join(","),
            other => panic!("unexpected operation {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(sources, ["p/a.rs", "p/b.rs"]);
}

#[test]
fn write_archive_records_entries_inputs_and_digest_output() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"
write_archive(
    [
        {
            "kind": "directory",
            "path": "etc",
            "mode": 493,
            "owner_id": 7,
            "group_id": 8,
            "mtime": 9,
        },
        {
            "kind": "file",
            "source": "src/app.conf",
            "path": "etc/app.conf",
            "mode": 420,
            "owner_id": 7,
            "group_id": 8,
            "mtime": 9,
        },
    ],
    ".struo/out/p/layer.tar",
    sha256_output = ".struo/out/p/layer.tar.sha256",
    identifier = "write-layer",
)
"#)
        .unwrap();
    });

    assert_eq!(store.actions.len(), 1);
    let action = &store.actions[0];
    assert_eq!(action.inputs, vec!["src/app.conf".to_string()]);
    assert_eq!(
        action.outputs,
        vec![
            ".struo/out/p/layer.tar".to_string(),
            ".struo/out/p/layer.tar.sha256".to_string(),
        ]
    );
    assert_eq!(action.identifier.as_deref(), Some("write-layer"));
    assert!(!action.depends_on_prior_actions);
    assert_eq!(
        action.operation,
        Some(DeclaredActionOperation::WriteArchive {
            entries: vec![
                DeclaredArchiveEntry {
                    kind: DeclaredArchiveEntryKind::Directory,
                    source: None,
                    path: "etc".to_string(),
                    target: None,
                    mode: 493,
                    directory_mode: 493,
                    owner_id: 7,
                    group_id: 8,
                    mtime: 9,
                },
                DeclaredArchiveEntry {
                    kind: DeclaredArchiveEntryKind::File,
                    source: Some("src/app.conf".to_string()),
                    path: "etc/app.conf".to_string(),
                    target: None,
                    mode: 420,
                    directory_mode: 493,
                    owner_id: 7,
                    group_id: 8,
                    mtime: 9,
                },
            ],
            output: ".struo/out/p/layer.tar".to_string(),
            sha256_output: Some(".struo/out/p/layer.tar.sha256".to_string()),
            uncompressed_sha256_output: None,
            format: DeclaredArchiveFormat::Tar,
        })
    );
}

#[test]
fn write_archive_declares_compressed_archives_and_symlinks() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"write_archive(
    [
        {"kind": "file", "source": "src/app", "path": "usr/bin/app", "mode": 493},
        {"kind": "symlink", "path": "usr/bin/tool", "target": "/usr/bin/app"},
    ],
    ".struo/out/p/layer.tar.gz",
    sha256_output = ".struo/out/p/layer.gz.sha256",
    uncompressed_sha256_output = ".struo/out/p/layer.tar.sha256",
    format = "tar.gz",
)"#)
        .unwrap();
    });
    let action = &store.actions[0];
    assert_eq!(action.inputs, vec!["src/app".to_string()]);
    assert_eq!(
        action.outputs,
        vec![
            ".struo/out/p/layer.tar.gz".to_string(),
            ".struo/out/p/layer.gz.sha256".to_string(),
            ".struo/out/p/layer.tar.sha256".to_string(),
        ]
    );
    let Some(DeclaredActionOperation::WriteArchive {
        entries,
        format,
        uncompressed_sha256_output,
        ..
    }) = &action.operation
    else {
        panic!("expected an archive action");
    };
    assert_eq!(*format, DeclaredArchiveFormat::TarGz);
    assert_eq!(
        uncompressed_sha256_output.as_deref(),
        Some(".struo/out/p/layer.tar.sha256")
    );
    assert_eq!(entries[1].kind, DeclaredArchiveEntryKind::Symlink);
    assert_eq!(entries[1].target.as_deref(), Some("/usr/bin/app"));
}

#[test]
fn write_archive_rejects_inconsistent_symlinks_and_digests() {
    for (script, message) in [
        (
            r#"write_archive([{"kind": "symlink", "path": "a"}], "out.tar")"#,
            "target",
        ),
        (
            r#"write_archive([{"kind": "file", "source": "s", "path": "a", "target": "b"}], "out.tar")"#,
            "target",
        ),
        (
            r#"write_archive([], "out.tar", uncompressed_sha256_output = "d")"#,
            "tar.gz",
        ),
        (
            r#"write_archive([], "out.zip", format = "zip", uncompressed_sha256_output = "d")"#,
            "tar.gz",
        ),
        (r#"write_archive([], "out.rar", format = "rar")"#, "zip"),
    ] {
        let tmp = TempDir::new().unwrap();
        let store = store_for(tmp.path(), "p");
        let (_, result) = with_active_store(store, || run(script));
        let error = result.unwrap_err().to_string();
        assert!(error.contains(message), "{script}: {error}");
    }
}

#[test]
fn materialize_host_file_records_a_content_addressed_operation() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("toolchain.bin");
    std::fs::write(&source, b"toolchain").unwrap();
    let store = store_for(tmp.path(), "p");
    let source_literal = serde_json::to_string(source.to_str().unwrap()).unwrap();
    let script = format!("materialize_host_file({source_literal}, \".struo/out/p/toolchain.bin\")");
    let (store, ()) = with_active_store(store, || run(&script).unwrap());

    assert_eq!(store.actions.len(), 1);
    assert!(!store.actions[0].depends_on_prior_actions);
    assert_eq!(
        store.actions[0].operation,
        Some(DeclaredActionOperation::MaterializeHostFile {
            source: source.to_string_lossy().into_owned(),
            source_sha256: "0db3de82a739e43a2b560d166d037c3c0061601bb194866eb79b2c87045d00f2"
                .to_string(),
            source_mode: Some(struo_host_tree::host_file_mode(
                &std::fs::metadata(&source).unwrap()
            )),
            destination: ".struo/out/p/toolchain.bin".to_string(),
        })
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let engine = AnalysisEngine::new().unwrap();
        assert!(engine.observations_hold(
            tmp.path(),
            &store.observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown
        ));
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!engine.observations_hold(
            tmp.path(),
            &store.observations,
            CommandPolicy::Rerun,
            &UnchangedWorkspace::Unknown
        ));
    }
}

#[test]
fn download_and_extract_records_a_checksum_pinned_operation() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"download_and_extract(
    "https://downloads.example.test/Vendor.zip",
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    ".struo/out/p/archive",
    authorization_env = "VENDOR_AUTHORIZATION",
    identifier = "vendor-artifact",
)"#)
        .unwrap();
    });

    assert_eq!(store.actions.len(), 1);
    let action = &store.actions[0];
    assert_eq!(action.inputs, Vec::<String>::new());
    assert_eq!(action.outputs, vec![".struo/out/p/archive".to_string()]);
    assert_eq!(action.identifier.as_deref(), Some("vendor-artifact"));
    assert!(!action.depends_on_prior_actions);
    assert_eq!(
        action.operation,
        Some(DeclaredActionOperation::Download {
            urls: vec!["https://downloads.example.test/Vendor.zip".to_string()],
            integrity: struo_foundation::Integrity::new(
                "sha256",
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            )
            .unwrap(),
            extract: Some(struo_foundation::ExtractFormat::Zip),
            strip_components: 0,
            executables: Vec::new(),
            request_headers: BTreeMap::new(),
            destination: ".struo/out/p/archive".to_string(),
            authorization_env: Some("VENDOR_AUTHORIZATION".to_string()),
        })
    );
}

#[test]
fn download_records_mirrors_and_an_sri_pin() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"download(
    urls = ["file:///cache/left-pad-1.3.0.tgz", "https://registry.example.test/left-pad.tgz"],
    destination = ".struo/out/p/left-pad",
    integrity = "sha1-qUqP5cyxm6YcTAhz05Hph5gvu9M=",
    extract = "tar.gz",
    strip_components = 1,
)"#)
        .unwrap();
    });
    let action = &store.actions[0];
    assert_eq!(action.outputs, vec![".struo/out/p/left-pad".to_string()]);
    assert!(!action.depends_on_prior_actions);
    assert_eq!(
        action.operation,
        Some(DeclaredActionOperation::Download {
            urls: vec![
                "file:///cache/left-pad-1.3.0.tgz".to_string(),
                "https://registry.example.test/left-pad.tgz".to_string(),
            ],
            integrity: struo_foundation::Integrity::new(
                "sha1",
                "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3"
            )
            .unwrap(),
            extract: Some(struo_foundation::ExtractFormat::TarGz),
            strip_components: 1,
            executables: Vec::new(),
            request_headers: BTreeMap::new(),
            destination: ".struo/out/p/left-pad".to_string(),
            authorization_env: None,
        })
    );
}

#[test]
fn download_rejects_ambiguous_pins_and_unknown_formats() {
    let tmp = TempDir::new().unwrap();
    for script in [
        r#"download(urls = ["https://x.test/a"], destination = "a", integrity = {"sha256": "ab" * 32, "sha1": "ab" * 20})"#,
        r#"download(urls = ["https://x.test/a"], destination = "a", integrity = {"md5": "ab" * 16})"#,
        r#"download(urls = ["https://x.test/a"], destination = "a", integrity = {"sha256": "ab" * 32}, extract = "rar")"#,
        r#"download(urls = ["https://x.test/a"], destination = "a", integrity = {"sha256": "ab" * 32}, strip_components = 1)"#,
        r#"download(urls = [], destination = "a", integrity = {"sha256": "ab" * 32})"#,
    ] {
        let store = store_for(tmp.path(), "p");
        let (_, result) = with_active_store(store, || run(script));
        assert!(result.is_err(), "accepted {script}");
    }
}

#[test]
fn materialize_host_tree_records_a_content_addressed_operation() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("toolchain");
    std::fs::create_dir_all(source.join("bin")).unwrap();
    std::fs::write(source.join("bin/tool"), b"toolchain").unwrap();
    let store = store_for(tmp.path(), "p");
    let source_literal = serde_json::to_string(source.to_str().unwrap()).unwrap();
    let script = format!("materialize_host_tree({source_literal}, \".struo/out/p/toolchain\")");
    let (store, ()) = with_active_store(store, || run(&script).unwrap());

    assert_eq!(store.actions.len(), 1);
    assert!(!store.actions[0].depends_on_prior_actions);
    assert!(matches!(
        store.actions[0].operation,
        Some(DeclaredActionOperation::MaterializeHostTree {
            ref source_sha256,
            ref destination,
            ..
        }) if source_sha256.len() == 64 && destination == ".struo/out/p/toolchain"
    ));
}

#[test]
fn run_action_records_command_setup_paths() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["tool"],
    outputs = [".struo/out/p/generated"],
    clean_paths = [".struo/out/p/generated", ".struo/tmp/p/home"],
    create_dirs = [".struo/out/p/generated", ".struo/tmp/p/home"],
)
"#)
        .unwrap();
    });

    assert_eq!(store.actions.len(), 1);
    let action = &store.actions[0];
    assert_eq!(
        action.clean_paths,
        vec![
            ".struo/out/p/generated".to_string(),
            ".struo/tmp/p/home".to_string(),
        ]
    );
    assert_eq!(
        action.create_dirs,
        vec![
            ".struo/out/p/generated".to_string(),
            ".struo/tmp/p/home".to_string(),
        ]
    );
}

#[test]
fn run_action_records_cwd() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"
run_action(
    argv = ["tool"],
    outputs = [".struo/out/p/generated"],
    cwd = "p",
)
"#)
        .unwrap();
    });

    assert_eq!(store.actions.len(), 1);
    assert_eq!(store.actions[0].cwd, Some("p".to_string()));
}

#[test]
fn run_action_defaults_cwd_to_none() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (store, ()) = with_active_store(store, || {
        run(r#"run_action(argv = ["tool"], outputs = [".struo/out/p/generated"])"#).unwrap();
    });

    assert_eq!(store.actions.len(), 1);
    assert_eq!(store.actions[0].cwd, None);
}

#[test]
fn write_bytes_rejects_out_of_range_integers() {
    let tmp = TempDir::new().unwrap();
    let store = store_for(tmp.path(), "p");
    let (_, err) = with_active_store(store, || {
        run(r#"write_path(".struo/out/p/blob.bin", [256])"#).unwrap_err()
    });
    let message = format!("{err:?}");
    assert!(message.contains("0..=255"), "{message}");
}

#[test]
fn glob_matches_preserves_expansion_separator_case_and_dot_rules() {
    for (pattern, path, expected) in [
        ("*.exs", "mix.exs", "True"),
        ("*.exs", "tools/helper.exs", "False"),
        ("apps/*/config/*.exs", "apps/foo/config/dev.exs", "True"),
        (
            "apps/*/config/*.exs",
            "apps/foo/vendor/current/dev.exs",
            "False",
        ),
        (
            "apps/**/config/*.exs",
            "apps/foo/nested/config/dev.exs",
            "True",
        ),
        ("[ab]?.exs", "a1.exs", "True"),
        ("*.exs", ".hidden.exs", "True"),
        ("*.exs", "mix.EXS", "False"),
    ] {
        assert_eq!(
            eval_string(&format!("value = str(glob_matches({pattern:?}, {path:?}))")).unwrap(),
            expected,
        );
    }
    assert!(run("glob_matches('[', 'x')").is_err());
}

#[test]
fn glob_expands_against_active_package_directory() {
    let tmp = TempDir::new().unwrap();
    let pkg = tmp.path().join("apps/ios/AppCore/Sources");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("a.src"), "").unwrap();
    std::fs::write(pkg.join("b.src"), "").unwrap();
    std::fs::write(pkg.join("c.txt"), "").unwrap();

    let store = store_for(tmp.path(), "apps/ios/AppCore");
    let (store, ()) = with_active_store(store, || {
        run(r#"
matches = glob(["Sources/*.src"])
run_action(argv = ["echo"] + matches, outputs = ["out"])
"#)
        .unwrap();
    });
    assert_eq!(store.actions.len(), 1);
    let argv = &store.actions[0].argv;
    assert_eq!(argv[0], "echo");
    assert!(argv[1..].iter().any(|p| p.ends_with("Sources/a.src")));
    assert!(argv[1..].iter().any(|p| p.ends_with("Sources/b.src")));
    assert!(!argv[1..].iter().any(|p| p.ends_with("Sources/c.txt")));
}

#[test]
fn glob_ignores_struo_runtime_state() {
    let tmp = TempDir::new().unwrap();
    std::fs::create_dir_all(tmp.path().join("src")).unwrap();
    std::fs::create_dir_all(tmp.path().join(".struo/out/app")).unwrap();
    std::fs::create_dir_all(tmp.path().join("packages/lib/.struo/out/app")).unwrap();
    std::fs::write(tmp.path().join("src/main.rs"), "").unwrap();
    std::fs::write(tmp.path().join(".struo/out/app/generated.rs"), "").unwrap();
    std::fs::write(
        tmp.path().join("packages/lib/.struo/out/app/generated.rs"),
        "",
    )
    .unwrap();

    let matches = expand_globs(tmp.path(), "", &["**/*".to_string()]).unwrap();

    assert_eq!(matches, vec!["src/main.rs"]);
}

#[test]
fn single_star_does_not_cross_path_separators() {
    // A `srcs = ["*.swift"]` pattern at a package root should return the swift
    // files at that root only, not swift files buried in subdirectories.
    // Historically the glob crate's default made `*` absorb `/` too, so a
    // parent package's `*.swift` would silently pull in a subpackage's
    // sources. Locking single-segment `*` semantics keeps package boundaries
    // predictable.
    let workspace = TempDir::new().unwrap();
    let package = workspace.path().join("packages/app");
    std::fs::create_dir_all(package.join("sub")).unwrap();
    std::fs::write(package.join("root.swift"), "").unwrap();
    std::fs::write(package.join("sub/nested.swift"), "").unwrap();

    let matches = expand_globs(workspace.path(), "packages/app", &["*.swift".to_string()]).unwrap();

    assert_eq!(matches, vec!["packages/app/root.swift".to_string()]);
}

#[test]
fn double_star_still_crosses_path_separators() {
    // The `**` glob keeps its recursive meaning; only bare `*` is
    // single-segment. Users who want cross-directory matching write `**`
    // explicitly, which is the shell/gitignore/rsync convention.
    let workspace = TempDir::new().unwrap();
    let package = workspace.path().join("packages/app");
    std::fs::create_dir_all(package.join("sub/deep")).unwrap();
    std::fs::write(package.join("root.swift"), "").unwrap();
    std::fs::write(package.join("sub/nested.swift"), "").unwrap();
    std::fs::write(package.join("sub/deep/leaf.swift"), "").unwrap();

    let matches = expand_globs(
        workspace.path(),
        "packages/app",
        &["**/*.swift".to_string()],
    )
    .unwrap();

    assert_eq!(
        matches,
        vec![
            "packages/app/root.swift".to_string(),
            "packages/app/sub/deep/leaf.swift".to_string(),
            "packages/app/sub/nested.swift".to_string(),
        ]
    );
}

#[test]
fn glob_returns_no_matches_for_a_missing_package_directory() {
    let workspace = TempDir::new().unwrap();

    let matches = expand_globs(
        workspace.path(),
        "packages/missing",
        &["src/**/*.rs".to_string()],
    )
    .unwrap();

    assert!(matches.is_empty());
}

#[cfg(unix)]
#[test]
fn glob_excludes_generated_trees_before_resolving_external_symlinks() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    let package = workspace.path().join("packages/app");
    std::fs::create_dir_all(package.join("lib")).unwrap();
    std::fs::create_dir_all(external.path().join("package")).unwrap();
    std::fs::write(package.join("lib/app.ex"), "").unwrap();
    std::fs::write(external.path().join("package/index.js"), "").unwrap();
    std::os::unix::fs::symlink(external.path(), package.join("node_modules")).unwrap();

    let store = store_for(workspace.path(), "packages/app");
    let (store, ()) = with_active_store(store, || {
        run(r#"
matches = glob(["**/*"], exclude = ["**/node_modules/**/*"])
run_action(argv = ["echo"] + matches, outputs = ["out"])
"#)
        .unwrap();
    });

    assert_eq!(
        store.actions[0].argv,
        vec!["echo".to_string(), "packages/app/lib/app.ex".to_string()]
    );
}

#[cfg(unix)]
#[test]
fn glob_skips_a_symlink_whose_target_is_gone() {
    let workspace = TempDir::new().unwrap();
    let package = workspace.path().join("packages/app");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("app.rs"), "").unwrap();
    std::os::unix::fs::symlink("gone.rs", package.join("dangling.rs")).unwrap();

    let matches = expand_globs(workspace.path(), "packages/app", &["*.rs".to_string()]).unwrap();

    assert_eq!(matches, vec!["packages/app/app.rs".to_string()]);
}

#[cfg(unix)]
#[test]
fn glob_skips_a_missing_symlink_target_outside_the_workspace() {
    let workspace = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let package = workspace.path().join("packages/app");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("app.rs"), "").unwrap();
    // Test suites and interrupted tooling leave links like this behind. The
    // target is gone, so the match names nothing and is dropped; refusing to
    // load the graph would make the whole workspace unusable.
    std::os::unix::fs::symlink(outside.path().join("gone.rs"), package.join("stale.rs")).unwrap();

    let matches = expand_globs(workspace.path(), "packages/app", &["*.rs".to_string()]).unwrap();

    assert_eq!(matches, vec!["packages/app/app.rs".to_string()]);
}

#[cfg(unix)]
#[test]
fn glob_skips_a_symlink_that_resolves_outside_the_workspace() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    let package = workspace.path().join("packages/app");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("app.rs"), "").unwrap();
    // A hybrid Cargo + Bazel project leaves convenience symlinks like
    // `bazel-<workspace>` pointing into the Bazel output tree. They exist
    // and resolve fine, but their targets live outside the Cargo workspace.
    // The glob should drop them instead of failing the whole graph load.
    std::fs::create_dir_all(external.path().join("bin")).unwrap();
    std::os::unix::fs::symlink(external.path(), package.join("bazel-app")).unwrap();

    let matches = expand_globs(workspace.path(), "packages/app", &["**/*".to_string()]).unwrap();

    assert_eq!(matches, vec!["packages/app/app.rs".to_string()]);
}

#[cfg(unix)]
#[test]
fn glob_skips_a_missing_relative_symlink_target_inside_the_workspace() {
    let workspace = TempDir::new().unwrap();
    let package = workspace.path().join("packages/app");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("app.rs"), "").unwrap();
    std::os::unix::fs::symlink("../shared/generated.rs", package.join("generated.rs")).unwrap();

    let matches = expand_globs(workspace.path(), "packages/app", &["*.rs".to_string()]).unwrap();

    assert_eq!(matches, vec!["packages/app/app.rs".to_string()]);
}

#[cfg(unix)]
#[test]
fn glob_preserves_an_internal_directory_symlinks_logical_path() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join("shared/resources")).unwrap();
    std::fs::create_dir_all(workspace.path().join("app/priv")).unwrap();
    std::fs::write(workspace.path().join("shared/resources/value.txt"), "value").unwrap();
    std::os::unix::fs::symlink(
        "../../shared/resources",
        workspace.path().join("app/priv/resources"),
    )
    .unwrap();

    let matches = expand_globs(workspace.path(), "app", &["priv/**/*".to_string()]).unwrap();

    assert_eq!(matches, vec!["app/priv/resources"]);
}

#[cfg(unix)]
#[test]
fn walk_workspace_files_exposes_external_symlink_without_following_it() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    let headers = workspace.path().join("App/Headers");
    std::fs::create_dir_all(&headers).unwrap();
    std::fs::write(headers.join("Local.h"), "local").unwrap();
    std::fs::write(external.path().join("External.h"), "external").unwrap();
    std::os::unix::fs::symlink(
        external.path().join("External.h"),
        headers.join("External.h"),
    )
    .unwrap();

    let store = store_for(workspace.path(), "App");
    let (store, ()) = with_active_store(store, || {
        run(r#"
matches = walk_workspace_files("App/Headers")
run_action(argv = ["echo"] + matches, outputs = ["out"])
"#)
        .unwrap();
    });

    assert_eq!(
        store.actions[0].argv,
        vec![
            "echo".to_string(),
            "App/Headers/External.h".to_string(),
            "App/Headers/Local.h".to_string(),
        ]
    );
}

#[cfg(unix)]
#[test]
fn glob_does_not_follow_a_cyclic_directory_symlink() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join("app/test/fixture")).unwrap();
    std::fs::write(workspace.path().join("app/test/fixture/value.exs"), "value").unwrap();
    std::os::unix::fs::symlink("..", workspace.path().join("app/test/fixture/parent")).unwrap();

    let matches = expand_globs(workspace.path(), "app", &["test/**/*".to_string()]).unwrap();

    assert_eq!(
        matches,
        vec!["app/test/fixture/parent", "app/test/fixture/value.exs"]
    );
}

#[test]
fn glob_normalizes_package_parent_segments_without_losing_the_logical_path() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join("app")).unwrap();
    std::fs::create_dir_all(workspace.path().join("shared")).unwrap();
    std::fs::write(workspace.path().join("shared/value.ex"), "value").unwrap();

    let matches = expand_globs(workspace.path(), "app", &["../shared/*.ex".to_string()]).unwrap();

    assert_eq!(matches, vec!["shared/value.ex"]);
}

/// A symlink whose canonical target lives outside the workspace is
/// silently dropped from glob results (and the target is recorded as
/// an observed host path so its appearance or disappearance still
/// invalidates cached work). This preserves hybrid layouts such as a
/// Cargo project that also runs Bazel, which leaves `bazel-*`
/// convenience symlinks pointing into the Bazel output tree. Windows
/// junctions and symlinks behave similarly via the same canonicalize
/// call, but get their own test once Windows CI exists.
#[cfg(unix)]
#[test]
fn glob_silently_drops_symlink_that_escapes_workspace() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    let pkg = workspace.path().join("apps/ios/AppCore");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("kept.src"), "").unwrap();
    std::fs::write(external.path().join("stolen.src"), "").unwrap();
    std::os::unix::fs::symlink(external.path().join("stolen.src"), pkg.join("escape.src")).unwrap();

    let matches =
        expand_globs(workspace.path(), "apps/ios/AppCore", &["*.src".to_string()]).unwrap();

    assert_eq!(matches, vec!["apps/ios/AppCore/kept.src".to_string()]);
}

/// A real file reached by descending through a directory symlink that
/// points outside the workspace is included by its workspace-relative
/// path (Swift Package Manager's registry integration stores unpacked
/// package sources under `~/.cache/swifterpm/…-registry/` and only
/// symlinks them into `<workspace>/.build/registry/downloads/`, and the
/// individual `.swift` files inside are then real regulars). Struo must
/// return the workspace-relative path because that is what the build
/// tools reference; the earlier hard-error was a regression.
#[cfg(unix)]
#[test]
fn glob_includes_real_files_reached_via_symlinked_ancestor_pointing_outside() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    // Recreate the SPM registry-download shape: an unpacked package sitting
    // in an external cache, exposed inside the workspace only through a
    // `Sources` directory symlink.
    let external_sources = external.path().join("Sources/Algorithms");
    std::fs::create_dir_all(&external_sources).unwrap();
    std::fs::write(external_sources.join("Flatten.swift"), "// swift").unwrap();
    let pkg_dir = workspace
        .path()
        .join(".build/registry/downloads/apple/swift-algorithms/1.2.1");
    std::fs::create_dir_all(&pkg_dir).unwrap();
    std::os::unix::fs::symlink(external.path().join("Sources"), pkg_dir.join("Sources")).unwrap();

    let matches = expand_globs(
        workspace.path(),
        "",
        &[
            ".build/registry/downloads/apple/swift-algorithms/1.2.1/Sources/Algorithms/*.swift"
                .to_string(),
        ],
    )
    .unwrap();

    assert_eq!(
        matches,
        vec![
            ".build/registry/downloads/apple/swift-algorithms/1.2.1/Sources/Algorithms/Flatten.swift"
                .to_string()
        ]
    );
}

/// The same shape as above, plus an active analysis store: the
/// workspace-relative path is included in the result AND the canonical
/// target (outside the workspace) is recorded in the host cache so a
/// change under the SPM cache still invalidates the build.
#[cfg(unix)]
#[test]
fn glob_observes_canonical_target_when_symlinked_ancestor_escapes_workspace() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    let external_sources = external.path().join("Sources/Algorithms");
    std::fs::create_dir_all(&external_sources).unwrap();
    let external_file = external_sources.join("Flatten.swift");
    std::fs::write(&external_file, "// swift").unwrap();
    let pkg_dir = workspace
        .path()
        .join(".build/registry/downloads/apple/swift-algorithms/1.2.1");
    std::fs::create_dir_all(&pkg_dir).unwrap();
    std::os::unix::fs::symlink(external.path().join("Sources"), pkg_dir.join("Sources")).unwrap();

    let store = store_for(workspace.path(), "");
    let (store, ()) = with_active_store(store, || {
        let matches = expand_globs(
            workspace.path(),
            "",
            &[
                ".build/registry/downloads/apple/swift-algorithms/1.2.1/Sources/Algorithms/*.swift"
                    .to_string(),
            ],
        )
        .unwrap();
        assert_eq!(
            matches,
            vec![
                ".build/registry/downloads/apple/swift-algorithms/1.2.1/Sources/Algorithms/Flatten.swift"
                    .to_string()
            ]
        );
    });

    let canonical_external = std::fs::canonicalize(&external_file).unwrap();
    assert!(
        store
            .host_cache
            .observed_paths()
            .contains(canonical_external.as_os_str()),
        "canonical path outside the workspace should be observed for change tracking; observed = {:?}",
        store.host_cache.observed_paths()
    );
}

#[test]
fn walk_files_includes_hidden_paths_and_prunes_excluded_trees() {
    let workspace = TempDir::new().unwrap();
    let package = workspace.path().join("containers/demo");
    std::fs::create_dir_all(package.join(".hidden")).unwrap();
    std::fs::create_dir_all(package.join("nested/.struo/out")).unwrap();
    std::fs::create_dir_all(package.join("target/debug")).unwrap();
    std::fs::write(package.join("Dockerfile"), "FROM scratch\n").unwrap();
    std::fs::write(package.join(".hidden/config"), "secret = false\n").unwrap();
    std::fs::write(package.join("nested/.struo/out/generated"), "generated\n").unwrap();
    std::fs::write(package.join("target/debug/app"), "binary\n").unwrap();

    let files = walk_package_files(
        workspace.path(),
        "containers/demo",
        ".",
        &["target".to_string()],
        &[".struo".to_string()],
    )
    .unwrap();

    assert_eq!(
        files,
        vec![
            "containers/demo/.hidden/config".to_string(),
            "containers/demo/Dockerfile".to_string(),
        ]
    );
}

#[test]
fn walk_files_global_expands_against_the_active_package() {
    let workspace = TempDir::new().unwrap();
    let package = workspace.path().join("containers/demo/context");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("message.txt"), "hello\n").unwrap();

    let store = store_for(workspace.path(), "containers/demo");
    let (_, value) = with_active_store(store, || {
        eval_string(r#"value = repr(walk_files("context"))"#).unwrap()
    });

    assert_eq!(value, r#"["containers/demo/context/message.txt"]"#);
}

#[cfg(unix)]
#[test]
fn walk_files_preserves_symlinks_without_resolving_their_targets() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    let package = workspace.path().join("containers/demo");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(external.path().join("secret.txt"), "secret\n").unwrap();
    std::os::unix::fs::symlink(external.path().join("secret.txt"), package.join("escape")).unwrap();
    std::os::unix::fs::symlink("missing.txt", package.join("dangling")).unwrap();

    let files = walk_package_files(workspace.path(), "containers/demo", ".", &[], &[]).unwrap();

    assert_eq!(
        files,
        vec![
            "containers/demo/dangling".to_string(),
            "containers/demo/escape".to_string(),
        ]
    );
}

pub(super) fn target(kind: &str) -> GraphTarget {
    use crate::graph::{TargetLabel, Verb};
    GraphTarget {
        deferred: None,
        definition_deps: std::sync::Arc::default(),
        generated_by: None,
        label: TargetLabel {
            package: "apps/ios".to_string(),
            name: "Sample".to_string(),
            id: "apps/ios/Sample".to_string(),
        },
        kind: kind.to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: BTreeMap::new(),
        attrs: BTreeMap::new(),
        verbs: vec![Verb {
            name: "build".to_string(),
            output_groups: Vec::new(),
            requires_outputs: Vec::new(),
        }],
        providers: Vec::new(),
        tools: Vec::new(),
        diagnostics: Vec::new(),
    }
}

#[test]
fn analysis_exposes_dependency_providers_by_role() {
    let source = r#"
def _impl(ctx):
    return {
        "default": ctx["deps"][0]["value"],
        "default_by_role": ctx["deps_by_role"]["deps"][0]["value"],
        "plugin": ctx["deps_by_role"]["plugins"][0]["value"],
    }

custom = {
    "_struo_target_kind": True,
    "kind": "custom",
    "impl": _impl,
}
"#;
    let engine = AnalysisEngine::from_source(source).unwrap();
    let mut target = target("custom");
    target.deps = vec!["default".to_string()];
    target
        .dependency_edges
        .insert("plugins".to_string(), vec!["plugin".to_string()]);
    let default = vec![serde_json::json!({"value": "default-provider"})];
    let named = BTreeMap::from([(
        "plugins".to_string(),
        vec![serde_json::json!({"value": "plugin-provider"})],
    )]);
    let workspace = TempDir::new().unwrap();

    let result = engine
        .analyze_target_verb_with_dependency_roles(
            &target,
            workspace.path(),
            &default,
            &named,
            "build",
        )
        .unwrap();

    assert_eq!(
        result.provider,
        serde_json::json!({
            "default": "default-provider",
            "default_by_role": "default-provider",
            "plugin": "plugin-provider",
        })
    );
}

#[test]
fn project_modules_written_with_capability_names_still_load() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"load("local.star", "legacy")

modules(
    paths = ["local.star"],
)

legacy(
    name = "root",
)
"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("local.star"),
        r#"
def _impl(ctx):
    return {"verb": ctx["verb"], "capability": ctx["capability"]}
legacy = target_kind(capabilities = [capability("build", ["default"])], impl = _impl)
"#,
    )
    .unwrap();
    let engine = AnalysisEngine::for_workspace(tmp.path()).unwrap();
    let graph = engine.load_graph_workspace(tmp.path()).unwrap();
    assert_eq!(
        graph[0]
            .verbs
            .iter()
            .map(|verb| verb.name.as_str())
            .collect::<Vec<_>>(),
        ["build"]
    );
    assert_eq!(
        engine
            .analyze_target(&graph[0], tmp.path(), &[])
            .unwrap()
            .provider,
        serde_json::json!({"verb": "build", "capability": "build"})
    );
}

#[test]
fn analyze_target_errors_on_unknown_target_kind() {
    let tmp = TempDir::new().unwrap();
    let err = analyze_target(&target("mystery_kind"), tmp.path(), &[])
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("no target kind found for kind `mystery_kind`"),
        "{err}"
    );
}

#[test]
fn target_kind_failures_preserve_structured_diagnostics() {
    let engine = AnalysisEngine::from_source(
        r#"
def _impl(ctx):
    fail(ctx["label"]["id"] + ": attribute `mode` has no matching select() branch")

custom = {
    "_struo_target_kind": True,
    "kind": "custom",
    "impl": _impl,
}
"#,
    )
    .unwrap();
    let tmp = TempDir::new().unwrap();

    let error = engine
        .analyze_target(&target("custom"), tmp.path(), &[])
        .unwrap_err();
    let failure = error
        .downcast_ref::<AnalysisFailure>()
        .expect("structured analysis failure");

    assert_eq!(failure.diagnostic.code, "select_no_matching_branch");
    assert_eq!(
        failure.diagnostic.target.as_deref(),
        Some("apps/ios/Sample")
    );
    assert_eq!(failure.diagnostic.attribute.as_deref(), Some("mode"));
    assert!(!failure.diagnostic.repairs.is_empty());
}

#[test]
fn target_kinds_can_declare_their_own_structured_diagnostics() {
    let engine = AnalysisEngine::from_source(
        r#"
def _impl(ctx):
    fail("struo.diagnostic.v1 " + '{"code": "custom_code", "message": "bad value", "attribute": "mode", "repairs": ["set it right"]}')

custom = {
    "_struo_target_kind": True,
    "kind": "custom",
    "impl": _impl,
}
"#,
    )
    .unwrap();
    let tmp = TempDir::new().unwrap();

    let error = engine
        .analyze_target(&target("custom"), tmp.path(), &[])
        .unwrap_err();
    let failure = error
        .downcast_ref::<AnalysisFailure>()
        .expect("structured analysis failure");

    assert_eq!(failure.diagnostic.code, "custom_code");
    assert_eq!(failure.diagnostic.message, "bad value");
    assert_eq!(failure.diagnostic.attribute.as_deref(), Some("mode"));
    assert_eq!(
        failure.diagnostic.target.as_deref(),
        Some("apps/ios/Sample")
    );
    assert_eq!(failure.diagnostic.repairs, vec!["set it right".to_string()]);
}

#[test]
fn a_target_kind_that_fails_reports_its_reason_without_the_traceback() {
    let message = |body: &str| {
        let engine = AnalysisEngine::from_source(format!(
            "def _impl(ctx):\n    {body}\n\ncustom = {{\"_struo_target_kind\": True, \"kind\": \"custom\", \"impl\": _impl}}\n"
        ))
        .unwrap();
        let tmp = TempDir::new().unwrap();
        let error = engine
            .analyze_target(&target("custom"), tmp.path(), &[])
            .unwrap_err();
        error
            .downcast_ref::<AnalysisFailure>()
            .expect("structured analysis failure")
            .diagnostic
            .message
            .clone()
    };

    assert_eq!(
        message("fail(ctx[\"label\"][\"id\"] + \": set `outs`\\nor remove it\")"),
        "`apps/ios/Sample`: set `outs`\nor remove it"
    );
    // A mistake in the target kind itself still shows where it is.
    let mistake = message("[][0]");
    assert!(mistake.contains("Traceback"), "{mistake}");
}

#[cfg(unix)]
#[test]
fn a_host_tool_that_refuses_to_run_is_reported_instead_of_the_traceback() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let tool = tmp.path().join("cargo");
    std::fs::write(
        &tool,
        "#!/bin/sh\necho 'no version is set for shim: cargo' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();

    let engine = AnalysisEngine::from_source(format!(
        r#"
def _impl(ctx):
    host_command(["{tool}", "metadata"])

custom = {{
    "_struo_target_kind": True,
    "kind": "custom",
    "impl": _impl,
}}
"#,
        tool = tool.display()
    ))
    .unwrap();

    let error = engine
        .analyze_target(&target("custom"), tmp.path(), &[])
        .unwrap_err();
    let failure = error
        .downcast_ref::<AnalysisFailure>()
        .expect("structured analysis failure");

    assert_eq!(failure.diagnostic.code, "host_tool_not_usable");
    assert_eq!(
        failure.diagnostic.target.as_deref(),
        Some("apps/ios/Sample")
    );
    // The executable, why it failed, and what to do, without the Starlark
    // traceback that used to bury all three.
    let message = &failure.diagnostic.message;
    assert!(message.contains("`cargo` is not usable"), "{message}");
    assert!(message.contains(&tool.display().to_string()), "{message}");
    assert!(
        message.contains("no version is set for shim: cargo"),
        "{message}"
    );
    assert!(message.contains("Run `cargo` yourself"), "{message}");
    assert!(!message.contains("Traceback"), "{message}");
    assert!(!failure.diagnostic.repairs.is_empty());
}

#[test]
fn workspace_configuration_drives_common_select_resolution() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join("modules")).unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"load("modules/configured.star", "configured")

modules(
    paths = ["modules/*.star"],
)

workspace(
    configuration = {"arch": "arm64", "os": "linux", "tokens": ["release"]},
)

configured(
    name = "Configured",
    mode = select({"default": "safe", "release": "fast"}),
)
"#,
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("modules/configured.star"),
        r#"def _impl(ctx):
    return {
        "mode": _configured_attr(ctx, "mode", "missing"),
        "os": ctx["configuration"]["os"],
        "arch": ctx["configuration"]["arch"],
    }

configured = target_kind(
    attrs = [attr("mode", "string")],
    providers = ["configured"],
    impl = _impl,
)
"#,
    )
    .unwrap();
    let graph = crate::load_graph_workspace(workspace.path()).unwrap();
    let engine = AnalysisEngine::for_workspace(workspace.path()).unwrap();

    let result = engine
        .analyze_target(&graph[0], workspace.path(), &[])
        .unwrap();

    assert_eq!(
        result.provider,
        serde_json::json!({"mode": "fast", "os": "linux", "arch": "aarch64"})
    );
}

#[test]
fn target_kind_has_impl_reads_custom_target_kind_impls() {
    let engine = AnalysisEngine::from_source(
        r#"
custom_library = {"_struo_target_kind": True, "impl": lambda ctx: None}
"#,
    )
    .unwrap();

    assert!(engine.target_kind_has_impl("custom_library"));
}

#[test]
fn analysis_context_exposes_visible_run_option() {
    let engine = AnalysisEngine::from_source_with_options(
        r#"
def _demo_impl(ctx):
    return {"visible": ctx["run"]["visible"], "args": ctx["run"]["args"]}

demo_kind = {"_struo_target_kind": True, "impl": _demo_impl}
"#,
        AnalysisOptions {
            run_visible: true,
            run_arguments: vec!["serve".into(), "--port".into(), "4001".into()],
            ..AnalysisOptions::default()
        },
    )
    .unwrap();
    let tmp = TempDir::new().unwrap();

    let result = engine
        .analyze_target_verb(&target("demo_kind"), tmp.path(), &[], "run")
        .unwrap();

    assert_eq!(result.provider["visible"], true);
    assert_eq!(
        result.provider["args"],
        serde_json::json!(["serve", "--port", "4001"])
    );

    let build_result = engine
        .analyze_target_verb(&target("demo_kind"), tmp.path(), &[], "build")
        .unwrap();
    assert_eq!(build_result.provider["visible"], false);
    assert_eq!(build_result.provider["args"], serde_json::json!([]));
}

#[test]
fn analysis_context_exposes_semantic_test_filters() {
    let engine = AnalysisEngine::from_source_with_options(
        r#"
def _demo_impl(ctx):
    return {"filters": ctx["test"]["filters"]}

demo_kind = {"_struo_target_kind": True, "impl": _demo_impl}
"#,
        AnalysisOptions {
            test_filters: vec!["tests/unit::case-a".to_string()],
            ..AnalysisOptions::default()
        },
    )
    .unwrap();
    let tmp = TempDir::new().unwrap();

    let result = engine
        .analyze_target_verb(&target("demo_kind"), tmp.path(), &[], "test")
        .unwrap();

    assert_eq!(
        result.provider["filters"],
        serde_json::json!(["tests/unit::case-a"])
    );
}

#[test]
fn analysis_context_exposes_test_batch_identity() {
    let engine = AnalysisEngine::from_source_with_options(
        r#"
def _demo_impl(ctx):
    return {"batch_id": ctx["test"]["batch_id"]}

demo_kind = {"_struo_target_kind": True, "impl": _demo_impl}
"#,
        AnalysisOptions {
            test_batch_id: Some("batch-a".to_string()),
            ..AnalysisOptions::default()
        },
    )
    .unwrap();
    let tmp = TempDir::new().unwrap();

    let result = engine
        .analyze_target_verb(&target("demo_kind"), tmp.path(), &[], "test")
        .unwrap();

    assert_eq!(result.provider["batch_id"], "batch-a");
}

#[test]
fn analysis_engine_debug_omits_module_source() {
    let engine = AnalysisEngine::from_source("# SECRET_MODULE_SOURCE").unwrap();

    let rendered = format!("{engine:?}");

    assert!(rendered.contains("source_len"));
    assert!(!rendered.contains("SECRET_MODULE_SOURCE"));
}

#[test]
fn workspace_analysis_engine_runs_custom_target_kind_impl() {
    let tmp = TempDir::new().unwrap();
    std::fs::create_dir(tmp.path().join("modules")).unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"load("modules/demo.star", "demo_kind")

modules(
    paths = ["modules/*.star"],
)

demo_kind(
    name = "Sample",
)
"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("modules/demo.star"),
        r#"
def _demo_impl(ctx):
    out = declare_output("hello.txt")
    run_action(
        argv = ["/bin/sh", "-c", "printf custom > \"$1\"", "sh", out],
        outputs = [out],
        identifier = "demo_build",
    )
    return {"out": out, "scratch": ctx["scratch_dir"]}

demo_kind = target_kind(
    docs = "Demo",
    attrs = [],
    deps = [],
    providers = ["demo_provider"],
    verbs = [
        verb("build", ["default"]),
    ],
    impl = _demo_impl,
)
"#,
    )
    .unwrap();
    let targets = crate::load_workspace(tmp.path()).unwrap();
    let target_kinds = targets
        .iter()
        .map(|target| target.kind.clone())
        .collect::<BTreeSet<_>>();
    let engine =
        AnalysisEngine::for_target_kinds(tmp.path(), AnalysisOptions::default(), &target_kinds)
            .unwrap();
    assert!(!engine
        .module_source()
        .contains("apple_library = target_kind("));
    assert!(!engine
        .module_source()
        .contains("rust_library = target_kind("));

    let result = engine
        .analyze_target(&target("demo_kind"), tmp.path(), &[])
        .unwrap();

    assert_eq!(result.actions.len(), 1);
    assert_eq!(result.actions[0].identifier.as_deref(), Some("demo_build"));
    assert_eq!(
        result.provider["out"],
        ".struo/out/apps/ios/Sample/hello.txt"
    );
    assert_eq!(
        result.provider["scratch"],
        ".struo/tmp/analysis/apps/ios/Sample"
    );
    let compiled_graph = engine
        .load_graph_workspace_from_targets(tmp.path(), targets)
        .unwrap();
    let regular_graph = crate::load_graph_workspace(tmp.path()).unwrap();
    assert_eq!(compiled_graph, regular_graph);
    assert_eq!(compiled_graph[0].kind, "demo_kind");
}

#[test]
fn target_kind_has_impl_returns_false_for_unknown_kind() {
    assert!(!target_kind_has_impl("mystery_kind").unwrap());
}

fn select_attr_value(branches: &[(&str, AttrValue)]) -> AttrValue {
    let inner: BTreeMap<String, AttrValue> = branches
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let mut outer = BTreeMap::new();
    outer.insert("select".to_string(), AttrValue::Map(inner));
    AttrValue::Map(outer)
}

#[test]
fn select_branches_detects_canonical_shape() {
    let value = select_attr_value(&[("ios", AttrValue::String("yes".to_string()))]);
    assert!(select_branches(&value).is_some());

    let not_a_select = AttrValue::Map(BTreeMap::from([(
        "select".to_string(),
        AttrValue::String("x".to_string()),
    )]));
    assert!(select_branches(&not_a_select).is_none());

    let map_with_extra_key = AttrValue::Map(BTreeMap::from([
        ("select".to_string(), AttrValue::Map(BTreeMap::new())),
        ("else".to_string(), AttrValue::String("x".to_string())),
    ]));
    assert!(select_branches(&map_with_extra_key).is_none());
}

#[cfg(unix)]
#[test]
fn walk_files_can_include_directories_with_no_remaining_entries() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("tree/empty")).unwrap();
    std::fs::create_dir_all(root.join("tree/only-ignored")).unwrap();
    std::fs::create_dir_all(root.join("tree/full")).unwrap();
    std::fs::write(root.join("tree/full/file"), "x").unwrap();
    std::fs::write(root.join("tree/only-ignored/skip.log"), "x").unwrap();
    let (_, listed) = with_active_store(store_for(root, ""), || {
        eval_string(
            r#"value = ",".join(walk_files("tree", excluded_names = ["skip.log"], include_empty_directories = True))"#,
        )
    });
    assert_eq!(
        listed.unwrap(),
        "tree/empty,tree/full/file,tree/only-ignored"
    );
    let (_, plain) = with_active_store(store_for(root, ""), || {
        eval_string(r#"value = ",".join(walk_files("tree", excluded_names = ["skip.log"]))"#)
    });
    assert_eq!(plain.unwrap(), "tree/full/file");
}

#[cfg(unix)]
#[test]
fn host_symlink_target_reports_links_and_is_revalidated() {
    let workspace = TempDir::new().unwrap();
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("real"), "x").unwrap();
    std::os::unix::fs::symlink("real", dir.path().join("link")).unwrap();
    let source = format!(
        "value = host_symlink_target({:?}) + \"|\" + host_symlink_target({:?})",
        dir.path().join("link").to_str().unwrap(),
        dir.path().join("real").to_str().unwrap()
    );
    let (_, result) =
        with_active_store(store_for(workspace.path(), "test"), || eval_string(&source));
    assert_eq!(result.unwrap(), "real|");
}

#[cfg(unix)]
#[test]
fn host_symlink_target_rejects_non_utf8_targets_and_invalidates_replay() {
    use std::os::unix::ffi::OsStringExt as _;

    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    let original = "file-\u{fffd}";
    std::fs::write(root.join(original), "x").unwrap();
    std::os::unix::fs::symlink(original, root.join("link")).unwrap();
    let source = format!("value = host_symlink_target({:?})", root.join("link"));
    let (_, result) = with_active_store(store_for(root, ""), || eval_string(&source));
    assert_eq!(result.unwrap(), original);
    let mut observations = AnalysisObservations::default();
    observations.push_for_test(Observation::SymlinkTarget {
        path: root.join("link").to_str().unwrap().to_owned(),
        target: original.to_owned(),
    });
    let target = std::ffi::OsString::from_vec(b"file-\xff".to_vec());
    std::fs::remove_file(root.join("link")).unwrap();
    std::os::unix::fs::symlink(target, root.join("link")).unwrap();
    assert!(!AnalysisEngine::from_source("").unwrap().observations_hold(
        root,
        &observations,
        CommandPolicy::Rerun,
        &globals::UnchangedWorkspace::Unknown,
    ));
    let (_, result) = with_active_store(store_for(root, ""), || eval_string(&source));
    assert!(result.unwrap_err().to_string().contains("non-UTF-8 target"));
}

#[cfg(unix)]
#[test]
fn walk_symlinks_lists_each_link_with_its_target() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("ctx/sub")).unwrap();
    std::fs::write(root.join("ctx/real"), "x").unwrap();
    std::os::unix::fs::symlink("real", root.join("ctx/link")).unwrap();
    std::os::unix::fs::symlink("../real", root.join("ctx/sub/up")).unwrap();
    std::os::unix::fs::symlink("real", root.join("ctx/skip")).unwrap();
    let (_, listed) = with_active_store(store_for(root, ""), || {
        eval_string(
            r#"value = "|".join([entry.replace(chr(0), "->") for entry in walk_symlinks("ctx", excluded_names = ["skip"])])"#,
        )
    });
    assert_eq!(listed.unwrap(), "ctx/link->real|ctx/sub/up->../real");
}

#[test]
fn selected_execution_context_is_absent_outside_analysis() {
    assert!(eval_bool("value = execution_context() == None").unwrap());
}

#[test]
fn execution_platform_follows_the_provider_that_runs_commands() {
    let workspace = TempDir::new().unwrap();
    let source = r#"
def impl(ctx):
    host = {"os": host_os(), "arch": host_arch()}
    return {"platform": execution_platform(), "is_host": execution_platform() == host}
custom = {"_struo_target_kind": True, "kind": "custom", "impl": impl}
"#;
    let mut worker = struo_foundation::RemoteExecution::provider("workers");
    worker.executor = Some("reapi".into());
    let mut declared = worker.clone();
    declared.properties.insert(
        "platform".into(),
        serde_json::json!({"OSFamily": "linux", "Arch": "aarch64"}),
    );
    for (execution, expected) in [
        (None, None),
        (Some(worker), Some(serde_json::Value::Null)),
        (
            Some(declared),
            Some(serde_json::json!({"os": "linux", "arch": "arm64"})),
        ),
    ] {
        let provider = AnalysisEngine::from_source_with_options(
            source,
            AnalysisOptions {
                execution,
                ..Default::default()
            },
        )
        .unwrap()
        .analyze_target(&target("custom"), workspace.path(), &[])
        .unwrap()
        .provider;
        match expected {
            Some(platform) => assert_eq!(provider["platform"], platform),
            None => assert_eq!(provider["is_host"], true),
        }
    }
}

#[test]
fn a_genrule_for_another_system_uses_that_systems_shell() {
    let workspace = TempDir::new().unwrap();
    let mut worker = struo_foundation::RemoteExecution::provider("workers");
    worker.executor = Some("reapi".into());
    let engine = AnalysisEngine::for_workspace_with_options(
        workspace.path(),
        AnalysisOptions {
            execution: Some(worker),
            ..Default::default()
        },
    )
    .unwrap();
    // No architecture, so `execution_platform()` knows nothing.
    for (shell, expected) in [
        (None, "/bin/bash"),
        (Some("sh"), "/bin/sh"),
        (Some("/opt/only-there/zsh"), "/opt/only-there/zsh"),
    ] {
        let mut target = target("genrule");
        target.exec_properties = BTreeMap::from([("OSFamily".into(), "Plan9".into())]);
        let mut attrs = serde_json::json!({"outs": ["out"], "cmd": "echo hi > $@"});
        if let Some(shell) = shell {
            attrs["shell"] = shell.into();
        }
        target.attrs = serde_json::from_value(attrs).unwrap();
        let result = engine
            .analyze_target(&target, workspace.path(), &[])
            .unwrap();
        assert_eq!(result.actions[0].argv[0], expected);
    }
}

#[test]
fn selected_execution_context_reaches_analysis_and_deferred_planners() {
    let workspace = TempDir::new().unwrap();
    let source = r#"
def plan(ctx):
    if ctx["execution"] != execution_context():
        fail("planner execution context differs")
    binding = execution_context()
    run_action([binding["properties"]["program"] if binding else "local"], outputs = ctx["outputs"])
def impl(ctx):
    if ctx["execution"] != execution_context():
        fail("analysis execution context differs")
    expand_actions(implementation = "plan", inputs = [], outputs = ["result"], args = {})
    return {"execution": ctx["execution"], "host_os": host_os()}
custom = {"_struo_target_kind": True, "kind": "custom", "impl": impl}
"#;
    let target = target("custom");
    let mut binding = struo_foundation::RemoteExecution::provider("workers");
    binding.environment = Some("immutable-environment".into());
    binding
        .properties
        .insert("program".into(), serde_json::json!("/worker/bin/tool"));
    binding.properties.insert(
        "metadata".into(),
        serde_json::json!({"enabled": true, "versions": [1, 2], "unset": null}),
    );
    let mut keys = BTreeSet::new();
    let mut coordinator_os = None;
    for execution in [None, Some(binding.clone())] {
        let engine = AnalysisEngine::from_source_with_options(
            source,
            AnalysisOptions {
                execution: execution.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        let result = engine
            .analyze_target(&target, workspace.path(), &[])
            .unwrap();
        assert_eq!(
            result.provider["execution"],
            serde_json::to_value(&execution).unwrap()
        );
        if let Some(expected) = &coordinator_os {
            assert_eq!(&result.provider["host_os"], expected);
        } else {
            coordinator_os = Some(result.provider["host_os"].clone());
        }
        let expanded = engine
            .expand_actions(&target, workspace.path(), &result.actions[0])
            .unwrap();
        assert_eq!(
            expanded.actions[0].argv,
            [if execution.is_some() {
                "/worker/bin/tool"
            } else {
                "local"
            }]
        );
        keys.insert(
            engine
                .analysis_key(
                    &target,
                    workspace.path(),
                    &[],
                    &BTreeMap::new(),
                    "build",
                    "executable",
                )
                .unwrap(),
        );
    }
    binding
        .properties
        .insert("program".into(), serde_json::json!("/worker/bin/other"));
    let engine = AnalysisEngine::from_source_with_options(
        source,
        AnalysisOptions {
            execution: Some(binding),
            ..Default::default()
        },
    )
    .unwrap();
    keys.insert(
        engine
            .analysis_key(
                &target,
                workspace.path(),
                &[],
                &BTreeMap::new(),
                "build",
                "executable",
            )
            .unwrap(),
    );
    assert_eq!(keys.len(), 3);
}

#[test]
fn provider_keys_preserve_content_order_multiplicity_and_roles() {
    let engine = AnalysisEngine::from_source("").unwrap();
    let target = target("custom");
    let root = TempDir::new().unwrap();
    let a: SharedProvider = serde_json::json!({"items": ["a", "λ\n"], "n": 17}).into();
    let b: SharedProvider = serde_json::json!({"items": ["b"], "n": 19}).into();
    let key = |deps: &[SharedProvider], roles: &BTreeMap<String, Vec<SharedProvider>>| {
        engine
            .analysis_key(&target, root.path(), deps, roles, "build", "executable")
            .unwrap()
    };
    let restored: SharedProvider =
        serde_json::from_slice::<serde_json::Value>(&serde_json::to_vec(a.as_ref()).unwrap())
            .unwrap()
            .into();
    let empty = BTreeMap::new();
    let baseline = key(&[a.clone(), b.clone()], &empty);
    assert_eq!(baseline, key(&[restored, b.clone()], &empty));
    assert_eq!(baseline, key(&[a.clone(), b.clone()], &empty));
    let variants = [
        key(&[b.clone(), a.clone()], &empty),
        key(&[a.clone(), a.clone()], &empty),
        key(std::slice::from_ref(&a), &empty),
        key(
            &[],
            &BTreeMap::from([("tools".into(), vec![a.clone(), b.clone()])]),
        ),
        key(
            &[],
            &BTreeMap::from([("plugins".into(), vec![a.clone(), b.clone()])]),
        ),
        key(
            &[a.clone(), b.clone()],
            &BTreeMap::from([("tools".into(), vec![])]),
        ),
        key(&[a, b], &BTreeMap::from([("plugins".into(), vec![])])),
    ];
    let unique: BTreeSet<_> = std::iter::once(baseline).chain(variants).collect();
    assert_eq!(unique.len(), 8);
}

#[test]
fn analysis_key_namespace_invalidates_v1_even_without_providers() {
    use sha2::{Digest, Sha256};

    let engine = AnalysisEngine::from_source("").unwrap();
    let target = target("custom");
    let root = TempDir::new().unwrap();
    let fields = [
        b"executable".to_vec(),
        crate::modules::BUILT_IN_MODULE_PATH.as_bytes().to_vec(),
        Vec::new(),
        root.path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .as_bytes()
            .to_vec(),
        b"build".to_vec(),
        serde_json::to_vec(&target).unwrap(),
        serde_json::to_vec(&AnalysisOptions::default()).unwrap(),
        serde_json::to_vec(&crate::BuildConfiguration::default()).unwrap(),
        Vec::new(),
        0_u64.to_le_bytes().to_vec(),
    ];
    let expected = |schema: &[u8], roles: bool| {
        let mut digest = Sha256::new();
        for field in std::iter::once(schema).chain(fields.iter().map(Vec::as_slice)) {
            digest.update((field.len() as u64).to_le_bytes());
            digest.update(field);
        }
        if roles {
            digest.update(8_u64.to_le_bytes());
            digest.update(0_u64.to_le_bytes());
        }
        hex::encode(digest.finalize())
    };
    let key = engine
        .analysis_key(
            &target,
            root.path(),
            &[],
            &BTreeMap::new(),
            "build",
            "executable",
        )
        .unwrap();
    assert_eq!(key, expected(b"struo.analysis.v2", true));
    assert_ne!(key, expected(b"struo.analysis.v1", false));
}
