mod context;
mod history;
mod selection;

pub(crate) use selection::{narrow, ImpactRuns};

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use struo_core::{ResourceLimits, SandboxMode, TestPlan};
use struo_frontend::GraphTarget;

use super::query::test_plan::portable::PortableTestPlan;
use super::test_schedule::hosted::{client::Host, metadata, report};

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run(
    workspace: &Path,
    graph: Vec<GraphTarget>,
    output: crate::cli::Output,
    plan: TestPlan,
    jobs: Option<usize>,
    sandbox: SandboxMode,
    limits: ResourceLimits,
    configuration: super::test_schedule::Configuration,
    whole_workspace: bool,
) -> Result<ExitCode> {
    let portable = PortableTestPlan::export(workspace, &graph, plan.clone())?;
    let before = context::configuration(workspace, &graph);
    let commit = context::clean_commit(workspace).await;
    let metadata = metadata::collect(workspace).await;
    let execution = super::test_schedule::execute(
        workspace,
        Some(graph.clone()),
        plan,
        jobs,
        sandbox,
        limits,
        configuration,
    )
    .await?;
    let succeeded = execution.runs.iter().all(|run| run["success"] == true);
    let value = json!({"schema": "struo.portable_test_execution.v1", "plan_id": portable.id,
        "selected_batch_ids": portable.plan.batches.iter().map(|batch| &batch.id).collect::<Vec<_>>(),
        "complete": true, "success": succeeded, "execution": execution});
    let submitted = match before {
        Ok(before) => {
            publish(
                workspace,
                &graph,
                &portable,
                &value,
                &before,
                commit.as_deref(),
                metadata,
                whole_workspace,
            )
            .await
        }
        Err(error) => Err(error),
    };
    if let Err(error) = &submitted {
        tracing::warn!(%error, "coverage report unavailable; tests retain their execution verdict");
    }
    let result = json!({"execution": value, "coverage_reported": submitted.is_ok(),
        "coverage_error": submitted.err().map(|error| format!("{error:#}"))});
    super::query::write_body(
        output,
        || {
            format!(
                "Tests {}; coverage report {}\n",
                if succeeded { "passed" } else { "failed" },
                if result["coverage_reported"] == true {
                    "submitted"
                } else {
                    "unavailable"
                }
            )
        },
        &result,
    )
    .await?;
    Ok(if succeeded {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Runs a plan coverage selection narrowed, then reports each decided
/// target as its own run, in the scope it was decided in and naming its
/// impact run, so the host links the skipped tests to the run. A target the
/// selection skipped whole is reported as a run without tests. Reporting
/// failures never change the tests' verdict.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_selected(
    workspace: &Path,
    graph: Vec<GraphTarget>,
    output: crate::cli::Output,
    plan: TestPlan,
    impact_runs: ImpactRuns,
    jobs: Option<usize>,
    sandbox: SandboxMode,
    limits: ResourceLimits,
    configuration: super::test_schedule::Configuration,
) -> Result<ExitCode> {
    let metadata = metadata::collect(workspace).await;
    let started = std::time::Instant::now();
    let (execution, modules, succeeded) = if plan.batches.is_empty() {
        (Value::Null, Ok(Vec::new()), true)
    } else {
        let execution = super::test_schedule::execute(
            workspace,
            Some(graph),
            plan.clone(),
            jobs,
            sandbox,
            limits,
            configuration,
        )
        .await?;
        let succeeded = execution.runs.iter().all(|run| run["success"] == true);
        let assigned = plan
            .batches
            .iter()
            .map(|batch| batch.id.clone())
            .collect::<Vec<_>>();
        let value = json!({"schema": "struo.portable_test_execution.v1", "plan_id": plan.id,
            "selected_batch_ids": assigned, "complete": true, "success": succeeded, "execution": execution});
        // Without the results, a target that ran must not be reported as
        // a run without tests, so nothing is reported.
        let modules = report::project(&value, &plan.id, &plan, &assigned)
            .map(|(modules, _)| modules)
            .context("selected test results are not reportable");
        (value, modules, succeeded)
    };
    let duration = u64::try_from(started.elapsed().as_millis())
        .unwrap_or(u64::MAX)
        .min(i32::MAX as u64);
    let reported = match modules {
        Ok(modules) => {
            report_selected(workspace, &impact_runs, &modules, &metadata, duration).await
        }
        Err(error) => Err(error),
    };
    if let Err(error) = &reported {
        tracing::warn!(%error, "selected runs were not reported; tests retain their execution verdict");
    }
    let result = json!({"execution": execution, "impact_runs": impact_runs.values().map(|(_, id)| id).collect::<Vec<_>>(),
        "selection_reported": reported.is_ok()});
    super::query::write_body(
        output,
        || format!("Tests {}\n", if succeeded { "passed" } else { "failed" }),
        &result,
    )
    .await?;
    Ok(if succeeded {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

async fn report_selected(
    workspace: &Path,
    impact_runs: &ImpactRuns,
    modules: &[Value],
    metadata: &Value,
    duration: u64,
) -> Result<()> {
    if impact_runs.is_empty() {
        return Ok(());
    }
    let host = Host::resolve(workspace)?;
    for (target, (scope, impact_run)) in impact_runs {
        let module = modules.iter().find(|module| module["name"] == *target);
        let mut payload = metadata.clone();
        payload.as_object_mut().context("invalid report metadata")?.extend(
            json!({
                "id": uuid::Uuid::now_v7().to_string(), "build_system": "once", "scheme": scope,
                "ran_at": chrono::Utc::now().to_rfc3339(),
                "duration": module.map_or(duration, |module| module["duration"].as_u64().unwrap_or(0)),
                "status": module.map_or("success", |module| module["status"].as_str().unwrap_or("success")),
                "test_modules": module.into_iter().collect::<Vec<_>>(),
                "test_impact_run_id": impact_run, "coverage_enabled": false,
            })
            .as_object()
            .context("invalid report")?
            .clone(),
        );
        host.post("", &payload).await?;
    }
    Ok(())
}

/// Where the workspace sits in its Git repository. Struo names files from
/// the workspace root and Tuist from the repository's, as Git does, so a
/// workspace in a monorepo's subdirectory prefixes every path and pattern
/// it sends and strips that prefix from the paths Git reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Repository {
    /// `luft/` for a workspace at `luft`, empty at the repository root.
    prefix: String,
}

impl Repository {
    pub async fn locate(workspace: &Path) -> Result<Self> {
        metadata::git_output(workspace, &["rev-parse", "--show-prefix"])
            .await
            .map(|prefix| Self { prefix })
            .context("the workspace is not in a Git repository")
    }

    /// A workspace path from the repository root.
    pub fn path(&self, path: &str) -> String {
        format!("{}{path}", self.prefix)
    }

    /// A workspace path from the repository root, as a pattern matching
    /// only itself.
    pub fn literal(&self, path: &str) -> String {
        glob_literal(&self.path(path))
    }

    /// A workspace-relative pattern, which a leading `!` makes an exclude,
    /// from the repository root.
    pub fn pattern(&self, pattern: &str) -> String {
        let prefix = glob_literal(&self.prefix);
        match pattern.strip_prefix('!') {
            Some(glob) => format!("!{prefix}{glob}"),
            None => format!("{prefix}{pattern}"),
        }
    }

    /// A path Git reports from the repository root, from the workspace's,
    /// or `None` outside the workspace.
    pub fn workspace_path<'a>(&self, path: &'a str) -> Option<&'a str> {
        path.strip_prefix(self.prefix.as_str())
    }

    /// Renames the files a target's coverage and evidence name.
    fn rename(&self, coverage: &mut Value, evidence: &mut Value) {
        let files = coverage["files"].as_array_mut().into_iter().flatten();
        let paths = evidence["paths"].as_array_mut().into_iter().flatten();
        for path in files.map(|file| &mut file["path"]).chain(paths) {
            if let Some(renamed) = path.as_str().map(|name| self.path(name)) {
                *path = renamed.into();
            }
        }
    }
}

/// A repository path as a tracked-file pattern matching only itself.
fn glob_literal(path: &str) -> String {
    path.chars()
        .map(|character| match character {
            '*' | '?' | '[' | ']' | '\\' | '{' | '}' => format!("[{character}]"),
            _ => character.to_string(),
        })
        .collect()
}

/// Names each covered file's Git blob at the measured commit.
async fn attach_blob_ids(workspace: &Path, commit: &str, coverage: &mut Value) -> Result<()> {
    for file in coverage["files"]
        .as_array_mut()
        .context("missing coverage files")?
    {
        let path = file["path"].as_str().context("missing coverage path")?;
        let blob = metadata::git(workspace, &["rev-parse", &format!("{commit}:{path}")])
            .await
            .context("coverage source is not tracked at the measured commit")?;
        file["git_blob_id"] = blob.into();
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn publish(
    workspace: &Path,
    graph: &[GraphTarget],
    portable: &PortableTestPlan,
    value: &Value,
    before: &BTreeMap<String, context::Configuration>,
    commit: Option<&str>,
    metadata: Value,
    whole_workspace: bool,
) -> Result<()> {
    let commit = commit.context("coverage baselines require a clean Git checkout")?;
    ensure!(
        value["success"] == true,
        "failed executions cannot publish coverage checkpoints"
    );
    ensure!(
        context::clean_commit(workspace).await.as_deref() == Some(commit),
        "checkout changed during coverage collection"
    );
    ensure!(
        *before == context::configuration(workspace, graph)?,
        "test configuration changed during coverage collection"
    );
    portable.validate(workspace, graph)?;
    let assigned = portable
        .plan
        .batches
        .iter()
        .map(|batch| batch.id.clone())
        .collect::<Vec<_>>();
    let (modules, _) = report::project(value, &portable.id, &portable.plan, &assigned)?;
    let modules = modules
        .into_iter()
        .filter(|module| {
            module["name"]
                .as_str()
                .is_some_and(|name| before.contains_key(name))
        })
        .collect::<Vec<_>>();
    ensure!(
        !modules.is_empty(),
        "no complete coverage targets to report"
    );
    let host = Host::resolve(workspace)?;
    history::sync(workspace, &host, commit).await?;
    let repository = Repository::locate(workspace).await?;
    let settings = struo_frontend::load_coverage_selection(workspace)?;
    let paths = selection::coverage_paths(&repository, &settings.coverage_paths);
    for module in modules {
        let target = module["name"].as_str().context("missing reported target")?;
        let runs = value["execution"]["runs"]
            .as_array()
            .context("missing executions")?;
        let matching = runs
            .iter()
            .filter(|run| run["target"] == target)
            .collect::<Vec<_>>();
        ensure!(
            matching.len() == 1
                && matching[0]["record"]["cache"] == "bypass"
                && portable
                    .plan
                    .batches
                    .iter()
                    .any(|batch| batch.target == target && batch.test_filters.is_empty()),
            "coverage reporting requires a freshly measured complete whole-target observation"
        );
        let results = &matching[0]["results"];
        let configuration = before
            .get(target)
            .context("target has no coverage selection contract")?;
        let scope = context::observation_scope(results, target, configuration)?;
        let mut coverage = results["coverage"].clone();
        let mut evidence = results["coverage_evidence"].clone();
        repository.rename(&mut coverage, &mut evidence);
        if !paths.is_empty() {
            coverage["paths"] = paths.clone().into();
        }
        attach_blob_ids(workspace, commit, &mut coverage).await?;
        let id = uuid::Uuid::now_v7().to_string();
        let (coverage, evidence) = attach_uploads(&host, &id, coverage, evidence).await?;
        let mut payload = metadata.clone();
        payload.as_object_mut().unwrap().extend(
            json!({
                "id": id, "build_system": "once", "scheme": scope,
                "ran_at": chrono::Utc::now().to_rfc3339(), "duration": module["duration"],
                "status": module["status"], "test_modules": [module], "git_dirty": false,
                "coverage": coverage, "coverage_evidence": evidence,
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        host.post("", &payload).await?;
    }
    // Every target of the workspace reported, so the commit's coverage is
    // whole, as `tuist coverage complete` signals for the other clients.
    if whole_workspace {
        host.post(&format!("coverage/commits/{commit}/complete"), &json!({}))
            .await?;
    }
    Ok(())
}

/// The run's coverage and evidence, each inline when its NDJSON is within
/// the server's inline threshold, and otherwise uploaded raw-DEFLATE
/// compressed to the URL `coverage/uploads` signs, the run naming the
/// upload's key, as `tuist_ex` attaches them. Evidence uploads as one scope
/// per line with its files as paths rather than indices.
async fn attach_uploads(
    host: &Host,
    run: &str,
    mut coverage: Value,
    mut evidence: Value,
) -> Result<(Value, Value)> {
    let threshold = host
        .get_optional("coverage/settings")
        .await
        .ok()
        .flatten()
        .and_then(|settings| settings["inline_threshold_bytes"].as_u64())
        .unwrap_or(500_000);
    let lines = |values: &[Value]| -> Result<Vec<u8>> {
        let mut out = Vec::new();
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                out.push(b'\n');
            }
            serde_json::to_writer(&mut out, value)?;
        }
        Ok(out)
    };
    let files = lines(
        coverage["files"]
            .as_array()
            .context("missing coverage files")?,
    )?;
    let paths = evidence["paths"].as_array().cloned().unwrap_or_default();
    let scopes = evidence["scopes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|mut scope| {
            let named = scope["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|index| {
                    index
                        .as_u64()
                        .and_then(|i| paths.get(usize::try_from(i).ok()?))
                })
                .cloned()
                .collect::<Vec<_>>();
            scope["files"] = named.into();
            scope
        })
        .collect::<Vec<_>>();
    let scopes = lines(&scopes)?;
    let upload_files = files.len() as u64 > threshold;
    let upload_evidence = evidence["status"] == "collected" && scopes.len() as u64 > threshold;
    if !upload_files && !upload_evidence {
        return Ok((coverage, evidence));
    }
    let signed = host
        .post("coverage/uploads", &json!({"test_run_id": run}))
        .await?;
    if upload_files {
        let url = signed["upload_url"]
            .as_str()
            .context("missing coverage upload URL")?;
        host.put_storage(
            url,
            super::test_schedule::hosted::client::deflate_bytes(&files)?,
        )
        .await?;
        let object = coverage.as_object_mut().context("invalid coverage")?;
        object.remove("files");
        object.insert("storage_key".into(), signed["storage_key"].clone());
    }
    if upload_evidence {
        let url = signed["evidence_upload_url"]
            .as_str()
            .context("missing evidence upload URL")?;
        host.put_storage(
            url,
            super::test_schedule::hosted::client::deflate_bytes(&scopes)?,
        )
        .await?;
        let object = evidence.as_object_mut().context("invalid evidence")?;
        object.remove("paths");
        object.remove("scopes");
        object.insert("storage_key".into(), signed["evidence_storage_key"].clone());
    }
    Ok((coverage, evidence))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subdirectory_workspaces_name_files_from_the_repository_root() {
        let nested = Repository {
            prefix: "apps/[web]/".into(),
        };
        assert_eq!(nested.path("src/a.rs"), "apps/[web]/src/a.rs");
        assert_eq!(nested.literal("src/a.rs"), "apps/[[]web[]]/src/a.rs");
        assert_eq!(nested.pattern("crates/**"), "apps/[[]web[]]/crates/**");
        assert_eq!(nested.pattern("!docs/**"), "!apps/[[]web[]]/docs/**");
        assert_eq!(
            nested.workspace_path("apps/[web]/src/a.rs"),
            Some("src/a.rs")
        );
        assert_eq!(nested.workspace_path("server/lib/a.ex"), None);
        assert_eq!(nested.workspace_path("apps/[web]2/a.rs"), None);
        let mut coverage = json!({"files": [{"path": "src/a.rs"}]});
        let mut evidence = json!({"paths": ["src/a.rs", "tests/b.rs"]});
        nested.rename(&mut coverage, &mut evidence);
        assert_eq!(coverage["files"][0]["path"], "apps/[web]/src/a.rs");
        assert_eq!(
            evidence["paths"],
            json!(["apps/[web]/src/a.rs", "apps/[web]/tests/b.rs"])
        );

        let root = Repository {
            prefix: String::new(),
        };
        assert_eq!(root.pattern("!docs/**"), "!docs/**");
        assert_eq!(
            root.workspace_path("server/lib/a.ex"),
            Some("server/lib/a.ex")
        );
    }
}
