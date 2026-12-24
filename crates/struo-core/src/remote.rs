use std::collections::BTreeMap;
use std::path::Path;

use futures::FutureExt;
use struo_cas::{ActionResult, CacheProvider};

use crate::{ExecutionPermit, Executor, RemoteExecution, ResourceRequest, Result, WorkspacePath};

pub(crate) mod ahead;
mod archive;
mod blaxel;
mod boat;
mod cloudflare;
mod daytona;
mod docker;
mod e2b;
mod http;
mod infrastructure;
pub(crate) mod orchestrator;
pub(crate) use infrastructure::scoped_state_root;
pub use infrastructure::{with_operation_supervision, with_state_root};
mod langsmith;
mod lifecycle;
mod limits;
pub use limits::{executor_limits, static_executor_limits, ExecutorLimits, Platform};
mod microsandbox;
mod northflank;
mod opensandbox;
mod output_install;
#[cfg(target_os = "linux")]
pub(crate) use output_install::import_private_outputs_before;
pub(crate) use output_install::restore_output_snapshots;
pub(crate) use output_install::{import_private_outputs, import_workspace_private_outputs};
mod path;
pub(crate) use path::output_roots;
mod phase;
mod runloop;
mod sprites;
mod tensorlake;
#[cfg(test)]
mod test_server;
mod together;
pub(crate) mod toolchain;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
mod tuist;
mod tuist_sandbox;
pub use tuist_sandbox::orchestrator::{TuistOrchestrator, TuistOrchestratorSpec};
mod vercel;
mod worker_pool;

pub(crate) struct PreparedCommand<'a> {
    pub lease: Option<ExecutionPermit>,
    pub argv: &'a [String],
    pub env: &'a BTreeMap<String, String>,
    pub cwd: Option<&'a WorkspacePath>,
    pub inputs: &'a [WorkspacePath],
    pub outputs: &'a [WorkspacePath],
    pub resources: &'a ResourceRequest,
    pub redirect: crate::local::Redirect<'a>,
    pub timeout_ms: Option<u64>,
    pub success_exit_codes: &'a [i32],
    /// Directory for state that must outlive this action, such as the
    /// cleanup journal for paid sandboxes and retained worker pools. `None`
    /// keeps that state under the workspace root.
    pub state_root: Option<&'a Path>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct PhasePermit {
    _action: Option<ExecutionPermit>,
    staging: Option<crate::executor::staging::StagingPermit>,
}

impl PreparedCommand<'_> {
    pub fn accepts_exit_code(&self, exit_code: i32) -> bool {
        self.success_exit_codes.contains(&exit_code)
    }

    /// Where durable executor state lives when inputs stage in `workspace_root`.
    pub fn state_root<'b>(&'b self, workspace_root: &'b Path) -> &'b Path {
        self.state_root.unwrap_or(workspace_root)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct CommandFilesystemSetup<'a> {
    pub clean_paths: &'a [WorkspacePath],
    pub create_dirs: &'a [WorkspacePath],
    pub post_setup_inputs: &'a [WorkspacePath],
    pub inline_files: &'a [(WorkspacePath, Vec<u8>)],
}

pub(super) async fn phase_permit(
    lease: Option<&ExecutionPermit>,
    bytes: u64,
) -> Result<PhasePermit> {
    let staging = match lease {
        Some(lease) => Some(lease.acquire_staging(bytes).await?),
        None => None,
    };
    Ok(PhasePermit {
        _action: lease.cloned(),
        staging,
    })
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub(crate) fn execute_command<'a>(
    executor: Executor,
    remote: &'a RemoteExecution,
    command: PreparedCommand<'a>,
    guard: Option<&'a crate::toolchain_guard::Manifest>,
    network: crate::NetworkPolicy,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    stream_to_parent: bool,
    setup: CommandFilesystemSetup<'a>,
    bypass_cache: bool,
) -> futures::future::BoxFuture<'a, Result<ActionResult>> {
    Box::pin(async move {
        if guard.is_some() && executor != Executor::TuistSandbox {
            return Err(executor.unsupported("actions that require a toolchain"));
        }
        if !matches!(
            executor,
            Executor::Docker
                | Executor::Tuist
                | Executor::Reapi
                | Executor::TuistSandbox
                | Executor::Sprites
        ) && (!setup.clean_paths.is_empty()
            || !setup.create_dirs.is_empty()
            || !setup.post_setup_inputs.is_empty())
        {
            return Err(executor.unsupported("explicit command filesystem setup"));
        }
        let wrapped;
        let command = if command.env.contains_key(crate::local::tools::POLICY) {
            let managed =
                executor == Executor::Sprites && remote.properties.contains_key("worker_pool");
            wrapped = crate::worker::tool_sandbox::wrap(
                &command,
                managed,
                crate::local::tools::image_runtime(executor),
                network,
            );
            PreparedCommand {
                argv: &wrapped.0,
                env: &wrapped.1,
                ..command
            }
        } else {
            command
        };
        tracing::debug!(
            provider = %remote.provider,
            executor = executor.name(),
            environment_identity = "unverified-provider-reference",
            inputs = command.inputs.len(),
            outputs = command.outputs.len(),
            "dispatching remote command"
        );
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
                microsandbox::execute_command(
                    remote,
                    command,
                    workspace_root,
                    cache,
                    stream_to_parent,
                )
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
            #[cfg(any(target_os = "linux", target_vendor = "apple"))]
            Executor::Tuist | Executor::Reapi => {
                futures::FutureExt::boxed(tuist::execute_command(
                    remote,
                    command,
                    workspace_root,
                    cache,
                    stream_to_parent,
                    setup,
                    bypass_cache,
                ))
                .await
            }
            #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
            Executor::Tuist | Executor::Reapi => {
                Err(executor.unsupported("REAPI remote execution on this host"))
            }
            Executor::TuistSandbox => {
                Box::pin(tuist_sandbox::execute_command(
                    remote,
                    command,
                    guard,
                    network,
                    workspace_root,
                    cache,
                    stream_to_parent,
                    setup,
                ))
                .await
            }
            Executor::Local => unreachable!("local execution does not use a remote transport"),
        }
    })
}

/// Bind Tuist execution to the image its service runs now when the binding
/// does not pin one, so a worker image roll does not break it. Other
/// bindings are returned unchanged.
pub fn bind_execution_image<'a>(
    mut binding: RemoteExecution,
    cache: &'a CacheProvider,
) -> futures::future::BoxFuture<'a, Result<RemoteExecution>> {
    Box::pin(async move {
        if binding.environment.is_some()
            || binding.executor.as_deref().unwrap_or(&binding.provider) != "tuist"
        {
            return Ok(binding);
        }
        let CacheProvider::Tuist(cache) = cache else {
            return Ok(binding);
        };
        let execution = cache.execution().await?;
        tracing::debug!(image = %execution.image(), "resolved Tuist execution image");
        binding.environment = Some(execution.image().to_string());
        Ok(binding)
    })
}

pub(super) fn join_path(root: &str, rel: &str) -> String {
    if root.ends_with('/') {
        format!("{root}{rel}")
    } else {
        format!("{root}/{rel}")
    }
}
