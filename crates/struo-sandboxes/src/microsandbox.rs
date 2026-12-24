use std::path::Path;

use struo_cas::{ActionResult, CacheProvider};

use crate::{Error, RemoteExecution, Result};

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
mod guard;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
pub use guard::maybe_run_helper;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
mod guest;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
mod input;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
mod machine;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
pub(super) use machine::start_machine;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
use machine::Machine;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
mod output;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
use super::PreparedCommand;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
use std::collections::BTreeMap;
#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
use struo_core::sandbox_support::stream::{self, Destination};

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
mod path {
    use crate::WorkspacePath;

    pub(super) fn guest_path(root: &str, path: &WorkspacePath) -> String {
        super::super::join_path(root, path.as_str())
    }

    pub(super) fn guest_child(parent: &str, name: &str) -> String {
        super::super::join_path(parent, name)
    }
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
pub(super) async fn execute_command(
    remote: &RemoteExecution,
    command: PreparedCommand<'_>,
    workspace_root: &Path,
    cache: &CacheProvider,
    stream_to_parent: bool,
) -> Result<ActionResult> {
    if command.argv.is_empty() {
        return Err(Error::EmptyArgv);
    }
    let machine = Machine::start(
        remote.environment.as_deref(),
        None,
        command.resources,
        command.lease.clone(),
    )
    .await?;
    let watch = if stream_to_parent {
        Watch::Parent
    } else {
        Watch::Nobody
    };
    let result = machine
        .run(&command, None, workspace_root, cache, watch)
        .await;
    let cleanup = machine.stop().await;

    match (result, cleanup) {
        (Ok(result), Ok(())) => Ok(result),
        (Ok(_), Err(error)) | (Err(error), Ok(())) => Err(error),
        (Err(error), Err(cleanup_error)) => {
            tracing::warn!(provider = "microsandbox", %cleanup_error, "failed to remove remote sandbox after execution failure");
            Err(error)
        }
    }
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
/// Stops and removes a micro-VM, holding its host admission lease until the
/// VM is gone so a cancelled caller cannot free memory the VM still uses.
struct SandboxCleanup {
    sandbox: Option<microsandbox::Sandbox>,
    lease: Option<crate::ExecutionPermit>,
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
impl SandboxCleanup {
    fn new(sandbox: microsandbox::Sandbox, lease: Option<crate::ExecutionPermit>) -> Self {
        Self {
            sandbox: Some(sandbox),
            lease,
        }
    }

    async fn run(mut self) -> Result<()> {
        let sandbox = self.sandbox.take().expect("cleanup sandbox is present");
        spawn_cleanup(sandbox, self.lease.take())
            .await
            .map_err(|source| Error::RemoteProviderApi {
                provider: "microsandbox".to_string(),
                message: format!("cleanup task failed: {source}"),
            })?
    }
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
impl Drop for SandboxCleanup {
    fn drop(&mut self) {
        let Some(sandbox) = self.sandbox.take() else {
            return;
        };
        let lease = self.lease.take();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    if let Err(error) = cleanup_sandbox(sandbox, lease).await {
                        tracing::warn!(provider = "microsandbox", %error, "failed to remove remote sandbox");
                    }
                });
            }
            Err(error) => {
                tracing::warn!(
                    sandbox = sandbox.name(),
                    %error,
                    "skipping async microsandbox cleanup because no Tokio runtime is available"
                );
            }
        }
    }
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
fn spawn_cleanup(
    sandbox: microsandbox::Sandbox,
    lease: Option<crate::ExecutionPermit>,
) -> tokio::task::JoinHandle<Result<()>> {
    tokio::spawn(cleanup_sandbox(sandbox, lease))
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
async fn cleanup_sandbox(
    sandbox: microsandbox::Sandbox,
    lease: Option<crate::ExecutionPermit>,
) -> Result<()> {
    let name = sandbox.name().to_string();
    // The guest's disk is deleted next, so there is nothing for a graceful
    // shutdown to save.
    let stopped = guest::killed(
        &name,
        async {
            sandbox
                .kill()
                .await
                .map_err(|source| microsandbox_error(&source))?;
            sandbox
                .wait()
                .await
                .map(drop)
                .map_err(|source| microsandbox_error(&source))
        },
        guest::KILL_TIMEOUT,
    )
    .await;
    // Persisted state is only removed once the guest has exited; removing it
    // under a guest that may still run would hide that guest from later cleanup.
    let result = match stopped {
        Ok(()) => {
            match tokio::time::timeout(guest::REMOVE_TIMEOUT, sandbox.remove_persisted()).await {
                Ok(removed) => removed.map_err(|source| microsandbox_error(&source)),
                Err(_) => Err(Error::RemoteProviderApi {
                    provider: "microsandbox".to_string(),
                    message: format!(
                        "removing stopped sandbox {name} timed out after {}s",
                        guest::REMOVE_TIMEOUT.as_secs()
                    ),
                }),
            }
        }
        Err(error) => Err(error),
    };
    // Cleanup is bounded, so the host lease returns even when the guest may
    // still be running; the error above reports that possibility.
    drop(lease);
    result
}

#[allow(clippy::unused_async)]
#[cfg(not(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
)))]
pub(super) async fn execute_command(
    _remote: &RemoteExecution,
    _command: super::PreparedCommand<'_>,
    _workspace_root: &Path,
    _cache: &CacheProvider,
    _stream_to_parent: bool,
) -> Result<ActionResult> {
    Err(Error::RemoteProviderConfig {
        provider: "microsandbox".to_string(),
        message: microsandbox_unavailable_message().to_string(),
    })
}

/// Nothing to guard in a build without the provider.
#[cfg(not(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
)))]
pub fn maybe_run_helper() -> Option<i32> {
    None
}

/// There is no machine to start in a build without the provider.
#[cfg(not(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
)))]
#[allow(clippy::unused_async)]
pub(super) async fn start_machine(
    _image: &str,
    _disk_mib: Option<u32>,
    _resources: &crate::ResourceRequest,
    _lease: crate::ExecutionPermit,
) -> Result<Box<dyn struo_core::sandbox_support::Guest>> {
    Err(Error::RemoteProviderConfig {
        provider: "microsandbox".to_string(),
        message: microsandbox_unavailable_message().to_string(),
    })
}

#[cfg(not(feature = "remote-microsandbox"))]
fn microsandbox_unavailable_message() -> &'static str {
    "the embedded Microsandbox provider is not enabled in this build"
}

#[cfg(all(
    feature = "remote-microsandbox",
    not(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")))
))]
fn microsandbox_unavailable_message() -> &'static str {
    "the embedded Microsandbox provider is only available on Linux and Apple Silicon macOS"
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
/// Who sees a command's output while it runs.
#[derive(Clone, Copy)]
enum Watch<'a> {
    Nobody,
    /// This process's own output streams.
    Parent,
    Observer(&'a dyn struo_core::ActionOutputObserver),
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
impl Watch<'_> {
    async fn pass_on(self, bytes: &[u8], destination: Destination) -> Result<()> {
        match self {
            Self::Nobody => Ok(()),
            Self::Parent => stream::write_parent(bytes, destination, true).await,
            Self::Observer(observer) => {
                observer.observe(destination.into(), bytes);
                Ok(())
            }
        }
    }
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
async fn collect_output(
    handle: &mut microsandbox::ExecHandle,
    cache: &CacheProvider,
    watch: Watch<'_>,
) -> Result<ActionResult> {
    let (mut stdout_reader, mut stdout_writer) = tokio::io::duplex(stream::PIPE_CAPACITY);
    let (mut stderr_reader, mut stderr_writer) = tokio::io::duplex(stream::PIPE_CAPACITY);
    let collect = async {
        let mut exit_code = None;
        while let Some(event) = handle.recv().await {
            match event {
                microsandbox::ExecEvent::Started { .. } => {}
                microsandbox::ExecEvent::Stdout(data) => {
                    watch.pass_on(&data, Destination::Stdout).await?;
                    stream::write_pipe(&mut stdout_writer, &data).await?;
                }
                microsandbox::ExecEvent::Stderr(data) => {
                    watch.pass_on(&data, Destination::Stderr).await?;
                    stream::write_pipe(&mut stderr_writer, &data).await?;
                }
                microsandbox::ExecEvent::Exited { code } => {
                    exit_code = Some(code);
                    break;
                }
                microsandbox::ExecEvent::Failed(payload) => {
                    return Err(Error::RemoteProviderApi {
                        provider: "microsandbox".to_string(),
                        message: format!("{payload:?}"),
                    });
                }
                microsandbox::ExecEvent::StdinError(payload) => {
                    return Err(Error::RemoteProviderApi {
                        provider: "microsandbox".to_string(),
                        message: format!("{payload:?}"),
                    });
                }
            }
        }
        stream::shutdown_pipe(&mut stdout_writer).await?;
        stream::shutdown_pipe(&mut stderr_writer).await?;
        // A stream that ends without an `Exited` event leaves the real exit
        // status unknown. Surface that explicitly instead of inventing a -1,
        // which would silently report a possibly successful command as failed
        // and skip retrieving its declared outputs.
        exit_code.ok_or_else(|| Error::RemoteProviderApi {
            provider: "microsandbox".to_string(),
            message: "command stream ended without an exit status".to_string(),
        })
    };
    let stdout_store = async {
        cache
            .put_stream(&mut stdout_reader)
            .await
            .map_err(Error::from)
    };
    let stderr_store = async {
        cache
            .put_stream(&mut stderr_reader)
            .await
            .map_err(Error::from)
    };
    let (exit_code, stdout, stderr) = tokio::try_join!(collect, stdout_store, stderr_store)?;
    Ok(ActionResult {
        exit_code,
        stdout: Some(stdout),
        stderr: Some(stderr),
        outputs: BTreeMap::new(),
    })
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
fn microsandbox_error(source: &microsandbox::MicrosandboxError) -> Error {
    Error::RemoteProviderApi {
        provider: "microsandbox".to_string(),
        message: source.to_string(),
    }
}

#[cfg(all(
    feature = "remote-microsandbox",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
fn sandbox_name() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    format!("struo-{}-{nanos}", std::process::id())
}
