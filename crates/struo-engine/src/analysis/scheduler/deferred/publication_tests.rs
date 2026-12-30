use super::*;

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn published_requests_inherit_cached_and_late_producer_readiness() {
    use crate::analysis::BuildSession;
    use struo_cas::CacheProvider;
    use struo_frontend::analysis::AnalysisOptions;

    for full in [false, true] {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("module.star"), r#"
def _seed(ctx):
    return {"targets": [{"name": "left", "kind": "record"}, {"name": "right", "kind": "record"}], "deferred": [defer_graph(key = "seed", after = ["./left"], implementation = "advance", promises = {"product": "product"})]}
def _record(ctx):
    write_path(declare_output("record"), ctx["label"]["name"])
    return {}
def advance(ctx):
    return {"deferred": [defer_graph(key = "published", after = ["./left", "./right"], after_any = True, implementation = "finish", promises = {"product": "product"})]}
def finish(ctx):
    return {"targets": [{"name": "product", "kind": "product", "attrs": {"seen": ",".join(sorted(ctx["inputs"].keys()))}}]}
record = target_kind(verbs = [verb("build", [])], impl = _record)
product = target_kind(attrs = [attr("seen", "string")])
project = target_kind(resolver = _seed)
"#).unwrap();
        std::fs::write(
            workspace.path().join("struo.star"),
            r#"load("module.star", "project")

modules(
    paths = ["module.star"],
)

project(
    name = "root",
)
"#,
        )
        .unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let session = BuildSession::new_with_options(
            workspace.path(),
            &cache,
            graph,
            AnalysisOptions::default(),
            struo_core::SandboxMode::default(),
        )
        .await
        .unwrap();
        let targets = session.graph_targets();
        session
            .build_with_analysis(&targets["left"])
            .await
            .unwrap()
            .unwrap();
        let left = session
            .build_with_analysis(&targets["left"])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(left.cache_state, struo_core::EvidenceCacheState::Hit);
        let right = session
            .build_with_analysis(&targets["right"])
            .await
            .unwrap()
            .unwrap();
        let reachable = ["left", "right", "product"]
            .into_iter()
            .map(String::from)
            .collect::<HashSet<_>>();
        let mut builds = BuildState::new(
            &targets,
            &reachable,
            &reachable,
            HashMap::new(),
            Waits::default(),
        )
        .unwrap();
        builds.record_completion("left", left).unwrap();
        let mut state = DeferredState {
            partial_requests: PartialReadiness::new(&targets, &reachable, &builds.outcomes),
            targets: targets.clone(),
            reachable: reachable.clone(),
            builds,
            active: HashSet::from(["right".into()]),
            expanded: HashMap::new(),
            expanding: HashSet::new(),
            eligible: HashSet::new(),
            validated: false,
            reverse_deps: None,
            completed_acyclic: FxHashSet::default(),
            acyclic_def_deps: FxHashSet::default(),
            acyclic_def_keep_alive: Vec::new(),
            pending_expansions: std::collections::BinaryHeap::new(),
            waiting_on_expansion: Vec::new(),
            demanded: None,
            scan_cache: Arc::default(),
            restored_producers: HashMap::new(),
        };
        let mut scheduler = BuildScheduler::new(
            "product",
            session.build_context(),
            &targets,
            &reachable,
            &reachable,
            &session.uncached_work,
        );
        scheduler.max_in_flight = 1;
        let mut running = RunningTasks::new();
        state.schedule_ready(&scheduler, &mut running).unwrap();
        let Completion::Expanded(expanded) = running.join_next().await.unwrap().unwrap().unwrap()
        else {
            panic!("expected seed publication")
        };
        let ExpandedCompletion {
            target,
            result,
            fingerprint,
            permit,
            producers,
            ..
        } = *expanded;
        if full {
            state.record_completion("right", right.clone()).unwrap();
        }
        state
            .apply_expansion(&scheduler, &target, result, fingerprint, &producers)
            .unwrap();
        drop(permit);
        state.schedule_ready(&scheduler, &mut running).unwrap();
        assert_eq!(
            running.len(),
            1,
            "a cached producer did not notify the new request"
        );
        if !full {
            state.record_completion("right", right).unwrap();
        }
        let Completion::Expanded(expanded) = running.join_next().await.unwrap().unwrap().unwrap()
        else {
            panic!("expected published request")
        };
        let ExpandedCompletion {
            target,
            result,
            fingerprint,
            permit,
            producers,
            ..
        } = *expanded;
        let expected = if full {
            vec!["left", "right"]
        } else {
            vec!["left"]
        };
        assert_eq!(producers, expected);
        state
            .apply_expansion(&scheduler, &target, result, fingerprint, &producers)
            .unwrap();
        drop(permit);
        assert!(state.targets["product"]
            .definition_ids()
            .eq(expected.iter().copied()));
        assert_eq!(
            state.targets["product"].attrs["seen"],
            struo_frontend::AttrValue::String(expected.join(","))
        );
        let mut remaining_full = 0;
        let mut budget = session.expansion_budget.lock().unwrap();
        while budget.try_reserve(false).is_ok() {
            remaining_full += 1;
        }
        assert_eq!(remaining_full, if full { 1022 } else { 1023 });
        let mut remaining_partial = 0;
        while budget.try_reserve(true).unwrap() {
            remaining_partial += 1;
        }
        assert_eq!(remaining_partial, if full { 1024 } else { 1023 });
    }
}
