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

#[test]
fn graph_resolvers_cannot_read_or_declare_local_execution_state() {
    for body in [
        "    if local_execution_state_enabled():\n        return {}\n    return {}",
        "    if local_execution_state_enabled(optional = True):\n        return {}\n    return {}",
        "    local_execution_state('fixture.v1', ['resolver'], 'compiler', 1024)\n    return {}",
    ] {
        let workspace = TempDir::new().unwrap();
        std::fs::write(
            workspace.path().join("struo.star"),
            "modules(\n    paths = [\"defs.star\"],\n)\n",
        )
        .unwrap();
        std::fs::write(
            workspace.path().join("defs.star"),
            format!(
                r"
def resolve(ctx):
{body}
def impl(ctx):
    return {{}}
custom = target_kind(resolver = resolve, impl = impl)
"
            ),
        )
        .unwrap();
        let engine = AnalysisEngine::for_workspace_with_options(
            workspace.path(),
            AnalysisOptions {
                local_execution_state: LocalStateUse::Always,
                ..AnalysisOptions::default()
            },
        )
        .unwrap();
        let seed = crate::Target {
            package: String::new(),
            kind: "custom".to_string(),
            name: "seed".to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: Vec::new(),
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: std::collections::BTreeMap::new(),
            attrs: BTreeMap::new(),
            typed_attrs: BTreeMap::new(),
            resolver_input_exclude: Vec::new(),
            generated_by: None,
        };
        let error = engine
            .load_graph_workspace_from_seeds_recorded(workspace.path(), vec![seed], vec![])
            .unwrap_err();
        assert!(
            error.to_string().contains("not graph resolution"),
            "unexpected error: {error:#}"
        );
    }
}

#[test]
fn graph_analysis_key_ignores_local_execution_state() {
    let workspace = TempDir::new().unwrap();
    let target = target("custom");
    let make = |mode| {
        AnalysisEngine::from_source_with_options(
            r#"
def impl(ctx):
    return {}
custom = {"_struo_target_kind": True, "kind": "custom", "impl": impl}
"#
            .to_string(),
            AnalysisOptions {
                local_execution_state: mode,
                ..AnalysisOptions::default()
            },
        )
        .unwrap()
    };
    let never = make(LocalStateUse::Never);
    let optional = make(LocalStateUse::Optional);
    let always = make(LocalStateUse::Always);

    let g_never = never
        .graph_analysis_key(&target, workspace.path(), &[], &BTreeMap::new(), "v", "exe")
        .unwrap();
    let g_optional = optional
        .graph_analysis_key(&target, workspace.path(), &[], &BTreeMap::new(), "v", "exe")
        .unwrap();
    let g_always = always
        .graph_analysis_key(&target, workspace.path(), &[], &BTreeMap::new(), "v", "exe")
        .unwrap();
    assert_eq!(g_never, g_optional);
    assert_eq!(g_never, g_always);

    let a_never = never
        .analysis_key(&target, workspace.path(), &[], &BTreeMap::new(), "v", "exe")
        .unwrap();
    let a_optional = optional
        .analysis_key(&target, workspace.path(), &[], &BTreeMap::new(), "v", "exe")
        .unwrap();
    let a_always = always
        .analysis_key(&target, workspace.path(), &[], &BTreeMap::new(), "v", "exe")
        .unwrap();
    assert_ne!(a_never, a_optional);
    assert_ne!(a_never, a_always);
    assert_ne!(a_optional, a_always);
}
