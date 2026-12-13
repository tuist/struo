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
    let graph = vec![second, third, first];
    let bytes = serde_json::to_vec(&CachedGraph::encode(&graph)).unwrap();
    assert!(bytes.len() < serde_json::to_vec(&graph).unwrap().len() * 3 / 4);
    let restored = serde_json::from_slice::<CachedGraph>(&bytes)
        .unwrap()
        .decode()
        .unwrap();
    assert_eq!(restored, graph);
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
    Arc::make_mut(&mut encoded.targets[0].target.definition_deps).push("ambiguous".into());
    assert!(encoded.decode().is_none());

    let mut encoded = CachedGraph::encode([&target]);
    encoded.definitions = vec![vec!["x".repeat(1024 * 1024)]; 65];
    assert!(encoded.decode().is_none());
}

#[test]
fn targets_sharing_a_definition_list_count_and_materialize_it_once() {
    let target = target("first");
    let mut encoded = CachedGraph::encode(std::iter::repeat_n(&target, 65));
    encoded.definitions[0] = vec!["x".repeat(1024 * 1024)];
    let restored = encoded.decode().unwrap();
    assert_eq!(restored.len(), 65);
    assert_eq!(restored[64].definition_deps[0].len(), 1024 * 1024);
    assert!(restored
        .iter()
        .all(|target| Arc::ptr_eq(&target.definition_deps, &restored[0].definition_deps)));
}
