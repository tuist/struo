use std::path::Path;

use anyhow::Result;
use struo_cas::CacheProvider;
use struo_core::{ResourceLimits, SandboxMode};
use struo_frontend::analysis::AnalysisOptions;
use struo_frontend::GraphTarget;

pub enum DefinitionScope<'a> {
    All,
    Explicit(&'a str),
    Default,
}

pub fn validate_test_child_admission<'a>(
    workspace: &'a Path,
    cache: &'a CacheProvider,
    mut resolved: super::ResolvedConfiguration,
    sandbox: SandboxMode,
    limits: ResourceLimits,
    portable: bool,
) -> futures::future::BoxFuture<'a, Result<()>> {
    Box::pin(async move {
        if portable {
            let (_, loading) = resolved.load_graph_recorded(workspace)?;
            resolved.loading = loading;
        }
        let (graph, loading) = resolved.load_graph_recorded(workspace)?;
        let mut local = resolved.clone();
        local.loading = loading;
        let _session = super::analysis::BuildSession::new_with_options_with_configuration(
            workspace,
            cache,
            graph,
            AnalysisOptions::default(),
            sandbox,
            &local,
        )
        .await?
        .with_resource_limits(limits);
        Ok(())
    })
}

pub fn resolve_definitions<'a>(
    workspace: &'a Path,
    cache: &'a CacheProvider,
    graph: Vec<GraphTarget>,
    sandbox: SandboxMode,
    limits: ResourceLimits,
    resolved: &'a super::ResolvedConfiguration,
    scope: DefinitionScope<'a>,
) -> futures::future::BoxFuture<
    'a,
    Result<(
        Vec<GraphTarget>,
        struo_session::discovery_handoff::DiscoveryHandoff,
    )>,
> {
    Box::pin(async move {
        if !graph.iter().any(|target| target.deferred.is_some()) {
            return Ok((graph, resolved.discovery.clone()));
        }
        let session = super::analysis::BuildSession::new_with_options_with_configuration(
            workspace,
            cache,
            graph,
            AnalysisOptions::default(),
            sandbox,
            resolved,
        )
        .await?
        .with_resource_limits(limits);
        let graph = session.resolve_definitions(scope).await?;
        let handoff = session.discovery_handoff()?;
        Ok((graph, handoff))
    })
}
