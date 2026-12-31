//! What an execution provider can run, checked before an action is placed.
//!
//! Some adapters fit an oversized request to what they have: Tuist gives it
//! the largest VM the account holds, and Docker clamps it to the daemon. A
//! caller that must not run on less than it asked for checks these limits
//! first and places the action elsewhere when they fall short.

use struo_cas::CacheProvider;

use crate::{Executor, RemoteExecution, Result};
pub use struo_foundation::{
    requested_platform, static_executor_limits, tuist_limits, ExecutorLimits, Platform,
};

const GIB: u64 = 1024 * 1024 * 1024;

/// Everything the provider reports, including limits read from its service.
pub async fn executor_limits(
    remote: &RemoteExecution,
    cache: &CacheProvider,
) -> Result<ExecutorLimits> {
    let limits = static_executor_limits(remote)?;
    Ok(match Executor::from_binding(remote)? {
        Executor::Tuist => {
            let CacheProvider::Tuist(tuist) = cache else {
                return Err(crate::Error::RemoteProviderConfig {
                    provider: remote.provider.clone(),
                    message: "Tuist remote execution needs the Tuist cache".into(),
                });
            };
            let largest_gb =
                tuist_limits::largest_vm_gb(tuist.execution().await?.max_concurrency());
            ExecutorLimits {
                max_cpu_slots: Some(usize::try_from(largest_gb / 2).unwrap_or(usize::MAX)),
                max_memory_bytes: Some(largest_gb * GIB),
                ..limits
            }
        }
        Executor::Docker => {
            let (host, platform) = super::sandboxes(Executor::Docker)?.docker_limits().await?;
            ExecutorLimits {
                max_cpu_slots: Some(host.cpu_slots),
                max_memory_bytes: Some(host.memory_bytes),
                platforms: platform.map(|platform| vec![platform]),
                ..limits
            }
        }
        _ => limits,
    })
}
