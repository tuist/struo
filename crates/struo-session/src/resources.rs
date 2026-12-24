//! The resource pool the running command admits its work through.

use std::future::Future;
use std::sync::Arc;

use struo_core::{ResourceLimits, ResourcePool};

tokio::task_local! {
    static COMMAND: (ResourceLimits, Arc<ResourcePool>);
}

pub async fn with_command_resources<T>(
    resources: Arc<ResourcePool>,
    action_limits: ResourceLimits,
    operation: impl Future<Output = T>,
) -> T {
    COMMAND
        .scope(
            (action_limits, resources.clone()),
            struo_frontend::analysis::with_analysis_resources(resources, operation),
        )
        .await
}

pub fn pool(limits: &ResourceLimits) -> Option<Arc<ResourcePool>> {
    COMMAND
        .try_with(|(configured, resources)| (configured == limits).then(|| resources.clone()))
        .ok()
        .flatten()
}
