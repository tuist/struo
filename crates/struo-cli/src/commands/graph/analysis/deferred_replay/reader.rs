use std::io::{BufReader, Read};
use std::path::Path;

use struo_frontend::analysis::{AnalysisEngine, CommandPolicy, Observation, UnchangedWorkspace};
use struo_frontend::GraphTarget;

use super::{key, Snapshot, MAX_BYTES, MEMORY_BYTES, SCHEMA};

pub(crate) fn replay(
    engine: &AnalysisEngine,
    workspace: &Path,
    seed: Vec<GraphTarget>,
) -> Vec<GraphTarget> {
    settled(engine, workspace, &seed).unwrap_or(seed)
}

/// The graph `seed` settled into the last time every promise in it was
/// resolved, when everything that resolution observed still holds. Checking
/// the observations against `engine` also records them there, so what a
/// session then reports having observed includes what the resolution read.
pub(in crate::commands::graph::analysis) fn settled(
    engine: &AnalysisEngine,
    workspace: &Path,
    seed: &[GraphTarget],
) -> Option<Vec<GraphTarget>> {
    if !seed.iter().any(|target| target.deferred.is_some()) {
        return None;
    }
    {
        let resources = struo_frontend::analysis::analysis_resource_pool();
        let _permit = resources.try_reserve_memory(MEMORY_BYTES)?;
        let file = std::fs::File::open(workspace.join(".struo/deferred-graph.json")).ok()?;
        if file.metadata().ok()?.len() > MAX_BYTES {
            return None;
        }
        let snapshot: Snapshot =
            serde_json::from_reader(BufReader::new(file.take(MAX_BYTES + 1))).ok()?;
        if snapshot.schema != SCHEMA
            || snapshot.key != key(engine, workspace, seed)?
            || snapshot
                .graph
                .iter()
                .any(|target| target.deferred.is_some())
        {
            return None;
        }
        snapshot.loading.as_ref()?.validate_current().ok()?;
        for operation in &snapshot.evidence.extractions {
            let struo_frontend::analysis::DeclaredActionOperation::ExtractArchive {
                source,
                destination,
                format,
                strip_components,
            } = operation
            else {
                return None;
            };
            struo_core::Action::ExtractArchive {
                source: struo_core::WorkspacePath::try_from(source.as_str()).ok()?,
                destination: struo_core::WorkspacePath::try_from(destination.as_str()).ok()?,
                format: *format,
                strip_components: *strip_components,
                input_digest: None,
            }
            .validate_workspace_paths(workspace)
            .ok()?;
        }
        for (path, expected) in &snapshot.evidence.sources {
            if struo_core::digest_source_path(workspace, path).ok()? != *expected {
                return None;
            }
        }
        for observations in std::iter::once(snapshot.evidence.resolution.as_ref()?)
            .chain(&snapshot.evidence.observations)
        {
            if observations
                .entries()
                .iter()
                .any(|entry| matches!(entry, Observation::Command { .. }))
            {
                return None;
            }
            if !engine.observations_hold(
                workspace,
                observations,
                CommandPolicy::TrustDeclaredInputs,
                &UnchangedWorkspace::Unknown,
            ) {
                return None;
            }
        }
        if !engine.validate_graph(workspace, &snapshot.graph).is_empty() {
            return None;
        }
        Some(snapshot.graph)
    }
}
