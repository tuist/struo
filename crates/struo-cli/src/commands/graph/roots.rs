//! Building several roots in one session.
//!
//! A build without a target selects every buildable root of the workspace.
//! Loading the graph, expanding it, and looking up the closure the roots
//! share once per root repeats that work for each of them, so this builds
//! every root that still needs validation through one session and one
//! scheduler run. Receipts keep their per-root meaning: a root whose receipt
//! still holds is reported from it and stays out of the session.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use struo_cas::CacheProvider;
use struo_core::{EvidenceCacheState, ResourceLimits, RunEventBus, SandboxMode};

use super::capability::build_outcome_record;
use super::{
    analysis, build_receipt, bus_events, earliest_position, emit_capability_completion_sounds,
    ensure_capability, record_capability_run, run_target_capability, write_record, BuildReporters,
    BusOutputObserver, CapabilityRunRecord, InventoryProjection, ResolvedConfiguration,
    EVENT_BUS_CAPACITY,
};
use crate::cli::Output;
use crate::commands::change_tracker::{self, ChangePosition};

/// The earliest of several watcher positions, or `None` when there are none
/// or they came from different watcher instances and cannot be compared.
fn earliest_of<'a>(
    positions: impl IntoIterator<Item = &'a ChangePosition>,
) -> Option<&'a ChangePosition> {
    let mut earliest = None;
    for position in positions {
        earliest = Some(match earliest {
            None => position,
            Some(current) => earliest_position(Some(current), Some(position))?,
        });
    }
    earliest
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn build_roots(
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    roots: &[String],
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    resolved: &ResolvedConfiguration,
    graph_inventory: Option<&InventoryProjection>,
) -> Result<()> {
    let Some(run_id) = roots.first() else {
        return Ok(());
    };
    let bus = RunEventBus::new(EVENT_BUS_CAPACITY);
    let reporters = BuildReporters::start(&bus, workspace, output, run_id, resolved).await;
    let result = Box::pin(build_roots_on(
        &bus,
        workspace,
        cache,
        output,
        roots,
        sandbox,
        resource_limits,
        resolved,
        graph_inventory,
        reporters
            .live
            .supports(struo_core::DEPENDENCY_INVENTORY_FEATURE),
    ))
    .await;
    bus_events::run_completed(&bus, i32::from(result.is_err()));
    reporters.finish().await;
    let records = result?;
    if let Some(record) = records
        .iter()
        .find(|record| record.cache_state != EvidenceCacheState::Hit)
        .or(records.last())
    {
        emit_capability_completion_sounds(record);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn build_roots_on(
    bus: &RunEventBus,
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    roots: &[String],
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    resolved: &ResolvedConfiguration,
    graph_inventory: Option<&InventoryProjection>,
    report_dependencies: bool,
) -> Result<Vec<CapabilityRunRecord>> {
    let started_at = Instant::now();
    let run_id = &roots[0];
    let xdg = struo_core::Xdg::from_env();
    let resources = crate::dispatch::resource_pool(&resource_limits).unwrap_or_else(|| {
        std::sync::Arc::new(struo_core::ResourcePool::new(resource_limits.clone()))
    });
    let stored_receipts = if graph_inventory.is_some() {
        roots.iter().map(|_| None).collect()
    } else {
        futures::future::join_all(roots.iter().map(|root| {
            build_receipt::read(workspace, root, sandbox, &resolved.path_suffix, &resources)
        }))
        .await
    };
    // One window covering every receipt and the workspace's recorded digests,
    // so one watcher round trip serves them all. A window wider than any of
    // them needs is only ever conservative.
    let digest_position =
        analysis::recorded_digest_position(workspace, resource_limits.memory_bytes);
    let prior_position = earliest_of(
        stored_receipts
            .iter()
            .flatten()
            .map(build_receipt::position)
            .chain(digest_position.as_ref()),
    );
    let initial_snapshot = change_tracker::snapshot(workspace, &xdg, &[], prior_position).await;
    let mut records = Vec::with_capacity(roots.len());
    for (root, receipt) in roots.iter().zip(stored_receipts) {
        let mut record = build_receipt::load(
            cache,
            workspace,
            root,
            sandbox,
            &resolved.path_suffix,
            initial_snapshot.as_ref(),
            receipt,
        )
        .await
        .filter(|record| {
            !report_dependencies
                || record
                    .dependency_inventory
                    .as_ref()
                    .is_some_and(|inventory| inventory.schema == 1)
        });
        if let Some(record) = &mut record {
            if report_dependencies {
                analysis::dependencies::report_record(bus, record).await;
            }
            // Receipt snapshots have already been sent; release their memory
            // before admitting actions for roots whose receipts missed.
            record.dependency_inventory = None;
        }
        if record.is_some() {
            if root != run_id {
                bus_events::target_queued(bus, root);
            }
            let duration_ms = u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
            bus_events::target_completed(bus, root, duration_ms, true, 0);
        }
        records.push(record);
    }
    let pending = roots
        .iter()
        .zip(&records)
        .filter(|(_, record)| record.is_none())
        .map(|(root, _)| root.clone())
        .collect::<Vec<_>>();
    if !pending.is_empty() {
        let changes = analysis::known_changes(initial_snapshot.as_ref(), digest_position.as_ref());
        let mut session = analysis::BuildSession::load_workspace_with_configuration_for_targets(
            workspace, cache, sandbox, resolved, &changes, &pending,
        )
        .await?
        .with_resource_pool(resources)
        .with_event_bus(bus.clone())
        .with_dependency_reporting(report_dependencies)
        .with_output_observer(BusOutputObserver::new(bus.clone(), run_id.clone()));
        session.with_known_changes(changes);
        let session = session;
        let mut built = Vec::with_capacity(pending.len());
        let outcomes = match session.build_roots(run_id, &pending).await {
            Ok(outcomes) => outcomes,
            Err(error) => {
                for root in &pending {
                    session.report_failed_dependencies(root).await;
                }
                return Err(error);
            }
        };
        for (target, outcome) in outcomes {
            let capability = ensure_capability(&target, "build")?;
            let (record, deferred) = if let Some(outcome) = outcome {
                build_outcome_record(&target, capability, outcome)
            } else {
                let record =
                    run_target_capability(workspace, cache, &target, "build", sandbox, &session)
                        .await?;
                (record, BTreeSet::new())
            };
            built.push((record, deferred));
        }
        for (record, _) in &mut built {
            session.report_dependencies(record).await;
            record_capability_run(workspace, record).await;
        }
        // Dependencies can perform mandatory uncached work even when a root's
        // own actions are cache hits. A receipt must never skip that work.
        if session.performed_uncached_work()
            || built
                .iter()
                .any(|(record, _)| record.cache_state == EvidenceCacheState::Bypass)
        {
            futures::future::join_all(
                pending.iter().map(|root| {
                    build_receipt::clear(workspace, root, sandbox, &resolved.path_suffix)
                }),
            )
            .await;
        } else {
            let outputs = built
                .iter()
                .flat_map(|(record, _)| record.outputs.iter().cloned())
                .collect::<Vec<_>>();
            let final_snapshot = change_tracker::position(
                workspace,
                &xdg,
                &outputs,
                initial_snapshot.as_ref().map(|snapshot| &snapshot.position),
            )
            .await;
            if let Some(final_snapshot) = final_snapshot {
                session.record_digest_position(Some(final_snapshot.position.clone()));
                session.record_resolution(Some(&final_snapshot.position));
                session.record_replay_position(initial_snapshot.as_ref(), &final_snapshot);
                session.record_target_outcomes(Some(&final_snapshot.position));
                if initial_snapshot.as_ref().is_some_and(|initial| {
                    initial.position.instance_id == final_snapshot.position.instance_id
                        && (initial.position.source_generation
                            == final_snapshot.position.source_generation
                            || session
                                .source_changes_match(final_snapshot.source_changes.as_deref()))
                }) {
                    // The session observed the union of what the roots read,
                    // so each receipt names at least what its root depends on.
                    let environment = session.observed_environment();
                    let host_paths = session.observed_host_paths();
                    let host_answers = session.receipt_host_observations();
                    let source_digests =
                        session.observed_source_digests(final_snapshot.source_changes.as_deref());
                    let actions = session.used_action_digests();
                    for (record, deferred) in &built {
                        let produced = session.recorded_output_digests(&record.outputs);
                        build_receipt::store_blocking(
                            workspace,
                            &record.target,
                            sandbox,
                            &resolved.path_suffix,
                            resolved.digest,
                            &final_snapshot,
                            build_receipt::Observations {
                                environment: &environment,
                                host_paths: &host_paths,
                                host_answers: host_answers.as_ref(),
                                source_digests: &source_digests,
                                produced: &produced,
                                deferred,
                                selected: &[],
                                actions: actions.clone(),
                            },
                            record,
                        );
                    }
                }
            }
        }
        let inventories = match graph_inventory {
            Some(projection) => built
                .iter()
                .map(|(record, _)| session.prepare_build_inventory(record, projection))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .map(Some)
                .collect(),
            None => built.iter().map(|_| None).collect::<Vec<_>>(),
        };
        let mut built = built.into_iter().zip(inventories);
        let mut ordered = Vec::with_capacity(records.len());
        for record in records {
            if let Some(record) = record {
                write_record(output, &record).await?;
                ordered.push(record);
                continue;
            }
            let ((record, _), inventory) = built.next().expect("one built record per pending root");
            match inventory {
                Some(inventory) => inventory.write().await?,
                None => write_record(output, &record).await?,
            }
            ordered.push(record);
        }
        return Ok(ordered);
    }
    let mut ordered = Vec::with_capacity(records.len());
    for record in records.into_iter().flatten() {
        write_record(output, &record).await?;
        ordered.push(record);
    }
    Ok(ordered)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn position(instance: &str, source: u64, output: u64) -> ChangePosition {
        ChangePosition {
            instance_id: instance.to_string(),
            source_generation: source,
            output_generation: output,
        }
    }

    #[test]
    fn earliest_of_picks_the_oldest_generation_of_one_instance() {
        let positions = [
            position("a", 9, 9),
            position("a", 7, 3),
            position("a", 4, 8),
        ];
        assert_eq!(earliest_of(&positions), Some(&positions[1]));
    }

    #[test]
    fn earliest_of_gives_up_across_watcher_instances() {
        let positions = [
            position("a", 9, 9),
            position("a", 2, 2),
            position("b", 1, 1),
            position("a", 1, 1),
        ];
        assert_eq!(earliest_of(&positions), None);
        assert_eq!(earliest_of(std::iter::empty()), None);
    }
}
