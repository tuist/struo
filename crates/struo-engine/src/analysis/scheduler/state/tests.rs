use std::collections::BTreeSet;

use super::super::super::AvailableInput;
use super::*;
use struo_cas::ActionResult;
use struo_frontend::TargetLabel;

fn target(name: &str, deps: &[&str], roles: &[(&str, Vec<&str>)]) -> Arc<GraphTarget> {
    Arc::new(GraphTarget {
        deferred: None,
        definition_deps: std::sync::Arc::default(),
        generated_by: None,
        label: TargetLabel {
            package: String::new(),
            name: name.to_string(),
            id: name.to_string(),
        },
        kind: "test".to_string(),
        deps: deps.iter().map(|dep| (*dep).to_string()).collect(),
        dependency_edges: roles
            .iter()
            .map(|(role, deps)| {
                (
                    (*role).to_string(),
                    deps.iter().map(|dep| (*dep).to_string()).collect(),
                )
            })
            .collect(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: std::collections::BTreeMap::new(),
        attrs: BTreeMap::new(),
        verbs: Vec::new(),
        providers: Vec::new(),
        tools: Vec::new(),
        diagnostics: Vec::new(),
    })
}

fn outcome() -> BuildOutcome {
    let digest = Digest::of_bytes(b"output");
    BuildOutcome {
        workspace_local: false,
        provider: serde_json::json!({"output": "out"}).into(),
        action_digest: Digest::of_bytes(b"action"),
        input_digest: None,
        input_fingerprint: None,
        source_digests: None,
        available_inputs: BTreeMap::from([(
            "out".to_string(),
            AvailableInput {
                blob_digest: digest,
                same_target: true,
                materialized: false,
            },
        )]),
        outputs: vec!["out".to_string()],
        cache_tag: "hit",
        cache_state: struo_core::EvidenceCacheState::Hit,
        result: ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([("out".to_string(), digest)]),
        },
        cached_results: Vec::new(),
        intermediate_outputs: BTreeSet::new(),
        read_only_outputs: BTreeSet::new(),
        per_action_outcomes: Vec::new(),
        tracked_reads: None,
        cache_keys: Vec::new(),
        input_layer: None,
    }
}

fn early(target_id: &str) -> super::super::super::pipeline::EarlyTarget {
    super::super::super::pipeline::EarlyTarget {
        target_id: target_id.to_string(),
        provider: serde_json::json!({}).into(),
        path: "early".to_string(),
        input: AvailableInput {
            blob_digest: Digest::of_bytes(b"early"),
            same_target: false,
            materialized: true,
        },
    }
}

#[test]
fn the_last_reader_moves_an_unretained_outcome() {
    let dep = target("dep", &[], &[]);
    let root = target("root", &["dep"], &[]);
    let targets = HashMap::from([
        ("dep".to_string(), dep),
        ("root".to_string(), Arc::clone(&root)),
    ]);
    let reachable = targets.keys().cloned().collect();
    let retained = HashSet::from(["root".to_string()]);
    let mut state = BuildState::new(
        &targets,
        &reachable,
        &retained,
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();
    let outcome = outcome();
    let provider_pointer = std::ptr::from_ref(outcome.provider.as_ref());
    state.record_completion("dep", outcome).unwrap();

    let inputs = state.dependency_inputs(&root, &reachable).unwrap();
    let available_inputs = inputs.input_layers.flatten();

    assert!(!state.outcomes.contains_key("dep"));
    assert_eq!(
        std::ptr::from_ref(inputs.providers[0].as_ref()),
        provider_pointer
    );
    assert!(!available_inputs["out"].same_target);
    assert!(!available_inputs["out"].materialized);
    assert!(!inputs.early_dependencies);
    assert_eq!(state.ready.len(), 2);
}

#[test]
fn settled_roles_share_metadata_without_retaining_the_full_outcome() {
    let dep = target("dep", &[], &[]);
    let root = target("root", &["dep"], &[("tools", vec!["dep", "dep"])]);
    let targets = HashMap::from([
        ("dep".to_string(), dep),
        ("root".to_string(), Arc::clone(&root)),
    ]);
    let reachable = targets.keys().cloned().collect();
    let mut state = BuildState::new(
        &targets,
        &reachable,
        &HashSet::new(),
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();
    state.record_settled("dep", outcome(), false).unwrap();
    assert!(!state.outcomes.contains_key("dep"));
    assert!(!state.dependents.contains_key("dep"));
    assert_eq!(state.remaining_readers["dep"], 3);
    assert_eq!(state.remaining_deps["root"], 0);

    let inputs = state.dependency_inputs(&root, &reachable).unwrap();

    assert_eq!(inputs.providers.len(), 1);
    assert_eq!(inputs.providers_by_role["tools"].len(), 2);
    assert_eq!(inputs.action_digests.len(), 3);
    assert!(!state.completed_dep_meta.contains_key("dep"));
    assert!(inputs.providers_by_role["tools"]
        .iter()
        .all(|provider| std::ptr::eq(provider.as_ref(), inputs.providers[0].as_ref())));
}

#[test]
fn a_retained_outcome_survives_its_last_dependency_reader() {
    let dep = target("dep", &[], &[]);
    let root = target("root", &["dep"], &[]);
    let targets = HashMap::from([
        ("dep".to_string(), dep),
        ("root".to_string(), Arc::clone(&root)),
    ]);
    let reachable = targets.keys().cloned().collect();
    let mut state = BuildState::new(
        &targets,
        &reachable,
        &reachable,
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();
    state.record_completion("dep", outcome()).unwrap();

    let inputs = state.dependency_inputs(&root, &reachable).unwrap();
    let available_inputs = inputs.input_layers.flatten();

    assert!(state.outcomes.contains_key("dep"));
    assert!(state.outcomes["dep"].available_inputs["out"].same_target);
    assert!(!available_inputs["out"].same_target);
    assert!(std::ptr::eq(
        state.outcomes["dep"].provider.as_ref(),
        inputs.providers[0].as_ref()
    ));
}

#[test]
fn overlapping_dependency_inputs_preserve_edge_precedence() {
    for retain in [false, true] {
        let mut root = target("root", &["normal"], &[("tools", vec!["role"])]);
        Arc::make_mut(&mut root).definition_deps =
            Arc::new(vec![Arc::new("definition".to_string())]);
        let targets = HashMap::from([
            ("normal".to_string(), target("normal", &[], &[])),
            ("role".to_string(), target("role", &[], &[])),
            ("definition".to_string(), target("definition", &[], &[])),
            ("root".to_string(), Arc::clone(&root)),
        ]);
        let reachable = targets.keys().cloned().collect();
        let retained = if retain { &reachable } else { &HashSet::new() };
        let mut state = BuildState::new(
            &targets,
            &reachable,
            retained,
            HashMap::new(),
            Waits::default(),
        )
        .unwrap();
        for name in ["normal", "role", "definition"] {
            let mut outcome = outcome();
            let input = AvailableInput {
                blob_digest: Digest::of_bytes(name.as_bytes()),
                same_target: true,
                materialized: name == "definition",
            };
            outcome.available_inputs =
                BTreeMap::from([("shared".to_string(), input), (name.to_string(), input)]);
            state.record_completion(name, outcome).unwrap();
        }

        let inputs = state.dependency_inputs(&root, &reachable).unwrap();
        let available_inputs = inputs.input_layers.flatten();

        assert_eq!(available_inputs.len(), 4);
        for (path, expected) in [
            ("shared", "definition"),
            ("normal", "normal"),
            ("role", "role"),
            ("definition", "definition"),
        ] {
            let input = &available_inputs[path];
            assert_eq!(input.blob_digest, Digest::of_bytes(expected.as_bytes()));
            assert_eq!(input.materialized, expected == "definition");
            assert!(!input.same_target);
        }
        assert_eq!(inputs.providers.len(), 1);
        assert_eq!(inputs.providers_by_role["tools"].len(), 1);
        assert_eq!(inputs.all_action_digests().len(), 3);
        if retain {
            assert!(state.outcomes["normal"].available_inputs["shared"].same_target);
        }
    }
}

#[test]
fn restored_outcomes_release_all_repeated_edges_but_not_unfinished_dependencies() {
    let root = target(
        "root",
        &["done", "pending"],
        &[("tools", vec!["done", "done"])],
    );
    let targets = HashMap::from([
        ("done".to_string(), target("done", &[], &[])),
        ("pending".to_string(), target("pending", &[], &[])),
        ("root".to_string(), Arc::clone(&root)),
    ]);
    let reachable = targets.keys().cloned().collect();
    let mut state = BuildState::new(
        &targets,
        &reachable,
        &HashSet::new(),
        HashMap::from([("done".to_string(), outcome())]),
        Waits::default(),
    )
    .unwrap();
    assert_eq!(state.completed, 1);
    assert_eq!(state.ready.pop().unwrap().2 .0, "pending");
    assert!(state.ready.is_empty());
    state.record_completion("pending", outcome()).unwrap();
    assert_eq!(state.ready.pop().unwrap().2 .0, "root");
    assert!(state.ready.is_empty());
    let inputs = state.dependency_inputs(&root, &reachable).unwrap();
    assert_eq!(inputs.providers.len(), 2);
    assert_eq!(inputs.providers_by_role["tools"].len(), 2);
    assert_eq!(inputs.action_digests.len(), 4);
    assert!(state.outcomes.is_empty());
}

#[test]
fn incomplete_dependency_identity_survives_intermediate_target_completion() {
    let producer = target("producer", &[], &[]);
    let middle = target("middle", &["producer"], &[]);
    let root = target("root", &["middle"], &[]);
    let targets = HashMap::from([
        ("producer".to_string(), Arc::clone(&producer)),
        ("middle".to_string(), Arc::clone(&middle)),
        ("root".to_string(), Arc::clone(&root)),
    ]);
    let reachable = targets.keys().cloned().collect();
    let mut state = BuildState::new(
        &targets,
        &reachable,
        &HashSet::new(),
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();
    state.dependency_inputs(&producer, &reachable).unwrap();
    state
        .record_early(early("producer"), &HashSet::from(["middle".to_string()]))
        .unwrap();
    assert!(
        state
            .dependency_inputs(&middle, &reachable)
            .unwrap()
            .early_dependencies
    );
    state.record_completion("middle", outcome()).unwrap();
    state.record_completion("producer", outcome()).unwrap();
    assert!(
        state
            .dependency_inputs(&root, &reachable)
            .unwrap()
            .early_dependencies
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn repeated_input_sets_preserve_order_and_subsets() {
    for ordinary in [false, true] {
        let definitions: Vec<_> = (0..70).map(|i| format!("definition-{i:02}")).collect();
        let mut targets: HashMap<_, _> = definitions
            .iter()
            .map(|id| (id.clone(), target(id, &[], &[])))
            .collect();
        for name in ["first", "subset", "reverse", "repeat"] {
            let normal = "normal".to_string();
            targets.insert(normal.clone(), target(&normal, &[], &[]));
            let mut root = target(name, &[&normal], &[("tools", vec![&normal])]);
            let ids = Arc::make_mut(&mut Arc::make_mut(&mut root).definition_deps);
            *ids = definitions.iter().cloned().map(Arc::new).collect();
            if name == "subset" {
                ids.remove(69);
                ids.remove(7);
            }
            if name == "reverse" {
                ids.reverse();
            }
            if ordinary {
                let root = Arc::make_mut(&mut root);
                root.deps.extend(
                    Arc::make_mut(&mut root.definition_deps)
                        .drain(..)
                        .map(Arc::unwrap_or_clone),
                );
            }
            targets.insert(name.into(), root);
        }
        let shared_definitions = Arc::clone(&targets["first"].definition_deps);
        Arc::make_mut(targets.get_mut("repeat").unwrap()).definition_deps = shared_definitions;
        let reachable = targets.keys().cloned().collect();
        let mut state = BuildState::new(
            &targets,
            &reachable,
            &HashSet::new(),
            HashMap::new(),
            Waits::default(),
        )
        .unwrap();
        let normal_ids = ["normal".to_string()];
        for id in definitions.iter().chain(&normal_ids) {
            let mut result = outcome();
            result.action_digest = Digest::of_bytes(id.as_bytes());
            result.provider = serde_json::json!({"id": id}).into();
            let input = AvailableInput {
                blob_digest: result.action_digest,
                same_target: true,
                materialized: id.ends_with('9'),
            };
            result.available_inputs =
                BTreeMap::from([("shared".into(), input), (id.clone(), input)]);
            state.record_completion(id, result).unwrap();
        }
        for name in ["first", "subset", "reverse", "repeat"] {
            let root = &targets[name];
            let inputs = state.dependency_inputs(root, &reachable).unwrap();
            let available_inputs = inputs.input_layers.flatten();
            let definitions = root.definition_ids().cloned().collect::<Vec<_>>();
            let selected = if ordinary {
                &root.deps[1..]
            } else {
                &definitions
            };
            let expected = if ordinary {
                "normal"
            } else {
                selected.last().unwrap()
            };
            assert_eq!(
                available_inputs["shared"].blob_digest,
                Digest::of_bytes(expected.as_bytes())
            );
            assert_eq!(
                available_inputs["shared"].materialized,
                expected.ends_with('9')
            );
            assert_eq!(available_inputs.len(), selected.len() + 2);
            assert_eq!(
                inputs.providers.len(),
                if ordinary { selected.len() + 1 } else { 1 }
            );
            assert_eq!(inputs.providers[0]["id"], "normal");
            if ordinary {
                for (provider, id) in inputs.providers[1..].iter().zip(selected) {
                    assert_eq!(provider["id"], *id);
                }
            }
            assert_eq!(inputs.providers_by_role["tools"].len(), 1);
            assert_eq!(inputs.providers_by_role["tools"][0]["id"], "normal");
            let normal = "normal".to_string();
            assert_eq!(
                available_inputs[&normal].blob_digest,
                Digest::of_bytes(normal.as_bytes())
            );
            let ids: Vec<_> = if ordinary {
                std::iter::once(normal.as_str())
                    .chain(selected.iter().map(String::as_str))
                    .chain(std::iter::once(normal.as_str()))
                    .collect()
            } else {
                [normal.as_str(), normal.as_str()]
                    .into_iter()
                    .chain(selected.iter().map(String::as_str))
                    .collect()
            };
            let expected_digests: Vec<_> = ids
                .into_iter()
                .map(|id| (id.to_string(), Digest::of_bytes(id.as_bytes())))
                .collect();
            assert_eq!(inputs.all_action_digests(), expected_digests);
            for id in selected {
                let input = &available_inputs[id];
                assert_eq!(input.blob_digest, Digest::of_bytes(id.as_bytes()));
                assert_eq!(input.materialized, id.ends_with('9'));
                assert!(!input.same_target);
            }
        }
        assert!(state.outcomes.is_empty());
    }
}

#[test]
fn partial_definition_inputs_do_not_replace_completed_outputs() {
    for ordinary in [false, true] {
        let mut targets = HashMap::from([("producer".into(), target("producer", &[], &[]))]);
        let definitions = Arc::new(vec![Arc::new("producer".into())]);
        for name in ["partial", "complete", "repeated"] {
            let mut root = target(name, &[], &[]);
            if ordinary {
                Arc::make_mut(&mut root).deps = vec!["producer".into()];
            } else {
                Arc::make_mut(&mut root).definition_deps = Arc::clone(&definitions);
            }
            targets.insert(name.into(), root);
        }
        let reachable = targets.keys().cloned().collect();
        let mut state = BuildState::new(
            &targets,
            &reachable,
            &HashSet::new(),
            HashMap::new(),
            Waits::default(),
        )
        .unwrap();
        state
            .dependency_inputs(&targets["producer"], &reachable)
            .unwrap();
        state
            .record_early(early("producer"), &HashSet::from(["partial".into()]))
            .unwrap();
        let partial = state
            .dependency_inputs(&targets["partial"], &reachable)
            .unwrap();
        assert!(partial.early_dependencies);
        assert_eq!(
            partial
                .input_layers
                .flatten()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["early"]
        );
        state.record_completion("producer", outcome()).unwrap();
        for name in ["complete", "repeated"] {
            let inputs = state.dependency_inputs(&targets[name], &reachable).unwrap();
            let available_inputs = inputs.input_layers.flatten();
            assert_eq!(available_inputs.len(), 1);
            assert!(!inputs.early_dependencies);
            assert_eq!(
                available_inputs["out"].blob_digest,
                Digest::of_bytes(b"output")
            );
            assert!(!available_inputs["out"].same_target);
        }
        assert!(state.outcomes.is_empty());
    }
}

#[test]
fn an_expansion_updates_state_as_a_rebuild_would() {
    let before = HashMap::from([
        (
            "root".to_string(),
            target("root", &["promised", "base"], &[]),
        ),
        ("promised".to_string(), target("promised", &["base"], &[])),
        ("base".to_string(), target("base", &[], &[])),
    ]);
    let reachable_before = before.keys().cloned().collect::<HashSet<_>>();
    let mut state = BuildState::new(
        &before,
        &reachable_before,
        &reachable_before,
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();
    state.record_completion("base", outcome()).unwrap();

    // The expansion replaces a ready promise with a target that waits on a
    // new one, which lengthens the chain above the completed `base`.
    let mut after = before.clone();
    after.insert(
        "promised".to_string(),
        target("promised", &["fresh"], &[("tools", vec!["base"])]),
    );
    after.insert("fresh".to_string(), target("fresh", &["base"], &[]));
    let reachable_after = after.keys().cloned().collect::<HashSet<_>>();
    state
        .apply_expansion(
            &after,
            &reachable_after,
            &reachable_after
                .difference(&reachable_before)
                .cloned()
                .collect(),
            &["promised".to_string(), "fresh".to_string()],
            &[Arc::clone(&before["promised"])],
        )
        .unwrap();

    let rebuilt = BuildState::new(
        &after,
        &reachable_after,
        &reachable_after,
        HashMap::from([("base".to_string(), outcome())]),
        Waits::default(),
    )
    .unwrap();
    let sorted = |state: &BuildState| {
        state
            .dependents
            .iter()
            .map(|(id, ids)| {
                let mut ids = ids
                    .iter()
                    .map(|&i| state.labels[i as usize].clone())
                    .collect::<Vec<_>>();
                ids.sort();
                (id.clone(), ids)
            })
            .collect::<BTreeMap<_, _>>()
    };
    let ready = |state: &BuildState| {
        state
            .ready
            .iter()
            .map(|(_, depth, Reverse(id))| (*depth, id.clone()))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(state.remaining_deps, rebuilt.remaining_deps);
    assert_eq!(sorted(&state), sorted(&rebuilt));
    assert_eq!(state.remaining_readers, rebuilt.remaining_readers);
    for id in &reachable_after {
        assert_eq!(state.critical_depth(id), rebuilt.critical_depth(id));
    }
    assert_eq!(ready(&state), BTreeSet::from([(3, "fresh".to_string())]));
    assert_eq!(ready(&state), ready(&rebuilt));
}

// A role the target kind marks as not waiting no longer holds the target
// back, so a compile starts before an unrelated definition gate completes.
// The gate stays in the build, and the role still waits on other kinds.
#[test]
fn a_target_starts_without_dependencies_on_roles_it_does_not_wait_for() {
    let mut other = target("other", &[], &[("resolution", vec!["gate"])])
        .as_ref()
        .clone();
    other.kind = "other".to_string();
    let compile = target("compile", &["source"], &[("resolution", vec!["gate"])]);
    let targets = HashMap::from([
        ("source".to_string(), target("source", &[], &[])),
        ("gate".to_string(), target("gate", &["slow"], &[])),
        ("slow".to_string(), target("slow", &[], &[])),
        ("compile".to_string(), Arc::clone(&compile)),
        ("other".to_string(), Arc::new(other)),
    ]);
    let reachable = targets.keys().cloned().collect::<HashSet<_>>();
    let waits = Waits::new(HashSet::from([(
        "test".to_string(),
        "resolution".to_string(),
    )]));
    let mut state =
        BuildState::new(&targets, &reachable, &HashSet::new(), HashMap::new(), waits).unwrap();
    let mut ready =
        std::iter::from_fn(|| state.ready.pop().map(|(_, _, id)| id.0)).collect::<Vec<_>>();
    ready.sort();
    assert_eq!(ready, ["slow", "source"]);

    state.record_completion("source", outcome()).unwrap();
    assert_eq!(state.ready.pop().unwrap().2 .0, "compile");
    assert!(
        state.ready.is_empty(),
        "the other kind still waits on the gate"
    );
    let inputs = state.dependency_inputs(&compile, &reachable).unwrap();
    assert_eq!(
        inputs
            .action_digests
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["source"]
    );
    assert!(!inputs.providers_by_role.contains_key("resolution"));

    state.record_completion("compile", outcome()).unwrap();
    state.record_completion("slow", outcome()).unwrap();
    assert_eq!(state.ready.pop().unwrap().2 .0, "gate");
    state.record_completion("gate", outcome()).unwrap();
    assert_eq!(state.ready.pop().unwrap().2 .0, "other");
    assert!(
        state.completed < reachable.len(),
        "the build waits for every target"
    );
}

#[test]
fn apply_expansion_computes_exact_diamond_depths_and_ranks_deferred_first() {
    let mut deferred_target: GraphTarget = serde_json::from_value(serde_json::json!({
        "label": {"package": "", "name": "expand", "id": "expand"},
        "kind": "test",
        "verbs": []
    }))
    .unwrap();
    deferred_target.deferred = Some(Arc::new(
        serde_json::from_value(serde_json::json!({
            "owner": {"package": "", "name": "expand", "id": "expand"},
            "request": {
                "key": "k",
                "after": [],
                "implementation": "expand",
                "promises": {"expand": "test"},
                "args": {}
            }
        }))
        .unwrap(),
    ));
    let targets = HashMap::from([
        (
            "root".to_string(),
            target("root", &["long_a", "short"], &[]),
        ),
        ("long_a".to_string(), target("long_a", &["long_b"], &[])),
        ("long_b".to_string(), target("long_b", &["leaf"], &[])),
        ("short".to_string(), target("short", &["leaf"], &[])),
        ("leaf".to_string(), target("leaf", &[], &[])),
        ("expand".to_string(), Arc::new(deferred_target)),
    ]);
    let prev_reachable = HashSet::from(["leaf".to_string(), "expand".to_string()]);
    let mut state = BuildState::new(
        &targets,
        &prev_reachable,
        &prev_reachable,
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();
    let next_reachable = targets.keys().cloned().collect::<HashSet<_>>();
    let changed = vec![
        "root".to_string(),
        "long_a".to_string(),
        "long_b".to_string(),
        "short".to_string(),
    ];
    state
        .apply_expansion(
            &targets,
            &next_reachable,
            &next_reachable
                .difference(&prev_reachable)
                .cloned()
                .collect(),
            &changed,
            &[],
        )
        .unwrap();

    assert_eq!(state.critical_depth("root"), 1);
    assert_eq!(state.critical_depth("long_a"), 2);
    assert_eq!(state.critical_depth("long_b"), 3);
    assert_eq!(state.critical_depth("short"), 2);
    assert_eq!(state.critical_depth("leaf"), 4);

    // Deferred targets pop before regular targets even when regular targets have
    // a deeper critical path.
    let first = state.ready.pop().unwrap();
    let second = state.ready.pop().unwrap();
    assert!(first.0);
    assert_eq!(first.2 .0, "expand");
    assert!(!second.0);
    assert_eq!(second.2 .0, "leaf");
    assert_eq!(second.1, 4);
}

#[test]
fn apply_expansion_propagates_depths_regardless_of_changed_order_and_evicts_non_early_dep_meta() {
    // Reverse-ordered `changed` list (child before parent) must still compute
    // identical depths to a full rebuild, and non-early dependencies must be
    // evicted from `completed_dep_meta` once their last reader consumes them.
    let before = HashMap::from([
        ("leaf".to_string(), target("leaf", &[], &[])),
        ("mid".to_string(), target("mid", &["leaf"], &[])),
    ]);
    let prev_reachable = HashSet::from(["leaf".to_string(), "mid".to_string()]);
    let mut state = BuildState::new(
        &before,
        &prev_reachable,
        &HashSet::new(),
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();

    // Complete `leaf`, consume it from non-early `mid`: its metadata should be
    // evicted from `completed_dep_meta` because no early consumer referenced it.
    state.record_completion("leaf", outcome()).unwrap();
    assert!(state.completed_dep_meta.contains_key("leaf"));
    let _inputs = state
        .dependency_inputs(&before["mid"], &prev_reachable)
        .unwrap();
    assert!(!state.outcomes.contains_key("leaf"));
    assert!(
        !state.completed_dep_meta.contains_key("leaf"),
        "non-early consumed dependency should be evicted from completed_dep_meta"
    );

    // Add a new chain above `mid` with `changed` listed downstream-before-upstream.
    let mut after = before.clone();
    after.insert("top".to_string(), target("top", &["upper"], &[]));
    after.insert("upper".to_string(), target("upper", &["mid"], &[]));
    let next_reachable = after.keys().cloned().collect::<HashSet<_>>();
    let newly_reachable = FxHashSet::from_iter(["upper".to_string(), "top".to_string()]);
    state
        .apply_expansion(
            &after,
            &next_reachable,
            &newly_reachable,
            &["upper".to_string(), "top".to_string()],
            &[],
        )
        .unwrap();
    assert_eq!(state.critical_depth("top"), 1);
    assert_eq!(state.critical_depth("upper"), 2);
    assert_eq!(state.critical_depth("mid"), 3);
}

#[test]
fn early_consumer_pins_dependency_in_completed_dep_meta() {
    let targets = HashMap::from([
        ("early_dep".to_string(), target("early_dep", &[], &[])),
        ("done_dep".to_string(), target("done_dep", &[], &[])),
        (
            "consumer".to_string(),
            target("consumer", &["early_dep", "done_dep"], &[]),
        ),
    ]);
    let reachable = targets.keys().cloned().collect::<HashSet<_>>();
    let mut state = BuildState::new(
        &targets,
        &reachable,
        &HashSet::new(),
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();
    state.record_completion("done_dep", outcome()).unwrap();
    // Schedule `early_dep` so it can publish an early output.
    let _ = state
        .dependency_inputs(&targets["early_dep"], &reachable)
        .unwrap();
    let eligible = HashSet::from(["consumer".to_string()]);
    state
        .record_early(
            crate::analysis::pipeline::EarlyTarget {
                target_id: "early_dep".to_string(),
                provider: serde_json::json!({"early": true}).into(),
                path: "out.rmeta".to_string(),
                input: AvailableInput {
                    blob_digest: Digest::of_bytes(b"rmeta"),
                    same_target: false,
                    materialized: false,
                },
            },
            &eligible,
        )
        .unwrap();
    let inputs = state
        .dependency_inputs(&targets["consumer"], &reachable)
        .unwrap();
    assert!(inputs.early_dependencies);
    assert!(
        state.completed_dep_meta.contains_key("done_dep"),
        "early consumer must keep its already-completed sibling in completed_dep_meta for flush_pending_outcomes"
    );
}

#[test]
fn record_completion_drops_flat_available_inputs_when_input_layer_is_present() {
    let dep = target("dep", &[], &[]);
    let root = target("root", &["dep"], &[]);
    let targets = HashMap::from([
        ("dep".to_string(), dep),
        ("root".to_string(), Arc::clone(&root)),
    ]);
    let reachable = targets.keys().cloned().collect();
    let mut state = BuildState::new(
        &targets,
        &reachable,
        &reachable,
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();
    let mut dep_outcome = outcome();
    let expected_digest = dep_outcome.available_inputs["out"].blob_digest;
    dep_outcome.input_layer = Some(InputLayer::whole(&dep_outcome.available_inputs));
    state.record_completion("dep", dep_outcome).unwrap();

    // Retained outcome releases the flat map because `input_layer` owns it.
    let stored = &state.outcomes["dep"];
    assert!(stored.available_inputs.is_empty());
    let resolved = stored.resolved_available_inputs();
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved["out"].blob_digest, expected_digest);
    assert!(!resolved["out"].same_target);

    // Downstream dependency flattening sees the exact same entry.
    let inputs = state.dependency_inputs(&root, &reachable).unwrap();
    let flattened = inputs.input_layers.flatten();
    assert_eq!(flattened.len(), 1);
    assert_eq!(flattened["out"].blob_digest, expected_digest);
    let owned = state
        .outcomes
        .remove("dep")
        .unwrap()
        .into_available_inputs();
    assert_eq!(owned.len(), 1);
    assert_eq!(owned["out"].blob_digest, flattened["out"].blob_digest);
    assert_eq!(owned["out"].same_target, flattened["out"].same_target);
    assert_eq!(owned["out"].materialized, flattened["out"].materialized);
}

fn target_with_defs(
    name: &str,
    deps: &[&str],
    def_deps: Arc<Vec<Arc<String>>>,
) -> Arc<GraphTarget> {
    let mut t = (*target(name, deps, &[])).clone();
    t.definition_deps = def_deps;
    Arc::new(t)
}

fn outcome_for(label: &str) -> BuildOutcome {
    let digest = Digest::of_bytes(label.as_bytes());
    let out_path = format!("out/{label}");
    let available = BTreeMap::from([(
        out_path.clone(),
        AvailableInput {
            blob_digest: digest,
            same_target: true,
            materialized: false,
        },
    )]);
    let mut o = outcome();
    o.action_digest = Digest::of_bytes(format!("act:{label}").as_bytes());
    o.available_inputs = available.clone();
    o.input_layer = Some(InputLayer::whole(&available));
    o.outputs = vec![out_path.clone()];
    o.result.outputs = BTreeMap::from([(out_path, digest)]);
    o
}

#[test]
fn restored_definition_groups_preserve_depth_without_pinning_inputs() {
    let defs = Arc::new(vec![Arc::new("dep".to_string())]);
    let targets = HashMap::from([
        ("dep".to_string(), target("dep", &[], &[])),
        (
            "consumer".to_string(),
            target_with_defs("consumer", &[], defs),
        ),
        ("root".to_string(), target("root", &["consumer"], &[])),
    ]);
    let state = BuildState::new(
        &targets,
        &targets.keys().cloned().collect(),
        &HashSet::new(),
        HashMap::from([
            ("dep".to_string(), outcome()),
            ("consumer".to_string(), outcome()),
        ]),
        Waits::default(),
    )
    .unwrap();
    assert_eq!(state.critical_depth("dep"), 3);
    assert_eq!(state.remaining_readers["dep"], 0);
}

#[test]
fn shared_definition_deps_match_uncompressed_readiness_inputs_and_expansion() {
    let shared_defs = Arc::new(vec![
        Arc::new("def_a".to_string()),
        Arc::new("def_b".to_string()),
    ]);
    let def_a = target("def_a", &[], &[]);
    let def_b = target("def_b", &["def_a"], &[]);
    let c1 = target_with_defs("c1", &["def_a"], Arc::clone(&shared_defs));
    let c2 = target_with_defs("c2", &[], Arc::clone(&shared_defs));
    let c3 = target_with_defs("c3", &[], Arc::clone(&shared_defs));
    let root = target("root", &["c1", "c2", "c3"], &[]);

    let targets: HashMap<String, Arc<GraphTarget>> =
        [def_a, def_b, c1.clone(), c2.clone(), c3.clone(), root]
            .into_iter()
            .map(|t| (t.label.id.clone(), t))
            .collect();
    let reachable: HashSet<String> = targets.keys().cloned().collect();
    let retained: HashSet<String> = ["root".to_string()].into_iter().collect();

    let mut state = BuildState::new(
        &targets,
        &reachable,
        &retained,
        HashMap::new(),
        Waits::default(),
    )
    .unwrap();

    assert_eq!(state.critical_depth("root"), 1);
    assert_eq!(state.critical_depth("c1"), 2);
    assert_eq!(state.critical_depth("c2"), 2);
    assert_eq!(state.critical_depth("c3"), 2);
    assert_eq!(state.critical_depth("def_b"), 3);
    assert_eq!(state.critical_depth("def_a"), 4);

    let pop_ready = |state: &mut BuildState| -> Option<String> {
        state.ready.pop().map(|(_, _, Reverse(id))| id)
    };

    assert_eq!(pop_ready(&mut state).as_deref(), Some("def_a"));
    assert_eq!(pop_ready(&mut state), None);
    state
        .record_completion("def_a", outcome_for("def_a"))
        .unwrap();

    assert_eq!(pop_ready(&mut state).as_deref(), Some("def_b"));
    assert_eq!(pop_ready(&mut state), None);
    state
        .record_completion("def_b", outcome_for("def_b"))
        .unwrap();

    let mut released = vec![
        pop_ready(&mut state).unwrap(),
        pop_ready(&mut state).unwrap(),
        pop_ready(&mut state).unwrap(),
    ];
    released.sort();
    assert_eq!(released, vec!["c1", "c2", "c3"]);

    for consumer in [&c1, &c2] {
        let inputs = state.dependency_inputs(consumer, &reachable).unwrap();
        let flat = inputs.input_layers.flatten();
        assert!(flat.contains_key("out/def_a"));
        assert!(flat.contains_key("out/def_b"));
        let ids: BTreeSet<String> = inputs
            .all_action_digests()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            ids,
            BTreeSet::from(["def_a".to_string(), "def_b".to_string()])
        );
    }

    let def_c = target("def_c", &[], &[]);
    let c3_new = target_with_defs("c3", &[], Arc::new(vec![Arc::new("def_c".to_string())]));
    let mut updated_targets = targets.clone();
    updated_targets.insert("def_c".to_string(), def_c);
    updated_targets.insert("c3".to_string(), c3_new.clone());
    let mut updated_reachable = reachable.clone();
    updated_reachable.insert("def_c".to_string());
    let newly_reachable: FxHashSet<String> = ["def_c".to_string()].into_iter().collect();
    state
        .apply_expansion(
            &updated_targets,
            &updated_reachable,
            &newly_reachable,
            &["c3".to_string(), "def_c".to_string()],
            &[Arc::clone(&c3)],
        )
        .unwrap();
    assert_eq!(pop_ready(&mut state).as_deref(), Some("def_c"));
    state
        .record_completion("def_c", outcome_for("def_c"))
        .unwrap();
    assert_eq!(pop_ready(&mut state).as_deref(), Some("c3"));
    let c3_inputs = state
        .dependency_inputs(&c3_new, &updated_reachable)
        .unwrap();
    assert!(c3_inputs.input_layers.flatten().contains_key("out/def_c"));
}
