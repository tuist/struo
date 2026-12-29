use std::path::Path;

use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use struo_frontend::analysis::{
    globals_for_prelude, with_active_store, AnalysisOptions, AnalysisStore, DeclaredAction,
};
use struo_frontend::{load_local_execution_state, load_workspace};
use tempfile::TempDir;

const STATE: &str = "state = local_execution_state(namespace = 'fixture.state.v1', key = ['owner', 'compile'], compatibility = {'compiler': 'v1'}, estimated_growth_bytes = 1024)\n";

fn declare(source: &str, enabled: bool, build_dir: &str) -> Result<AnalysisStore, String> {
    let workspace = TempDir::new().unwrap();
    let mut store = AnalysisStore::new(workspace.path().into(), String::new(), build_dir.into());
    if enabled {
        store.local_execution_state = struo_frontend::analysis::LocalStateUse::Always;
    }
    let (store, result) = with_active_store(store, || {
        Module::with_temp_heap(|module| {
            let ast = AstModule::parse("test.star", source.into(), &Dialect::Standard)
                .map_err(|error| error.to_string())?;
            Evaluator::new(&module)
                .eval_module(ast, &globals_for_prelude())
                .map_err(|error| error.to_string())?;
            Ok::<_, String>(())
        })
    });
    result.map(|()| store)
}

#[test]
fn local_execution_state_configuration_is_explicit_positive_and_root_only() {
    let workspace = TempDir::new().unwrap();
    let manifest = workspace.path().join("struo.star");
    let automatic = |workspace: &Path| {
        load_local_execution_state(workspace)
            .unwrap()
            .is_some_and(|state| state.automatic && state.max_size > 0)
    };
    assert!(automatic(workspace.path()));
    std::fs::write(&manifest, "").unwrap();
    assert!(automatic(workspace.path()));
    for fields in [
        "",
        "enabled = False",
        "max_size = '2GiB'",
        "enabled = False, max_size = 0",
    ] {
        std::fs::write(&manifest, format!("local_execution_state({fields})\n")).unwrap();
        assert_eq!(load_local_execution_state(workspace.path()).unwrap(), None);
    }
    for (value, bytes) in [
        ("'2GiB'", 2 * 1024 * 1024 * 1024),
        ("'500MB'", 500_000_000),
        ("1234", 1234),
    ] {
        let source = format!("local_execution_state(enabled = True, max_size = {value})");
        std::fs::write(&manifest, format!("{source}\n")).unwrap();
        let state = load_local_execution_state(workspace.path())
            .unwrap()
            .unwrap();
        assert_eq!((state.max_size, state.automatic), (bytes, false));
        std::fs::write(&manifest, format!("directory('pkg', lambda: {source})\n")).unwrap();
        assert!(load_workspace(workspace.path())
            .unwrap_err()
            .to_string()
            .contains("outside directory(...)"));
    }
    for fields in [
        "enabled = True",
        "enabled = True, max_size = 0",
        "enabled = True, max_size = '0GiB'",
        "enabled = True, max_size = 'lots'",
        "enabled = True, max_size = -1",
        "enabled = True, max_size = '18446744073709551615TiB'",
        "enabled = True, max_size = 100, unknown = True",
    ] {
        std::fs::write(&manifest, format!("local_execution_state({fields})\n")).unwrap();
        let error = load_local_execution_state(workspace.path())
            .unwrap_err()
            .to_string();
        assert!(error.contains("struo.star"), "{error}");
        assert!(load_workspace(workspace.path()).is_err(), "{fields}");
    }
}

#[test]
fn local_execution_state_public_descriptor_round_trips_and_legacy_defaults_survive() {
    let source = format!("{STATE}run_action(['compiler', state['path']], inputs = ['src/main'], outputs = ['result'], local_state = state)\n");
    let store = declare(&source, true, ".struo/out/owner").unwrap();
    let action = &store.actions[0];
    let state = action.local_state.as_ref().unwrap();
    assert!(state.path.starts_with(".struo/local-execution-state/data/"));
    assert_eq!(
        state.path.len(),
        ".struo/local-execution-state/data/".len() + 64
    );
    assert_eq!(state.estimated_growth_bytes, 1024);
    assert_eq!(state.compatibility.len(), 64);
    let encoded = serde_json::to_value(action).unwrap();
    assert_eq!(
        serde_json::from_value::<DeclaredAction>(encoded.clone()).unwrap(),
        *action
    );
    let mut legacy = encoded;
    legacy.as_object_mut().unwrap().remove("local_state");
    let legacy: DeclaredAction = serde_json::from_value(legacy).unwrap();
    assert!(legacy.local_state.is_none());
    assert!(serde_json::to_value(legacy)
        .unwrap()
        .get("local_state")
        .is_none());
    assert!(serde_json::to_value(AnalysisOptions::default())
        .unwrap()
        .get("local_execution_state")
        .is_none());
    assert_eq!(
        serde_json::to_value(AnalysisOptions {
            local_execution_state: struo_frontend::analysis::LocalStateUse::Always,
            ..AnalysisOptions::default()
        })
        .unwrap()["local_execution_state"],
        "always"
    );
    assert!(declare(
        "value = local_execution_state_enabled()\nrun_action(['plain'], local_state = None)\n",
        false,
        "out"
    )
    .unwrap()
    .actions[0]
        .local_state
        .is_none());
}

#[test]
fn local_execution_state_family_and_compatibility_have_separate_identities() {
    let source = format!("{STATE}run_action(['compiler'], local_state = state)\n");
    let baseline = declare(&source, true, "out").unwrap().actions[0]
        .local_state
        .clone()
        .unwrap();
    let changed = declare(&source.replace("'v1'", "'v2'"), true, "out")
        .unwrap()
        .actions[0]
        .local_state
        .clone()
        .unwrap();
    assert_eq!(baseline.path, changed.path);
    assert_ne!(baseline.compatibility, changed.compatibility);
    for (source, build_dir) in [
        (source.replace("'owner'", "'other'"), "out"),
        (source.clone(), "other"),
    ] {
        assert_ne!(
            baseline.path,
            declare(&source, true, build_dir).unwrap().actions[0]
                .local_state
                .as_ref()
                .unwrap()
                .path
        );
    }
}

#[test]
fn local_execution_state_rejects_malformed_and_aliased_declarations() {
    let source = format!("{STATE}run_action(['compiler'], local_state = state)\n");
    assert!(declare(&source, false, "out")
        .unwrap_err()
        .contains("capability"));
    for bad in ["None", "0", "-1", "'1024'"] {
        assert!(declare(
            &source.replace(
                "estimated_growth_bytes = 1024",
                &format!("estimated_growth_bytes = {bad}")
            ),
            true,
            "out"
        )
        .is_err());
    }
    for edit in [
        "state['path'] = '../escape'",
        "state['compatibility'] = 'not-a-digest'",
        "state['extra'] = True",
        "state['estimated_growth_bytes'] = 0",
    ] {
        assert!(
            declare(
                &format!("{STATE}{edit}\nrun_action(['compiler'], local_state = state)\n"),
                true,
                "out"
            )
            .is_err(),
            "{edit}"
        );
    }
    for field in ["inputs", "outputs", "clean_paths", "create_dirs"] {
        for path in [
            "state['path']",
            "state['path'] + '/child'",
            "'.struo'",
            "'./.struo/local-execution-state/data'",
            "'other/../.struo'",
        ] {
            assert!(declare(&format!("{STATE}run_action(['compiler'], {field} = [{path}], local_state = state)\n"), true, "out").is_err(), "{field}: {path}");
        }
    }
    for field in ["stdout", "stderr"] {
        assert!(declare(
            &format!(
                "{STATE}run_action(['compiler'], {field} = state['path'], local_state = state)\n"
            ),
            true,
            "out"
        )
        .is_err());
    }
    assert!(declare(
        &format!("{source}run_action(['second'], local_state = state)\n"),
        true,
        "out"
    )
    .unwrap_err()
    .contains("already owned"));
    for order in [true, false] {
        let first = "run_action(['first'], outputs = [state['path']])\n";
        let owner = "run_action(['compiler'], local_state = state)\n";
        let source = format!(
            "{STATE}{}{}",
            if order { first } else { owner },
            if order { owner } else { first }
        );
        assert!(declare(&source, true, "out").is_err());
    }
}

#[test]
fn an_output_directory_must_hold_every_output_the_state_link_moves() {
    let declaration = |edit: &str, action: &str| {
        let state = STATE.replace(
            "estimated_growth_bytes = 1024",
            "estimated_growth_bytes = 1024, output_dir = 'out/app'",
        );
        declare(
            &format!("{state}{edit}\nrun_action(['compiler'], local_state = state, {action})\n"),
            true,
            "out",
        )
    };
    let args = "local_args = ['--state', state['path'], '--log=' + state['output_link'] + '/log']";
    let accepted = declaration(
        "",
        &format!("outputs = ['out/app/result', 'out/app/log'], {args}"),
    )
    .unwrap();
    let state = accepted.actions[0].local_state.as_ref().unwrap();
    assert_ne!(state.output_link.as_deref(), Some(state.path.as_str()));

    for (edit, action, message) in [
        (
            "",
            format!("outputs = ['out/apple/result'], {args}"),
            "outside it",
        ),
        (
            "",
            "outputs = ['out/app/result']".to_owned(),
            "needs local_args",
        ),
        (
            "state['output_link'] = '.struo/local-execution-state/links/../data'",
            format!("outputs = ['out/app/result'], {args}"),
            "safe managed output link",
        ),
        (
            "state.pop('output_dir')",
            format!("outputs = ['out/app/result'], {args}"),
            "output_link must come from",
        ),
        (
            "state['outputs'] = {'out/app/result': 'result'}",
            format!("outputs = ['out/app/result'], {args}"),
            "no outputs mapping",
        ),
    ] {
        let error = declaration(edit, &action).unwrap_err();
        assert!(error.contains(message), "{edit} {action}: {error}");
    }
}

#[test]
fn local_execution_state_configuration_inputs_are_explicit_and_legacy_defaulted() {
    let source = format!(
        "{}run_action(['compiler'], inputs = ['configuration.stdout'], local_state = state)\n",
        STATE.replace(
            "estimated_growth_bytes = 1024",
            "estimated_growth_bytes = 1024, compatibility_inputs = ['configuration.stdout']"
        )
    );
    let store = declare(&source, true, "out").unwrap();
    assert_eq!(
        store.actions[0]
            .local_state
            .as_ref()
            .unwrap()
            .compatibility_inputs,
        ["configuration.stdout"]
    );
    assert!(declare(
        &source.replace(", inputs = ['configuration.stdout'],", ", inputs = [],",),
        true,
        "out"
    )
    .unwrap_err()
    .contains("must be declared action inputs"));
    let legacy = declare(
        &format!("{STATE}run_action(['compiler'], local_state = state)\n"),
        true,
        "out",
    )
    .unwrap();
    assert!(legacy.actions[0]
        .local_state
        .as_ref()
        .unwrap()
        .compatibility_inputs
        .is_empty());
    let encoded = serde_json::to_value(&legacy.actions[0]).unwrap();
    assert!(encoded["local_state"].get("compatibility_inputs").is_none());
    let decoded: DeclaredAction = serde_json::from_value(encoded).unwrap();
    assert!(decoded.local_state.unwrap().compatibility_inputs.is_empty());
}

#[test]
fn local_execution_state_private_outputs_and_timestamp_inputs_are_checked() {
    let source = "state = local_execution_state('fixture.v1', ['compile'], 'v1', 1024, timestamp_inputs = ['source'], outputs = {'out': 'private/result'})\nrun_action(['compiler'], inputs = ['source'], outputs = ['out'], local_state = state)\n";
    let store = declare(source, true, "out-dir").unwrap();
    let state = store.actions[0].local_state.as_ref().unwrap();
    assert_eq!(state.timestamp_inputs, ["source"]);
    assert_eq!(state.outputs["out"], "private/result");
    assert_eq!(
        serde_json::from_value::<DeclaredAction>(serde_json::to_value(&store.actions[0]).unwrap())
            .unwrap(),
        store.actions[0]
    );
    for bad in [
        "../escape",
        "/absolute",
        "private/../escape",
        "",
        "private//result",
    ] {
        assert!(
            declare(&source.replace("private/result", bad), true, "out-dir").is_err(),
            "{bad}"
        );
    }
    assert!(declare(
        &source.replace(", inputs = ['source']", ", inputs = []"),
        true,
        "out-dir"
    )
    .unwrap_err()
    .contains("must be declared action inputs"));
    assert!(declare(
        &source.replace("outputs = ['out']", "outputs = []"),
        true,
        "out-dir"
    )
    .unwrap_err()
    .contains("must name declared action outputs"));
}

#[test]
fn local_execution_state_portable_round_trips_and_rejects_timestamp_inputs() {
    let source = r"
state = local_execution_state(
    namespace = 'fixture.portable.v1',
    key = ['compile'],
    compatibility = 'v1',
    estimated_growth_bytes = 1024,
    portable = True,
)
run_action(['compiler', state['path']], inputs = ['source'], outputs = ['out'], local_state = state)
";
    let store = declare(source, true, "out-dir").unwrap();
    let state = store.actions[0].local_state.as_ref().unwrap();
    assert!(state.portable);
    assert_eq!(
        serde_json::from_value::<DeclaredAction>(serde_json::to_value(&store.actions[0]).unwrap())
            .unwrap(),
        store.actions[0]
    );
    let legacy = declare(&source.replace("portable = True,\n", ""), true, "out-dir").unwrap();
    assert!(!legacy.actions[0].local_state.as_ref().unwrap().portable);
    assert!(
        serde_json::to_value(&legacy.actions[0]).unwrap()["local_state"]
            .get("portable")
            .is_none()
    );
    let with_timestamps = source.replace(
        "portable = True,",
        "portable = True, timestamp_inputs = ['source'],",
    );
    assert!(declare(&with_timestamps, true, "out-dir")
        .unwrap_err()
        .contains("timestamp_inputs"));
}
