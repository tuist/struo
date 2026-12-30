use super::*;

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn zig_continuations_settle_equally_after_partial_capacity_is_exhausted() {
    use crate::analysis::BuildSession;
    use struo_cas::CacheProvider;
    use struo_frontend::analysis::AnalysisOptions;

    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(
        workspace.path().join("module.star"),
        r#"
def _record(ctx):
    return {}
record = target_kind(verbs = [verb("build", [])], impl = _record)
"#,
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"load("module.star", "record")

modules(
    paths = ["module.star"],
)

record(
    name = "fixture",
)

zig_dependencies(
    name = "dependencies",
    srcs = ["build.zig.zon"],
)
"#,
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("build.zig.zon"),
        r#".{ .dependencies = .{
        .a = .{ .url = "https://invalid.example/a.tar.gz", .hash = "eager-pin" },
        .b = .{ .url = "https://invalid.example/b.tar.gz", .hash = "lazy-pin" },
        .stable = .{ .url = "https://invalid.example/stable.tar.gz", .hash = "stable-pin" },
        .other = .{ .url = "https://invalid.example/other.tar.gz", .hash = "other-pin" },
    } }"#,
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let mut expected = None;
    for exhaust in [false, true] {
        let session = BuildSession::new_with_options(
            workspace.path(),
            &cache,
            graph.clone(),
            AnalysisOptions::default(),
            struo_core::SandboxMode::default(),
        )
        .await
        .unwrap();
        let targets = session.graph_targets();
        let fixture = session
            .build_with_analysis(&targets["fixture"])
            .await
            .unwrap()
            .unwrap();
        let reachable = targets.keys().cloned().collect::<HashSet<_>>();
        let mut state = DeferredState {
            builds: BuildState::new(
                &targets,
                &reachable,
                &reachable,
                HashMap::new(),
                Waits::default(),
            )
            .unwrap(),
            partial_requests: PartialReadiness::new(&targets, &reachable, &HashMap::new()),
            targets: targets.clone(),
            reachable: reachable.clone(),
            active: HashSet::new(),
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
            "dependencies",
            session.build_context(),
            &targets,
            &reachable,
            &reachable,
            &session.uncached_work,
        );
        scheduler.max_in_flight = 1;
        let mut running = RunningTasks::new();
        for (index, snapshot) in [
            vec![("lazy-pin", r#".{ .dependencies = .{ .renamed = .{ .url = "https://invalid.example/unused.tar.gz", .hash = "leaf-pin", .lazy = true } } }"#), ("stable-pin", ".{}")],
            vec![("eager-pin", r#".{ .dependencies = .{ .leaf = .{ .url = "https://invalid.example/leaf.tar.gz", .hash = "leaf-pin" } } }"#)],
            vec![("other-pin", ".{}")],
            vec![("leaf-pin", ".{}")],
        ].into_iter().enumerate() {
            let current = state.targets.values().filter(|target| target.deferred.is_some())
                .min_by_key(|target| &target.label.id).unwrap().clone();
            let current_args = current.deferred.as_ref().unwrap().request.args.to_value();
            // Each round is a new run over the promises the last one left.
            scheduler.resolving = Some(vec![current.label.id.clone()]);
            state.demanded = None;
            for (pin, manifest) in snapshot {
                let producer = current_args["pending"]
                    .as_object().unwrap().iter().find(|(_, value)| value.as_str() == Some(pin)).unwrap().0;
                let output = format!(".struo/out/{producer}/fetch/zig-pkg/{pin}");
                std::fs::create_dir_all(workspace.path().join(&output)).unwrap();
                std::fs::write(workspace.path().join(&output).join("build.zig.zon"), manifest).unwrap();
                let mut outcome = fixture.clone();
                outcome.outputs = vec![output];
                state.record_completion(producer, outcome).unwrap();
            }
            state.active = state.targets.iter()
                .filter(|(_, target)| target.deferred.is_none())
                .map(|(id, _)| id.clone()).collect();
            state.schedule_ready(&scheduler, &mut running).unwrap();
            if exhaust && index == 1 {
                assert!(running.is_empty(), "an exhausted continuation consumed a partial snapshot");
                continue;
            }
            let Completion::Expanded(expanded) =
                running.join_next().await.unwrap().unwrap().unwrap() else { panic!("expected expansion") };
            let ExpandedCompletion {
                target,
                result,
                fingerprint,
                permit,
                producers,
                ..
            } = *expanded;
            state
                .apply_expansion(&scheduler, &target, result, fingerprint, &producers)
                .unwrap();
            drop(permit);
            if index == 0 {
                assert!(state.targets.values().any(|target| target.kind == "zig_package"
                    && target.deferred.is_none()
                    && serde_json::to_value(&target.attrs).unwrap()["import_name"] == "stable"));
                if exhaust {
                    while session.expansion_budget.lock().unwrap().try_reserve(true).unwrap() {}
                }
            }
        }
        assert!(state
            .targets
            .values()
            .all(|target| target.deferred.is_none()));
        let settled = state
            .targets
            .values()
            .filter(|target| target.kind == "zig_package")
            .map(|target| {
                (
                    target.label.id.clone(),
                    serde_json::to_value((
                        &target.attrs,
                        &target.deps,
                        &target.dependency_edges,
                        &target.srcs,
                    ))
                    .unwrap(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(settled.len(), 6);
        if let Some(expected) = &expected {
            assert_eq!(
                &settled, expected,
                "budget fallback changed settled package semantics"
            );
        }
        expected = Some(settled);
    }
}
