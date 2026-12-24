//! Running one verb against one graph target, and reporting it.
//!
//! Holds the record shape a verb run produces plus the helpers that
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
use struo_session::cli::{Format, Output};
use struo_session::commands::util::cache_tag;
use struo_session::render;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VerbRunRecord {
    pub target: String,
    pub kind: String,
    pub verb: String,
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

pub fn default_cache_state() -> EvidenceCacheState {
    EvidenceCacheState::Hit
}

pub fn default_action_result() -> ActionResult {
    ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs: BTreeMap::new(),
    }
}

pub fn build_target<'a>(
    workspace: &'a Path,
    cache: &'a CacheProvider,
    target: &'a GraphTarget,
    session: &'a analysis::BuildSession,
    sandbox: SandboxMode,
) -> futures::future::BoxFuture<'a, Result<VerbRunRecord>> {
    Box::pin(async move {
        build_target_deferring(workspace, cache, target, session, sandbox)
            .await
            .map(|(record, _, _)| record)
    })
}

/// The record, the outputs left in the cache, and the restored dependency outputs.
pub type DeferringBuild = (VerbRunRecord, BTreeSet<String>, BTreeMap<String, Digest>);

/// Build a target, also answering which of its outputs the build left in the
/// cache rather than on disk, and which dependency outputs a target without
/// actions of its own restored to disk instead.
pub fn build_target_deferring<'a>(
    workspace: &'a Path,
    cache: &'a CacheProvider,
    target: &'a GraphTarget,
    session: &'a analysis::BuildSession,
    sandbox: SandboxMode,
) -> futures::future::BoxFuture<'a, Result<DeferringBuild>> {
    Box::pin(async move {
        let verb = ensure_verb(target, "build")?;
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
                    .iter()
                    .map(|(path, input)| (path.clone(), input.blob_digest))
                    .collect()
            } else {
                BTreeMap::new()
            };
            let (record, deferred) = build_outcome_record(target, verb, outcome);
            (record, deferred, selected)
        } else {
            let record =
                run_target_verb(workspace, cache, target, "build", sandbox, session).await?;
            (record, BTreeSet::new(), BTreeMap::new())
        };
        session.report_dependencies(&mut record).await;
        Ok((record, deferred, selected))
    })
}

pub fn build_outcome_record(
    target: &GraphTarget,
    verb: &struo_frontend::Verb,
    outcome: analysis::BuildOutcome,
) -> (VerbRunRecord, BTreeSet<String>) {
    let record = VerbRunRecord {
        target: target.label.id.clone(),
        kind: target.kind.clone(),
        verb: verb.name.clone(),
        status: "completed".to_string(),
        action_digest: outcome.action_digest.to_string(),
        cache: outcome.cache_tag.to_string(),
        output_groups: verb.output_groups.clone(),
        required_outputs: verb.requires_outputs.clone(),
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

pub fn load_graph_for_verb_with_configuration(
    workspace: &Path,
    target_id: &str,
    verb: &str,
    resolved: &super::ResolvedConfiguration,
) -> Result<Option<(Vec<GraphTarget>, struo_frontend::LoadingInputs)>> {
    let (graph, loading) = resolved
        .load_graph_recorded(workspace)
        .context("loading graph")?;
    if let Some(target) = graph.iter().find(|target| target.label.id == target_id) {
        let (declared, _) = resolved.workspace_targets_recorded(workspace)?;
        // Only a declared target can still run as a plain script or task.
        if !declared.iter().any(|target| target.id() == target_id) {
            ensure_verb(target, verb)?;
        }
        return Ok(graph_supports(&graph, target_id, verb).then_some((graph, loading)));
    }
    let claimed = struo_frontend::deferred_graph::selector_anchor(
        graph.iter().filter_map(|target| target.deferred.as_deref()),
        target_id,
    )?
    .is_some();
    if claimed {
        return Ok(Some((graph, loading)));
    }
    let ids = |supported: bool| {
        graph
            .iter()
            .map(|target| target.label.id.as_str())
            .filter(|id| !supported || graph_supports(&graph, id, verb))
            .collect::<Vec<_>>()
    };
    let mut names = ids(true);
    if names.is_empty() {
        names = ids(false);
    }
    Err(struo_session::commands::suggest::unknown_target(
        target_id, names,
    ))
}

pub fn graph_supports(graph: &[GraphTarget], target_id: &str, verb: &str) -> bool {
    graph
        .iter()
        .find(|target| target.label.id == target_id)
        .is_some_and(|target| target.verbs.iter().any(|candidate| candidate.name == verb))
}

pub fn run_target_verb<'a>(
    workspace: &'a Path,
    cache: &'a CacheProvider,
    target: &'a GraphTarget,
    verb_name: &'a str,
    sandbox: SandboxMode,
    session: &'a analysis::BuildSession,
) -> futures::future::BoxFuture<'a, Result<VerbRunRecord>> {
    Box::pin(async move {
        analysis::ensure_graph_target_valid(target)?;
        let verb = ensure_verb(target, verb_name)?;
        let outputs = action::output_paths(target, verb_name)?;
        let mut action = action::action_for(target, verb_name, &outputs)?;
        set_sandbox(&mut action, sandbox);
        let outcome = struo_core::Runner::with_cache(cache.clone(), workspace, RunOpts::default())
            .with_executor_resources(session.executor_resources()?.clone())
            .run(&action)
            .await
            .with_context(|| format!("executing {verb_name} for {}", target.label.id))?;
        if outcome.result.exit_code != 0 {
            struo_session::commands::evidence::record_outcome(
                workspace,
                EvidenceSubject::target(target.label.id.as_str(), verb_name),
                &action,
                &outcome,
            )
            .await;
            anyhow::bail!(
                "{} failed for {} with exit code {}",
                verb_name,
                target.label.id,
                outcome.result.exit_code
            );
        }
        let cache = cache_tag(outcome.cache).to_string();
        let cache_state = EvidenceCacheState::from(outcome.cache);
        let result = outcome.result;
        Ok(VerbRunRecord {
            target: target.label.id.clone(),
            kind: target.kind.clone(),
            verb: verb.name.clone(),
            status: "completed".to_string(),
            action_digest: outcome.action.to_string(),
            cache,
            output_groups: verb.output_groups.clone(),
            required_outputs: verb.requires_outputs.clone(),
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
    })
}

pub fn set_sandbox(action: &mut struo_core::Action, sandbox_mode: SandboxMode) {
    if let struo_core::Action::RunCommand { sandbox, .. } = action {
        *sandbox = (*sandbox).stronger(sandbox_mode);
    }
}

pub fn record_verb_run<'a>(
    workspace: &'a Path,
    record: &'a VerbRunRecord,
) -> futures::future::BoxFuture<'a, ()> {
    Box::pin(async move {
        let Some(action_digest) = Digest::from_hex(&record.action_digest) else {
            tracing::warn!(
                target = %record.target,
                verb = %record.verb,
                action_digest = %record.action_digest,
                "skipping evidence for invalid action digest"
            );
            return;
        };
        struo_session::commands::evidence::record_action_result(
            workspace,
            EvidenceSubject::target(record.target.as_str(), record.verb.as_str()),
            action_digest,
            record.input_digest,
            record.input_fingerprint.clone(),
            record.cache_state,
            &record.result,
        )
        .await;
    })
}

pub fn ensure_verb<'a>(target: &'a GraphTarget, verb: &str) -> Result<&'a struo_frontend::Verb> {
    target
        .verbs
        .iter()
        .find(|candidate| candidate.name == verb)
        .ok_or_else(|| unsupported_verb(target, verb))
}

pub fn unsupported_verb(target: &GraphTarget, verb: &str) -> anyhow::Error {
    let available = target
        .verbs
        .iter()
        .map(|verb| verb.name.as_str())
        .collect::<Vec<_>>();
    if available.is_empty() {
        if let Err(invalid) = super::analysis::ensure_graph_target_valid(target) {
            return invalid;
        }
        return anyhow!(
            "{} ({}) does not expose any verbs",
            target.label.id,
            target.kind
        );
    }
    anyhow!(
        "{} ({}) does not expose `{}`. Available verbs: {}",
        target.label.id,
        target.kind,
        verb,
        available.join(", ")
    )
}

pub fn write_record(
    output: Output,
    record: &VerbRunRecord,
) -> futures::future::BoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let body = match output.format {
            Format::Human => render_human(record),
            Format::Json | Format::Toon => render::structured(output.format, record)?,
        };
        let mut out = tokio::io::stdout();
        out.write_all(body.as_bytes()).await?;
        out.flush().await?;
        Ok(())
    })
}

/// Copies what the program printed from the logs its run declares.
pub fn write_program_output<'a>(
    workspace: &'a Path,
    record: &'a VerbRunRecord,
) -> futures::future::BoxFuture<'a, Result<()>> {
    Box::pin(async move {
        let mut out = tokio::io::stdout();
        for path in &record.outputs {
            let is_log = Path::new(path)
                .file_name()
                .is_some_and(|name| name == "stdout.log" || name == "stderr.log");
            if !is_log {
                continue;
            }
            let Ok(mut log) = tokio::fs::File::open(workspace.join(path)).await else {
                continue;
            };
            if log.metadata().await?.len() > 0 {
                out.write_all(b"\n").await?;
                tokio::io::copy(&mut log, &mut out).await?;
            }
        }
        out.flush().await?;
        Ok(())
    })
}

pub fn render_human(record: &VerbRunRecord) -> String {
    let groups = if record.output_groups.is_empty() {
        "none".to_string()
    } else {
        record.output_groups.join(", ")
    };
    let mut out = format!(
        "struo: {} {} ({}) cache {}, exit={}\noutputs: {}\n",
        record.verb, record.target, record.kind, record.cache, record.result.exit_code, groups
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
