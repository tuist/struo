//! Running one capability against one graph target, and reporting it.
//!
//! Holds the record shape a capability run produces plus the helpers that
//! resolve, execute, and render it. Split out of the graph command
//! dispatch so `mod.rs` stays a table of contents.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{
    EvidenceCacheState, EvidenceSubject, InputFingerprintManifest, RunOpts, SandboxMode,
};
use struo_frontend::GraphTarget;
use tokio::io::AsyncWriteExt;

use super::{action, analysis};
use crate::cli::{Format, Output};
use crate::commands::util::cache_tag;
use crate::render;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct CapabilityRunRecord {
    pub target: String,
    pub kind: String,
    pub capability: String,
    pub status: String,
    pub action_digest: String,
    pub cache: String,
    pub output_groups: Vec<String>,
    pub required_outputs: Vec<String>,
    pub outputs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_results: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependency_inventory: Option<struo_core::DependencyInventory>,
    #[serde(skip, default)]
    pub input_digest: Option<Digest>,
    #[serde(skip, default)]
    pub input_fingerprint: Option<InputFingerprintManifest>,
    #[serde(skip, default = "default_cache_state")]
    pub cache_state: EvidenceCacheState,
    #[serde(skip, default = "default_action_result")]
    pub result: ActionResult,
}

pub(super) fn default_cache_state() -> EvidenceCacheState {
    EvidenceCacheState::Hit
}

pub(super) fn default_action_result() -> ActionResult {
    ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs: BTreeMap::new(),
    }
}

pub(super) async fn build_target(
    workspace: &Path,
    cache: &CacheProvider,
    target: &GraphTarget,
    session: &analysis::BuildSession,
    sandbox: SandboxMode,
) -> Result<CapabilityRunRecord> {
    build_target_deferring(workspace, cache, target, session, sandbox)
        .await
        .map(|(record, _, _)| record)
}

/// Build a target, also answering which of its outputs the build left in the
/// cache rather than on disk, and which dependency outputs a target without
/// actions of its own restored to disk instead.
pub(super) async fn build_target_deferring(
    workspace: &Path,
    cache: &CacheProvider,
    target: &GraphTarget,
    session: &analysis::BuildSession,
    sandbox: SandboxMode,
) -> Result<(CapabilityRunRecord, BTreeSet<String>, Vec<String>)> {
    let capability = ensure_capability(target, "build")?;
    let outcome = match session.build_with_analysis(target).await {
        Ok(outcome) => outcome,
        Err(error) => {
            session.report_failed_dependencies(&target.label.id).await;
            return Err(error);
        }
    };
    let (mut record, deferred, selected) = if let Some(outcome) = outcome {
        let selected = if outcome.cache_keys.is_empty() {
            outcome
                .resolved_available_inputs()
                .keys()
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let (record, deferred) = build_outcome_record(target, capability, outcome);
        (record, deferred, selected)
    } else {
        let record =
            run_target_capability(workspace, cache, target, "build", sandbox, session).await?;
        (record, BTreeSet::new(), Vec::new())
    };
    session.report_dependencies(&mut record).await;
    Ok((record, deferred, selected))
}

pub(super) fn build_outcome_record(
    target: &GraphTarget,
    capability: &struo_frontend::Capability,
    outcome: analysis::BuildOutcome,
) -> (CapabilityRunRecord, BTreeSet<String>) {
    let record = CapabilityRunRecord {
        target: target.label.id.clone(),
        kind: target.kind.clone(),
        capability: capability.name.clone(),
        status: "completed".to_string(),
        action_digest: outcome.action_digest.to_string(),
        cache: outcome.cache_tag.to_string(),
        output_groups: capability.output_groups.clone(),
        required_outputs: capability.requires_outputs.clone(),
        outputs: outcome.outputs,
        test_results: None,
        dependency_inventory: None,
        input_digest: outcome.input_digest,
        input_fingerprint: outcome.input_fingerprint,
        cache_state: outcome.cache_state,
        result: outcome.result,
    };
    (record, outcome.intermediate_outputs)
}

pub fn load_graph_for_capability_with_configuration(
    workspace: &Path,
    target_id: &str,
    capability: &str,
    resolved: &super::ResolvedConfiguration,
) -> Result<Option<(Vec<GraphTarget>, struo_frontend::LoadingInputs)>> {
    let (graph, loading) = resolved
        .load_graph_recorded(workspace)
        .context("loading graph")?;
    let claimed = if graph.iter().any(|target| target.label.id == target_id) {
        false
    } else {
        struo_frontend::deferred_graph::selector_anchor(
            graph.iter().filter_map(|target| target.deferred.as_deref()),
            target_id,
        )?
        .is_some()
    };
    Ok((claimed || graph_supports(&graph, target_id, capability)).then_some((graph, loading)))
}

pub(super) fn graph_supports(graph: &[GraphTarget], target_id: &str, capability: &str) -> bool {
    graph
        .iter()
        .find(|target| target.label.id == target_id)
        .is_some_and(|target| {
            target
                .capabilities
                .iter()
                .any(|candidate| candidate.name == capability)
        })
}

pub(super) async fn run_target_capability(
    workspace: &Path,
    cache: &CacheProvider,
    target: &GraphTarget,
    capability_name: &str,
    sandbox: SandboxMode,
    session: &analysis::BuildSession,
) -> Result<CapabilityRunRecord> {
    analysis::ensure_graph_target_valid(target)?;
    let capability = ensure_capability(target, capability_name)?;
    let outputs = action::output_paths(target, capability_name)?;
    let mut action = action::action_for(target, capability_name, &outputs)?;
    set_sandbox(&mut action, sandbox);
    let outcome = struo_core::Runner::with_cache(cache.clone(), workspace, RunOpts::default())
        .with_executor_resources(session.executor_resources()?.clone())
        .run(&action)
        .await
        .with_context(|| format!("executing {capability_name} for {}", target.label.id))?;
    if outcome.result.exit_code != 0 {
        crate::commands::evidence::record_outcome(
            workspace,
            EvidenceSubject::target(target.label.id.as_str(), capability_name),
            &action,
            &outcome,
        )
        .await;
        anyhow::bail!(
            "{} failed for {} with exit code {}",
            capability_name,
            target.label.id,
            outcome.result.exit_code
        );
    }
    let cache = cache_tag(outcome.cache).to_string();
    let cache_state = EvidenceCacheState::from(outcome.cache);
    let result = outcome.result;
    Ok(CapabilityRunRecord {
        target: target.label.id.clone(),
        kind: target.kind.clone(),
        capability: capability.name.clone(),
        status: "completed".to_string(),
        action_digest: outcome.action.to_string(),
        cache,
        output_groups: capability.output_groups.clone(),
        required_outputs: capability.requires_outputs.clone(),
        outputs: outputs
            .into_iter()
            .map(|output| output.as_str().to_string())
            .collect(),
        test_results: None,
        dependency_inventory: None,
        input_digest: action.input_digest(),
        input_fingerprint: None,
        cache_state,
        result,
    })
}

pub(super) fn set_sandbox(action: &mut struo_core::Action, sandbox_mode: SandboxMode) {
    if let struo_core::Action::RunCommand { sandbox, .. } = action {
        *sandbox = (*sandbox).stronger(sandbox_mode);
    }
}

pub(super) async fn record_capability_run(workspace: &Path, record: &CapabilityRunRecord) {
    let Some(action_digest) = Digest::from_hex(&record.action_digest) else {
        tracing::warn!(
            target = %record.target,
            capability = %record.capability,
            action_digest = %record.action_digest,
            "skipping evidence for invalid action digest"
        );
        return;
    };
    crate::commands::evidence::record_action_result(
        workspace,
        EvidenceSubject::target(record.target.as_str(), record.capability.as_str()),
        action_digest,
        record.input_digest,
        record.input_fingerprint.clone(),
        record.cache_state,
        &record.result,
    )
    .await;
}

pub(super) fn ensure_capability<'a>(
    target: &'a GraphTarget,
    capability: &str,
) -> Result<&'a struo_frontend::Capability> {
    target
        .capabilities
        .iter()
        .find(|candidate| candidate.name == capability)
        .ok_or_else(|| unsupported_capability(target, capability))
}

pub(super) fn unsupported_capability(target: &GraphTarget, capability: &str) -> anyhow::Error {
    let available = target
        .capabilities
        .iter()
        .map(|capability| capability.name.as_str())
        .collect::<Vec<_>>();
    if available.is_empty() {
        return anyhow!(
            "{} ({}) does not expose any capabilities",
            target.label.id,
            target.kind
        );
    }
    anyhow!(
        "{} ({}) does not expose `{}`. Available capabilities: {}",
        target.label.id,
        target.kind,
        capability,
        available.join(", ")
    )
}

pub(super) async fn write_record(output: Output, record: &CapabilityRunRecord) -> Result<()> {
    let body = match output.format {
        Format::Human => render_human(record),
        Format::Json | Format::Toon => render::structured(output.format, record)?,
    };
    let mut out = tokio::io::stdout();
    out.write_all(body.as_bytes()).await?;
    out.flush().await?;
    Ok(())
}

pub(super) fn render_human(record: &CapabilityRunRecord) -> String {
    let groups = if record.output_groups.is_empty() {
        "none".to_string()
    } else {
        record.output_groups.join(", ")
    };
    let mut out = format!(
        "struo: {} {} ({}) cache {}, exit={}\noutputs: {}\n",
        record.capability,
        record.target,
        record.kind,
        record.cache,
        record.result.exit_code,
        groups
    );
    if !record.required_outputs.is_empty() {
        out.push_str("requires: ");
        out.push_str(&record.required_outputs.join(", "));
        out.push('\n');
    }
    if !record.outputs.is_empty() {
        out.push_str("paths:\n");
        for path in &record.outputs {
            out.push_str("  ");
            out.push_str(path);
            out.push('\n');
        }
    }
    out
}
