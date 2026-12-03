use std::collections::BTreeSet;

use super::*;
use struo_cas::ActionResult;
use struo_frontend::TargetLabel;

fn target(name: &str, deps: &[&str], roles: &[(&str, Vec<&str>)]) -> Arc<GraphTarget> {
    Arc::new(GraphTarget {
        deferred: None,
        definition_deps: Vec::new(),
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
        attrs: BTreeMap::new(),
        capabilities: Vec::new(),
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
        per_action_outcomes: Vec::new(),
        cache_keys: Vec::new(),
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
        struo_frontend::analysis::analysis_resource_pool(),
    )
    .unwrap();
    let outcome = outcome();
    let provider_pointer = std::ptr::from_ref(outcome.provider.as_ref());
    state.record_completion("dep", outcome).unwrap();

    let inputs = state.dependency_inputs(&root, &reachable).unwrap();

    assert!(!state.outcomes.contains_key("dep"));
    assert_eq!(
        std::ptr::from_ref(inputs.providers[0].as_ref()),
        provider_pointer
    );
    assert!(!inputs.available_inputs["out"].same_target);
    assert!(!inputs.available_inputs["out"].materialized);
    assert!(!inputs.early_dependencies);
    assert_eq!(state.ready.len(), 2);
}

#[test]
fn repeated_roles_keep_an_outcome_alive_until_every_edge_is_read() {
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
        struo_frontend::analysis::analysis_resource_pool(),
    )
    .unwrap();
    state.record_completion("dep", outcome()).unwrap();
    assert_eq!(state.remaining_readers["dep"], 3);
    assert_eq!(state.remaining_deps["root"], 0);

    let inputs = state.dependency_inputs(&root, &reachable).unwrap();

    assert_eq!(inputs.providers.len(), 1);
    assert_eq!(inputs.providers_by_role["tools"].len(), 2);
    assert_eq!(inputs.action_digests.len(), 3);
    assert!(!state.outcomes.contains_key("dep"));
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
        struo_frontend::analysis::analysis_resource_pool(),
    )
    .unwrap();
    state.record_completion("dep", outcome()).unwrap();

    let inputs = state.dependency_inputs(&root, &reachable).unwrap();

    assert!(state.outcomes.contains_key("dep"));
    assert!(state.outcomes["dep"].available_inputs["out"].same_target);
    assert!(!inputs.available_inputs["out"].same_target);
    assert!(std::ptr::eq(
        state.outcomes["dep"].provider.as_ref(),
        inputs.providers[0].as_ref()
    ));
}

#[test]
fn overlapping_dependency_inputs_preserve_edge_precedence() {
    for retain in [false, true] {
        let mut root = target("root", &["normal"], &[("tools", vec!["role"])]);
        Arc::make_mut(&mut root).definition_deps = vec!["definition".to_string()];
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
            struo_frontend::analysis::analysis_resource_pool(),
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

        assert_eq!(inputs.available_inputs.len(), 4);
        for (path, expected) in [
            ("shared", "definition"),
            ("normal", "normal"),
            ("role", "role"),
            ("definition", "definition"),
        ] {
            let input = &inputs.available_inputs[path];
            assert_eq!(input.blob_digest, Digest::of_bytes(expected.as_bytes()));
            assert_eq!(input.materialized, expected == "definition");
            assert!(!input.same_target);
        }
        assert_eq!(inputs.providers.len(), 1);
        assert_eq!(inputs.providers_by_role["tools"].len(), 1);
        assert_eq!(inputs.action_digests.len(), 3);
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
        struo_frontend::analysis::analysis_resource_pool(),
    )
    .unwrap();
    assert_eq!(state.completed, 1);
    assert_eq!(state.ready.pop().unwrap().1 .0, "pending");
    assert!(state.ready.is_empty());
    state.record_completion("pending", outcome()).unwrap();
    assert_eq!(state.ready.pop().unwrap().1 .0, "root");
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
        ("producer".to_string(), producer),
        ("middle".to_string(), Arc::clone(&middle)),
        ("root".to_string(), Arc::clone(&root)),
    ]);
    let reachable = targets.keys().cloned().collect();
    let mut state = BuildState::new(
        &targets,
        &reachable,
        &HashSet::new(),
        HashMap::new(),
        struo_frontend::analysis::analysis_resource_pool(),
    )
    .unwrap();
    state
        .record_early(
            super::super::super::pipeline::EarlyTarget {
                target_id: "producer".to_string(),
                provider: serde_json::json!({}).into(),
                available_inputs: BTreeMap::new(),
            },
            &HashSet::from(["middle".to_string()]),
        )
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

#[tokio::test]
async fn repeated_definition_inputs_preserve_order_subsets_and_memory_pressure() {
    for budget in [1, 1024 * 1024] {
        let resources = Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, budget),
        ));
        let definitions: Vec<_> = (0..70).map(|i| format!("definition-{i:02}")).collect();
        let mut targets: HashMap<_, _> = definitions
            .iter()
            .map(|id| (id.clone(), target(id, &[], &[])))
            .collect();
        targets.insert("normal".into(), target("normal", &[], &[]));
        for name in ["first", "subset", "reverse", "repeat", "evicted"] {
            let mut root = target(name, &["normal"], &[("tools", vec!["normal"])]);
            let ids = &mut Arc::make_mut(&mut root).definition_deps;
            *ids = definitions.clone();
            if name == "subset" {
                ids.remove(69);
                ids.remove(7);
            }
            if name == "reverse" {
                ids.reverse();
            }
            targets.insert(name.into(), root);
        }
        let reachable = targets.keys().cloned().collect();
        let mut state = BuildState::new(
            &targets,
            &reachable,
            &HashSet::new(),
            HashMap::new(),
            Arc::clone(&resources),
        )
        .unwrap();
        for id in definitions.iter().map(String::as_str).chain(["normal"]) {
            let mut result = outcome();
            result.action_digest = Digest::of_bytes(id.as_bytes());
            let input = AvailableInput {
                blob_digest: result.action_digest,
                same_target: true,
                materialized: id.ends_with('9'),
            };
            result.available_inputs =
                BTreeMap::from([("shared".into(), input), (id.into(), input)]);
            state.record_completion(id, result).unwrap();
        }
        for name in ["first", "subset", "reverse", "repeat", "evicted"] {
            if name == "evicted" {
                let permit = tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    resources.acquire(struo_core::ResourceRequest {
                        cpu_slots: 0,
                        memory_bytes: budget,
                        slots: BTreeMap::new(),
                    }),
                )
                .await
                .expect("optional merged inputs must yield memory to actions");
                drop(permit);
            }
            let root = &targets[name];
            let inputs = state.dependency_inputs(root, &reachable).unwrap();
            let expected = root.definition_deps.last().unwrap();
            assert_eq!(
                inputs.available_inputs["shared"].blob_digest,
                Digest::of_bytes(expected.as_bytes())
            );
            assert_eq!(
                inputs.available_inputs["shared"].materialized,
                expected.ends_with('9')
            );
            assert_eq!(
                inputs.available_inputs.len(),
                root.definition_deps.len() + 2
            );
            assert_eq!(inputs.providers.len(), 1);
            assert_eq!(inputs.providers_by_role["tools"].len(), 1);
            let expected_digests: Vec<_> = ["normal", "normal"]
                .into_iter()
                .chain(root.definition_deps.iter().map(String::as_str))
                .map(|id| (id.to_string(), Digest::of_bytes(id.as_bytes())))
                .collect();
            assert_eq!(inputs.action_digests, expected_digests);
            for id in &root.definition_deps {
                let input = &inputs.available_inputs[id];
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
    let mut targets = HashMap::from([("producer".into(), target("producer", &[], &[]))]);
    for name in ["partial", "complete", "repeated"] {
        let mut root = target(name, &[], &[]);
        Arc::make_mut(&mut root).definition_deps = vec!["producer".into()];
        targets.insert(name.into(), root);
    }
    let reachable = targets.keys().cloned().collect();
    let mut state = BuildState::new(
        &targets,
        &reachable,
        &HashSet::new(),
        HashMap::new(),
        struo_frontend::analysis::analysis_resource_pool(),
    )
    .unwrap();
    state
        .record_early(
            super::super::super::pipeline::EarlyTarget {
                target_id: "producer".into(),
                provider: serde_json::json!({}).into(),
                available_inputs: BTreeMap::new(),
            },
            &HashSet::from(["partial".into()]),
        )
        .unwrap();
    let partial = state
        .dependency_inputs(&targets["partial"], &reachable)
        .unwrap();
    assert!(partial.early_dependencies);
    assert!(partial.available_inputs.is_empty());
    state.record_completion("producer", outcome()).unwrap();
    for name in ["complete", "repeated"] {
        let inputs = state.dependency_inputs(&targets[name], &reachable).unwrap();
        assert!(!inputs.early_dependencies);
        assert_eq!(
            inputs.available_inputs["out"].blob_digest,
            Digest::of_bytes(b"output")
        );
        assert!(!inputs.available_inputs["out"].same_target);
    }
    assert!(state.outcomes.is_empty());
}
