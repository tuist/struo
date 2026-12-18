use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use struo_cas::{CacheProvider, Digest};
use struo_core::SandboxMode;
use struo_frontend::{Diagnostic, TriggerInvocation};

use super::analysis::{BuildSession, KnownChanges};
use super::capability::{ensure_capability, record_capability_run, CapabilityRunRecord};
use super::configuration::ResolvedConfiguration;

/// The configuration a trigger invocation builds, tests, or runs in.
pub(crate) fn trigger_configuration(
    configuration: struo_frontend::BuildConfiguration,
) -> ResolvedConfiguration {
    let digest = Digest::of_bytes(&configuration.canonical_bytes());
    ResolvedConfiguration {
        configuration,
        digest,
        path_suffix: format!("/cfg-{}", &digest.to_hex()[..16]),
        native_targets: None,
        loading: struo_frontend::LoadingInputs::default(),
        resolution_observations: None,
        native_deferred_targets: Vec::new(),
        execution: None,
        discovery: crate::commands::test_schedule::DiscoveryHandoff::default(),
        selection: None,
    }
}

pub(crate) struct TriggerBatch {
    sessions: Vec<BuildSession>,
    members: Vec<(usize, TriggerInvocation)>,
    pub resolution: Value,
}

impl TriggerBatch {
    pub(crate) async fn prepare(
        workspace: &Path,
        cache: &CacheProvider,
        invocations: &[TriggerInvocation],
    ) -> Result<Self> {
        let mut sessions = Vec::new();
        let mut configurations = BTreeMap::new();
        let mut members = Vec::new();
        let mut resolution = Vec::new();
        let workspace_configuration = struo_frontend::load_workspace_configuration(workspace)?;
        for invocation in invocations {
            let configuration = invocation
                .configuration
                .resolve_in(&workspace_configuration)?;
            let digest = Digest::of_bytes(&configuration.canonical_bytes());
            let index = if let Some(index) = configurations.get(&digest.to_string()) {
                *index
            } else {
                let resolved = trigger_configuration(configuration);
                let session = BuildSession::load_workspace_with_configuration(
                    workspace,
                    cache,
                    SandboxMode::Inputs,
                    &resolved,
                    &KnownChanges::Unknown,
                )
                .await?;
                let index = sessions.len();
                configurations.insert(digest.to_string(), index);
                sessions.push(session);
                index
            };
            let session = &sessions[index];
            let target = session.target(&invocation.target)?;
            ensure_capability(target, &invocation.capability)?;
            if !session.has_implementation(target) {
                bail!(
                    "trigger target `{}` needs an analysis-backed target kind",
                    invocation.target
                );
            }
            resolution.push(json!({
                "invocation": invocation,
                "configuration": invocation.configuration.resolve_in(&workspace_configuration)?,
                "kind": target.kind,
                "resolution": session.trigger_resolution()?,
            }));
            members.push((index, invocation.clone()));
        }
        for session in &mut sessions {
            session.refresh_loading_admission()?;
        }
        Ok(Self {
            sessions,
            members,
            resolution: json!(resolution),
        })
    }

    pub(crate) async fn execute(&self, workspace: &Path) -> Vec<Value> {
        let mut records = Vec::new();
        // Roots may share uncacheable dependencies and output directories.
        // Only the session's dependency/action scheduler runs concurrently.
        for (index, invocation) in &self.members {
            let result = execute_member(workspace, &self.sessions[*index], invocation).await;
            records.push(match result {
                Ok(record) => json!({"invocation": invocation, "status": "passed", "result": record}),
                Err(error) => json!({
                    "invocation": invocation, "status": "failed", "error": format!("{error:#}"),
                    "diagnostics": [Diagnostic::new("trigger_invocation_failed", format!("{error:#}"))
                        .with_target(&invocation.target).with_attribute("capability")
                        .with_repair(format!("Inspect struo query capabilities {} and repair the failing {} capability", invocation.target, invocation.capability))],
                }),
            });
        }
        records
    }
}

async fn execute_member(
    workspace: &Path,
    session: &BuildSession,
    invocation: &TriggerInvocation,
) -> Result<CapabilityRunRecord> {
    let target = session.target(&invocation.target)?;
    let capability = ensure_capability(target, &invocation.capability)?;
    if invocation.capability != "build"
        && !capability.requires_outputs.is_empty()
        && target
            .capabilities
            .iter()
            .any(|entry| entry.name == "build")
    {
        let outcome = session
            .build_with_analysis(target)
            .await?
            .context("trigger prerequisite has no analysis implementation")?;
        let record = record_from_outcome(target, "build", outcome)?;
        record_capability_run(workspace, &record).await;
    }
    let outcome = if invocation.capability == "build" {
        session.build_with_analysis(target).await?
    } else {
        session
            .run_with_analysis(target, &invocation.capability)
            .await?
    }
    .context("trigger capability has no analysis implementation")?;
    let record = record_from_outcome(target, &invocation.capability, outcome)?;
    record_capability_run(workspace, &record).await;
    Ok(record)
}

fn record_from_outcome(
    target: &struo_frontend::GraphTarget,
    capability: &str,
    outcome: super::analysis::BuildOutcome,
) -> Result<CapabilityRunRecord> {
    let declared = ensure_capability(target, capability)?;
    Ok(CapabilityRunRecord {
        target: target.label.id.clone(),
        kind: target.kind.clone(),
        capability: capability.to_string(),
        status: "completed".to_string(),
        action_digest: outcome.action_digest.to_string(),
        cache: outcome.cache_tag.to_string(),
        output_groups: declared.output_groups.clone(),
        required_outputs: declared.requires_outputs.clone(),
        outputs: outcome.outputs,
        test_results: outcome
            .provider
            .pointer("/test_info/outputs/results")
            .and_then(Value::as_str)
            .map(str::to_string),
        dependency_inventory: None,
        input_digest: outcome.input_digest,
        input_fingerprint: outcome.input_fingerprint,
        cache_state: outcome.cache_state,
        result: outcome.result,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use futures::FutureExt;
    use struo_core::{ResourceLimits, ResourcePool, ResourceRequest};

    use super::*;

    #[tokio::test]
    async fn configurations_admit_actions_against_all_retained_loading() {
        let workspace = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let memory = external.path().join("memory.txt");
        std::fs::write(&memory, "1").unwrap();
        std::fs::create_dir(workspace.path().join("modules")).unwrap();
        std::fs::write(
            workspace.path().join("struo.toml"),
            format!(
                "[modules]\npaths = [\"modules/*.star\"]\n[[target]]\nname = \"check\"\nkind = \"check\"\n[target.attrs]\nmemory = {}\nrunner = {}\n",
                json!(memory.to_str().unwrap()),
                json!(std::env::current_exe().unwrap().to_str().unwrap()),
            ),
        )
        .unwrap();
        std::fs::write(
            workspace.path().join("modules/check.star"),
            r#"
def _impl(ctx):
    run_action(
        argv = [ctx["attr"]["runner"], "--list"],
        outputs = [],
        resources = {"memory_bytes": int(host_file_read(ctx["attr"]["memory"]))},
    )
    return {}

check = target_kind(
    attrs = [attr("memory", "string", required = True), attr("runner", "string", required = True)],
    capabilities = [capability("build", ["default"])],
    impl = _impl,
)
"#,
        )
        .unwrap();
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(1, 1024 << 20)));
        Box::pin(struo_frontend::analysis::with_analysis_resources(
            pool.clone(),
            async {
                let invocations: Vec<TriggerInvocation> = ["first", "second"]
                    .into_iter()
                    .map(|token| {
                        serde_json::from_value(json!({
                            "target": "check", "capability": "build",
                            "configuration": {"os": "linux", "arch": "x86_64", "tokens": [token]},
                        }))
                        .unwrap()
                    })
                    .collect();
                let cache = CacheProvider::open_local(external.path().join("cache"));
                let batch = TriggerBatch::prepare(workspace.path(), &cache, &invocations)
                    .await
                    .unwrap();
                let (mut available, mut high) = (0, pool.limits().memory_bytes);
                while available < high {
                    let request = available + (high - available).div_ceil(2);
                    if pool
                        .acquire_required(ResourceRequest::new(1, request))
                        .now_or_never()
                        .transpose()
                        .unwrap()
                        .is_some()
                    {
                        available = request;
                    } else {
                        high = request - 1;
                    }
                }
                std::fs::write(&memory, (available + 1).to_string()).unwrap();
                let outcomes =
                    tokio::time::timeout(Duration::from_secs(5), batch.execute(workspace.path()))
                        .await
                        .expect(
                            "an impossible action must fail instead of waiting for retained state",
                        );
                assert_eq!(outcomes.len(), 2);
                for outcome in outcomes {
                    assert_eq!(outcome["status"], "failed", "{outcome}");
                    assert!(
                        outcome["error"]
                            .as_str()
                            .unwrap()
                            .contains("cannot fit beside retained loading/discovery state"),
                        "{outcome}"
                    );
                }
            },
        ))
        .await;
    }
}
