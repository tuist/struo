use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_frontend::analysis::{
    AnalysisEngine, AnalysisOptions, CommandPolicy, UnchangedWorkspace,
};
use struo_frontend::{GraphTarget, ResolutionRecord};

use super::ResolvedConfiguration;
use struo_session::discovery_handoff::DiscoveryHandoff;

#[derive(Debug)]
pub struct LoadedSelection {
    key: Digest,
    reusable: bool,
    pub(crate) graph: Vec<GraphTarget>,
    pub(crate) record: ResolutionRecord,
    pub(crate) native_seeds: BTreeSet<String>,
    pub(crate) analyzer: AnalysisEngine,
    pub(crate) memory: DiscoveryHandoff,
}

impl ResolvedConfiguration {
    fn selection_key(&self, workspace: &Path) -> Result<Digest> {
        Ok(Digest::of_bytes(&serde_json::to_vec(&(
            workspace,
            &self.configuration,
            &self.path_suffix,
            &self.native_targets,
            &self.native_deferred_targets,
            &self.execution,
            &self.event,
        ))?))
    }

    pub fn prepare_build_selection(
        &mut self,
        workspace: &Path,
        sandbox: struo_core::SandboxMode,
    ) -> Result<()> {
        if self.discovery.is_present() {
            return Ok(());
        }
        let mut loading = self.loading.clone();
        loading.validate_current()?;
        let (targets, native_seeds) = match &self.native_targets {
            Some(targets) => (
                targets.clone(),
                targets.iter().map(struo_frontend::Target::id).collect(),
            ),
            None => struo_frontend::load_workspace_with_native_seeds(
                workspace,
                &self.configuration,
                &mut loading,
            )?,
        };
        let local_state = self.local_execution_state(workspace, sandbox)?;
        let kinds = targets.iter().map(|target| target.kind.clone()).collect();
        let analyzer = AnalysisEngine::for_target_kinds_recorded(
            workspace,
            AnalysisOptions {
                execution: self.execution.clone(),
                event: self.event.clone(),
                local_execution_state: local_state.into(),
                ..Default::default()
            },
            &kinds,
            loading.clone(),
        )?
        .with_configuration(self.configuration.clone(), self.path_suffix.clone())
        .with_loading_inputs(Some(loading));
        let (graph, record) = analyzer.load_graph_workspace_from_seeds_recorded(
            workspace,
            targets,
            self.native_deferred_targets.clone(),
        )?;
        let reusable = record.observations.is_complete()
            && analyzer
                .clone()
                .with_tool_paths(BTreeMap::new())
                .validate_observations(
                    workspace,
                    &record.observations,
                    CommandPolicy::TrustDeclaredInputs,
                    &UnchangedWorkspace::Unknown,
                )
                .is_ok();
        let memory = DiscoveryHandoff::capture_with(|writer| {
            Ok(serde_json::to_writer(
                writer,
                &(graph, record, native_seeds),
            )?)
        })?;
        let (graph, record, native_seeds) =
            memory.restore()?.context("missing selection snapshot")?;
        self.selection = Some(Arc::new(LoadedSelection {
            key: self.selection_key(workspace)?,
            reusable,
            graph,
            record,
            native_seeds,
            analyzer,
            memory,
        }));
        Ok(())
    }

    pub fn finish_build_selection(&mut self) {
        if self
            .selection
            .as_ref()
            .is_some_and(|selection| !selection.reusable)
        {
            self.selection = None;
        }
    }

    pub(crate) fn reusable_build_selection(
        &self,
        workspace: &Path,
    ) -> Result<Option<&LoadedSelection>> {
        if self
            .selection
            .as_ref()
            .is_some_and(|selection| !selection.reusable)
        {
            return Ok(None);
        }
        self.selected_graph(workspace)
    }

    pub(crate) fn selected_graph(&self, workspace: &Path) -> Result<Option<&LoadedSelection>> {
        let Some(selection) = &self.selection else {
            return Ok(None);
        };
        if self.discovery.is_present() || selection.key != self.selection_key(workspace)? {
            return Ok(None);
        }
        selection
            .record
            .loading
            .as_ref()
            .context("missing selection loading evidence")?
            .validate_current()?;
        // Resolvers can invalidate their own observations by preparing discovery state.
        // Such evidence is valid only for immediate selection, never execution.
        if !selection.reusable {
            return Ok(Some(selection));
        }
        // Recheck live host state without the resolver's filesystem/env memo;
        // command answers remain invocation-local and their programs must match.
        selection
            .analyzer
            .clone()
            .with_tool_paths(BTreeMap::new())
            .validate_observations(
                workspace,
                &selection.record.observations,
                CommandPolicy::TrustDeclaredInputs,
                &UnchangedWorkspace::Unknown,
            )
            .map_err(|stale| anyhow::anyhow!("selection no longer describes the host: {stale}"))?;
        Ok(Some(selection))
    }
}
