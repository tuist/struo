use std::future::Future;
use std::sync::Arc;

use crate::ResourcePermit;

tokio::task_local! {
    static PERMIT: Arc<ResourcePermit>;
    static PRIORITY: usize;
}

/// Associate a scheduling priority with all resource acquisitions made while
/// `future` is polled. Higher values are admitted ahead of lower ones; equal
/// priorities stay FIFO.
pub async fn with_scheduling_priority<F: Future>(priority: usize, future: F) -> F::Output {
    PRIORITY.scope(priority, future).await
}

pub fn current_priority() -> usize {
    PRIORITY.try_with(|priority| *priority).unwrap_or(0)
}

/// Retain an admitted reservation for execution and any owned blocking work.
///
/// Blocking workers explicitly clone the reservation before spawning. Dropping
/// this future cancels the caller without releasing resources still in use.
pub async fn with_resource_permit<F: Future>(permit: ResourcePermit, future: F) -> F::Output {
    PERMIT.scope(Arc::new(permit), future).await
}

pub fn current() -> Option<Arc<ResourcePermit>> {
    PERMIT.try_with(Arc::clone).ok()
}

pub fn owned_blocking<F, O>(operation: F) -> impl FnOnce() -> O
where
    F: FnOnce() -> O,
{
    let owner = current();
    move || {
        let _owner = owner;
        operation()
    }
}
