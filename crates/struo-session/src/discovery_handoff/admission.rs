use anyhow::Result;
use struo_core::{ResourcePool, ResourceRequest};
use struo_frontend::LoadingInputs;

use super::{Arc, DiscoveryHandoff};

#[derive(Debug, Clone)]
pub struct DiscoveryAdmission {
    resources: Arc<ResourcePool>,
    capacity: u64,
    _handoff: DiscoveryHandoff,
    _loading: LoadingInputs,
}

impl DiscoveryHandoff {
    pub fn admission(
        &self,
        resources: &Arc<ResourcePool>,
        loading: &LoadingInputs,
    ) -> Result<DiscoveryAdmission> {
        loading.validate_resource_pool(resources)?;
        let capacity = if let Some(retained) = self.0.as_ref() {
            anyhow::ensure!(
                Arc::ptr_eq(&retained.resources, resources),
                "invocation discovery admission pool changed"
            );
            let mut memory = retained.memory.lock().expect("discovery memory lock");
            *memory
                .sealed
                .get_or_insert_with(|| resources.unreserved_memory_bytes())
        } else {
            resources.unreserved_memory_bytes()
        };
        Ok(DiscoveryAdmission {
            resources: resources.clone(),
            capacity,
            _handoff: self.clone(),
            _loading: loading.clone(),
        })
    }
}

impl DiscoveryAdmission {
    /// Memory this invocation can admit beside the state it retains.
    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    pub fn ensure_fits(
        &self,
        resources: &Arc<ResourcePool>,
        request: &ResourceRequest,
    ) -> Result<()> {
        anyhow::ensure!(
            Arc::ptr_eq(&self.resources, resources),
            "graph admission pool changed while loading or discovery memory is retained"
        );
        let limits = resources.limits();
        if limits.memory_bytes == 0 {
            return Ok(());
        }
        let required = if request.memory_bytes == 0 {
            if limits.default_action_memory_bytes == 0 {
                struo_core::ResourceLimits::new(1, u64::MAX).default_action_memory_bytes
            } else {
                limits.default_action_memory_bytes
            }
        } else {
            request.memory_bytes
        };
        anyhow::ensure!(required <= self.capacity,
            "required memory estimate of {required} bytes cannot fit beside retained loading/discovery state ({capacity} bytes usable); increase --memory-limit or reduce test workers",
            capacity = self.capacity);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use struo_core::ResourceLimits;

    use super::*;

    #[test]
    fn concurrent_discovery_reads_do_not_consume_capacity() {
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(2, 512 << 20)));
        let _retained = pool.try_reserve_memory(16 << 20).unwrap();
        let capacity = || {
            DiscoveryHandoff::default()
                .admission(&pool, &LoadingInputs::default())
                .unwrap()
                .capacity()
        };
        let expected = capacity();
        assert!(pool.try_reserve_memory(expected).is_some());
        assert!(pool.try_reserve_memory(expected + 1).is_none());
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    for _ in 0..100 {
                        assert_eq!(capacity(), expected);
                    }
                });
            }
        });
    }

    #[test]
    fn required_default_cannot_wait_behind_retained_state_or_move_to_another_pool() {
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(1, 256 << 20)));
        let _retained = pool.try_reserve_memory(16 << 20).unwrap();
        let admission = DiscoveryHandoff::default()
            .admission(&pool, &LoadingInputs::default())
            .unwrap();
        admission
            .ensure_fits(&pool, &ResourceRequest::new(1, 1 << 20))
            .unwrap();
        let error = admission
            .ensure_fits(&pool, &ResourceRequest::default())
            .unwrap_err();
        assert!(error.to_string().contains("cannot fit beside retained"));
        let roomy = Arc::new(ResourcePool::new(ResourceLimits::new(1, 512 << 20)));
        let admission = DiscoveryHandoff::default()
            .admission(&roomy, &LoadingInputs::default())
            .unwrap();
        assert!(admission
            .ensure_fits(&pool, &ResourceRequest::default())
            .is_err());
        assert!(admission
            .ensure_fits(&roomy, &ResourceRequest::new(1, 512 << 20))
            .is_err());
    }

    #[tokio::test]
    async fn fitting_requests_still_queue_behind_transient_work() {
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(2, 512 << 20)));
        let _retained = pool.try_reserve_memory(16 << 20).unwrap();
        let admission = DiscoveryHandoff::default()
            .admission(&pool, &LoadingInputs::default())
            .unwrap();
        let first = pool.acquire(ResourceRequest::default()).await;
        admission
            .ensure_fits(&pool, &ResourceRequest::default())
            .unwrap();
        assert!(tokio::time::timeout(
            std::time::Duration::from_millis(20),
            pool.acquire(ResourceRequest::default())
        )
        .await
        .is_err());
        drop(first);
        let _second = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            pool.acquire(ResourceRequest::default()),
        )
        .await
        .unwrap();
    }
}
