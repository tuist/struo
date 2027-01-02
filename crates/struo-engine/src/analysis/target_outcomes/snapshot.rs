use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use struo_cas::Digest;
use struo_frontend::analysis::{CommandPolicy, SharedProvider};
use struo_frontend::GraphTarget;
use struo_session::bus_events;

use super::super::cached_graph::{MAX_BYTES, MEMORY_BYTES};
use super::super::input_layers::{InputLayer, InputLayers};
use super::super::{report_reused_actions, AvailableInput, BuildContext, DependencyInputs};
use super::{hash_field, TargetOutcomes};

const FILE: &str = "root-inputs.v1";

#[derive(Deserialize, Serialize)]
struct Snapshot {
    order: Vec<String>,
    providers: Vec<SharedProvider>,
    roles: BTreeMap<String, Vec<SharedProvider>>,
    digests: Vec<(String, Digest)>,
    paths: Vec<(String, AvailableInput)>,
}

impl TargetOutcomes {
    // Bind the inputs to both the validated graph and every dependency's
    // content-addressed record. The root's own record changes on each edit.
    fn snapshot_key(
        &self,
        context: &BuildContext,
        graph: Digest,
        root: &GraphTarget,
        reachable: &HashSet<String>,
    ) -> Option<blake3::Hasher> {
        let mut hash = blake3::Hasher::new();
        hash.update(graph.as_bytes());
        let key = context.analyzer.analysis_key(
            root,
            &self.workspace,
            &[],
            &BTreeMap::new(),
            FILE,
            context.analysis_memo.executable_identity()?,
        )?;
        hash_field(&mut hash, key.as_bytes());
        if let Some(state) = context.producers.local_state() {
            hash_field(&mut hash, state.workspace_key().as_bytes());
        }
        let mut count = 0;
        for (id, name) in &self.stored {
            if id != &root.label.id && reachable.contains(id) {
                hash_field(&mut hash, id.as_bytes());
                hash_field(&mut hash, name.as_bytes());
                count += 1;
            }
        }
        (count + 1 == reachable.len()).then_some(hash)
    }

    pub(in crate::analysis) fn snapshot_dependencies(
        &self,
        context: &BuildContext,
        graph: Digest,
        root: &GraphTarget,
        reachable: &HashSet<String>,
        inputs: &DependencyInputs,
    ) -> Option<()> {
        let _permit = context.resources.try_reserve_memory(MEMORY_BYTES)?;
        let order = self.carried.lock().ok()?;
        if order.len() + 1 != reachable.len()
            || order
                .iter()
                .any(|id| id == &root.label.id || !reachable.contains(id))
            || order.iter().collect::<HashSet<_>>().len() != order.len()
        {
            return None;
        }
        let mut hash = self.snapshot_key(context, graph, root, reachable)?;
        let snapshot = Snapshot {
            order: order.clone(),
            providers: inputs.providers.clone(),
            roles: inputs.providers_by_role.clone(),
            digests: inputs.all_action_digests(),
            paths: inputs
                .input_layers
                .flatten_borrowed()
                .into_iter()
                .map(|(path, input)| (path.to_owned(), input))
                .collect(),
        };
        drop(order);
        let mut temp = super::super::cache_record::stage_json(&self.directory, &snapshot).ok()?;
        if temp.as_file().metadata().ok()?.len() + 32 > MAX_BYTES {
            return None;
        }
        let mut file = std::fs::File::open(temp.path()).ok()?;
        std::io::copy(&mut file, &mut hash).ok()?;
        temp.write_all(hash.finalize().as_bytes()).ok()?;
        temp.persist(self.directory.join(FILE)).ok()?;
        tracing::debug!(
            dependencies = reachable.len() - 1,
            "stored root dependency snapshot"
        );
        Some(())
    }

    pub(in crate::analysis) async fn restore_dependencies(
        &self,
        context: &BuildContext,
        graph: Digest,
        root: &str,
        targets: &HashMap<String, Arc<GraphTarget>>,
        reachable: &HashSet<String>,
    ) -> Option<DependencyInputs> {
        if !self.enabled
            || self.stored.is_empty()
            || !self.learned.lock().ok()?.is_empty()
            || context.producers.has_fingerprints()
        {
            return None;
        }
        context.changes.sources()?;
        context.changes.outputs()?;
        let file = std::fs::File::open(self.directory.join(FILE)).ok()?;
        let permit = context.resources.try_reserve_memory(MEMORY_BYTES)?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        let (payload, checksum) = bytes.split_at(bytes.len().checked_sub(32)?);
        let mut hash = self.snapshot_key(context, graph, targets.get(root)?, reachable)?;
        if hash.update(payload).finalize().as_bytes() != checksum {
            return None;
        }
        let snapshot: Snapshot = serde_json::from_slice(payload).ok()?;
        let results = self.validate_snapshot_dependencies(
            context,
            targets,
            &snapshot.order,
            &permit,
            MAX_BYTES - bytes.len() as u64,
        )?;
        let mut keys = Vec::new();
        let mut local_keys = Vec::new();
        for dep in results {
            let id = &snapshot.order[dep.index];
            if let Some(outputs) = &dep.workspace_local_outputs {
                context.producers.mark_private(id, outputs.iter());
                local_keys.extend(dep.cache_keys);
            } else {
                keys.extend(dep.cache_keys);
            }
            self.carry_forward(id);
            if let Some(bus) = &context.event_bus {
                let publish = !context.suppressed_target_lifecycle.contains(id);
                if publish {
                    bus_events::target_queued(bus, id);
                    bus_events::target_executing(bus, id);
                }
                report_reused_actions(bus, id, &dep.actions, bus_events::now_ms());
                if publish {
                    bus_events::target_completed(bus, id, 0, true, 0);
                }
            }
        }
        self.used
            .lock()
            .expect("used actions lock")
            .extend(keys.iter().chain(&local_keys).copied());
        drop(permit);
        if self.marks_use {
            context.cache.mark_actions_used(keys).await;
            context
                .cache
                .local_tier()
                .mark_actions_used(local_keys)
                .await;
        }
        tracing::debug!(
            dependencies = snapshot.order.len(),
            "reused root dependency snapshot"
        );
        Some(DependencyInputs {
            providers: snapshot.providers,
            providers_by_role: snapshot.roles,
            action_digests: snapshot.digests,
            definition_action_digests: None,
            input_layers: InputLayers::new(vec![InputLayer::above(
                &InputLayers::default(),
                snapshot.paths,
            )]),
            early_dependencies: false,
        })
    }

    fn validate_snapshot_dependencies(
        &self,
        context: &BuildContext,
        targets: &HashMap<String, Arc<GraphTarget>>,
        order: &[String],
        permit: &struo_core::ResourcePermit,
        budget: u64,
    ) -> Option<Vec<ValidatedDependency>> {
        let remaining = AtomicU64::new(budget);
        let permits = std::iter::from_fn(|| permit.try_additional_default_without_eviction())
            .take(order.len().min(context.resources.max_parallel_actions()))
            .collect::<Vec<_>>();
        if permits.is_empty() {
            return None;
        }
        let workers = permits.len();
        let mut results = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for (offset, worker) in permits.into_iter().enumerate() {
                let jobs = order.iter().enumerate().skip(offset).step_by(workers);
                let remaining = &remaining;
                handles.push(
                    std::thread::Builder::new()
                        .spawn_scoped(scope, move || {
                            let _worker = worker;
                            jobs.map(|(index, id)| {
                                self.validate_snapshot_dependency(
                                    index, context, targets, id, remaining,
                                )
                            })
                            .collect::<Option<Vec<_>>>()
                        })
                        .ok()?,
                );
            }
            let mut results = Vec::with_capacity(order.len());
            for handle in handles {
                results.extend(handle.join().ok()??);
            }
            Some(results)
        })?;
        results.sort_unstable_by_key(|dep| dep.index);
        Some(results)
    }

    fn validate_snapshot_dependency(
        &self,
        index: usize,
        context: &BuildContext,
        targets: &HashMap<String, Arc<GraphTarget>>,
        id: &str,
        remaining: &AtomicU64,
    ) -> Option<ValidatedDependency> {
        let name = self.stored.get(id)?;
        let file = std::fs::File::open(self.record_path(name)).ok()?;
        let len = file.metadata().ok()?.len();
        remaining
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(len))
            .ok()?;
        let mut raw = Vec::with_capacity(usize::try_from(len).ok()?);
        file.take(len + 1).read_to_end(&mut raw).ok()?;
        if raw.len() as u64 != len || Digest::of_bytes(&raw).to_hex() != *name {
            return None;
        }
        let record = self.validate_record(
            targets.get(id)?,
            self.decode_record(&raw)?,
            &context.changes,
            Some(&context.source_digest_cache),
            context.producers.may_start_over(),
        )?;
        if record.result.exit_code != 0
            || !record.intermediate_outputs.is_empty()
            || record.provider.materialize_before_dependent_analysis()
            || !context.analyzer.observations_hold(
                &self.workspace,
                &record.observations,
                CommandPolicy::Rerun,
                &context.unchanged,
            )
        {
            return None;
        }
        Some(ValidatedDependency {
            index,
            workspace_local_outputs: record
                .workspace_local
                .then(|| record.result.outputs.into_keys().collect()),
            cache_keys: record.cache_keys,
            actions: record.per_action_outcomes,
        })
    }
}

struct ValidatedDependency {
    index: usize,
    /// Outputs of a result that must stay out of shared caches, which whatever
    /// reads them inherits.
    workspace_local_outputs: Option<Vec<String>>,
    cache_keys: Vec<Digest>,
    actions: Vec<super::super::PerActionOutcome>,
}
