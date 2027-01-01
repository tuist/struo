use std::collections::BTreeMap;
use std::sync::Arc;

use struo_frontend::{TargetLabel, Verb};
use tempfile::TempDir;

use super::*;
use crate::commands::query::test_plan::plan;

#[test]
fn deleted_source_still_matches_its_declared_pattern() {
    let workspace = TempDir::new().unwrap();
    let graph = vec![
        target("lib", "library", &["src/**/*.rs"], &[], false),
        target("tests", "test", &["tests/**/*.rs"], &["lib"], true),
    ];

    let report = selection_report(
        workspace.path(),
        &graph,
        &["src/removed/module.rs".to_string()],
    )
    .unwrap();

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].id, "tests");
    assert_eq!(
        report.tests[0].reasons,
        vec!["changed dependency `lib` input `src/removed/module.rs`"]
    );
    assert!(report.unmatched_paths.is_empty());
}

#[test]
fn affected_deps_reach_tests_transitively_within_the_package() {
    let workspace = TempDir::new().unwrap();
    let affected_deps = |name: &str| {
        BTreeMap::from([(
            "_affected_deps".to_string(),
            AttrValue::List(vec![AttrValue::String(name.to_string())]),
        )])
    };
    let mut ui = target("ws/ui", "test", &["libs/ui/**/*"], &[], true);
    ui.attrs = affected_deps("./core");
    let mut app = target("ws/app", "test", &["apps/app/**/*"], &[], true);
    app.attrs = affected_deps("ui");
    let graph = vec![
        target("ws/core", "library", &["libs/core/**/*"], &[], false),
        ui,
        app,
        target("ws/other", "test", &["libs/other/**/*"], &[], true),
    ];

    let report =
        selection_report(workspace.path(), &graph, &["ws/libs/core/a.ts".to_string()]).unwrap();

    let reason = "changed dependency `ws/core` input `ws/libs/core/a.ts`".to_string();
    assert_eq!(
        report
            .tests
            .iter()
            .map(|test| (test.id.as_str(), test.reasons.clone()))
            .collect::<Vec<_>>(),
        vec![("ws/ui", vec![reason.clone()]), ("ws/app", vec![reason])]
    );
}

#[test]
fn graph_definition_changes_select_every_test() {
    let workspace = TempDir::new().unwrap();
    let graph = vec![
        target("unit", "test", &["unit.rs"], &[], true),
        target("integration", "test", &["integration.rs"], &[], true),
    ];

    let report = selection_report(workspace.path(), &graph, &["struo.star".to_string()]).unwrap();

    assert_eq!(
        report
            .tests
            .iter()
            .map(|test| test.id.as_str())
            .collect::<Vec<_>>(),
        vec!["unit", "integration"]
    );
}

#[test]
fn test_plan_identity_is_stable_and_independent_of_changed_path_order() {
    let workspace = TempDir::new().unwrap();
    let graph = vec![target(
        "unit",
        "test",
        &["src/**/*.rs", "tests/**/*.rs"],
        &[],
        true,
    )];

    let first = plan(
        workspace.path(),
        &graph,
        &["tests/a.rs".to_string(), "src/a.rs".to_string()],
    )
    .unwrap();
    let second = plan(
        workspace.path(),
        &graph,
        &["src/a.rs".to_string(), "tests/a.rs".to_string()],
    )
    .unwrap();

    assert_eq!(first.id, second.id);
    assert_eq!(first.batches, second.batches);
}

#[test]
fn paths_outside_known_packages_conservatively_select_every_test() {
    let workspace = TempDir::new().unwrap();
    let graph = vec![target("tests/unit", "test", &["**/*.rs"], &[], true)];

    let report = selection_report(
        workspace.path(),
        &graph,
        &["documentation/README.md".to_string()],
    )
    .unwrap();

    assert_eq!(report.tests.len(), 1);
    assert!(report.tests[0].reasons[0].contains("has no declared owner"));
    assert_eq!(report.unmatched_paths, vec!["documentation/README.md"]);
}

#[test]
fn package_manifest_changes_select_only_package_dependents() {
    let workspace = TempDir::new().unwrap();
    let graph = vec![
        target("packages/core/Library", "library", &["src/**"], &[], false),
        target(
            "packages/core/UnitTests",
            "test",
            &["tests/**"],
            &["packages/core/Library"],
            true,
        ),
        target("apps/OtherTests", "test", &["tests/**"], &[], true),
    ];

    let report = selection_report(
        workspace.path(),
        &graph,
        &["packages/core/package.json".to_string()],
    )
    .unwrap();

    assert_eq!(
        report
            .tests
            .iter()
            .map(|test| test.id.as_str())
            .collect::<Vec<_>>(),
        vec!["packages/core/UnitTests"]
    );
    assert!(report.unmatched_paths.is_empty());
}

#[test]
fn unowned_files_use_the_nearest_package() {
    let workspace = TempDir::new().unwrap();
    let graph = vec![
        target("packages/core/UnitTests", "test", &["tests/**"], &[], true),
        target("apps/OtherTests", "test", &["tests/**"], &[], true),
    ];

    let report = selection_report(
        workspace.path(),
        &graph,
        &["packages/core/README.md".to_string()],
    )
    .unwrap();

    assert_eq!(report.tests[0].id, "packages/core/UnitTests");
    assert_eq!(report.tests.len(), 1);
    assert!(report.unmatched_paths.is_empty());
}

#[test]
fn changed_paths_that_are_not_workspace_relative_do_not_fail_selection() {
    let workspace = TempDir::new().unwrap();
    let graph = vec![target("unit", "test", &["tests/**/*.rs"], &[], true)];

    // Absolute paths and `..` escapes cannot be normalized to workspace-relative
    // form. They must degrade to conservative selection, not abort the command.
    let report = selection_report(
        workspace.path(),
        &graph,
        &["/etc/hosts".to_string(), "../outside/file.rs".to_string()],
    )
    .unwrap();

    assert_eq!(report.tests.len(), 1);
    assert!(report.tests[0].reasons[0].contains("has no declared owner"));
}

#[test]
fn configured_module_changes_select_every_test() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"modules(
    paths = ["modules/**/*.star"],
)
"#,
    )
    .unwrap();
    let graph = vec![target("unit", "test", &["tests/**/*.rs"], &[], true)];

    let report = selection_report(
        workspace.path(),
        &graph,
        &["modules/testing.star".to_string()],
    )
    .unwrap();

    assert_eq!(report.tests.len(), 1);
    assert!(report.tests[0].reasons[0].contains("changed graph definition"));
}

#[test]
fn default_selection_uses_only_test_roots_reported_by_the_resolver() {
    let mut resolver = target("cargo", "cargo_workspace", &["Cargo.toml"], &[], false);
    resolver.attrs.insert(
        "_default_test_roots".to_string(),
        AttrValue::List(vec![AttrValue::String("first_party_tests".to_string())]),
    );
    let graph = vec![
        resolver,
        target(
            "first_party_tests",
            "rust_test",
            &["tests/main.rs"],
            &[],
            true,
        ),
        target(
            "dependency_tests",
            "rust_test",
            &["vendor/dependency/tests.rs"],
            &[],
            true,
        ),
    ];

    let report =
        default_selection_report(&graph, &BTreeSet::from(["cargo_workspace".to_string()])).unwrap();

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].id, "first_party_tests");
    assert_eq!(report.policy.evidence, "resolver_test_roots");
}

#[test]
fn a_changed_workspace_manifest_selects_the_first_party_tests_it_reports() {
    let workspace = TempDir::new().unwrap();
    let mut resolver = target(
        "packages/tool/swift_package",
        "swift_package_workspace",
        &["Package.swift"],
        &["packages/tool/Tool"],
        false,
    );
    resolver.attrs.insert(
        "_default_test_roots".to_string(),
        AttrValue::List(vec![AttrValue::String("ToolTests".to_string())]),
    );
    let graph = vec![
        resolver,
        target(
            "packages/tool/Tool",
            "apple_library",
            &["Sources/Tool/Tool.swift"],
            &[],
            false,
        ),
        target(
            "packages/tool/ToolTests",
            "apple_test_bundle",
            &["Tests/ToolTests/Test.swift"],
            &["packages/tool/Tool"],
            true,
        ),
        target(
            "packages/tool/DependencyTests",
            "apple_test_bundle",
            &[".struo/swift-package-packages/dependency/Tests/Test.swift"],
            &[],
            true,
        ),
    ];

    let selected = |graph: &[GraphTarget]| {
        selection_report(
            workspace.path(),
            graph,
            &["packages/tool/Package.swift".to_string()],
        )
        .unwrap()
        .tests
        .into_iter()
        .map(|test| (test.id, test.reasons))
        .collect::<Vec<_>>()
    };

    assert_eq!(
        selected(&graph),
        vec![(
            "packages/tool/ToolTests".to_string(),
            vec!["changed workspace manifest `packages/tool/Package.swift` of `packages/tool/swift_package`".to_string()]
        )]
    );

    // A generated target that claims the manifest itself owns the change.
    let mut claimed = graph.clone();
    claimed[1].srcs.push("Package.swift".to_string());
    let selected = selected(&claimed);
    assert_eq!(
        selected
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        vec!["packages/tool/ToolTests"]
    );
    assert!(
        !selected[0]
            .1
            .iter()
            .any(|reason| reason.contains("workspace manifest")),
        "{selected:?}"
    );
}

#[test]
fn default_selection_resolves_reported_test_names_inside_the_seed_package() {
    let mut resolver = target(
        "packages/tool/swift_package",
        "swift_package_workspace",
        &["Package.swift"],
        &[],
        false,
    );
    resolver.attrs.insert(
        "_default_test_roots".to_string(),
        AttrValue::List(vec![AttrValue::String("ToolTests".to_string())]),
    );
    let graph = vec![
        resolver,
        target(
            "packages/tool/ToolTests",
            "apple_test_bundle",
            &["Tests/ToolTests/Test.swift"],
            &[],
            true,
        ),
    ];

    let report = default_selection_report(
        &graph,
        &BTreeSet::from(["swift_package_workspace".to_string()]),
    )
    .unwrap();

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].id, "packages/tool/ToolTests");
}

fn catalog(id: &str, kind: &str, roots: &[&str]) -> GraphTarget {
    let mut target = target(id, kind, &[], &[], false);
    target.attrs.insert(
        "_default_test_roots".to_string(),
        AttrValue::List(
            roots
                .iter()
                .map(|name| AttrValue::String((*name).to_string()))
                .collect(),
        ),
    );
    target
}

fn default_report(graph: &[GraphTarget]) -> Result<TestSelectionReport> {
    default_selection_report(graph, &BTreeSet::from(["workspace".to_string()]))
}

fn catalog_failure(graph: &[GraphTarget], code: &str, owner: &str) -> struo_frontend::Diagnostic {
    let diagnostic = default_report(graph)
        .unwrap_err()
        .downcast::<struo_frontend::analysis::AnalysisFailure>()
        .unwrap()
        .diagnostic;
    assert_eq!(diagnostic.code, code);
    assert_eq!(diagnostic.target.as_deref(), Some(owner));
    assert_eq!(diagnostic.attribute.as_deref(), Some("_default_test_roots"));
    assert!(!diagnostic.repairs.is_empty());
    diagnostic
}

#[test]
fn default_catalogs_expand_asymmetric_diamonds_without_widening_scope() {
    let graph = vec![
        catalog("seed", "workspace", &["left", "right", "direct", "left"]),
        catalog("left", "catalog", &["shared"]),
        catalog("right", "catalog", &["middle", "right_test"]),
        catalog("middle", "catalog", &["shared", "right_test"]),
        catalog("shared", "catalog", &["unit", "unit"]),
        catalog("second_seed", "workspace", &["shared"]),
        target("unit", "check", &[], &[], true),
        target("right_test", "check", &[], &[], true),
        target("direct", "check", &[], &[], true),
        target("unrelated", "check", &[], &["unit"], true),
        catalog("unrelated_catalog", "catalog", &["missing"]),
    ];

    let report = default_report(&graph).unwrap();
    assert_eq!(
        report
            .tests
            .iter()
            .map(|test| test.id.as_str())
            .collect::<Vec<_>>(),
        ["unit", "right_test", "direct"]
    );
    assert_eq!(report.policy.evidence, "resolver_test_roots");
    assert_eq!(report.policy.safety, "exact");
    let mut reversed = graph.clone();
    reversed.reverse();
    let mut ids = default_report(&reversed)
        .unwrap()
        .tests
        .into_iter()
        .map(|test| test.id)
        .collect::<Vec<_>>();
    ids.sort();
    assert_eq!(ids, ["direct", "right_test", "unit"]);
}

#[test]
fn default_catalog_references_are_relative_to_each_catalog_package() {
    let graph = vec![
        catalog("pkg/seed", "workspace", &["nested/catalog"]),
        catalog(
            "pkg/nested/catalog",
            "catalog",
            &["./tests", "deeper/catalog"],
        ),
        catalog("pkg/nested/deeper/catalog", "catalog", &["tests"]),
        target("pkg/nested/tests", "check", &[], &[], true),
        target("pkg/nested/deeper/tests", "check", &[], &[], true),
        target("pkg/tests", "check", &[], &[], true),
        target("tests", "check", &[], &[], true),
    ];
    let report = default_report(&graph).unwrap();
    assert_eq!(
        report
            .tests
            .iter()
            .map(|test| test.id.as_str())
            .collect::<Vec<_>>(),
        ["pkg/nested/tests", "pkg/nested/deeper/tests"]
    );
}

#[test]
fn explicit_empty_catalogs_do_not_fall_back_to_all_tests() {
    for graph in [
        vec![catalog("seed", "workspace", &[])],
        vec![
            catalog("seed", "workspace", &["empty"]),
            catalog("empty", "catalog", &[]),
        ],
        vec![catalog("seed", "workspace", &["empty"]), {
            let mut empty = catalog("empty", "catalog", &[]);
            empty.verbs = target("test", "check", &[], &[], true).verbs;
            empty
        }],
    ] {
        let mut graph = graph;
        graph.push(target("unrelated", "check", &[], &[], true));
        let report = default_report(&graph).unwrap();
        assert!(report.tests.is_empty());
        assert_eq!(report.policy.evidence, "resolver_test_roots");
    }
}

#[test]
fn absent_seed_catalog_preserves_legacy_dependency_selection() {
    let graph = vec![
        target("seed", "workspace", &[], &["library"], false),
        target("library", "library", &[], &[], false),
        target("unit", "check", &[], &["library"], true),
        target("unrelated", "check", &[], &[], true),
    ];
    let report = default_report(&graph).unwrap();
    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].id, "unit");
    assert_eq!(report.policy.evidence, "discovered_workspace_roots");
}

#[test]
fn roots_without_tests_fall_back_only_to_declared_tests() {
    let mut dependency = target("dependency_test", "check", &[], &[], true);
    dependency.generated_by = Some("seed".to_string());
    let graph = vec![
        target("seed", "workspace", &[], &["job"], false),
        target("job", "task", &[], &[], false),
        target("unit", "check", &[], &[], true),
        dependency,
    ];
    let report = default_report(&graph).unwrap();
    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].id, "unit");
}

#[test]
fn explicit_catalog_scope_does_not_include_legacy_seed_dependents() {
    let graph = vec![
        catalog("explicit_seed", "workspace", &["unit"]),
        target("legacy_seed", "workspace", &[], &["library"], false),
        target("library", "library", &[], &[], false),
        target("unit", "check", &[], &[], true),
        target("unrelated", "check", &[], &["library"], true),
    ];
    let report = default_report(&graph).unwrap();
    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].id, "unit");
}

#[test]
fn default_catalog_missing_references_report_the_owner_and_resolved_name() {
    for nested in [false, true] {
        let mut graph = vec![catalog("pkg/seed", "workspace", &["missing"])];
        let owner = if nested {
            graph[0] = catalog("pkg/seed", "workspace", &["catalog"]);
            graph.push(catalog("pkg/catalog", "catalog", &["missing"]));
            "pkg/catalog"
        } else {
            "pkg/seed"
        };
        let diagnostic = catalog_failure(&graph, "missing_default_test_root", owner);
        assert!(diagnostic.message.contains("pkg/missing"));
    }
}

#[test]
fn default_catalog_cycles_are_not_confused_with_shared_subcatalogs() {
    for graph in [
        vec![catalog("seed", "workspace", &["seed"])],
        vec![
            catalog("seed", "workspace", &["catalog"]),
            catalog("catalog", "catalog", &["seed"]),
        ],
        vec![
            catalog("seed", "workspace", &["catalog"]),
            catalog("catalog", "catalog", &["nested"]),
            catalog("nested", "catalog", &["catalog"]),
        ],
    ] {
        let owner = graph.last().unwrap().label.id.as_str();
        let diagnostic = catalog_failure(&graph, "cyclic_default_test_catalog", owner);
        assert!(diagnostic.message.contains("cycle"));
    }
}

#[test]
fn malformed_default_catalogs_are_rejected_on_seeds_and_nested_catalogs() {
    for value in [
        AttrValue::String("unit".to_string()),
        AttrValue::List(vec![AttrValue::List(vec![])]),
        AttrValue::List(vec![AttrValue::String(String::new())]),
        AttrValue::List(vec![AttrValue::String("./".to_string())]),
    ] {
        for nested in [false, true] {
            let mut graph = vec![catalog("seed", "workspace", &["catalog"])];
            if nested {
                graph.push(catalog("catalog", "catalog", &[]));
            }
            let owner = graph.last_mut().unwrap();
            owner
                .attrs
                .insert("_default_test_roots".to_string(), value.clone());
            let id = owner.label.id.clone();
            catalog_failure(&graph, "invalid_default_test_catalog", &id);
        }
    }
}

#[test]
fn absent_catalog_on_a_non_test_reference_is_not_an_explicit_empty_catalog() {
    let graph = vec![
        catalog("seed", "workspace", &["catalog"]),
        target("catalog", "catalog", &[], &[], false),
        target("unrelated", "check", &[], &[], true),
    ];
    let diagnostic = catalog_failure(&graph, "non_test_default_test_root", "seed");
    assert!(diagnostic.message.contains("`catalog`"));
}

fn manifest_catalog_graph() -> Vec<GraphTarget> {
    let mut seed = catalog("pkg/seed", "workspace", &["nested/catalog"]);
    seed.srcs.push("Workspace.manifest".to_string());
    vec![
        seed,
        catalog("pkg/nested/catalog", "catalog", &["deeper/catalog", "unit"]),
        catalog("pkg/nested/deeper/catalog", "catalog", &["unit", "unit"]),
        target("pkg/nested/unit", "check", &["tests/unit/**"], &[], true),
        target(
            "pkg/nested/deeper/unit",
            "check",
            &["tests/unit/**"],
            &[],
            true,
        ),
        target(
            "pkg/dependency_tests",
            "check",
            &["vendor/tests/**"],
            &[],
            true,
        ),
    ]
}

fn manifest_selection(graph: &[GraphTarget]) -> Result<TestSelectionReport> {
    let workspace = TempDir::new().unwrap();
    selection_report(
        workspace.path(),
        graph,
        &["pkg/Workspace.manifest".to_string()],
    )
}

#[test]
fn manifest_changes_expand_ready_catalogs_to_exact_first_party_tests() {
    let report = manifest_selection(&manifest_catalog_graph()).unwrap();
    assert_eq!(
        report
            .tests
            .iter()
            .map(|test| test.id.as_str())
            .collect::<Vec<_>>(),
        ["pkg/nested/unit", "pkg/nested/deeper/unit"]
    );
    for test in &report.tests {
        assert_eq!(
            test.reasons,
            ["changed workspace manifest `pkg/Workspace.manifest` of `pkg/seed`"]
        );
    }
    assert!(report.unmatched_paths.is_empty());
}

#[test]
fn manifest_changes_respect_explicit_empty_ready_catalogs() {
    for index in [0, 1] {
        let mut graph = manifest_catalog_graph();
        graph[index]
            .attrs
            .insert("_default_test_roots".to_string(), AttrValue::List(vec![]));
        let report = manifest_selection(&graph).unwrap();
        assert!(report.tests.is_empty());
        assert!(report.unmatched_paths.is_empty());
    }
}

#[test]
fn manifest_catalog_failures_preserve_structured_diagnostics() {
    for (value, code, reference) in [
        (
            AttrValue::List(vec![AttrValue::String("catalog".to_string())]),
            "cyclic_default_test_catalog",
            "pkg/nested/catalog",
        ),
        (
            AttrValue::List(vec![AttrValue::String("missing".to_string())]),
            "missing_default_test_root",
            "pkg/nested/missing",
        ),
        (
            AttrValue::String("unit".to_string()),
            "invalid_default_test_catalog",
            "pkg/nested/catalog",
        ),
        (
            AttrValue::List(vec![AttrValue::String("not_a_test".to_string())]),
            "non_test_default_test_root",
            "pkg/nested/not_a_test",
        ),
    ] {
        let mut graph = manifest_catalog_graph();
        graph[1]
            .attrs
            .insert("_default_test_roots".to_string(), value);
        graph.push(target("pkg/nested/not_a_test", "library", &[], &[], false));
        let diagnostic = manifest_selection(&graph)
            .unwrap_err()
            .downcast::<struo_frontend::analysis::AnalysisFailure>()
            .unwrap()
            .diagnostic;
        assert_eq!(diagnostic.code, code);
        assert_eq!(diagnostic.target.as_deref(), Some("pkg/nested/catalog"));
        assert_eq!(diagnostic.attribute.as_deref(), Some("_default_test_roots"));
        assert!(!diagnostic.repairs.is_empty());
        assert!(diagnostic.message.contains(reference));
    }
}

#[test]
fn root_package_owns_its_tree_except_the_paths_it_excludes() {
    let workspace = TempDir::new().unwrap();
    let mut root_library = target("app", "library", &["./**/*"], &["util"], false);
    root_library.attrs.insert(
        "srcs_exclude".to_string(),
        AttrValue::List(vec![
            AttrValue::String("crates/util/**".to_string()),
            AttrValue::String("target/**".to_string()),
        ]),
    );
    // `gen`'s build script reads `proto`, which lies in the root package's tree.
    let mut generated = target("gen", "library", &["crates/gen/**/*"], &[], false);
    generated.attrs.insert(
        "build_script_data".to_string(),
        AttrValue::List(vec![AttrValue::String("proto".to_string())]),
    );
    let graph = vec![
        target("util", "library", &["crates/util/**/*"], &[], false),
        target("util_tests", "test", &["crates/util/**/*"], &["util"], true),
        generated,
        target("gen_consumer_tests", "test", &[], &["gen"], true),
        root_library,
        target("app_tests", "test", &[], &["app"], true),
    ];
    let selected = |path: &str| {
        let report = selection_report(workspace.path(), &graph, &[path.to_string()]).unwrap();
        (
            report
                .tests
                .iter()
                .map(|test| test.id.clone())
                .collect::<Vec<_>>(),
            report.unmatched_paths,
        )
    };

    assert_eq!(
        selected("src/lib.rs"),
        (vec!["app_tests".to_string()], vec![])
    );
    assert_eq!(
        selected("docs/guide.md"),
        (vec!["app_tests".to_string()], vec![])
    );
    assert_eq!(
        selected("crates/util/src/lib.rs"),
        (
            vec!["util_tests".to_string(), "app_tests".to_string()],
            vec![]
        )
    );
    assert_eq!(
        selected("proto/api/v1/ref.proto"),
        (
            vec!["gen_consumer_tests".to_string(), "app_tests".to_string()],
            vec![]
        )
    );
    // Build output the root package excludes is nobody's input.
    assert_eq!(selected("target/debug/app"), (vec![], vec![]));
}

#[test]
fn a_path_another_target_owns_still_selects_the_targets_that_name_it() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join("src")).unwrap();
    std::fs::write(
        workspace.path().join("src/lib.rs"),
        "read(\"docs/reference/cli.md\")",
    )
    .unwrap();
    let mut app = target("app", "library", &["./**/*"], &[], false);
    for (name, pattern) in [
        ("_affected_srcs", "src/**"),
        ("_affected_mentions", "**/*.rs"),
    ] {
        app.attrs.insert(
            name.to_string(),
            AttrValue::List(vec![AttrValue::String(pattern.to_string())]),
        );
    }
    let graph = vec![
        app,
        target("app_tests", "test", &[], &["app"], true),
        target("docs_lint", "test", &["docs/**"], &[], true),
    ];
    let selected = |path: &str| {
        selection_report(workspace.path(), &graph, &[path.to_string()])
            .unwrap()
            .tests
            .into_iter()
            .map(|test| test.id)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        selected("docs/reference/cli.md"),
        ["app_tests", "docs_lint"]
    );
    assert_eq!(selected("docs/guide.md"), ["docs_lint"]);
}

#[test]
fn workspace_inputs_select_nested_catalog_leaves() {
    let workspace = TempDir::new().unwrap();
    let mut seed = catalog("seed", "workspace", &["nested"]);
    seed.attrs.insert(
        "_workspace_test_inputs".to_string(),
        AttrValue::List(vec![AttrValue::String("config/**".to_string())]),
    );
    let graph = vec![
        seed,
        catalog("nested", "catalog", &["actual_test"]),
        target("actual_test", "check", &["src/**"], &[], true),
        target("unrelated_test", "check", &["other/**"], &[], true),
    ];
    let report = selection_report(
        workspace.path(),
        &graph,
        &["config/settings.json".to_string()],
    )
    .unwrap();
    assert_eq!(
        report
            .tests
            .iter()
            .map(|test| test.id.as_str())
            .collect::<Vec<_>>(),
        ["actual_test"]
    );
}

#[test]
fn provider_inputs_remain_additive_with_workspace_catalogs_and_direct_owners() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir(workspace.path().join("modules")).unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"modules(
    paths = ["modules/*.star"],
)
"#,
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("modules/inputs.star"),
        r#"
def _metadata(ctx):
    return {"affected_inputs": ["shared/config"]}
reported = target_kind(providers = ["struo_test_info"], verbs = [verb("metadata", [])], impl = _metadata)
"#,
    )
    .unwrap();
    let mut provider = target("provider", "reported", &[], &[], false);
    provider.providers.push("struo_test_info".to_string());
    let mut seed = catalog("seed", "workspace", &["nested"]);
    for (name, pattern) in [
        ("_workspace_test_inputs", "shared/**"),
        ("_affected_srcs", "**/*"),
    ] {
        seed.attrs.insert(
            name.to_string(),
            AttrValue::List(vec![AttrValue::String(pattern.to_string())]),
        );
    }
    let graph = vec![
        seed,
        catalog("nested", "catalog", &["catalog_test"]),
        target("catalog_test", "check", &["src/**"], &[], true),
        provider,
        target("provider_test", "check", &[], &["provider"], true),
        target("owner", "library", &["shared/**"], &[], false),
        target("owner_test", "check", &[], &["owner"], true),
        target("unrelated_test", "check", &["other/**"], &[], true),
    ];
    let report =
        selection_report(workspace.path(), &graph, &["shared/config".to_string()]).unwrap();
    assert_eq!(
        report
            .tests
            .iter()
            .map(|test| test.id.as_str())
            .collect::<Vec<_>>(),
        ["catalog_test", "provider_test", "owner_test"]
    );
    assert!(report.unmatched_paths.is_empty());
}

#[test]
fn catch_all_excludes_nested_catalog_leaves_from_fallback() {
    let workspace = TempDir::new().unwrap();
    let mut seed = catalog("seed", "workspace", &["nested"]);
    seed.attrs.insert(
        "_affected_srcs".to_string(),
        AttrValue::List(vec![AttrValue::String("**/*".to_string())]),
    );
    let graph = vec![
        seed,
        catalog("nested", "catalog", &["actual_test"]),
        target("actual_test", "check", &["src/**"], &[], true),
        target("unrelated_test", "check", &["other/**"], &[], true),
    ];
    let report =
        selection_report(workspace.path(), &graph, &["docs/guide.md".to_string()]).unwrap();
    assert_eq!(
        report
            .tests
            .iter()
            .map(|test| test.id.as_str())
            .collect::<Vec<_>>(),
        ["unrelated_test"]
    );
}

fn promised(id: &str) -> GraphTarget {
    let mut target = target(id, "check", &[], &[], true);
    target.deferred = Some(std::sync::Arc::new(
        struo_frontend::deferred_graph::DeferredExpansion {
            owner: target.label.clone(),
            request: struo_frontend::deferred_graph::DeferredGraph {
                key: "discover".to_string(),
                after: Vec::new(),
                after_any: false,
                fallback: None,
                implementation: "expand".to_string(),
                promises: BTreeMap::from([(id.to_string(), "check".to_string())]),
                build_deps: BTreeMap::new(),
                selectors: BTreeMap::new(),
                args: struo_frontend::deferred_graph::DeferredArgs::default(),
                read: BTreeMap::new(),
                read_if_contains: BTreeMap::new(),
                follow_directory_links: false,
            },
        },
    ));
    target
}

#[test]
fn scoped_plans_ignore_unrelated_promises_but_whole_graph_selection_rejects_them() {
    let workspace = TempDir::new().unwrap();
    let mut seed = catalog("seed", "workspace", &["unit"]);
    seed.deps.push("unrelated".to_string());
    let graph = vec![
        seed,
        target("unit", "check", &[], &[], true),
        promised("unrelated"),
    ];
    let report = default_report(&graph).unwrap();
    assert_eq!(report.tests[0].id, "unit");
    let plan =
        super::super::plan_from_selection_with_graph(workspace.path(), &graph, report).unwrap();
    assert_eq!(plan.batches.len(), 1);
    assert_eq!(
        super::super::explicit_plan(workspace.path(), &graph, &["unit".to_string()])
            .unwrap()
            .batches
            .len(),
        1
    );
    assert!(super::super::explicit_unit_plan(&graph, "unit", "unit::case").is_ok());
    assert!(selection_report(workspace.path(), &graph, &[]).is_err());
    let mut fallback = graph.clone();
    fallback[0].attrs.clear();
    assert!(default_report(&fallback).is_err());
}

#[test]
fn scoped_plans_reject_unresolved_transitive_dependencies_in_every_role() {
    let workspace = TempDir::new().unwrap();
    for role in ["deps", "named", "definition"] {
        let mut helper = target("helper", "library", &[], &[], false);
        match role {
            "deps" => helper.deps.push("pending".to_string()),
            "named" => {
                helper
                    .dependency_edges
                    .insert("tools".to_string(), vec!["pending".to_string()]);
            }
            _ => Arc::make_mut(&mut helper.definition_deps).push(Arc::new("pending".to_string())),
        }
        let graph = vec![
            catalog("seed", "workspace", &["unit"]),
            target("unit", "check", &[], &["helper"], true),
            helper,
            promised("pending"),
        ];
        assert!(default_report(&graph).is_err(), "role={role}");
        assert!(
            super::super::explicit_plan(workspace.path(), &graph, &["unit".to_string()]).is_err(),
            "role={role}"
        );
        assert!(
            super::super::explicit_unit_plan(&graph, "unit", "unit::case").is_err(),
            "role={role}"
        );
    }
}

#[test]
fn empty_catalogs_still_require_resolved_definition_provenance() {
    let mut nested = catalog("nested", "catalog", &[]);
    Arc::make_mut(&mut nested.definition_deps).push(Arc::new("pending".to_string()));
    let graph = vec![
        catalog("seed", "workspace", &["nested"]),
        nested,
        promised("pending"),
    ];
    assert!(default_report(&graph).is_err());
}

// Turborepo's seed claims every file through `_affected_srcs`, as turbo's
// root package does. Beside a Cargo workspace at the same root, that claim
// must not take a changed `Cargo.toml` from the Cargo seed, nor a file only
// the Cargo side would fall back to, while a file no task reads still selects
// none of the Turborepo tests.
#[test]
fn a_catch_all_seed_leaves_other_owners_their_tests() {
    let workspace = TempDir::new().unwrap();
    let strings = |values: &[&str]| {
        AttrValue::List(
            values
                .iter()
                .map(|value| AttrValue::String((*value).to_string()))
                .collect(),
        )
    };
    let mut cargo = target("cargo", "cargo_workspace", &["Cargo.toml"], &[], false);
    cargo
        .attrs
        .insert("_default_test_roots".to_string(), strings(&["rust_tests"]));
    let mut turbo = target("turbo", "turbo_workspace", &["turbo.json"], &[], false);
    turbo
        .attrs
        .insert("_default_test_roots".to_string(), strings(&["web__test"]));
    turbo
        .attrs
        .insert("_affected_srcs".to_string(), strings(&["**/*"]));
    let mut web = target(
        "web__test",
        "turbo_test",
        &["apps/web/**/*"],
        &["web__build"],
        true,
    );
    web.attrs
        .insert("_affected_srcs".to_string(), strings(&["apps/web/**"]));
    let mut build = target("web__build", "turbo_task", &["apps/web/**/*"], &[], false);
    build
        .attrs
        .insert("_affected_srcs".to_string(), strings(&["apps/web/**"]));
    let mut rust_tests = target(
        "rust_tests",
        "rust_test",
        &["crates/core/**/*.rs"],
        &[],
        true,
    );
    rust_tests
        .attrs
        .insert("_affected_srcs".to_string(), strings(&["crates/core/**"]));
    let graph = vec![
        cargo,
        turbo,
        web,
        build,
        rust_tests,
        target(
            "swift_tests",
            "apple_test_bundle",
            &["Sources/**/*.swift"],
            &[],
            true,
        ),
    ];
    let selected = |path: &str| {
        selection_report(workspace.path(), &graph, &[path.to_string()])
            .unwrap()
            .tests
            .into_iter()
            .map(|test| test.id)
            .collect::<Vec<_>>()
    };

    assert_eq!(selected("Cargo.toml"), ["rust_tests"]);
    assert_eq!(selected("turbo.json"), ["web__test"]);
    assert_eq!(selected("apps/web/page.tsx"), ["web__test"]);
    // Root-package targets without `_affected_srcs` keep the nearest-package
    // fallback; the Turborepo test, which declares what it reads, does not.
    assert_eq!(selected("README.md"), ["rust_tests", "swift_tests"]);
    // A path outside every package, such as documentation a doc-test
    // includes, keeps the conservative whole-scope fallback for every test
    // but the catch-all seed's own.
    let report =
        selection_report(workspace.path(), &graph, &["docs/guide.md".to_string()]).unwrap();
    assert_eq!(report.unmatched_paths, ["docs/guide.md"]);
    assert_eq!(
        report
            .tests
            .into_iter()
            .map(|test| test.id)
            .collect::<Vec<_>>(),
        ["rust_tests", "swift_tests"]
    );
    let mut turbo_only = graph.clone();
    turbo_only.retain(|target| target.kind.starts_with("turbo"));
    let report =
        selection_report(workspace.path(), &turbo_only, &["README.md".to_string()]).unwrap();
    assert!(report.tests.is_empty(), "{:?}", report.tests);
}

fn target(id: &str, kind: &str, srcs: &[&str], deps: &[&str], test: bool) -> GraphTarget {
    let (package, name) = id.rsplit_once('/').unwrap_or(("", id));
    GraphTarget {
        deferred: None,
        definition_deps: Arc::default(),
        generated_by: None,
        label: TargetLabel {
            package: package.to_string(),
            name: name.to_string(),
            id: id.to_string(),
        },
        kind: kind.to_string(),
        deps: deps.iter().map(ToString::to_string).collect(),
        dependency_edges: BTreeMap::new(),
        srcs: srcs.iter().map(ToString::to_string).collect(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: BTreeMap::new(),
        attrs: BTreeMap::new(),
        verbs: test
            .then(|| Verb {
                name: "test".to_string(),
                output_groups: Vec::new(),
                requires_outputs: Vec::new(),
            })
            .into_iter()
            .collect(),
        providers: Vec::new(),
        tools: Vec::new(),
        diagnostics: Vec::new(),
    }
}
