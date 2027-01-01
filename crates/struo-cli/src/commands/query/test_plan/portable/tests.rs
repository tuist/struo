use std::collections::BTreeMap;

use super::*;
use struo_core::{
    SelectedTest, TestSelectionPolicy, TestSelectionReport, TestSharding, TestUnit,
    TEST_SELECTION_SCHEMA,
};
use struo_frontend::{TargetLabel, Verb};

fn fixture() -> (tempfile::TempDir, Vec<GraphTarget>, PortableTestPlan) {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("struo.star"), "").unwrap();
    std::fs::write(workspace.path().join("input"), "discovery input").unwrap();
    let graph = vec![GraphTarget {
        deferred: None,
        definition_deps: std::sync::Arc::default(),
        generated_by: None,
        label: TargetLabel {
            package: String::new(),
            name: "tests".into(),
            id: "tests".into(),
        },
        kind: "custom_test".into(),
        deps: vec![],
        dependency_edges: BTreeMap::default(),
        srcs: vec!["input".into()],
        visibility: vec![],
        unmet_compatibility: Vec::new(),
        exec_properties: BTreeMap::new(),
        attrs: BTreeMap::default(),
        verbs: vec![Verb {
            name: "test".into(),
            output_groups: vec![],
            requires_outputs: vec![],
        }],
        providers: vec![],
        tools: vec![],
        diagnostics: vec![],
    }];
    let manifest = TestManifest::new(
        "tests",
        None,
        "normalized_results",
        true,
        "runner_args",
        TestSharding {
            supported: true,
            granularity: "file".into(),
        },
        [("a", "first"), ("b", "first"), ("c", "second")]
            .into_iter()
            .map(|(id, file)| TestUnit {
                id: id.into(),
                name: id.into(),
                suite: "suite".into(),
                file: Some(file.into()),
            })
            .collect(),
    )
    .unwrap()
    .with_discovery_fingerprint(Some(
        discovery_fingerprint(workspace.path(), &graph, "tests").unwrap(),
    ))
    .unwrap();
    super::super::super::write_test_manifest(workspace.path(), &manifest, false).unwrap();
    let selection = TestSelectionReport {
        schema: TEST_SELECTION_SCHEMA.into(),
        policy: TestSelectionPolicy {
            mode: "explicit".into(),
            safety: "exact".into(),
            evidence: "requested_targets".into(),
        },
        changed_paths: vec![],
        unmatched_paths: vec![],
        tests: vec![SelectedTest {
            id: "tests".into(),
            kind: "custom_test".into(),
            reasons: vec![],
        }],
    };
    let plan = PortableTestPlan::export(
        workspace.path(),
        &graph,
        super::super::plan_from_selection_with_graph(workspace.path(), &graph, selection).unwrap(),
    )
    .unwrap();
    (workspace, graph, plan)
}

#[test]
fn portable_document_rejects_invalid_identity_scopes_and_fixture_splitting() {
    let (workspace, graph, portable) = fixture();
    assert_eq!(portable.plan.batches.len(), 2);
    let legacy = serde_json::to_value(&portable).unwrap();
    assert!(legacy.get("excluded_bindings").is_none());
    serde_json::from_value::<PortableTestPlan>(legacy)
        .unwrap()
        .validate(workspace.path(), &graph)
        .unwrap();
    for filters in [
        vec![vec!["a"], vec!["a", "b", "c"]],
        vec![vec!["a"], vec!["b"], vec!["c"]],
        vec![vec!["a", "b"]],
        vec![vec!["unknown"]],
    ] {
        let mut invalid = portable.clone();
        invalid.plan = TestPlan::new(
            invalid.plan.selection,
            filters
                .into_iter()
                .map(|units| {
                    TestBatch::new("tests", units.into_iter().map(str::to_string).collect())
                        .unwrap()
                })
                .collect(),
        )
        .unwrap();
        invalid.id = invalid.identity().unwrap();
        assert!(invalid.validate(workspace.path(), &graph).is_err());
    }
    let mut invalid = portable.clone();
    invalid.schema = "struo.portable_test_plan.v999".into();
    assert!(invalid.validate(workspace.path(), &graph).is_err());
    let mut invalid = portable.clone();
    invalid.id = "forged".into();
    assert!(invalid.validate(workspace.path(), &graph).is_err());
    assert!(portable.select(&["unknown".into()]).is_err());
    let id = portable.plan.batches[0].id.clone();
    assert!(portable.select(&[id.clone(), id.clone()]).is_err());
    assert_eq!(
        portable.select(&[id]).unwrap().batches,
        portable.plan.batches[..1]
    );
}

#[test]
fn portable_binding_rejects_changed_inputs_configuration_and_module_implementation() {
    let (workspace, graph, portable) = fixture();
    std::fs::write(workspace.path().join("input"), "changed").unwrap();
    assert!(portable
        .validate(workspace.path(), &graph)
        .unwrap_err()
        .to_string()
        .contains("stale"));
    std::fs::write(workspace.path().join("input"), "discovery input").unwrap();
    let mut changed_graph = graph.clone();
    changed_graph[0].srcs.push("new_input".into());
    assert!(portable.validate(workspace.path(), &changed_graph).is_err());
    let mut changed_graph = graph.clone();
    changed_graph[0].attrs.insert(
        "mode".into(),
        struo_frontend::AttrValue::String("changed".into()),
    );
    assert!(portable.validate(workspace.path(), &changed_graph).is_err());
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"modules(
    paths = ["custom.star"],
)
"#,
    )
    .unwrap();
    std::fs::write(workspace.path().join("custom.star"), "VALUE = 2\n").unwrap();
    assert!(portable
        .validate(workspace.path(), &graph)
        .unwrap_err()
        .to_string()
        .contains("stale"));
}

#[test]
fn coverage_plans_bind_excluded_targets_even_when_no_batches_remain() {
    for retain_other in [false, true] {
        let (workspace, mut graph, portable) = fixture();
        let mut other = graph[0].clone();
        other.label.id = "retained".into();
        other.label.name = "retained".into();
        other.srcs = vec!["other".into()];
        graph.push(other);
        std::fs::write(workspace.path().join("other"), "unrelated input").unwrap();
        let mut selection = portable.plan.selection;
        selection.policy.safety = "approximate".into();
        selection.policy.evidence = "declared_graph_and_opt_in_coverage".into();
        selection.changed_paths = vec!["struo.star".into()];
        selection.tests.clear();
        let batches = if retain_other {
            selection.tests.push(SelectedTest {
                id: "retained".into(),
                kind: "custom_test".into(),
                reasons: vec![],
            });
            vec![TestBatch::new("retained", vec![]).unwrap()]
        } else {
            vec![]
        };
        let plan = PortableTestPlan::export(
            workspace.path(),
            &graph,
            TestPlan::new(selection, batches).unwrap(),
        )
        .unwrap();
        plan.validate(workspace.path(), &graph).unwrap();
        let mut incomplete = plan.clone();
        incomplete.excluded_bindings.clear();
        incomplete.id = incomplete.identity().unwrap();
        assert!(incomplete.validate(workspace.path(), &graph).is_err());
        std::fs::write(workspace.path().join("input"), "excluded input changed").unwrap();
        assert!(plan
            .validate(workspace.path(), &graph)
            .unwrap_err()
            .to_string()
            .contains("stale"));
    }
}

#[test]
fn portable_binding_ignores_runtime_outputs_but_tracks_recursive_sources() {
    for patterns in [
        vec!["**/*".into(), "nested/**/*".into()],
        vec![".".into(), "./nested/**/*".into()],
        vec!["nested".into()],
        vec!["nested/*".into()],
    ] {
        let (workspace, mut graph, portable) = fixture();
        graph[0].srcs = patterns;
        let source = workspace.path().join("nested/deeper/source");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "first").unwrap();
        let plan = TestPlan::new(
            portable.plan.selection,
            vec![TestBatch::new("tests", vec![]).unwrap()],
        )
        .unwrap();
        let portable = PortableTestPlan::export(workspace.path(), &graph, plan).unwrap();

        let output = workspace.path().join(".struo/out/tests/binary");
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        std::fs::write(&output, "generated output").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        std::fs::write(&output, "changed generated output").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();

        std::fs::write(&source, "other").unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());
        std::fs::write(&source, "first").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();

        let added = workspace.path().join("nested/deeper/added");
        std::fs::write(&added, "new source").unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());
        std::fs::remove_file(added).unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        std::fs::remove_file(source).unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());
    }
}

#[test]
fn portable_binding_preserves_directory_only_source_patterns() {
    for pattern in ["nested/*/", "nested/subdir/"] {
        let (workspace, mut graph, portable) = fixture();
        graph[0].srcs = vec![pattern.into()];
        let source = workspace.path().join("nested/subdir/input.rs");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "first").unwrap();
        let unrelated = workspace.path().join("nested/unrelated.txt");
        std::fs::write(&unrelated, "first").unwrap();
        let plan = TestPlan::new(
            portable.plan.selection,
            vec![TestBatch::new("tests", vec![]).unwrap()],
        )
        .unwrap();
        let portable = PortableTestPlan::export(workspace.path(), &graph, plan).unwrap();

        std::fs::write(&unrelated, "other").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        std::fs::write(workspace.path().join("nested/added.txt"), "not a source").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        std::fs::write(&source, "other").unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());
        std::fs::write(&source, "first").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        std::fs::write(workspace.path().join("nested/subdir/added.rs"), "source").unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());

        let directory = workspace.path().join("nested/subdir");
        std::fs::remove_dir_all(&directory).unwrap();
        std::fs::write(&directory, "first").unwrap();
        let portable =
            PortableTestPlan::export(workspace.path(), &graph, portable.plan.clone()).unwrap();
        std::fs::write(&directory, "other").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
    }
}

#[test]
fn portable_binding_tracks_provider_runtime_inputs_before_overlapping_sources() {
    for field in ["affected_inputs", "test_discovery_inputs"] {
        let (workspace, mut graph, portable) = fixture();
        graph[0].srcs = vec!["tree".into(), "tree/subdir/**/*".into()];
        std::fs::write(
            workspace.path().join("struo.star"),
            r#"modules(
    paths = ["custom.star"],
)
"#,
        )
        .unwrap();
        std::fs::write(
            workspace.path().join("custom.star"),
            format!(
                "def _impl(ctx):\n    return {{\"{field}\": [\"tree/subdir\"]}}\ncustom_test = target_kind(impl = _impl)\n"
            ),
        )
        .unwrap();
        let source = workspace.path().join("tree/subdir/.struo/input");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "first").unwrap();
        let unrelated = workspace.path().join("tree/.struo/unrelated");
        std::fs::create_dir_all(unrelated.parent().unwrap()).unwrap();
        std::fs::write(&unrelated, "first").unwrap();
        let plan = TestPlan::new(
            portable.plan.selection,
            vec![TestBatch::new("tests", vec![]).unwrap()],
        )
        .unwrap();
        let portable = PortableTestPlan::export(workspace.path(), &graph, plan).unwrap();

        std::fs::write(&unrelated, "other").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        std::fs::write(&source, "other").unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());
        std::fs::write(&source, "first").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        let added = workspace.path().join("tree/subdir/.struo/added");
        std::fs::write(&added, "source").unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());
        std::fs::remove_file(added).unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        std::fs::remove_file(source).unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());
    }
}

#[test]
fn portable_binding_tracks_explicit_runtime_sources() {
    for (package, declared) in [
        ("", ".struo/packages/input.rs"),
        ("", ".struo/packages"),
        ("package", "./.struo/packages/input.rs"),
    ] {
        let (workspace, mut graph, mut portable) = fixture();
        graph[0].label.package = package.into();
        if !package.is_empty() {
            graph[0].label.id = format!("{package}/tests");
        }
        portable.plan.selection.tests[0].id = graph[0].label.id.clone();
        graph[0].srcs = vec!["**/*".into(), declared.into()];
        let source = workspace.path().join(".struo/packages/input.rs");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "first").unwrap();
        let plan = TestPlan::new(
            portable.plan.selection,
            vec![TestBatch::new(&graph[0].label.id, vec![]).unwrap()],
        )
        .unwrap();
        let portable = PortableTestPlan::export(workspace.path(), &graph, plan).unwrap();

        std::fs::create_dir_all(workspace.path().join(".struo/out")).unwrap();
        std::fs::write(workspace.path().join(".struo/out/binary"), "output").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        std::fs::write(&source, "other").unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());
        std::fs::write(&source, "first").unwrap();
        portable.validate(workspace.path(), &graph).unwrap();
        std::fs::remove_file(source).unwrap();
        assert!(portable.validate(workspace.path(), &graph).is_err());
    }
}

#[cfg(unix)]
#[test]
fn portable_binding_tracks_symlink_sources_with_multiple_patterns() {
    let (workspace, mut graph, portable) = fixture();
    graph[0].srcs = vec!["alias/**/*.rs".into(), "tests/**/*.rs".into()];
    std::fs::create_dir_all(workspace.path().join("hidden")).unwrap();
    std::fs::create_dir_all(workspace.path().join("tests/nested")).unwrap();
    std::fs::write(workspace.path().join("tests/nested/test.rs"), "test").unwrap();
    let source = workspace.path().join("hidden/source.rs");
    std::fs::write(&source, "first").unwrap();
    std::os::unix::fs::symlink("hidden", workspace.path().join("alias")).unwrap();
    let plan = TestPlan::new(
        portable.plan.selection,
        vec![TestBatch::new("tests", vec![]).unwrap()],
    )
    .unwrap();
    let portable = PortableTestPlan::export(workspace.path(), &graph, plan).unwrap();

    std::fs::write(
        workspace.path().join("hidden/unrelated.txt"),
        "not a source",
    )
    .unwrap();
    portable.validate(workspace.path(), &graph).unwrap();
    std::fs::write(&source, "other").unwrap();
    assert!(portable.validate(workspace.path(), &graph).is_err());
    std::fs::write(&source, "first").unwrap();
    portable.validate(workspace.path(), &graph).unwrap();
    std::fs::write(workspace.path().join("hidden/added.rs"), "new source").unwrap();
    assert!(portable.validate(workspace.path(), &graph).is_err());
    std::fs::remove_file(workspace.path().join("hidden/added.rs")).unwrap();
    portable.validate(workspace.path(), &graph).unwrap();
    std::fs::remove_file(source).unwrap();
    assert!(portable.validate(workspace.path(), &graph).is_err());
}

#[test]
fn portable_binding_revalidates_metadata_inputs_of_transitive_dependencies() {
    let (workspace, mut graph, portable) = fixture();
    graph[0].kind = "shellspec_test".into();
    graph[0].deps = vec!["direct".into()];
    let mut direct = graph[0].clone();
    direct.label.id = "direct".into();
    direct.label.name = "direct".into();
    direct.kind = "cargo_graph_definitions".into();
    direct.deps = vec!["transitive".into()];
    let mut transitive = graph[0].clone();
    transitive.label.id = "transitive".into();
    transitive.label.name = "transitive".into();
    transitive.deps.clear();
    transitive.srcs.clear();
    transitive.attrs.insert(
        "data".into(),
        struo_frontend::AttrValue::List(vec![struo_frontend::AttrValue::String("data".into())]),
    );
    graph.extend([direct, transitive]);
    let data = workspace.path().join("data");
    std::fs::write(&data, "original").unwrap();
    let plan = TestPlan::new(
        portable.plan.selection,
        vec![TestBatch::new("tests", vec![]).unwrap()],
    )
    .unwrap();
    let portable = PortableTestPlan::export(workspace.path(), &graph, plan).unwrap();
    portable.validate(workspace.path(), &graph).unwrap();
    std::fs::write(&data, "changed").unwrap();
    assert!(portable
        .validate(workspace.path(), &graph)
        .unwrap_err()
        .to_string()
        .contains("portable test plan is stale"));
}

#[cfg(unix)]
#[test]
fn portable_binding_looks_up_named_sources_without_walking_their_package() {
    use std::os::unix::fs::PermissionsExt;
    let (workspace, graph, _) = fixture();
    let fingerprint = || discovery_fingerprint(workspace.path(), &graph, "tests");
    let before = fingerprint().unwrap();
    // A walk of the package would fail on a directory it cannot read.
    let locked = workspace.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let after = fingerprint();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(after.unwrap(), before);

    std::fs::write(workspace.path().join("input"), "changed input").unwrap();
    assert_ne!(fingerprint().unwrap(), before);
}

#[cfg(unix)]
#[test]
fn portable_binding_tracks_links_that_leave_the_workspace() {
    let (workspace, mut graph, _) = fixture();
    graph[0].srcs = vec!["**/*".into()];
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("cases"), "first").unwrap();
    std::os::unix::fs::symlink(outside.path().join("cases"), workspace.path().join("cases"))
        .unwrap();
    std::os::unix::fs::symlink(outside.path().join("later"), workspace.path().join("later"))
        .unwrap();
    let fingerprint = || discovery_fingerprint(workspace.path(), &graph, "tests").unwrap();
    let before = fingerprint();

    std::fs::write(outside.path().join("cases"), "second").unwrap();
    assert_ne!(fingerprint(), before);
    std::fs::write(outside.path().join("cases"), "first").unwrap();
    assert_eq!(fingerprint(), before);

    std::fs::write(outside.path().join("later"), "created").unwrap();
    assert_ne!(fingerprint(), before);
}

/// A cached build leaves a dependency's outputs off disk until an action reads
/// them, so running the tests can add them without changing any input.
#[test]
fn portable_binding_ignores_whether_dependency_outputs_are_on_disk() {
    let (workspace, mut graph, _) = fixture();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"modules(
    paths = ["custom.star"],
)
"#,
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("custom.star"),
        "def _impl(ctx):\n    return {\"sources\": walk_files(\".struo/out\", workspace_relative = True)}\ncustom_test = target_kind(impl = _impl)\n",
    )
    .unwrap();
    let mut producer = graph[0].clone();
    producer.label.id = "crates/source".into();
    producer.label.name = "source".into();
    producer.label.package = "crates".into();
    producer.srcs = vec![];
    graph.push(producer);
    graph[0].deps = vec!["crates/source".into()];
    graph[0]
        .srcs
        .push(".struo/out/crates/source/tree/**".into());
    let fingerprint =
        |graph: &[GraphTarget]| discovery_fingerprint(workspace.path(), graph, "tests").unwrap();
    std::fs::create_dir_all(workspace.path().join(".struo/out")).unwrap();
    let before = fingerprint(&graph);

    let tree = workspace.path().join(".struo/out/crates/source/tree");
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::write(tree.join("lib.rs"), "produced").unwrap();
    assert_eq!(fingerprint(&graph), before);

    let mut changed = graph.clone();
    changed[1].attrs.insert(
        "checksum".into(),
        struo_frontend::AttrValue::String("changed".into()),
    );
    assert_ne!(fingerprint(&changed), before);

    // Nothing in the graph produces this file, so its contents still count.
    let other = workspace.path().join(".struo/out/other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("data"), "first").unwrap();
    graph[0].srcs.push(".struo/out/other/data".into());
    let before = fingerprint(&graph);
    std::fs::write(other.join("data"), "second").unwrap();
    assert_ne!(fingerprint(&graph), before);
}
