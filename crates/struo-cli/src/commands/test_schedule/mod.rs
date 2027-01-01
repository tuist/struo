mod cancellation;
mod configuration;
mod executor;
pub(crate) mod hosted;
pub(crate) mod portable;
mod process;
mod report;
mod results;
mod validation;
mod worker;

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;
use struo_core::{ResourceLimits, SandboxMode, TestPlan, TestSchedule, TestTimingStore};
use tokio::io::AsyncWriteExt;

use crate::cli::{Format, Output};
use crate::render;

pub(crate) use configuration::{Configuration, DiscoveryHandoff};
pub(crate) use report::{render_failed_tests, render_human};

pub(crate) const MAX_TEST_WORKERS: usize = 256;

#[derive(Debug, Serialize)]
pub(crate) struct TestExecutionReport {
    pub plan: TestPlan,
    pub next_plan: TestPlan,
    pub schedule: TestSchedule,
    pub runs: Vec<Value>,
}

impl TestExecutionReport {
    fn succeeded(&self) -> bool {
        self.runs
            .iter()
            .all(|run| run.get("success").and_then(Value::as_bool) == Some(true))
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute(
    workspace: &Path,
    graph: Option<Vec<struo_frontend::GraphTarget>>,
    plan: TestPlan,
    requested_workers: Option<usize>,
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    mut configuration: Configuration,
) -> Result<TestExecutionReport> {
    validate_workers(requested_workers)?;
    let graph = match graph {
        Some(graph) => graph,
        None => struo_frontend::load_graph_workspace(workspace).context("loading graph")?,
    };
    validation::validate_plan_targets(workspace, &graph, &plan)?;
    if plan.batches.is_empty() {
        if graph.is_empty() {
            anyhow::bail!(
                "no tests to run, because this workspace has no targets. {}",
                crate::commands::suggest::NO_TARGETS_HELP
            );
        }
        if !plan.selection.changed_paths.is_empty()
            && graph
                .iter()
                .any(|target| target.verbs.iter().any(|verb| verb.name == "test"))
        {
            let now = executor::unix_ms_now()?;
            return Ok(TestExecutionReport {
                schedule: TestSchedule::new(&plan.id, "no_affected_tests", 1, now, now, 0, vec![])?,
                next_plan: plan.clone(),
                plan,
                runs: Vec::new(),
            });
        }
        anyhow::bail!(
            "no tests to run. `struo query tests` lists the test targets Struo knows about"
        );
    }
    configuration.units_discovered = validation::units_discovered(&plan);
    execute_validated(
        workspace,
        graph,
        plan,
        requested_workers,
        sandbox,
        resource_limits,
        None,
        false,
        configuration,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_validated(
    workspace: &Path,
    graph: Vec<struo_frontend::GraphTarget>,
    plan: TestPlan,
    requested_workers: Option<usize>,
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    portable: Option<portable::Invocation>,
    reporting: bool,
    configuration: Configuration,
) -> Result<TestExecutionReport> {
    validate_workers(requested_workers)?;
    anyhow::ensure!(!plan.batches.is_empty(), "test plan contains no batches");
    crate::commands::graph::prepare_graph_tools(workspace, &graph).await?;
    let store = TestTimingStore::open_workspace(workspace);
    let estimates = store.duration_estimates().await?;
    let executable = std::env::current_exe().context("resolving current struo executable")?;
    let workspace_path = workspace.to_path_buf();
    let scheduler_workspace = workspace_path.clone();
    let blocking_plan = plan.clone();
    let snapshot = configuration.snapshot()?;
    let admission = Box::pin(configuration::ScheduleAdmission::prepare(
        workspace,
        &plan,
        requested_workers,
        sandbox,
        &resource_limits,
        &configuration,
        snapshot.path(),
        portable.is_some(),
    ))
    .await?;
    let schedule = tokio::task::spawn_blocking(move || {
        let completed = executor::execute(
            &executable,
            &scheduler_workspace,
            &blocking_plan,
            &estimates,
            requested_workers,
            sandbox,
            &admission.limits,
            portable.as_ref(),
            snapshot.path(),
        );
        drop(admission);
        completed
    });
    let completed = cancellation::supervise(schedule, reporting)
        .await
        .context("joining test scheduler")??;
    results::persist(&workspace_path, &plan, &completed.runs)?;
    store.append(&completed.schedule.attempts).await?;
    let next_plan = if plan
        .batches
        .iter()
        .any(|batch| batch.test_filters.is_empty())
    {
        crate::commands::query::test_plan::plan_from_selection_with_graph(
            &workspace_path,
            &graph,
            plan.selection.clone(),
        )?
    } else {
        plan.clone()
    };
    Ok(TestExecutionReport {
        plan,
        next_plan,
        schedule: completed.schedule,
        runs: completed.runs,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run(
    workspace: &Path,
    graph: Option<Vec<struo_frontend::GraphTarget>>,
    output: Output,
    plan: TestPlan,
    requested_workers: Option<usize>,
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    configuration: Configuration,
) -> Result<ExitCode> {
    let report = execute(
        workspace,
        graph,
        plan,
        requested_workers,
        sandbox,
        resource_limits,
        configuration,
    )
    .await?;
    let succeeded = report.succeeded();
    write_report(output, &report).await?;
    Ok(if succeeded {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn validate_workers(workers: Option<usize>) -> Result<()> {
    if let Some(workers) = workers {
        if workers == 0 {
            anyhow::bail!("test worker count must be greater than zero");
        }
        if workers > MAX_TEST_WORKERS {
            anyhow::bail!("test worker count must not exceed {MAX_TEST_WORKERS}");
        }
    }
    Ok(())
}

async fn write_report(output: Output, report: &TestExecutionReport) -> Result<()> {
    let body = match output.format {
        Format::Human => report::render_human(report),
        Format::Json | Format::Toon => render::structured(output.format, report)?,
    };
    let mut stdout = tokio::io::stdout();
    stdout.write_all(body.as_bytes()).await?;
    stdout.flush().await?;
    Ok(())
}
