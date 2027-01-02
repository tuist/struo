use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_frontend::analysis::{DeclaredAction, DeclaredActionOperation, SharedProvider};
use tokio::sync::{mpsc, watch};

use super::{AvailableInput, BuildOutcome};

mod output_index;
use output_index::OutputIndex;

/// The first output a running target made ready for its dependents.
pub(super) struct EarlyTarget {
    pub target_id: String,
    pub provider: SharedProvider,
    pub path: String,
    pub input: AvailableInput,
}

struct Target {
    unannounced: Option<SharedProvider>,
    outputs: BTreeMap<Arc<str>, watch::Sender<Option<AvailableInput>>>,
    completed_outputs: HashSet<String>,
    /// Outputs whose command has ended.
    settled: HashSet<String>,
    complete: bool,
}

struct OutputLocation {
    owner: Arc<str>,
    path: Arc<str>,
}

#[derive(Default)]
struct Registry {
    targets: HashMap<Arc<str>, Target>,
    outputs: OutputIndex<OutputLocation>,
}

impl Registry {
    fn has_foreign_outputs(&self, owner: &str) -> bool {
        !self.outputs.is_empty() && (self.targets.len() > 1 || !self.targets.contains_key(owner))
    }

    fn insert_target(&mut self, id: &str, target: Target) {
        if let Some(previous) = self.targets.get(id) {
            for path in previous.outputs.keys() {
                self.outputs.remove(Path::new(path.as_ref()), |output| {
                    output.owner.as_ref() == id
                });
            }
        }
        let owner = Arc::<str>::from(id);
        for path in target.outputs.keys() {
            self.outputs.insert(
                Path::new(path.as_ref()),
                OutputLocation {
                    owner: Arc::clone(&owner),
                    path: Arc::clone(path),
                },
            );
        }
        self.targets.insert(owner, target);
    }

    fn subscribe(
        &self,
        owner: &str,
        paths: HashSet<&str>,
    ) -> BTreeMap<Arc<str>, watch::Receiver<Option<AvailableInput>>> {
        let mut waiting = BTreeMap::new();
        for path in paths {
            for output in self.outputs.overlapping(Path::new(path)) {
                if output.owner.as_ref() != owner {
                    waiting.entry(Arc::clone(&output.path)).or_insert_with(|| {
                        self.targets[&output.owner].outputs[&output.path].subscribe()
                    });
                }
            }
        }
        waiting
    }
}

pub(super) struct Pipeline {
    registry: Mutex<Registry>,
    events: mpsc::Sender<EarlyTarget>,
    completed_producers: Mutex<HashSet<String>>,
}

impl Pipeline {
    pub fn new(
        capacity: usize,
        completed_producers: HashSet<String>,
    ) -> (Self, mpsc::Receiver<EarlyTarget>) {
        let (events, receiver) = mpsc::channel(capacity.max(1));
        (
            Self {
                registry: Mutex::default(),
                events,
                completed_producers: Mutex::new(completed_producers),
            },
            receiver,
        )
    }

    pub fn register(
        &self,
        id: &str,
        provider: SharedProvider,
        actions: &[DeclaredAction],
        workspace_local: bool,
    ) -> Result<()> {
        let completion_paths = provider
            .get("action_completion_outputs")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect::<HashSet<_>>();
        if !workspace_local
            && completion_paths.is_empty()
            && !actions
                .iter()
                .any(|action| !action.ready_outputs.is_empty())
        {
            return Ok(());
        }
        if provider.materialize_before_dependent_analysis() {
            anyhow::ensure!(
                !actions
                    .iter()
                    .any(|action| !action.ready_outputs.is_empty()),
                "ready outputs cannot be published before required target materialization"
            );
            return Ok(());
        }
        let deferred = actions.iter().any(|action| {
            matches!(
                action.operation,
                Some(struo_frontend::analysis::DeclaredActionOperation::ExpandActions { .. })
            )
        });
        if deferred && (workspace_local || !completion_paths.is_empty()) {
            return Ok(());
        }
        anyhow::ensure!(
            !deferred,
            "ready-output producers cannot contain deferred action expansion"
        );
        for (index, action) in actions.iter().enumerate().filter(|_| !workspace_local) {
            for ready in &action.ready_outputs {
                anyhow::ensure!(
                    !action.intermediate && action.operation.is_none(),
                    "ready outputs require a non-intermediate command action"
                );
                for (other_index, other) in actions.iter().enumerate() {
                    for path in action_writes(other) {
                        if other_index == index
                            && (path == &ready.path || other.clean_paths.contains(path))
                        {
                            continue;
                        }
                        let path = std::path::Path::new(path);
                        let ready_path = std::path::Path::new(&ready.path);
                        anyhow::ensure!(
                            !path.starts_with(ready_path) && !ready_path.starts_with(path),
                            "ready output `{}` overlaps another action write",
                            ready.path
                        );
                    }
                }
            }
        }
        let completed_outputs = if self.completed_producers.lock().unwrap().contains(id) {
            completion_outputs(actions, workspace_local, &completion_paths)
        } else {
            HashSet::new()
        };
        let outputs = actions
            .iter()
            .flat_map(|action| &action.outputs)
            .map(|path| (Arc::<str>::from(path.as_str()), watch::channel(None).0))
            .collect();
        self.registry.lock().unwrap().insert_target(
            id,
            Target {
                unannounced: Some(provider),
                outputs,
                completed_outputs,
                settled: HashSet::new(),
                complete: false,
            },
        );
        Ok(())
    }

    /// Lets targets a deferred expansion adds release their completed outputs
    /// to ready dependents before capture, as the initial producers do.
    pub fn add_completed_producers(&self, ids: impl IntoIterator<Item = String>) {
        self.completed_producers.lock().unwrap().extend(ids);
    }

    pub fn can_publish_completed(&self, id: &str, path: &str) -> bool {
        self.registry
            .lock()
            .unwrap()
            .targets
            .get(id)
            .is_some_and(|target| target.completed_outputs.contains(path))
    }

    pub async fn ready(&self, id: &str, path: &str, digest: Digest) -> Result<()> {
        self.publish(
            id,
            path,
            AvailableInput {
                blob_digest: digest,
                same_target: false,
                materialized: true,
            },
        )
        .await
    }

    pub async fn action_complete(
        &self,
        id: &str,
        outputs: &BTreeMap<String, Digest>,
        materialized: bool,
    ) -> Result<()> {
        if let Some(target) = self.registry.lock().unwrap().targets.get_mut(id) {
            target.settled.extend(outputs.keys().cloned());
        }
        for (path, digest) in outputs {
            if self.can_publish_completed(id, path) {
                self.publish(
                    id,
                    path,
                    AvailableInput {
                        blob_digest: *digest,
                        same_target: false,
                        materialized,
                    },
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn publish(&self, id: &str, path: &str, input: AvailableInput) -> Result<()> {
        let event = {
            let mut registry = self.registry.lock().unwrap();
            let target = registry
                .targets
                .get_mut(id)
                .context("missing early-output producer")?;
            let output = target.outputs.get(path).context("unknown early output")?;
            if let Some(early) = *output.borrow() {
                anyhow::ensure!(
                    early.blob_digest == input.blob_digest,
                    "early output `{path}` changed after readiness"
                );
            }
            output.send_replace(Some(input));
            target.unannounced.take().map(|provider| EarlyTarget {
                target_id: id.to_string(),
                provider,
                path: path.to_string(),
                input,
            })
        };
        if let Some(event) = event {
            self.events
                .send(event)
                .await
                .context("graph scheduler stopped")?;
        }
        Ok(())
    }

    pub async fn inputs<'a>(
        &self,
        owner: &str,
        paths: impl Iterator<Item = &'a str>,
    ) -> Result<BTreeMap<String, AvailableInput>> {
        if !self.registry.lock().unwrap().has_foreign_outputs(owner) {
            return Ok(BTreeMap::new());
        }
        let unique_paths = paths.collect();
        let waiting = self.registry.lock().unwrap().subscribe(owner, unique_paths);
        let mut inputs = BTreeMap::new();
        for (path, mut state) in waiting {
            loop {
                if let Some(input) = *state.borrow_and_update() {
                    inputs.insert(path.to_string(), input);
                    break;
                }
                state
                    .changed()
                    .await
                    .context("output producer disappeared")?;
            }
        }
        Ok(inputs)
    }

    /// Whether another target's command made `path` available and still runs.
    pub fn is_early(&self, reader: &str, path: &str) -> bool {
        let registry = self.registry.lock().unwrap();
        let early = registry.outputs.overlapping(Path::new(path)).any(|output| {
            let target = &registry.targets[&output.owner];
            output.path.as_ref() == path
                && output.owner.as_ref() != reader
                && !target.complete
                && !target.settled.contains(path)
        });
        early
    }

    pub fn validate(&self, id: &str, outputs: &BTreeMap<String, Digest>) -> Result<()> {
        let registry = self.registry.lock().unwrap();
        if let Some(target) = registry.targets.get(id) {
            for (path, state) in &target.outputs {
                if let Some(early) = *state.borrow() {
                    if let Some(digest) = outputs.get(path.as_ref()) {
                        anyhow::ensure!(
                            early.blob_digest == *digest,
                            "early output `{path}` changed after readiness"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    pub fn complete(&self, id: &str, outcome: &BuildOutcome, restored: bool) -> Result<()> {
        self.validate(id, &outcome.result.outputs)?;
        let mut registry = self.registry.lock().unwrap();
        if let Some(target) = registry.targets.get_mut(id) {
            target.unannounced = None;
            target.complete = true;
            for (path, state) in &target.outputs {
                anyhow::ensure!(
                    state.borrow().is_none() || outcome.result.outputs.contains_key(path.as_ref()),
                    "ready output `{path}` missing at target completion"
                );
                let input = outcome
                    .available_inputs
                    .get(path.as_ref())
                    .copied()
                    .or_else(|| {
                        outcome
                            .input_layer
                            .as_ref()
                            .and_then(|layer| layer.lookup(path.as_ref()))
                    });
                if let Some(mut input) = input {
                    input.same_target = false;
                    if restored && outcome.outputs.iter().any(|output| output == path.as_ref()) {
                        input.materialized = true;
                    }
                    state.send_replace(Some(input));
                }
            }
        }
        Ok(())
    }
}

fn action_writes(action: &DeclaredAction) -> impl Iterator<Item = &String> {
    action
        .outputs
        .iter()
        .chain(&action.clean_paths)
        .chain(action.stdout.iter())
        .chain(action.stderr.iter())
        .chain(action.arg_files.iter().map(|file| &file.path))
}

fn completion_outputs(
    actions: &[DeclaredAction],
    workspace_local: bool,
    completion_paths: &HashSet<&str>,
) -> HashSet<String> {
    actions
        .iter()
        .enumerate()
        .filter(|(_, action)| {
            !action.intermediate
                && matches!(
                    action.operation,
                    None | Some(DeclaredActionOperation::WriteFile { .. })
                )
        })
        .flat_map(|(index, action)| {
            action.outputs.iter().filter(move |output| {
                let selected = completion_paths.contains(output.as_str())
                    || (workspace_local && action.operation.is_none());
                if !selected {
                    return false;
                }
                let output = std::path::Path::new(output);
                !actions.iter().enumerate().any(|(other_index, other)| {
                    other_index != index
                        && action_writes(other).any(|path| {
                            let path = std::path::Path::new(path);
                            path.starts_with(output) || output.starts_with(path)
                        })
                })
            })
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(paths: &[&str]) -> Target {
        Target {
            unannounced: Some(serde_json::Value::Null.into()),
            outputs: paths
                .iter()
                .map(|&path| (Arc::from(path), watch::channel(None).0))
                .collect(),
            completed_outputs: HashSet::new(),
            settled: HashSet::new(),
            complete: false,
        }
    }

    #[tokio::test]
    async fn an_output_is_early_for_other_targets_until_its_command_ends() {
        let (pipeline, _events) = Pipeline::new(1, HashSet::new());
        pipeline
            .registry
            .lock()
            .unwrap()
            .insert_target("producer", target(&["out/meta", "out/lib"]));
        assert!(pipeline.is_early("reader", "out/meta"));
        assert!(!pipeline.is_early("producer", "out/meta"));
        assert!(!pipeline.is_early("reader", "out"));

        let ended = BTreeMap::from([("out/meta".to_owned(), Digest::of_bytes(b"meta"))]);
        pipeline
            .action_complete("producer", &ended, true)
            .await
            .unwrap();
        assert!(!pipeline.is_early("reader", "out/meta"));
        assert!(pipeline.is_early("reader", "out/lib"));
    }

    #[test]
    fn subscriptions_exclude_the_owner_and_follow_replaced_targets() {
        let mut registry = Registry::default();
        registry.insert_target("consumer", target(&["out/owned", "out/shared"]));
        registry.insert_target("producer", target(&["out/old", "out/shared"]));

        let paths = HashSet::from(["out", "out/./shared"]);
        let waiting = registry.subscribe("consumer", paths.clone());
        assert_eq!(
            waiting.keys().map(AsRef::as_ref).collect::<Vec<&str>>(),
            ["out/old", "out/shared"],
        );

        registry.insert_target("producer", target(&["out/new"]));
        assert!(waiting["out/shared"].has_changed().is_err());
        let waiting = registry.subscribe("consumer", paths);
        assert_eq!(
            waiting.keys().map(AsRef::as_ref).collect::<Vec<&str>>(),
            ["out/new"],
        );
    }
}
