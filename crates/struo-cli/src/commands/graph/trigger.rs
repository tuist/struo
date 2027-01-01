use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use struo_cas::{CacheProvider, Digest};
use struo_core::SandboxMode;
use struo_frontend::{Diagnostic, TriggerInvocation};

use super::analysis::{BuildSession, KnownChanges};
use super::configuration::ResolvedConfiguration;
use super::verb::{ensure_verb, record_verb_run, VerbRunRecord};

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
        event: None,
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
        sandbox: SandboxMode,
    ) -> Result<Self> {
        let mut sessions = Vec::new();
        let mut configurations = BTreeMap::new();
        let mut members = Vec::new();
        let mut resolution = Vec::new();
        let workspace_configuration = struo_frontend::load_workspace_configuration(workspace)?;
        let baseline = Digest::of_bytes(&workspace_configuration.canonical_bytes());
        for invocation in invocations {
            let configuration = invocation
                .configuration
                .resolve_in(&workspace_configuration)?;
            let digest = Digest::of_bytes(&configuration.canonical_bytes());
            let index = if let Some(index) = configurations.get(&digest.to_string()) {
                *index
            } else {
                let mut resolved = trigger_configuration(configuration);
                // Only a trusted loop uses the direct CLI's execution policy and paths.
                if sandbox == SandboxMode::default() && digest == baseline {
                    resolved.path_suffix.clear();
                }
                let session = BuildSession::load_workspace_with_configuration(
                    workspace,
                    cache,
                    sandbox,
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
            ensure_verb(target, &invocation.verb)?;
            // A loop's `run` verb declares no actions, so it would pass here
            // without the loop ever starting.
            if target.kind == "loop" && invocation.verb == "run" {
                return Err(struo_frontend::analysis::AnalysisFailure {
                    diagnostic: Diagnostic::new(
                        "trigger_loop_unsupported",
                        format!(
                            "`{0}` is a loop, which only `struo run {0}` can start",
                            invocation.target
                        ),
                    )
                    .with_target(&invocation.target)
                    .with_attribute("invoke")
                    .with_repair(format!(
                        "Remove this invocation, and start the loop with `struo run {}` and its `--input` values",
                        invocation.target
                    )),
                }
                .into());
            }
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
                Ok(record) => {
                    let mut outcome = json!({
                        "invocation": invocation,
                        "status": "passed",
                        "result": record,
                    });
                    if record.result.exit_code != 0 {
                        outcome["status"] = json!("failed");
                        let mut error = format!("{} {} failed", record.verb, record.target);
                        if let Some(path) = &record.test_results {
                            error.push_str(": see ");
                            error.push_str(path);
                        }
                        outcome["error"] = Value::String(error);
                    }
                    outcome
                }
                Err(error) => json!({
                    "invocation": invocation, "status": "failed", "error": format!("{error:#}"),
                    "diagnostics": [Diagnostic::new("trigger_invocation_failed", format!("{error:#}"))
                        .with_target(&invocation.target).with_attribute("verb")
                        .with_repair(format!("Inspect struo query verbs {} and repair the failing {} verb", invocation.target, invocation.verb))],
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
) -> Result<VerbRunRecord> {
    let target = session.target(&invocation.target)?;
    let verb = ensure_verb(target, &invocation.verb)?;
    if invocation.verb != "build"
        && !verb.requires_outputs.is_empty()
        && target.verbs.iter().any(|entry| entry.name == "build")
    {
        let outcome = session
            .build_with_analysis(target)
            .await?
            .context("trigger prerequisite has no analysis implementation")?;
        let record = record_from_outcome(target, "build", outcome)?;
        record_verb_run(workspace, &record).await;
    }
    let outcome = if invocation.verb == "build" {
        session.build_with_analysis(target).await?
    } else {
        session.run_with_analysis(target, &invocation.verb).await?
    }
    .context("trigger verb has no analysis implementation")?;
    let mut record = record_from_outcome(target, &invocation.verb, outcome)?;
    if record.verb == "test" {
        super::apply_test_results(workspace, &mut record)?;
    }
    record_verb_run(workspace, &record).await;
    Ok(record)
}

fn record_from_outcome(
    target: &struo_frontend::GraphTarget,
    verb: &str,
    outcome: super::analysis::BuildOutcome,
) -> Result<VerbRunRecord> {
    let declared = ensure_verb(target, verb)?;
    Ok(VerbRunRecord {
        target: target.label.id.clone(),
        kind: target.kind.clone(),
        verb: verb.to_string(),
        status: "completed".to_string(),
        action_digest: outcome.action_digest.to_string(),
        cache: outcome.cache_tag.to_string(),
        output_groups: declared.output_groups.clone(),
        required_outputs: declared.requires_outputs.clone(),
        outputs: outcome.outputs,
        test_results: super::declared_test_results(&outcome.provider, verb)?,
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
            workspace.path().join("struo.star"),
            format!(
                "load('modules/check.star', 'check')\nmodules(paths = ['modules/*.star'])\ncheck(name = 'check', memory = {}, runner = {})\n",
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
    verbs = [verb("build", ["default"])],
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
                            "target": "check", "verb": "build",
                            "configuration": {"os": "linux", "arch": "x86_64", "tokens": [token]},
                        }))
                        .unwrap()
                    })
                    .collect();
                let cache = CacheProvider::open_local(external.path().join("cache"));
                let batch = TriggerBatch::prepare(
                    workspace.path(),
                    &cache,
                    &invocations,
                    SandboxMode::Inputs,
                )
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
