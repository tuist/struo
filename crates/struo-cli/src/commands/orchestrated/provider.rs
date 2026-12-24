//! The provider `use_infrastructure(orchestrator = ...)` selects.

use std::path::Path;

use anyhow::{bail, Context, Result};
use futures::future::BoxFuture;
use struo_cas::CacheProvider;
use struo_core::{Orchestrator, TuistOrchestrator, TuistOrchestratorSpec, Xdg};
use struo_frontend::InfrastructureProviderConfig;

use super::Orchestrators;

/// Find the configured provider. Each provider that can supply orchestrators has one
/// arm here and an implementation of [`Orchestrators`].
pub(crate) fn provider(workspace: &Path, xdg: &Xdg) -> Result<Box<dyn Orchestrators>> {
    let config = struo_frontend::load_infrastructure_config(workspace)?;
    let binding = config.orchestrator.as_ref().context(
        "no provider supplies sandboxes for an orchestrator; add `use_infrastructure(orchestrator = {\"provider\": \"<name>\"})` to struo.star",
    )?;
    let name = &binding.name;
    let provider = config.providers.get(name).with_context(|| {
        format!("`use_infrastructure(orchestrator = ...)` names `{name}`, which no `infrastructure(...)` declares")
    })?;
    match provider {
        InfrastructureProviderConfig::Tuist(_) => {
            let properties = serde_json::to_value(&binding.properties)?;
            Ok(Box::new(Tuist {
                session: crate::cache_provider::resolve(workspace, xdg)?,
                spec: serde_json::from_value(properties)
                    .context("reading the `properties` of `use_infrastructure(orchestrator = ...)`")?,
            }))
        }
        _ => bail!(
            "infrastructure `{name}` cannot supply sandboxes for an orchestrator; `kind = \"tuist\"` can"
        ),
    }
}

struct Tuist {
    session: CacheProvider,
    spec: TuistOrchestratorSpec,
}

impl Orchestrators for Tuist {
    fn create(&self) -> BoxFuture<'_, Result<Box<dyn Orchestrator>>> {
        Box::pin(async {
            let orchestrator = TuistOrchestrator::create(&self.session, &self.spec).await?;
            Ok(Box::new(orchestrator) as Box<dyn Orchestrator>)
        })
    }

    fn attach(&self, id: &str) -> Result<Box<dyn Orchestrator>> {
        Ok(Box::new(TuistOrchestrator::attach(&self.session, id)?))
    }
}
