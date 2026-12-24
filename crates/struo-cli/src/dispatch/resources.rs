use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use struo_core::{ResourceLimits, ResourcePool};
pub(crate) use struo_session::resources::{pool, with_command_resources};

pub(super) async fn scope<T>(
    resources: Arc<ResourcePool>,
    action_limits: ResourceLimits,
    cache_bytes: u64,
    operation: impl Future<Output = T>,
) -> Result<T> {
    let _cache = if cache_bytes == 0 {
        None
    } else {
        Some(resources.try_reserve_memory(cache_bytes).context(
            "insufficient command memory for cache transfers beside retained loading inputs",
        )?)
    };
    Ok(with_command_resources(resources, action_limits, operation).await)
}

pub(crate) async fn test_child_scope<T, F, Fut>(
    workspace: &Path,
    native_target: Option<&str>,
    mut limits: ResourceLimits,
    prepare: F,
) -> Result<T>
where
    F: FnOnce(Option<struo_frontend::NativeInvocation>, ResourceLimits) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let resources = Arc::new(ResourcePool::new(limits.clone()));
    let mut args = vec!["struo", "test"];
    args.extend(native_target);
    let args = args.iter().map(std::ffi::OsStr::new).collect::<Vec<_>>();
    let mut command = crate::cli::Cli::try_parse_from(&args)
        .map_err(|error| anyhow::anyhow!("invalid test child arguments: {error:?}"))?
        .command
        .context("missing test child command")?;
    let native = if native_target.is_some() {
        struo_frontend::analysis::with_analysis_resources_blocking(resources.clone(), || {
            crate::native_invocation::prepare(workspace, &mut command)
        })?
    } else {
        None
    };
    let root = native
        .as_ref()
        .map_or(workspace, |native| &native.workspace);
    let remote = matches!(
        crate::cache_provider::resolve_config(root, &struo_core::Xdg::from_env()),
        Ok(crate::cache_provider::ResolvedCacheProviderConfig::Tuist(_))
    );
    let cache = super::cache_budget::configure(&mut limits, &command, remote)?;
    scope(resources, limits.clone(), cache, prepare(native, limits)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cache_and_original_loading_share_the_command_total_and_action_pool() {
        let total = ResourceLimits::new(2, 1024 << 20);
        let pool = Arc::new(ResourcePool::new(total.clone()));
        let _loading = pool.try_reserve_memory(128 << 20).unwrap();
        let actions = total.with_memory_bytes(896 << 20);
        scope(pool.clone(), actions.clone(), 128 << 20, async {
            assert!(Arc::ptr_eq(&super::pool(&actions).unwrap(), &pool));
            assert!(Arc::ptr_eq(
                &struo_frontend::analysis::analysis_resource_pool(),
                &pool
            ));
            assert!(pool.try_reserve_memory(768 << 20).is_none());
            assert!(super::pool(&actions.with_memory_bytes(512 << 20)).is_none());
        })
        .await
        .unwrap();
        assert!(pool.try_reserve_memory(768 << 20).is_some());
    }
}
