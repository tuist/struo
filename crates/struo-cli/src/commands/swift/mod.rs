//! Swift Package Manager compatibility routing.

mod invocation;
mod passthrough;

use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use struo_core::{ResourceLimits, SandboxMode, Xdg};

use crate::cli::Output;

pub async fn run(
    workspace: &Path,
    xdg: &Xdg,
    output: Output,
    resource_limits: ResourceLimits,
    argv: Vec<String>,
) -> Result<ExitCode> {
    let Some(invocation) = invocation::Invocation::parse(&argv) else {
        return passthrough::run(workspace, &argv);
    };
    let graph = struo_frontend::load_graph_workspace(workspace)?;
    let Some(package) = invocation::Invocation::package(&graph) else {
        anyhow::bail!("supported package commands require one unambiguous graph workspace; use `struo build` or `struo test` to select targets explicitly");
    };
    let resolver_kinds = graph
        .iter()
        .filter(|target| target.label.id == package.build_target)
        .map(|target| target.kind.clone())
        .collect();
    let mut resolved = crate::commands::graph::resolve_invocation_configuration(workspace, &[])?;
    let output = Output::new(output.format, output.quiet || invocation.quiet)
        .with_color(output.color)
        .with_terminal_controls(output.terminal_controls)
        .with_verbose(output.verbose);
    let cache = crate::cache_provider::resolve(workspace, xdg)?;
    match invocation.command {
        invocation::Command::Build => {
            Box::pin(crate::commands::graph::build(
                workspace,
                &cache,
                output,
                &package.build_target,
                SandboxMode::Off,
                resource_limits,
                &resolved,
                None,
            ))
            .await
        }
        invocation::Command::Test => {
            let (graph, loading, observations) =
                resolved.load_graph_with_observations(workspace)?;
            resolved.loading = loading;
            resolved.resolution_observations = observations;
            let (graph, handoff) = crate::commands::graph::resolve_definitions(
                workspace,
                &cache,
                graph,
                SandboxMode::Off,
                resource_limits.clone(),
                &resolved,
                crate::commands::graph::DefinitionScope::Explicit(&package.build_target),
            )
            .await?;
            resolved.discovery = handoff.clone();
            let plan = crate::commands::query::default_test_plan_with_graph(
                workspace,
                &graph,
                &resolver_kinds,
            )?;
            if plan.batches.is_empty() {
                return Box::pin(crate::commands::graph::build(
                    workspace,
                    &cache,
                    output,
                    &package.build_target,
                    SandboxMode::Off,
                    resource_limits,
                    &resolved,
                    None,
                ))
                .await;
            }
            Box::pin(crate::commands::test_schedule::run(
                workspace,
                Some(graph),
                output,
                plan,
                Some(1),
                SandboxMode::Off,
                resource_limits,
                crate::commands::test_schedule::Configuration {
                    discovery: handoff,
                    ..Default::default()
                },
            ))
            .await
        }
    }
}
