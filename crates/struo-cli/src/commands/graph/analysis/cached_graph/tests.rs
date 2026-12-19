use super::*;

fn target(name: &str) -> GraphTarget {
    serde_json::from_value(serde_json::json!({
        "label": {"package": "pkg", "name": name, "id": format!("pkg/{name}")},
        "kind": "product",
        "deps": ["dep-b", "dep-a"],
        "dependency_edges": {"tools": ["tool"]},
        "definition_deps": ["producer-b", "producer-a", "producer-b"],
        "srcs": ["src/**"], "visibility": ["public"],
        "attrs": {"settings": {"items": [true, -7, "λ\n\""]}},
        "capabilities": [{"name": "build", "output_groups": ["default"]}],
        "providers": ["library"],
        "tools": [{"name": "compiler", "executables": ["compile"]}],
        "diagnostics": [{"code": "test", "message": "retained", "repairs": []}],
        "deferred": {
            "owner": {"package": "pkg", "name": "seed", "id": "pkg/seed"},
            "request": {
                "key": "expand", "after": ["metadata"], "implementation": "expand",
                "promises": {"first": "product", "second": "product"},
                "args": {"payload": "valueλ\n".repeat(4_000)}
            }
        }
    }))
    .unwrap()
}

#[test]
fn round_trip_preserves_graph_order_and_fields_without_repeating_shared_payloads() {
    let first = target("first");
    let mut second = first.clone();
    second.label.name = "second".into();
    second.label.id = "pkg/second".into();
    second
        .attrs
        .insert("distinct".into(), struo_frontend::AttrValue::Bool(true));
    let mut third = second.clone();
    third.label.name = "third".into();
    third.label.id = "pkg/third".into();
    Arc::make_mut(&mut third.definition_deps).rotate_left(1);
    third.deferred = None;
    third.generated_by = Some("pkg/seed".into());
    assert!(!serde_json::to_string(&third).unwrap().contains("pkg/seed"));
    let graph = vec![second, third, first];
    let bytes = serde_json::to_vec(&CachedGraph::encode(&graph)).unwrap();
    assert!(bytes.len() < serde_json::to_vec(&graph).unwrap().len() * 3 / 4);
    let restored = serde_json::from_slice::<CachedGraph>(&bytes)
        .unwrap()
        .decode()
        .unwrap();
    assert_eq!(restored, graph);
    assert_eq!(restored[1].generated_by.as_deref(), Some("pkg/seed"));
    let mut unrecorded = graph.clone();
    unrecorded[1].generated_by = None;
    assert_eq!(
        serde_json::to_vec(&CachedGraph::encode_definitions(&graph)).unwrap(),
        serde_json::to_vec(&CachedGraph::encode(&unrecorded)).unwrap()
    );
    assert!(Arc::ptr_eq(
        restored[0].deferred.as_ref().unwrap(),
        restored[2].deferred.as_ref().unwrap()
    ));

    let mut independent = graph.clone();
    independent[0].deferred = Some(Arc::new(
        (**independent[0].deferred.as_ref().unwrap()).clone(),
    ));
    assert_eq!(
        serde_json::to_vec(&CachedGraph::encode(&independent)).unwrap(),
        bytes
    );
    Arc::make_mut(&mut independent[0].definition_deps).swap(0, 1);
    assert_ne!(
        serde_json::to_vec(&CachedGraph::encode(&independent)).unwrap(),
        bytes
    );
}

#[test]
fn malformed_references_and_excessive_materialization_are_cache_misses() {
    let target = target("first");
    let mut encoded = CachedGraph::encode([&target]);
    encoded.targets[0].expansion = Some(usize::MAX);
    assert!(encoded.decode().is_none());
    let mut encoded = CachedGraph::encode([&target]);
    encoded.targets[0].definition = Some(usize::MAX);
    assert!(encoded.decode().is_none());
    let mut encoded = CachedGraph::encode([&target]);
    Arc::make_mut(&mut encoded.targets[0].target.definition_deps)
        .push(Arc::new("ambiguous".into()));
    assert!(encoded.decode().is_none());

    let mut encoded = CachedGraph::encode([&target]);
    let big_string = encoded.pool.strings.len();
    encoded.pool.strings.push("x".repeat(1024 * 1024));
    let overflow_count = (DEFINITION_MEMORY_BYTES / (1024 * 1024)) as usize + 1;
    encoded.definitions = vec![vec![big_string]; overflow_count];
    assert!(encoded.decode().is_none());
}

#[test]
fn targets_sharing_a_definition_list_count_and_materialize_it_once() {
    let target = target("first");
    let mut encoded = CachedGraph::encode(std::iter::repeat_n(&target, 65));
    let big_string = encoded.pool.strings.len();
    encoded.pool.strings.push("x".repeat(1024 * 1024));
    encoded.definitions[0] = vec![big_string];
    let restored = encoded.decode().unwrap();
    assert_eq!(restored.len(), 65);
    assert_eq!(restored[64].definition_deps[0].len(), 1024 * 1024);
    assert!(restored
        .iter()
        .all(|target| Arc::ptr_eq(&target.definition_deps, &restored[0].definition_deps)));
}

#[test]
fn shared_arg_subtrees_across_distinct_expansions_deduplicate_and_round_trip() {
    let shared_payload = serde_json::json!({
        "packages": (0..40).map(|i| serde_json::json!({
            "name": format!("crate-{i}"),
            "version": "1.2.3",
            "features": ["default", "std"],
            "score": -7,
            "ratio": 1.5,
            "flag": true,
            "empty": null,
        })).collect::<Vec<_>>()
    });
    let mut targets = Vec::new();
    for i in 0..8 {
        let mut t = target(&format!("part-{i}"));
        let mut exp = (**t.deferred.as_ref().unwrap()).clone();
        exp.request.key = format!("expand-{i}");
        exp.request.args = struo_frontend::deferred_graph::DeferredArgs::from(serde_json::json!({
            "part": i,
            "shared": shared_payload,
        }));
        t.deferred = Some(Arc::new(exp));
        targets.push(t);
    }
    let raw_bytes = serde_json::to_vec(&targets).unwrap().len();
    let encoded_bytes = serde_json::to_vec(&CachedGraph::encode(&targets)).unwrap();
    assert!(
        encoded_bytes.len() < raw_bytes / 3,
        "expected shared subtrees to deduplicate: encoded={} raw={raw_bytes}",
        encoded_bytes.len()
    );
    let restored = serde_json::from_slice::<CachedGraph>(&encoded_bytes)
        .unwrap()
        .decode()
        .unwrap();
    assert_eq!(restored, targets);
    for (left, right) in restored.iter().zip(&targets) {
        assert_eq!(
            left.deferred
                .as_ref()
                .unwrap()
                .request
                .argument_bytes()
                .unwrap(),
            right
                .deferred
                .as_ref()
                .unwrap()
                .request
                .argument_bytes()
                .unwrap()
        );
    }
}

#[test]
fn cyclic_and_exponential_arg_pools_are_rejected() {
    let target = target("first");

    // Forward/cyclic reference inside pool.nodes must be rejected.
    let mut cyclic = CachedGraph::encode([&target]);
    let bad_index = cyclic.pool.nodes.len();
    cyclic
        .pool
        .nodes
        .push(json_pool::PoolNode::Array(vec![json_pool::PoolVal::Node(
            bad_index,
        )]));
    cyclic.expansions[0].args = json_pool::PoolVal::Node(bad_index);
    assert!(cyclic.decode().is_none());

    // Exponential DAG bomb (2^25 copies of a leaf string) must be rejected before decoding.
    let mut bomb = CachedGraph::encode([&target]);
    bomb.pool.strings.clear();
    bomb.pool.nodes.clear();
    bomb.pool.strings.push("a".repeat(1024));
    bomb.pool
        .nodes
        .push(json_pool::PoolNode::Array(vec![json_pool::PoolVal::Str(0)]));
    for i in 0..25 {
        bomb.pool.nodes.push(json_pool::PoolNode::Array(vec![
            json_pool::PoolVal::Node(i),
            json_pool::PoolVal::Node(i),
        ]));
    }
    bomb.expansions[0].args = json_pool::PoolVal::Node(25);
    assert!(bomb.decode().is_none());

    // Unreferenced oversized definition table entry must be rejected instead of materializing.
    let mut unreferenced = CachedGraph::encode([&target]);
    let big_string = unreferenced.pool.strings.len();
    unreferenced.pool.strings.push("x".repeat(1024 * 1024));
    unreferenced.targets[0].definition = None;
    let overflow_count = (DEFINITION_MEMORY_BYTES / (1024 * 1024)) as usize + 1;
    unreferenced.definitions = vec![vec![big_string; overflow_count]];
    assert!(unreferenced.decode().is_none());

    // Pool nesting past MAX_ARGS_DEPTH must be rejected before decoding.
    let mut too_deep = CachedGraph::encode([&target]);
    too_deep.pool.strings.clear();
    too_deep.pool.nodes.clear();
    too_deep
        .pool
        .nodes
        .push(json_pool::PoolNode::Array(vec![json_pool::PoolVal::Null]));
    for i in 0..struo_frontend::deferred_graph::MAX_ARGS_DEPTH {
        too_deep
            .pool
            .nodes
            .push(json_pool::PoolNode::Array(vec![json_pool::PoolVal::Node(
                i,
            )]));
    }
    too_deep.expansions[0].args =
        json_pool::PoolVal::Node(struo_frontend::deferred_graph::MAX_ARGS_DEPTH);
    assert!(too_deep.decode().is_none());
}

#[test]
fn serde_json_private_number_key_round_trips_through_cached_graph_pool() {
    let mut first = target("first");
    let mut exp = (**first.deferred.as_ref().unwrap()).clone();
    exp.request.args = struo_frontend::deferred_graph::DeferredArgs::from(serde_json::json!({
        "invalid": {"$serde_json::private::Number": "not-a-number"},
        "numeric": {"$serde_json::private::Number": "42"},
    }));
    first.deferred = Some(Arc::new(exp));
    let bytes = serde_json::to_vec(&CachedGraph::encode([&first])).unwrap();
    let restored = serde_json::from_slice::<CachedGraph>(&bytes)
        .unwrap()
        .decode()
        .unwrap();
    assert_eq!(restored, vec![first]);
}

#[test]
fn sorted_definition_lists_factor_common_entries_and_round_trip() {
    let shared: Vec<String> = (0..200).map(|i| format!("dep-{i:04}")).collect();
    let mut targets = Vec::new();
    for i in 0..8 {
        let mut t = target(&format!("member-{i}"));
        let mut deps = shared.clone();
        deps.push(format!("dep-00{:02}-extra-{i}", i * 10));
        deps.sort();
        t.definition_deps = Arc::new(deps.into_iter().map(Arc::new).collect());
        targets.push(t);
    }
    let encoded = CachedGraph::encode(&targets);
    assert_eq!(encoded.common_definitions.len(), shared.len());
    assert!(encoded.definitions.iter().all(|extra| extra.len() == 1));
    let bytes = serde_json::to_vec(&encoded).unwrap();
    let restored = serde_json::from_slice::<CachedGraph>(&bytes)
        .unwrap()
        .decode()
        .unwrap();
    assert_eq!(restored, targets);

    assert!(Arc::ptr_eq(
        &restored[0].definition_deps[0],
        &restored[1].definition_deps[0]
    ));

    // Overlapping common and extra entries must be rejected.
    let mut duplicate = serde_json::from_slice::<CachedGraph>(&bytes).unwrap();
    let shared_entry = duplicate.common_definitions[0];
    duplicate.definitions[0].insert(0, shared_entry);
    assert!(duplicate.decode().is_none());

    // Unsorted common entries must be rejected.
    let mut unsorted = serde_json::from_slice::<CachedGraph>(&bytes).unwrap();
    unsorted.common_definitions.swap(0, 1);
    assert!(unsorted.decode().is_none());
}

#[test]
fn shared_dependency_and_request_lists_are_stored_once_and_round_trip() {
    // A resolver's targets can each depend on every resolved package, and its
    // requests wait on and read from the same producers.
    let producers: Vec<String> = (0..700).map(|i| format!("resolve_{i:040}")).collect();
    let mut targets = Vec::new();
    for i in 0..100 {
        let mut t = target(&format!("member-{i}"));
        t.deps = producers.clone();
        let mut expansion = (**t.deferred.as_ref().unwrap()).clone();
        expansion.request.key = format!("expand-{}", i % 3);
        expansion.request.after = producers.clone();
        expansion.request.read = producers
            .iter()
            .map(|producer| (producer.clone(), vec!["metadata.json".to_string()]))
            .collect();
        t.deferred = Some(Arc::new(expansion));
        targets.push(t);
    }
    targets[7].deps.swap(0, 1);
    let bytes = serde_json::to_vec(&CachedGraph::encode(&targets)).unwrap();
    // One copy of each distinct list, not one per target.
    let one_list = serde_json::to_vec(&producers).unwrap().len();
    assert!(
        bytes.len() < one_list * 8,
        "encoded={} one list={one_list}",
        bytes.len()
    );
    let restored = serde_json::from_slice::<CachedGraph>(&bytes)
        .unwrap()
        .decode()
        .unwrap();
    assert_eq!(restored, targets);

    let mut dangling = serde_json::from_slice::<CachedGraph>(&bytes).unwrap();
    dangling.targets[0].deps = Some(usize::MAX);
    assert!(dangling.decode().is_none());
    let mut dangling = serde_json::from_slice::<CachedGraph>(&bytes).unwrap();
    dangling.expansions[0].read = Some(usize::MAX);
    assert!(dangling.decode().is_none());
}

#[test]
fn references_to_a_shared_list_count_each_copy_against_the_budget() {
    let target = target("first");
    let mut encoded = CachedGraph::encode(std::iter::repeat_n(&target, 300));
    let big = encoded.pool.strings.len();
    encoded.pool.strings.push("x".repeat(1024 * 1024));
    encoded.string_lists = vec![vec![big]];
    for entry in &mut encoded.targets {
        entry.target.deps.clear();
        entry.deps = Some(0);
    }
    assert!(encoded.decode().is_none());
}
