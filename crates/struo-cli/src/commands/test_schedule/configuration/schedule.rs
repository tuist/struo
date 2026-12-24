use std::path::Path;

use anyhow::{Context, Result};
use struo_core::{ResourceLimits, ResourcePermit, SandboxMode, TestPlan};

use super::{Configuration, DiscoveryHandoff};
use crate::commands::test_schedule::executor;

pub(crate) struct ScheduleAdmission {
    pub limits: ResourceLimits,
    _memory: Option<ResourcePermit>,
    _handoff: DiscoveryHandoff,
}

impl ScheduleAdmission {
    #[allow(clippy::too_many_arguments)]
    pub async fn prepare(
        workspace: &Path,
        plan: &TestPlan,
        requested_workers: Option<usize>,
        sandbox: SandboxMode,
        limits: &ResourceLimits,
        configuration: &Configuration,
        snapshot: &Path,
        portable: bool,
    ) -> Result<Self> {
        let shared = crate::dispatch::resource_pool(limits);
        let resources = shared
            .clone()
            .unwrap_or_else(struo_frontend::analysis::analysis_resource_pool);
        anyhow::ensure!(
            shared.is_some() || resources.limits() == *limits,
            "test schedule admission pool does not match its resource limits"
        );
        let (limits, memory) = reserve_children(&resources, limits)?;
        let (_, child) = executor::allocation(&limits, requested_workers, plan.batches.len());
        let child_limits = limits.clone().with_memory_bytes(child.memory_bytes);
        let child_limits = ResourceLimits {
            cpu_slots: child.cpu_slots,
            ..child_limits
        };
        let first = &plan
            .batches
            .first()
            .context("test plan contains no batches")?
            .target;
        let mut targets = std::collections::BTreeMap::new();
        if !portable && !struo_frontend::root_manifest_path(workspace).exists() {
            for batch in &plan.batches {
                let directory = Path::new(&batch.target)
                    .parent()
                    .filter(|package| {
                        !package.as_os_str().is_empty()
                            && !package.is_absolute()
                            && !package
                                .components()
                                .any(|part| matches!(part, std::path::Component::ParentDir))
                    })
                    .map(|package| workspace.join(package))
                    .filter(|directory| directory.is_dir())
                    .unwrap_or_else(|| workspace.to_path_buf());
                targets.insert(directory, Some(batch.target.as_str()));
            }
        } else {
            targets.insert(
                workspace.to_path_buf(),
                (!portable).then_some(first.as_str()),
            );
        }
        for target in targets.into_values() {
            crate::dispatch::test_child_scope(
                workspace,
                target,
                child_limits.clone(),
                |native, limits| async move {
                    let root = native.as_ref().map_or(workspace, |native| &native.workspace);
                    let child = Configuration::read(snapshot)?;
                    let mut resolved = crate::commands::graph::resolve_invocation_configuration(
                        root,
                        &child.overrides,
                    )?;
                    if let Some(native) = &native {
                        resolved.loading.merge(&native.loading)?;
                        resolved.native_targets = Some(native.targets.clone());
                    }
                    if let Some(execution) = child.execution {
                        resolved = resolved.with_execution(execution)?;
                    }
                    anyhow::ensure!(
                        child.path_suffix == resolved.path_suffix,
                        "test configuration changed since the schedule started"
                    );
                    resolved.discovery = child.discovery;
                    let cache = crate::cache_provider::resolve(root, &struo_core::Xdg::from_env())?;
                    let result = Box::pin(crate::commands::graph::validate_test_child_admission(
                        root, &cache, resolved, sandbox, limits, portable,
                    ))
                    .await;
                    drop(native);
                    result
                },
            )
            .await
            .context("test batches cannot fit beside retained loading/discovery state; increase --memory-limit or reduce test workers")?;
        }
        Ok(Self {
            limits,
            _memory: memory,
            _handoff: configuration.discovery.clone(),
        })
    }
}

fn reserve_children(
    resources: &std::sync::Arc<struo_core::ResourcePool>,
    limits: &ResourceLimits,
) -> Result<(ResourceLimits, Option<ResourcePermit>)> {
    if limits.memory_bytes == 0 {
        return Ok((limits.clone(), None));
    }
    let available =
        struo_session::discovery_handoff::usable_memory(resources).min(limits.memory_bytes);
    anyhow::ensure!(
        available > 0,
        "test batches cannot fit beside retained loading/discovery state"
    );
    let memory = resources
        .try_reserve_memory(available)
        .context("test batches cannot fit beside retained loading/discovery state")?;
    Ok((limits.clone().with_memory_bytes(available), Some(memory)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use struo_core::ResourcePool;

    use super::*;

    #[test]
    fn children_share_only_memory_remaining_after_parent_retention() {
        let limits = ResourceLimits::new(2, 1024 << 20);
        let resources = Arc::new(ResourcePool::new(limits.clone()));
        let parent = resources.try_reserve_memory(128 << 20).unwrap();
        let (children, reservation) = reserve_children(&resources, &limits).unwrap();
        let (workers, child) = executor::allocation(&children, Some(2), 2);
        assert_eq!(workers, 2);
        assert!(child.memory_bytes < 448 << 20);
        assert!(resources.try_reserve_memory(1).is_none());
        drop(reservation);
        drop(parent);
        assert!(resources.try_reserve_memory(1023 << 20).is_some());
    }
}
