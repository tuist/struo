mod inputs;
mod mentions;
pub(crate) mod portable;
mod replay;
mod review_scope;
mod selection;

pub(crate) use replay::explicit_batch_plan;
pub(crate) use review_scope::{review_exclusions, ReviewScope};

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{ensure, Result};
use struo_core::{TestBatch, TestSelectionPolicy, TestSelectionReport, TEST_SELECTION_SCHEMA};
use struo_frontend::GraphTarget;

pub(crate) use struo_core::{SelectedTest as AffectedTestRecord, TestPlan};

fn ensure_target_closures_resolved<'a>(
    graph: &'a [GraphTarget],
    roots: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    let targets = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<BTreeMap<_, _>>();
    let mut pending = roots.into_iter().collect::<Vec<_>>();
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        let target = targets
            .get(id)
            .ok_or_else(|| crate::commands::suggest::unknown_target(id, targets.keys().copied()))?;
        super::ensure_graph_resolved(std::slice::from_ref(*target))?;
        pending.extend(target.dependency_ids().map(String::as_str));
    }
    Ok(())
}

/// `selection` without the tests that are incompatible with the
/// configuration; Struo chose them, so they are skipped rather than failed.
fn without_incompatible(
    graph: &[GraphTarget],
    mut selection: TestSelectionReport,
) -> TestSelectionReport {
    let kept = super::without_incompatible(
        graph,
        selection.tests.iter().map(|test| test.id.clone()).collect(),
    );
    selection.tests.retain(|test| kept.contains(&test.id));
    selection
}

/// Fails with an `incompatible_target` diagnostic when a target the user
/// named is incompatible with the configuration.
pub(crate) fn ensure_compatible<'a>(
    workspace: &Path,
    graph: &[GraphTarget],
    targets: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    let incompatible = struo_frontend::incompatible_targets(graph);
    for id in targets {
        if let Some(incompatibility) = incompatible.get(id) {
            let configuration =
                struo_frontend::load_workspace_configuration(workspace).unwrap_or_default();
            return Err(struo_frontend::analysis::AnalysisFailure {
                diagnostic: incompatibility.diagnostic(id, &configuration),
            }
            .into());
        }
    }
    Ok(())
}

pub(crate) fn affected_tests(
    workspace: &Path,
    graph: &[GraphTarget],
    changed_paths: &[String],
) -> Result<Vec<AffectedTestRecord>> {
    let selection = selection::selection_report(workspace, graph, changed_paths)?;
    Ok(without_incompatible(graph, selection).tests)
}

pub(crate) fn plan(
    workspace: &Path,
    graph: &[GraphTarget],
    changed_paths: &[String],
) -> Result<TestPlan> {
    let selection = selection::selection_report(workspace, graph, changed_paths)?;
    plan_from_selection_with_graph(workspace, graph, without_incompatible(graph, selection))
}

pub(crate) fn plan_for_execution(
    workspace: &Path,
    graph: &[GraphTarget],
    changed_paths: &[String],
) -> Result<TestPlan> {
    let selection = selection::selection_report(workspace, graph, changed_paths)?;
    let had_affected_tests = !selection.changed_paths.is_empty() && !selection.tests.is_empty();
    let selection = without_incompatible(graph, selection);
    ensure!(
        !had_affected_tests || !selection.tests.is_empty(),
        "no tests to run: all affected tests are incompatible with this configuration"
    );
    plan_from_selection_with_graph(workspace, graph, selection)
}

pub(crate) fn default_plan(
    workspace: &Path,
    graph: &[GraphTarget],
    resolver_kinds: &BTreeSet<String>,
) -> Result<TestPlan> {
    let selection = selection::default_selection_report(graph, resolver_kinds)?;
    plan_from_selection_with_graph(workspace, graph, without_incompatible(graph, selection))
}

pub(crate) fn explicit_plan(
    workspace: &Path,
    graph: &[GraphTarget],
    targets: &[String],
) -> Result<TestPlan> {
    ensure_target_closures_resolved(graph, targets.iter().map(String::as_str))?;
    ensure_compatible(workspace, graph, targets.iter().map(String::as_str))?;
    let by_id = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<BTreeMap<_, _>>();
    let tests = targets
        .iter()
        .map(|target_id| {
            let target = by_id.get(target_id.as_str()).ok_or_else(|| {
                crate::commands::suggest::unknown_target(target_id, by_id.keys().copied())
            })?;
            ensure!(
                target.verbs.iter().any(|verb| verb.name == "test"),
                "target `{target_id}` does not expose the test verb"
            );
            Ok(AffectedTestRecord {
                id: target.label.id.clone(),
                kind: target.kind.clone(),
                reasons: vec!["explicitly requested test target".to_string()],
            })
        })
        .collect::<Result<Vec<_>>>()?;
    plan_from_selection_with_graph(
        workspace,
        graph,
        TestSelectionReport {
            schema: TEST_SELECTION_SCHEMA.to_string(),
            policy: TestSelectionPolicy {
                mode: "explicit".to_string(),
                safety: "exact".to_string(),
                evidence: "requested_targets".to_string(),
            },
            changed_paths: Vec::new(),
            unmatched_paths: Vec::new(),
            tests,
        },
    )
}

pub(crate) fn explicit_unit_plan(
    graph: &[GraphTarget],
    target_id: &str,
    test_unit: &str,
) -> Result<TestPlan> {
    ensure_target_closures_resolved(graph, [target_id])?;
    let target = crate::commands::suggest::find_graph_target(graph, target_id)?;
    let selection = TestSelectionReport {
        schema: TEST_SELECTION_SCHEMA.to_string(),
        policy: TestSelectionPolicy {
            mode: "explicit".to_string(),
            safety: "exact".to_string(),
            evidence: "requested_test_unit".to_string(),
        },
        changed_paths: Vec::new(),
        unmatched_paths: Vec::new(),
        tests: vec![AffectedTestRecord {
            id: target.label.id.clone(),
            kind: target.kind.clone(),
            reasons: vec![format!("explicitly requested test unit `{test_unit}`")],
        }],
    };
    Ok(TestPlan::new(
        selection,
        vec![TestBatch::new(
            &target.label.id,
            vec![test_unit.to_string()],
        )?],
    )?)
}

pub(crate) fn plan_from_selection_with_graph(
    workspace: &Path,
    graph: &[GraphTarget],
    selection: TestSelectionReport,
) -> Result<TestPlan> {
    ensure_target_closures_resolved(graph, selection.tests.iter().map(|test| test.id.as_str()))?;
    let mut batches = Vec::new();
    for test in &selection.tests {
        let Some(manifest) = super::stored_test_manifest_record(workspace, &test.id)? else {
            batches.push(TestBatch::new(&test.id, Vec::new())?);
            continue;
        };
        let sharded = portable::shardable(&manifest)
            && super::test_manifest_is_current_with_graph(workspace, &test.id, &manifest, graph);
        if !sharded {
            batches.push(TestBatch::new(&test.id, Vec::new())?);
            continue;
        }
        batches.extend(batches_for_manifest(test, manifest)?);
    }
    Ok(TestPlan::new(selection, batches)?)
}

fn batches_for_manifest(
    test: &AffectedTestRecord,
    manifest: struo_core::TestManifest,
) -> Result<Vec<TestBatch>> {
    let mut batches = Vec::new();
    match manifest.sharding.granularity.as_str() {
        "case" => {
            for unit in manifest.units {
                batches.push(TestBatch::new(&test.id, vec![unit.id])?);
            }
        }
        "file" => {
            let mut by_file = BTreeMap::<String, Vec<String>>::new();
            let mut complete = true;
            for unit in manifest.units {
                let Some(file) = unit.file.filter(|file| !file.is_empty()) else {
                    complete = false;
                    break;
                };
                by_file.entry(file).or_default().push(unit.id);
            }
            if complete && !by_file.is_empty() {
                for units in by_file.into_values() {
                    batches.push(TestBatch::new(&test.id, units)?);
                }
            } else {
                batches.push(TestBatch::new(&test.id, Vec::new())?);
            }
        }
        _ => batches.push(TestBatch::new(&test.id, Vec::new())?),
    }
    Ok(batches)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use struo_core::{TestManifest, TestSharding, TestUnit};
    use struo_frontend::TargetLabel;
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn file_sharding_groups_manifest_units_without_worker_identity() {
        let workspace = TempDir::new().unwrap();
        write_manifest(
            workspace.path(),
            TestSharding {
                supported: true,
                granularity: "file".to_string(),
            },
            vec![
                unit("a", "one.py"),
                unit("b", "one.py"),
                unit("c", "two.py"),
            ],
        );

        let manifest = super::super::test_manifest_record(workspace.path(), "tests/unit").unwrap();
        let plan = batches_for_manifest(&selection().tests[0], manifest).unwrap();

        assert_eq!(plan.len(), 2);
        assert!(plan
            .iter()
            .any(|batch| batch.test_filters == ["tests/unit::a", "tests/unit::b"]));
        assert!(plan
            .iter()
            .any(|batch| batch.test_filters == ["tests/unit::c"]));
    }

    #[test]
    fn case_sharding_creates_one_stable_batch_per_unit() {
        let workspace = TempDir::new().unwrap();
        write_manifest(
            workspace.path(),
            TestSharding {
                supported: true,
                granularity: "case".to_string(),
            },
            vec![unit("a", "one.py"), unit("b", "one.py")],
        );

        let manifest = super::super::test_manifest_record(workspace.path(), "tests/unit").unwrap();
        let plan = batches_for_manifest(&selection().tests[0], manifest).unwrap();

        assert_eq!(plan.len(), 2);
        assert!(plan.iter().all(|batch| batch.test_filters.len() == 1));
    }

    #[test]
    fn explicit_plan_rejects_target_without_test_verb() {
        let workspace = TempDir::new().unwrap();
        let graph = vec![GraphTarget {
            deferred: None,
            definition_deps: std::sync::Arc::default(),
            generated_by: None,
            label: TargetLabel {
                package: String::new(),
                name: "application".to_string(),
                id: "application".to_string(),
            },
            kind: "example_binary".to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: Vec::new(),
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: BTreeMap::new(),
            attrs: BTreeMap::new(),
            verbs: Vec::new(),
            providers: Vec::new(),
            tools: Vec::new(),
            diagnostics: Vec::new(),
        }];

        let error =
            explicit_plan(workspace.path(), &graph, &["application".to_string()]).unwrap_err();

        assert!(error
            .to_string()
            .contains("target `application` does not expose the test verb"));
    }

    #[test]
    fn follow_up_plan_uses_scoped_graph_without_reloading_workspace() {
        let workspace = TempDir::new().unwrap();
        std::fs::write(workspace.path().join("struo.star"), "not valid Starlark").unwrap();
        write_manifest(
            workspace.path(),
            TestSharding {
                supported: false,
                granularity: "target".to_string(),
            },
            vec![unit("a", "one.py")],
        );

        let graph = vec![serde_json::from_value(serde_json::json!({
            "label": {"package": "tests", "name": "unit", "id": "tests/unit"},
            "kind": "pytest_test",
            "verbs": []
        }))
        .unwrap()];
        let plan = plan_from_selection_with_graph(workspace.path(), &graph, selection()).unwrap();

        assert_eq!(
            plan.batches,
            [TestBatch::new("tests/unit", vec![]).unwrap()]
        );
    }

    fn write_manifest(workspace: &Path, sharding: TestSharding, units: Vec<TestUnit>) {
        let manifest = TestManifest::new(
            "tests/unit",
            Some("demo".to_string()),
            "normalized_results",
            true,
            "runner_args",
            sharding,
            units,
        )
        .unwrap();
        let path = workspace.join(".struo/test-manifests/tests/unit/manifest.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    }

    fn selection() -> TestSelectionReport {
        TestSelectionReport {
            schema: TEST_SELECTION_SCHEMA.to_string(),
            policy: TestSelectionPolicy {
                mode: "affected".to_string(),
                safety: "conservative".to_string(),
                evidence: "declared_graph".to_string(),
            },
            changed_paths: vec!["src/lib.py".to_string()],
            unmatched_paths: Vec::new(),
            tests: vec![AffectedTestRecord {
                id: "tests/unit".to_string(),
                kind: "pytest_test".to_string(),
                reasons: vec!["selected".to_string()],
            }],
        }
    }

    fn unit(name: &str, file: &str) -> TestUnit {
        TestUnit {
            id: format!("tests/unit::{name}"),
            name: name.to_string(),
            suite: file.to_string(),
            file: Some(file.to_string()),
        }
    }
}
