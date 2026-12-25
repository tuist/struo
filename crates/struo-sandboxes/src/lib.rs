//! Executors that run commands in Docker, microVMs, and hosted sandboxes.
//!
//! Implements [`struo_core::sandbox_support::Sandboxes`], so `struo-core`
//! reaches these adapters without depending on them. Call [`install`] once
//! before running actions.

use std::path::Path;

use futures::future::BoxFuture;
use futures::FutureExt;
use struo_cas::{ActionResult, CacheProvider};
use struo_core::sandbox_support::{
    archive, http, join_path, path, phase, phase_permit, CommandFilesystemSetup, Guest,
    PhasePermit, PreparedCommand, Sandboxes,
};
use struo_core::{
    resolve_execution_argv, resolve_execution_env, worker, Error, ExecutionPermit, Executor,
    Platform, RemoteExecution, RemoteIoLimits, ResourceLimits, ResourcePool, ResourceRequest,
    Result, WorkerPoolSpec, WorkspacePath, Xdg,
};

#[cfg(test)]
use struo_core::{ExecutorResources, ResourceDomain};

#[cfg(test)]
mod action_budget;
mod blaxel;
mod boat;
mod cloudflare;
mod daytona;
mod docker;
mod e2b;
mod langsmith;
mod lifecycle;
mod microsandbox;
mod northflank;
mod opensandbox;
mod runloop;
mod sprites;
mod tensorlake;
#[cfg(test)]
mod test_server;
mod together;
mod vercel;
mod worker_pool;

#[doc(hidden)]
pub use microsandbox::maybe_run_helper as maybe_run_machine_guard;

struct Adapters;

/// Lets `struo-core` run actions on the executors in this crate.
pub fn install() {
    struo_core::sandbox_support::install_sandboxes(&Adapters);
}

impl Sandboxes for Adapters {
    #[allow(clippy::too_many_lines)]
    fn execute<'a>(
        &'a self,
        executor: Executor,
        remote: &'a RemoteExecution,
        command: PreparedCommand<'a>,
        workspace_root: &'a Path,
        cache: &'a CacheProvider,
        stream_to_parent: bool,
        setup: CommandFilesystemSetup<'a>,
    ) -> BoxFuture<'a, Result<ActionResult>> {
        let run = async move {
            match executor {
                Executor::Cloudflare => {
                    cloudflare::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    )
                    .boxed()
                    .await
                }
                Executor::OpenSandbox => {
                    opensandbox::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    )
                    .boxed()
                    .await
                }
                Executor::Docker => {
                    Box::pin(docker::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                        setup,
                    ))
                    .await
                }
                Executor::Microsandbox => {
                    Box::pin(microsandbox::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::LangSmith => {
                    Box::pin(langsmith::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::Boat => {
                    Box::pin(boat::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::Tensorlake => {
                    Box::pin(tensorlake::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::Sprites => {
                    Box::pin(sprites::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                        setup,
                    ))
                    .await
                }
                Executor::Blaxel => {
                    Box::pin(blaxel::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::Daytona => {
                    Box::pin(daytona::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::Vercel => {
                    Box::pin(vercel::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::Together => {
                    Box::pin(together::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::Runloop => {
                    Box::pin(runloop::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::E2b => {
                    Box::pin(e2b::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                Executor::Northflank => {
                    Box::pin(northflank::execute_command(
                        remote,
                        command,
                        workspace_root,
                        cache,
                        stream_to_parent,
                    ))
                    .await
                }
                _ => Err(executor.unsupported("sandbox execution").into()),
            }
        };
        // Clients read their keys when they are created, inside `run`.
        Box::pin(cache.credentials().clone().scope(run))
    }

    fn start_machine<'a>(
        &'a self,
        image: &'a str,
        disk_mib: Option<u32>,
        resources: &'a ResourceRequest,
        cache: &'a CacheProvider,
        lease: ExecutionPermit,
    ) -> BoxFuture<'a, Result<Box<dyn Guest>>> {
        let start = microsandbox::start_machine(image, disk_mib, resources, lease);
        Box::pin(cache.credentials().clone().scope(start))
    }

    fn docker_limits(&self) -> BoxFuture<'_, Result<(ResourceLimits, Option<Platform>)>> {
        docker::daemon_limits().boxed()
    }
}
