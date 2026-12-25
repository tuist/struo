use super::*;

fn engine(body: &str, enabled: bool) -> AnalysisEngine {
    AnalysisEngine::from_source_with_options(
        format!(
            r#"
def plan(ctx):
    state = local_execution_state("fixture.v1", ["child"], "compiler", 1024)
    run_action(["compiler"], outputs = ctx["outputs"], local_state = state)
def impl(ctx):
{body}
    return {{}}
custom = {{"_struo_target_kind": True, "kind": "custom", "impl": impl}}
"#
        ),
        AnalysisOptions {
            local_execution_state: if enabled {
                LocalStateUse::Always
            } else {
                LocalStateUse::Never
            },
            ..AnalysisOptions::default()
        },
    )
    .unwrap()
}

#[test]
fn local_execution_state_capability_reaches_analysis_and_deferred_expansion() {
    let workspace = TempDir::new().unwrap();
    let target = target("custom");
    let body = "    if local_execution_state_enabled():\n        state = local_execution_state('fixture.v1', ['parent'], 'compiler', 1024)\n        run_action(['compiler'], local_state = state)\n    expand_actions('plan', inputs = [], outputs = ['result'], args = {})";
    for enabled in [false, true] {
        let engine = engine(body, enabled);
        let analysis = engine
            .analyze_target(&target, workspace.path(), &[])
            .unwrap();
        assert_eq!(
            analysis
                .actions
                .iter()
                .filter(|action| action.local_state.is_some())
                .count(),
            usize::from(enabled)
        );
        let parent = analysis.actions.last().unwrap();
        let expanded = engine.expand_actions(&target, workspace.path(), parent);
        if enabled {
            assert!(expanded.unwrap().actions[0].local_state.is_some());
        } else {
            assert!(expanded.unwrap_err().to_string().contains("capability"));
        }
    }
}

#[test]
fn local_execution_state_cannot_alias_later_file_actions_or_cleanup() {
    let workspace = TempDir::new().unwrap();
    let target = target("custom");
    for operation in [
        "write_path(state['path'] + '/child', 'bad')",
        "prepare_path('.struo/local-execution-state', kind = 'remove')",
    ] {
        let body = format!("    state = local_execution_state('fixture.v1', ['parent'], 'compiler', 1024)\n    run_action(['compiler'], local_state = state)\n    {operation}");
        let error = engine(&body, true)
            .analyze_target(&target, workspace.path(), &[])
            .unwrap_err();
        assert!(error.to_string().contains("overlaps"), "{error:#}");
    }
}

#[test]
fn local_execution_state_paths_are_reserved_without_an_owner_in_this_target() {
    let workspace = TempDir::new().unwrap();
    let target = target("custom");
    for operation in [
        "run_action(['reader'], inputs = ['.struo/local-execution-state/data/other'])",
        "write_path('.struo/local-execution-state/data/other/value', 'bad')",
        "prepare_path('.struo', kind = 'remove')",
    ] {
        let body = format!("    {operation}");
        let error = engine(&body, true)
            .analyze_target(&target, workspace.path(), &[])
            .unwrap_err();
        assert!(error.to_string().contains("overlaps"), "{error:#}");
        assert!(engine(&body, false)
            .analyze_target(&target, workspace.path(), &[])
            .is_ok());
    }
}
