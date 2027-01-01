use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;
use struo_cas::CacheProvider;
use struo_core::SandboxMode;

use super::analysis::BuildSession;

#[derive(Debug, Serialize)]
pub struct ActionContractValidation {
    pub valid: bool,
    pub target: String,
    pub verb: String,
    pub actions_run: usize,
    pub actions: Vec<ActionValidationSummary>,
    pub diagnostics: Vec<struo_frontend::Diagnostic>,
    pub limitations: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ActionValidationSummary {
    pub index: usize,
    pub identifier: String,
    pub valid: bool,
    pub exit_code: i32,
    /// Files outside the workspace the traced action read or executed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub host_reads: Vec<String>,
}

pub async fn validate_action_contracts(
    workspace: &Path,
    cache: &CacheProvider,
    target_id: &str,
    verb: &str,
    selected_index: Option<usize>,
) -> Result<ActionContractValidation> {
    let (workspace, graph) = crate::native_invocation::query_target_graph(workspace, target_id)
        .context("loading graph")?;
    let target_id = struo_frontend::normalize_cli_target(&workspace, target_id)?;
    let schemas = struo_frontend::target_kind_schemas_for_workspace(&workspace)?;
    let forwarded =
        struo_frontend::forwarded_in_graph(&graph, &schemas, std::slice::from_ref(&target_id));
    let session = BuildSession::new(&workspace, cache, graph, SandboxMode::Off).await?;
    let requested = session.target(&target_id)?;
    // Analyzing the wrapper would build its dependencies outside the validation sandbox.
    let [owner] = forwarded.as_slice() else {
        anyhow::bail!(
            "`{target_id}` forwards to {} targets; validate one target at a time with `struo query validate-actions <target>`",
            forwarded.len()
        );
    };
    let target = session.target(owner)?;
    super::verb::ensure_verb(target, verb)?;
    if target.providers.iter().any(|name| name == "script_action") {
        if let Some(dep) = target.dependency_ids().next() {
            return Err(struo_frontend::analysis::AnalysisFailure {
                diagnostic: struo_frontend::Diagnostic::new(
                    "validation_requires_dependency",
                    format!("Cannot validate `{owner}` in isolation: analysis would build `{dep}` in the workspace"),
                )
                .with_target(owner)
                .with_repair(format!("Validate the prerequisite separately with `struo query validate-actions {dep}`")),
            }
            .into());
        }
    }
    let validations = session
        .validate_actions(target, verb, selected_index)
        .await?;
    let mut diagnostics = Vec::new();
    let mut limitations = BTreeSet::new();
    let mut actions = Vec::new();
    let mut actions_run = 0;
    for validation in validations {
        diagnostics.extend(validation.diagnostics);
        limitations.extend(validation.limitations);
        actions_run += usize::from(validation.ran);
        actions.push(ActionValidationSummary {
            index: validation.index,
            identifier: validation.identifier,
            valid: validation.valid,
            exit_code: validation.exit_code,
            host_reads: validation.host_reads,
        });
    }
    if selected_index.is_none() && actions.len() > 1 {
        limitations.insert(
            "Actions are probed independently, so outputs from an earlier probe are not materialized for a later action"
                .to_string(),
        );
    }
    Ok(ActionContractValidation {
        valid: diagnostics.is_empty() && actions.iter().all(|action| action.valid),
        target: requested.label.id.clone(),
        verb: verb.to_string(),
        actions_run,
        actions,
        diagnostics,
        limitations: limitations.into_iter().collect(),
    })
}
