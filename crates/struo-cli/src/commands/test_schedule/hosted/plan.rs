use std::path::Path;

use anyhow::{ensure, Context, Result};
use serde_json::json;

use super::{artifact, client, metadata};
use crate::cli::{Format, Output};
use crate::commands::test_coverage::ImpactRuns;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn plan(
    workspace: &Path,
    output: Output,
    changed_paths: &[String],
    target: Option<&str>,
    shards: u32,
    reference: Option<String>,
    coverage_selection: bool,
    limits: struo_core::ResourceLimits,
) -> Result<()> {
    ensure!(shards > 0, "--shards must be positive");
    let reference = reference
        .or_else(|| metadata::variable("TUIST_SHARD_REFERENCE"))
        .or_else(|| metadata::ci_run().map(|(provider, id)| format!("{provider}-{id}")))
        .filter(|value| !value.trim().is_empty())
        .context("pass --reference or set TUIST_SHARD_REFERENCE")?;
    let (portable, impact_runs) = crate::commands::query::test_plan_record_with_coverage(
        workspace,
        changed_paths,
        target,
        coverage_selection,
        limits,
    )
    .await?;
    // Shards report the targets they run under their impact runs; a target
    // selection skipped whole runs nowhere, so it's reported here, as a run
    // without tests, as an unsharded selection run reports it.
    let (impact_runs, skipped): (ImpactRuns, ImpactRuns) =
        impact_runs.into_iter().partition(|(target, _)| {
            portable
                .plan
                .batches
                .iter()
                .any(|batch| batch.target == *target)
        });
    // A shard reports a target's impact run only for the whole target: one
    // split into batches across shards stays unlinked, as before.
    let impact_runs = impact_runs
        .into_iter()
        .filter(|(target, _)| {
            let mut batches = portable
                .plan
                .batches
                .iter()
                .filter(|batch| batch.target == *target);
            batches
                .next()
                .is_some_and(|batch| batch.test_filters.is_empty())
                && batches.next().is_none()
        })
        .collect::<ImpactRuns>();
    if !skipped.is_empty() {
        let metadata = metadata::collect(workspace).await;
        let reported = crate::commands::test_coverage::report_decided(
            workspace,
            &[],
            &skipped,
            &serde_json::Value::Null,
            &portable.plan,
            &[],
            &metadata,
            0,
            None,
        )
        .await;
        if let Err(error) = reported {
            tracing::warn!(%error, "targets selection skipped were not reported");
        }
    }
    let value = if portable.plan.batches.is_empty() {
        json!({"shard_plan_id": "", "shards": []})
    } else {
        let host = client::Host::resolve(workspace)?;
        let created = host.post("shards", &json!({"reference": reference, "modules": portable.plan.batches.iter().map(|batch| &batch.id).collect::<Vec<_>>(), "granularity": "module", "shard_total": shards})).await?;
        let id =
            uuid::Uuid::parse_str(created["id"].as_str().context("missing hosted plan UUID")?)?
                .to_string();
        let count = created["shard_count"]
            .as_u64()
            .context("missing shard count")?;
        ensure!(
            count > 0 && count <= u64::from(shards),
            "invalid hosted shard count"
        );
        let file = tempfile::NamedTempFile::new()?;
        let bytes = crate::render::structured(Format::Json, &portable)?;
        artifact::write(file.path(), &id, bytes.as_bytes(), &impact_runs)?;
        host.upload(file.path(), &id, &reference).await?;
        tracing::info!(shard_plan_id = %id, shard_count = count, batch_count = portable.plan.batches.len(), "uploaded hosted test plan");
        json!({"shard_plan_id": id, "shards": (0..count).collect::<Vec<_>>()})
    };
    crate::commands::query::write_body(output, || format!("{value}\n"), &value).await
}
