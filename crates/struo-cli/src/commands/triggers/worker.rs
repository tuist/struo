use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde_json::{json, Value};
use struo_cas::CacheProvider;
use struo_core::ResourceLimits;
use struo_frontend::{Diagnostic, TriggerInvocation};

use super::registration::{failure, select};
use super::storage;
use crate::commands::graph::TriggerBatch;

pub(crate) async fn run(
    workspace: &Path,
    id: &str,
    event: Value,
    limits: ResourceLimits,
) -> Result<Value> {
    let mut lock = storage::lock(workspace)?;
    let _guard = lock
        .try_write()
        .context("another trigger operation owns this workspace")?;
    let selection = select(workspace, id, event)?;
    verify_checkout(workspace, &selection.observation.revision)?;
    let run_id = uuid::Uuid::now_v7().to_string();
    let path = workspace
        .join(".struo/triggers/runs")
        .join(format!("{run_id}.json"));
    let mut record = json!({
        "schema": "struo.trigger_run.v1",
        "id": run_id,
        "mode": "simulation",
        "status": "preparing",
        "selection": selection,
        "memory_limit": limits.memory_bytes,
        "struo_version": env!("CARGO_PKG_VERSION"),
    });
    storage::atomic_write(&path, &serde_json::to_vec(&record)?)?;
    let cache = CacheProvider::open_local(workspace.join(".struo/triggers/cache"));
    let invocations = match expand_affected(workspace, &selection) {
        Ok((invocations, affected)) => {
            if let Some(affected) = affected {
                record["affected"] = affected;
            }
            invocations
        }
        Err(error) => {
            record["status"] = json!("failed");
            record["error"] = json!(format!("{error:#}"));
            storage::atomic_write(&path, &serde_json::to_vec(&record)?)?;
            return Ok(record);
        }
    };
    if invocations.is_empty() {
        // Affected selection found nothing to test. Say so explicitly rather
        // than reporting an empty batch as an ordinary pass.
        record["status"] = json!("passed");
        record["outcomes"] = json!([]);
        storage::atomic_write(&path, &serde_json::to_vec(&record)?)?;
        return Ok(record);
    }
    let prepared = TriggerBatch::prepare(
        workspace,
        &cache,
        &invocations,
        struo_core::SandboxMode::Inputs,
    )
    .await;
    let batch = match prepared.and_then(|batch| {
        verify_checkout(workspace, &selection.observation.revision)?;
        Ok(batch)
    }) {
        Ok(batch) => batch,
        Err(error) => {
            record["status"] = json!("failed");
            record["error"] = json!(format!("{error:#}"));
            let diagnostic = struo_frontend::analysis::AnalysisFailure::find(&error).map_or_else(
                || Diagnostic::new("trigger_preparation_failed", format!("{error:#}"))
                    .with_attribute("invoke")
                    .with_repair("Inspect the selected targets with struo query target and struo query verbs; repair missing targets or verbs without narrowing the active registration"),
                |failure| failure.diagnostic.clone(),
            );
            record["diagnostics"] = json!([diagnostic]);
            storage::atomic_write(&path, &serde_json::to_vec(&record)?)?;
            return Ok(record);
        }
    };
    record["resolution"] = batch.resolution.clone();
    record["status"] = json!("running");
    storage::atomic_write(&path, &serde_json::to_vec(&record)?)?;
    let outcomes = batch.execute(workspace).await;
    record["status"] = json!(
        if outcomes.iter().all(|entry| entry["status"] == "passed") {
            "passed"
        } else {
            "failed"
        }
    );
    record["outcomes"] = json!(outcomes);
    if let Err(error) = verify_checkout(workspace, &selection.observation.revision) {
        record["status"] = json!("failed");
        record["error"] = json!(format!("{error:#}"));
        record["diagnostics"] =
            json!([
                Diagnostic::new("trigger_checkout_changed", format!("{error:#}"))
                    .with_attribute("revision")
                    .with_repair("Keep the exact checkout unchanged throughout trigger execution")
            ]);
    }
    storage::atomic_write(&path, &serde_json::to_vec(&record)?)?;
    tracing::info!(trigger = id, run = %run_id, status = %record["status"], "finished trigger simulation");
    Ok(record)
}

/// The selection's invocations with each `affected` one replaced by one test
/// invocation per affected test target, and a record of what was selected.
fn expand_affected(
    workspace: &Path,
    selection: &super::registration::Selection,
) -> Result<(Vec<TriggerInvocation>, Option<Value>)> {
    let invoke = &selection.trigger.invoke;
    if !invoke.iter().any(|invocation| invocation.affected) {
        return Ok((invoke.clone(), None));
    }
    let observation = &selection.observation;
    let changed_paths = match &observation.base {
        Some(base) => storage::git(
            workspace,
            &[
                "diff",
                "--name-only",
                "--no-renames",
                "-z",
                base,
                &observation.revision,
            ],
        )?
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let workspace_configuration = struo_frontend::load_workspace_configuration(workspace)?;
    let mut selected: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut tests = Vec::new();
    let mut expanded = Vec::new();
    for invocation in invoke {
        if !invocation.affected {
            expanded.push(invocation.clone());
            continue;
        }
        let configuration = invocation
            .configuration
            .resolve_in(&workspace_configuration)?;
        let key = String::from_utf8_lossy(&configuration.canonical_bytes()).into_owned();
        if !selected.contains_key(&key) {
            let ids = if observation.base.is_some() && changed_paths.is_empty() {
                Vec::new()
            } else {
                let graph = crate::commands::graph::trigger_configuration(configuration)
                    .load_graph(workspace)
                    .context("loading graph")?;
                crate::commands::query::test_plan::affected_tests(
                    workspace,
                    &graph,
                    &changed_paths,
                )?
                .into_iter()
                .map(|record| record.id)
                .collect()
            };
            selected.insert(key.clone(), ids);
        }
        for test in &selected[&key] {
            if !tests.contains(test) {
                tests.push(test.clone());
            }
            let member = TriggerInvocation {
                target: test.clone(),
                affected: false,
                ..invocation.clone()
            };
            if !expanded.contains(&member) {
                expanded.push(member);
            }
        }
    }
    let affected = json!({
        "base": observation.base,
        "mode": if observation.base.is_some() { "changed_paths" } else { "all_tests" },
        "changed_paths": changed_paths,
        "tests": tests,
    });
    Ok((expanded, Some(affected)))
}

fn verify_checkout(workspace: &Path, revision: &str) -> Result<()> {
    if storage::git(workspace, &["rev-parse", "HEAD"])?.trim() != revision {
        return Err(failure(
            "trigger_revision_mismatch",
            "checkout HEAD differs from the observation revision",
            "Check out the exact observed commit before running the trigger",
        ));
    }
    let status = storage::git(
        workspace,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;
    if !status.trim().is_empty() {
        return Err(failure("trigger_dirty_checkout", "trigger simulation requires a clean checkout", "Commit or remove local changes, keep event JSON outside the checkout, and ignore .struo/ runtime state"));
    }
    Ok(())
}
