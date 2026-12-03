use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use struo_cas::Digest;
use struo_frontend::analysis::{
    AnalysisEngine, AnalysisObservations, DeclaredAction, DeclaredActionOperation,
};
use struo_frontend::GraphTarget;

use super::{analysis_memo::AnalysisMemo, BuildOutcome};

mod reader;
pub(crate) use reader::replay;
pub(super) use reader::settled;

const SCHEMA: &str = "struo.deferred-graph.v3";
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MEMORY_BYTES: u64 = MAX_BYTES * 8;

#[derive(Default)]
pub(super) struct ReplayState {
    key: String,
    loading: Mutex<Option<struo_frontend::LoadingInputs>>,
    observations: Mutex<HashMap<String, AnalysisObservations>>,
    extractions: Mutex<HashMap<String, Vec<DeclaredActionOperation>>>,
    evidence: Mutex<Option<Evidence>>,
}

#[derive(Default, Deserialize, Serialize)]
struct Evidence {
    #[serde(default)]
    resolution: Option<AnalysisObservations>,
    sources: BTreeMap<String, Digest>,
    observations: Vec<AnalysisObservations>,
    producers: HashSet<String>,
    extractions: Vec<DeclaredActionOperation>,
}

#[derive(Deserialize, Serialize)]
struct Snapshot {
    schema: String,
    key: String,
    #[serde(default)]
    loading: Option<struo_frontend::LoadingInputs>,
    graph: Vec<GraphTarget>,
    evidence: Evidence,
}

fn key(engine: &AnalysisEngine, workspace: &Path, graph: &[GraphTarget]) -> Option<String> {
    let memo = AnalysisMemo::open(workspace, engine.transitive_sets());
    let mut graph = graph.iter().collect::<Vec<_>>();
    graph.sort_by(|a, b| a.label.id.cmp(&b.label.id));
    let first = engine.analysis_key(
        graph.first()?,
        workspace,
        &[],
        &BTreeMap::new(),
        "deferred-replay.v1",
        memo.executable_identity()?,
    )?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(first.as_bytes());
    serde_json::to_writer(&mut hasher, &graph).ok()?;
    Some(hasher.finalize().to_hex().to_string())
}

impl ReplayState {
    pub(super) fn new(
        engine: &AnalysisEngine,
        workspace: &Path,
        graph: &[GraphTarget],
    ) -> Option<Arc<Self>> {
        graph
            .iter()
            .any(|target| target.deferred.is_some())
            .then_some(())?;
        Some(Arc::new(Self {
            key: key(engine, workspace, graph)?,
            loading: Mutex::default(),
            observations: Mutex::default(),
            extractions: Mutex::default(),
            evidence: Mutex::new(Some(Evidence::default())),
        }))
    }

    pub(super) fn record_loading(&self, loading: &struo_frontend::LoadingInputs) {
        *self.loading.lock().expect("definition loading lock") = Some(loading.clone());
    }

    pub(super) fn record_resolution(&self, observations: &AnalysisObservations) {
        if let Some(evidence) = self
            .evidence
            .lock()
            .expect("definition evidence lock")
            .as_mut()
        {
            evidence.resolution = Some(observations.clone());
        }
    }

    pub(super) fn observe(
        &self,
        id: &str,
        observations: &AnalysisObservations,
        actions: &[DeclaredAction],
    ) {
        if actions.iter().any(|action| {
            action.inherit_parent_env
                || matches!(
                    action.operation,
                    Some(DeclaredActionOperation::ExpandActions { .. })
                )
        }) {
            *self.evidence.lock().expect("definition evidence lock") = None;
        }
        self.extractions
            .lock()
            .expect("definition extractions lock")
            .insert(
                id.to_owned(),
                actions
                    .iter()
                    .filter_map(|action| match &action.operation {
                        Some(operation @ DeclaredActionOperation::ExtractArchive { .. }) => {
                            Some(operation.clone())
                        }
                        _ => None,
                    })
                    .collect(),
            );
        self.observations
            .lock()
            .expect("definition observations lock")
            .insert(id.to_owned(), observations.clone());
    }

    pub(super) fn expanded(
        &self,
        producers: &[String],
        observations: AnalysisObservations,
        targets: &HashMap<String, Arc<GraphTarget>>,
        outcomes: &HashMap<String, BuildOutcome>,
    ) {
        let mut evidence = self.evidence.lock().expect("definition evidence lock");
        let Some(record) = evidence.as_mut() else {
            return;
        };
        let observed = self
            .observations
            .lock()
            .expect("definition observations lock");
        let extractions = self
            .extractions
            .lock()
            .expect("definition extractions lock");
        let mut pending = producers.to_vec();
        record.observations.push(observations);
        while let Some(id) = pending.pop() {
            if !record.producers.insert(id.clone()) {
                continue;
            }
            let Some((producer, outcome, observations)) = targets
                .get(&id)
                .zip(outcomes.get(&id))
                .zip(observed.get(&id))
                .map(|((a, b), c)| (a, b, c))
            else {
                *evidence = None;
                return;
            };
            let Some(sources) = outcome.source_digests.as_ref().filter(|_| {
                !super::has_uncached_actions(outcome.cache_state, &outcome.per_action_outcomes)
            }) else {
                *evidence = None;
                return;
            };
            for (path, digest) in sources {
                if record
                    .sources
                    .insert(path.clone(), *digest)
                    .is_some_and(|old| old != *digest)
                {
                    *evidence = None;
                    return;
                }
            }
            record.observations.push(observations.clone());
            record
                .extractions
                .extend(extractions.get(&id).into_iter().flatten().cloned());
            pending.extend(producer.dependency_ids().cloned());
        }
    }

    pub(super) fn store(&self, workspace: &Path, targets: &HashMap<String, Arc<GraphTarget>>) {
        #[derive(Serialize)]
        struct SnapshotRef<'a> {
            schema: &'static str,
            key: &'a str,
            loading: &'a struo_frontend::LoadingInputs,
            graph: Vec<&'a GraphTarget>,
            evidence: &'a Evidence,
        }

        if targets.values().any(|target| target.deferred.is_some()) {
            return;
        }
        let resources = struo_frontend::analysis::analysis_resource_pool();
        let Some(_permit) = resources.try_reserve_memory(MEMORY_BYTES) else {
            return;
        };
        let loading = self.loading.lock().expect("definition loading lock");
        let Some(loading) = loading.as_ref() else {
            return;
        };
        if loading.validate_current().is_err() {
            return;
        }
        let evidence = self.evidence.lock().expect("definition evidence lock");
        let Some(evidence) = evidence.as_ref() else {
            return;
        };
        if evidence.resolution.is_none() {
            return;
        }
        let mut graph = targets.values().map(Arc::as_ref).collect::<Vec<_>>();
        graph.sort_by(|a, b| a.label.id.cmp(&b.label.id));
        let record = SnapshotRef {
            schema: SCHEMA,
            key: &self.key,
            loading,
            graph,
            evidence,
        };
        let result = (|| -> anyhow::Result<()> {
            let directory = workspace.join(".struo");
            let temporary = super::cache_record::stage_json(&directory, &record)?;
            anyhow::ensure!(
                temporary.as_file().metadata()?.len() <= MAX_BYTES,
                "deferred graph replay exceeds size limit"
            );
            temporary.persist(directory.join("deferred-graph.json"))?;
            Ok(())
        })();
        if let Err(error) = result {
            tracing::debug!(%error, "could not persist deferred graph replay");
        }
    }
}
