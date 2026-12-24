use std::future::Future;
use std::path::Path;
use std::time::Duration;

use futures::future::BoxFuture;
use futures::FutureExt;
use struo_cas::{ActionResult, CacheProvider};
use tokio::time::Instant;

use super::{
    collect_output, guard, guest, input, microsandbox_error, output, sandbox_name, SandboxCleanup,
    Watch,
};
use crate::{
    join_path, resolve_execution_argv, resolve_execution_env, Error, ExecutionPermit,
    PreparedCommand, ResourceRequest, Result,
};
use struo_core::sandbox_support::Guest;
use struo_core::ActionOutputObserver;

/// Connections a guest may hold open at once. The provider refuses the 257th
/// by default, and a package manager installing a few hundred packages can
/// open one for each of them.
const MAX_CONNECTIONS: usize = 1024;

/// A micro-VM that runs commands until it is stopped. Files and background
/// processes a command leaves behind are there for the next one.
///
/// It holds its admission lease until the guest is gone. Dropping it without
/// [`stop`](Self::stop) removes the guest in the background.
pub(super) struct Machine {
    sandbox: microsandbox::Sandbox,
    cleanup: SandboxCleanup,
    guest_root: String,
}

impl Machine {
    /// `disk_mib` sizes the writable disk; `None` keeps the provider default.
    pub(super) async fn start(
        image: Option<&str>,
        disk_mib: Option<u32>,
        resources: &ResourceRequest,
        lease: Option<ExecutionPermit>,
    ) -> Result<Self> {
        let image = image.map_or_else(
            || {
                struo_cas::credentials::var("STRUO_MICROSANDBOX_IMAGE")
                    .ok()
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| "alpine".to_string())
            },
            str::to_string,
        );
        let guest_root = struo_cas::credentials::var("STRUO_MICROSANDBOX_WORKDIR")
            .unwrap_or_else(|_| "/workspace".to_string());
        let size = guest::GuestSize::for_request(
            lease.as_ref().map(ExecutionPermit::host_request),
            resources,
        )?;
        let name = sandbox_name();
        guard::watch(&name);
        let builder = microsandbox::Sandbox::builder(name)
            .image(image)
            .workdir("/")
            .cpus(size.cpus)
            .memory(size.memory_mib)
            .network(|network| network.max_connections(MAX_CONNECTIONS));
        let builder = match disk_mib {
            Some(size) => builder.oci_upper_size(size),
            None => builder,
        };
        let sandbox = builder
            .create()
            .await
            .map_err(|source| microsandbox_error(&source))?;
        Ok(Self {
            cleanup: SandboxCleanup::new(sandbox.clone(), lease),
            sandbox,
            guest_root,
        })
    }

    /// Run one command as `user`, or as the image's own user. Its output goes
    /// to `watch` as it is written.
    pub(super) async fn run(
        &self,
        command: &PreparedCommand<'_>,
        user: Option<&str>,
        workspace_root: &Path,
        cache: &CacheProvider,
        watch: Watch<'_>,
    ) -> Result<ActionResult> {
        let guest_root = &self.guest_root;
        let argv = resolve_execution_argv(command.argv, Path::new(guest_root));
        let env = resolve_execution_env(command.env, Path::new(guest_root));
        let (program, rest) = argv.split_first().ok_or(Error::EmptyArgv)?;
        let guest_cwd = command.cwd.map_or_else(
            || guest_root.clone(),
            |cwd| join_path(guest_root, cwd.as_str()),
        );
        let fs = self.sandbox.fs();
        input::stage_inputs(&fs, workspace_root, guest_root, command.inputs).await?;
        if user.is_some() {
            output::open_parents(&fs, guest_root, command.outputs).await?;
        }
        fs.mkdir(&guest_cwd)
            .await
            .map_err(|source| microsandbox_error(&source))?;

        let limit = command.timeout_ms.map(Duration::from_millis);
        let deadline = limit.map(|limit| (Instant::now() + limit, limit));
        let mut handle = within(deadline, async {
            self.sandbox
                .exec_stream_with(program, |exec| {
                    let exec = exec.args(rest.iter().cloned()).cwd(&guest_cwd);
                    let exec = match user {
                        Some(user) => exec.user(user),
                        None => exec,
                    };
                    env.iter()
                        .fold(exec, |exec, (key, value)| exec.env(key, value))
                })
                .await
                .map_err(|source| microsandbox_error(&source))
        })
        .await?;
        let result = within(deadline, collect_output(&mut handle, cache, watch)).await;
        if matches!(result, Err(Error::Timeout(_))) {
            // The machine may outlive this command, so the command must not.
            if let Err(error) = handle.kill().await {
                tracing::warn!(provider = "microsandbox", %error, "failed to kill a command that timed out");
            }
        }
        let result = result?;
        if command.accepts_exit_code(result.exit_code) {
            output::retrieve_outputs(&fs, workspace_root, guest_root, command.outputs).await?;
        }
        Ok(result)
    }

    /// Stop and remove the guest, then release its lease.
    pub(super) async fn stop(self) -> Result<()> {
        self.cleanup.run().await
    }
}

pub(crate) async fn start_machine(
    image: &str,
    disk_mib: Option<u32>,
    resources: &ResourceRequest,
    lease: ExecutionPermit,
) -> Result<Box<dyn Guest>> {
    let machine = Machine::start(Some(image), disk_mib, resources, Some(lease)).await?;
    Ok(Box::new(machine))
}

impl Guest for Machine {
    fn run<'a>(
        &'a self,
        command: &'a PreparedCommand<'a>,
        user: Option<&'a str>,
        workspace_root: &'a Path,
        cache: &'a CacheProvider,
        observer: Option<&'a dyn ActionOutputObserver>,
    ) -> BoxFuture<'a, Result<ActionResult>> {
        let watch = observer.map_or(Watch::Nobody, Watch::Observer);
        self.run(command, user, workspace_root, cache, watch)
            .boxed()
    }

    fn stop(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        (*self).stop().boxed()
    }
}

async fn within<T>(
    deadline: Option<(Instant, Duration)>,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    match deadline {
        Some((at, limit)) => tokio::time::timeout_at(at, work)
            .await
            .unwrap_or(Err(Error::Timeout(limit))),
        None => work.await,
    }
}
