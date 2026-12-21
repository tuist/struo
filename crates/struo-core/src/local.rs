//! Native execution of command actions on the host.
//!
//! Every action runs as the leader of its own process group so a timeout or a
//! cancelled run stops everything the action started, and output pipes that
//! outlive the leader are drained for a bounded time only.

pub(crate) mod agent_sandbox;
mod capture;
pub(crate) mod isolation;
mod private_outputs;
pub(crate) mod process_group;
pub(crate) mod read_only;
mod supervise;
pub(crate) mod tools;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;

use struo_cas::{ActionResult, CacheProvider};
use tokio::process::Command;
use tracing::debug;

use self::process_group::GroupChild;
use crate::stream::ActionOutputObserver;
use crate::{
    resolve_execution_argv, resolve_execution_env, Error, NetworkPolicy, Result, WorkspacePath,
};
pub(crate) use private_outputs::{validate_redirect, validate_workspace_artifacts};

/// Optional per-stream file redirection for a command. When a stream is
/// redirected, the child writes directly to the workspace-relative file
/// (an ordinary declared output) instead of the stream being captured
/// into the CAS. When both point at the same path the two streams share
/// one file handle, reproducing shell `2>&1`.
#[derive(Clone, Copy, Default)]
pub(crate) struct Redirect<'a> {
    pub stdout: Option<&'a WorkspacePath>,
    pub stderr: Option<&'a WorkspacePath>,
}

/// One local child process: what to run, where, and how its streams are
/// wired.
///
/// These five values travel together through every local execution path
/// and through the sandboxed path above it. Grouping them keeps the entry
/// points at three arguments instead of eight, and keeps the meaning of
/// each value at the call site attached to a field name.
#[derive(Clone, Copy)]
pub(crate) struct Invocation<'a> {
    pub guard_prefix: usize,
    pub argv: &'a [String],
    pub env: &'a BTreeMap<String, String>,
    pub cwd: Option<&'a WorkspacePath>,
    pub timeout_ms: Option<u64>,
    pub redirect: Redirect<'a>,
    pub network: NetworkPolicy,
    pub read_only_workspace: bool,
    pub workspace_artifacts: Option<private_outputs::WorkspaceArtifacts<'a>>,
    pub outputs: &'a [WorkspacePath],
    pub success_exit_codes: &'a [i32],
    pub lease: Option<&'a crate::ExecutionPermit>,
    /// Run under the file access trace helper.
    pub trace: Option<&'a crate::access_trace::Wrapper>,
}

/// How a child's stdout and stderr are consumed.
#[derive(Clone, Copy)]
enum Capture<'a> {
    /// Drain each pipe into the CAS and nowhere else.
    Cached,
    /// Mirror each pipe to this process's own stdout/stderr while
    /// capturing it into the CAS.
    Streaming,
    /// Report each chunk to a caller while retaining it in the CAS.
    Observed {
        stream_to_parent: bool,
        observer: &'a dyn ActionOutputObserver,
    },
}

fn open_redirect_file(
    path: &WorkspacePath,
    workspace_root: &Path,
    checked: bool,
) -> Result<std::fs::File> {
    let absolute = path.resolve(workspace_root);
    if let Some(parent) = absolute.parent() {
        std::fs::create_dir_all(parent).map_err(|source| Error::FileAction {
            action: "create_parent_dir",
            path: path.as_str().to_string(),
            source,
        })?;
    }
    let open = || {
        if !checked {
            return std::fs::File::create(&absolute);
        }
        let mut options = std::fs::OpenOptions::new();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(&absolute)?;
        private_outputs::check_redirect_file(&file.metadata()?)?;
        file.set_len(0)?;
        Ok(file)
    };
    open().map_err(|source| Error::FileAction {
        action: "redirect_output",
        path: path.as_str().to_string(),
        source,
    })
}

/// Streams sharing a destination path share a single file handle.
fn open_redirects(
    redirect: Redirect,
    workspace_root: &Path,
    checked: bool,
) -> Result<(Option<std::fs::File>, Option<std::fs::File>)> {
    let stdout_file = match redirect.stdout {
        Some(path) => Some(open_redirect_file(path, workspace_root, checked)?),
        None => None,
    };
    let stderr_file = match redirect.stderr {
        Some(path) => Some(if redirect.stdout == Some(path) {
            stdout_file
                .as_ref()
                .expect("stdout redirect open when stderr merges into it")
                .try_clone()
                .map_err(|source| Error::FileAction {
                    action: "redirect_output",
                    path: path.as_str().to_string(),
                    source,
                })?
        } else {
            open_redirect_file(path, workspace_root, checked)?
        }),
        None => None,
    };
    Ok((stdout_file, stderr_file))
}

/// Spawn attempts after the first while the program is still busy.
const BUSY_EXECUTABLE_RETRIES: u32 = 8;

/// Spawn `command`, retrying while the kernel reports its program busy.
///
/// A child forked by a concurrent action inherits, until its own exec, any
/// descriptor open at that moment, including one Struo holds while copying an
/// executable input into a sandbox. Executing that copy then fails with
/// `ETXTBSY` although nothing writes it anymore. The failed exec started
/// nothing, so trying again once the other child has exec'd is safe.
async fn spawn_retrying_busy(
    command: &mut Command,
    network: NetworkPolicy,
    stdout: Option<std::fs::File>,
    stderr: Option<std::fs::File>,
    workspace: &Path,
    lease_scope: Option<&crate::local_state::LeaseInheritance>,
    jobserver: Option<&crate::resources::JobserverClient>,
) -> std::io::Result<GroupChild> {
    let (stdout, stderr) = (stdout.as_ref(), stderr.as_ref());
    let mut delay = std::time::Duration::from_millis(2);
    for _ in 0..BUSY_EXECUTABLE_RETRIES {
        match spawn(
            command,
            network,
            stdout,
            stderr,
            workspace,
            lease_scope,
            jobserver,
        ) {
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                debug!(%error, delay_ms = delay.as_millis(), "retrying busy executable");
                tokio::time::sleep(delay).await;
                delay *= 2;
            }
            result => return result,
        }
    }
    spawn(
        command,
        network,
        stdout,
        stderr,
        workspace,
        lease_scope,
        jobserver,
    )
}

fn spawn(
    command: &mut Command,
    network: NetworkPolicy,
    stdout: Option<&std::fs::File>,
    stderr: Option<&std::fs::File>,
    workspace: &Path,
    lease_scope: Option<&crate::local_state::LeaseInheritance>,
    jobserver: Option<&crate::resources::JobserverClient>,
) -> std::io::Result<GroupChild> {
    let leases = match lease_scope {
        Some(crate::local_state::LeaseInheritance::Scoped(family)) => {
            crate::local_state::inheritance_scoped(workspace, family.as_ref())?
        }
        Some(crate::local_state::LeaseInheritance::AllActive) | None => {
            crate::local_state::inheritance(workspace)?
        }
    };
    #[cfg(target_os = "macos")]
    {
        let _ = network;
        // Avoid running libSystem fork handlers in a multithreaded process.
        GroupChild::spawn_native_with_leases(
            command.as_std(),
            stdout,
            stderr,
            &leases,
            jobserver.map(crate::resources::JobserverClient::raw_fd),
        )?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "local execution requires posix_spawn working-directory support",
            )
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(all(feature = "linux-posix-spawn", target_os = "linux", target_env = "gnu"))]
        if !network.is_denied() {
            if let Some(child) = GroupChild::spawn_native_with_leases(
                command.as_std(),
                stdout,
                stderr,
                &leases,
                jobserver.map(crate::resources::JobserverClient::raw_fd),
            )? {
                return Ok(child);
            }
        }
        let _ = network;
        crate::local_state::attach(command, leases);
        #[cfg(unix)]
        if let Some(client) = jobserver {
            client.inherit_on_exec(command);
        }
        #[cfg(not(unix))]
        let _ = jobserver;
        let stdio = |file: Option<&std::fs::File>| {
            file.map_or_else(
                || Ok(Stdio::piped()),
                |file| file.try_clone().map(Stdio::from),
            )
        };
        command.stdout(stdio(stdout)?);
        command.stderr(stdio(stderr)?);
        GroupChild::spawn(command)
    }
}

pub(crate) async fn execute_command(
    invocation: Invocation<'_>,
    workspace_root: &Path,
    cache: &CacheProvider,
) -> Result<ActionResult> {
    Box::pin(spawn_and_capture(
        invocation,
        workspace_root,
        cache,
        Capture::Cached,
    ))
    .await
}

pub(crate) async fn execute_command_streaming(
    invocation: Invocation<'_>,
    workspace_root: &Path,
    cache: &CacheProvider,
) -> Result<ActionResult> {
    Box::pin(spawn_and_capture(
        invocation,
        workspace_root,
        cache,
        Capture::Streaming,
    ))
    .await
}

pub(crate) async fn execute_command_observed(
    invocation: Invocation<'_>,
    workspace_root: &Path,
    cache: &CacheProvider,
    stream_to_parent: bool,
    observer: &dyn ActionOutputObserver,
) -> Result<ActionResult> {
    Box::pin(spawn_and_capture(
        invocation,
        workspace_root,
        cache,
        Capture::Observed {
            stream_to_parent,
            observer,
        },
    ))
    .await
}

/// Replaces each secret marker in `env` with the value the action's observer
/// grants, and returns a redactor for the granted values. Without an
/// observer nobody can attribute the grant, so it fails.
async fn grant_secrets(
    env: &mut BTreeMap<String, String>,
    capture: Capture<'_>,
) -> Result<crate::Redactor> {
    let mut granted_values = crate::Redactor::default();
    for value in env.values_mut() {
        let Some(name) = crate::secret_marker_name(value).map(str::to_owned) else {
            continue;
        };
        let Capture::Observed { observer, .. } = capture else {
            return Err(Error::SecretsUnavailable {
                reason: format!(
                    "secret `{name}` needs a run that records who it is handed to; run the action as a graph target"
                ),
            });
        };
        let granted = observer
            .grant_secret(&name)
            .await
            .map_err(|reason| Error::SecretsUnavailable { reason })?;
        granted_values.add(&name, &granted);
        granted.expose().clone_into(value);
    }
    Ok(granted_values)
}

/// Spawn one child under the workspace and collect its result.
///
/// The cached and streaming paths differ only in how the two pipes are
/// drained, so they share this body; keeping them as separate copies let
/// the spawn setup drift between them.
#[allow(clippy::too_many_lines)]
async fn spawn_and_capture(
    invocation: Invocation<'_>,
    workspace_root: &Path,
    cache: &CacheProvider,
    capture: Capture<'_>,
) -> Result<ActionResult> {
    let Invocation {
        argv,
        env,
        timeout_ms,
        redirect,
        network,
        read_only_workspace,
        trace,
        ..
    } = invocation;
    let mut argv = resolve_execution_argv(argv, workspace_root);
    let mut env = resolve_execution_env(env, workspace_root);
    let granted = grant_secrets(&mut env, capture).await?;
    let jobserver = invocation
        .lease
        .filter(|_| !read_only_workspace)
        .and_then(crate::ExecutionPermit::jobserver_client);
    if let Some(client) = &jobserver {
        inject_jobserver_env(&mut env, &client.makeflags);
    }
    let scratch = private_outputs::prepare_scratch(invocation, &mut argv)?;
    let scratch_path = scratch.as_ref().map(|(_, path)| path);
    let (program, rest) = argv.split_first().ok_or(Error::EmptyArgv)?;
    tracing::Span::current().record("program", tracing::field::display(program));

    let (mut command, reads) = if let Some(helpers) = env.remove(tools::POLICY) {
        if trace.is_some() || read_only_workspace {
            return Err(crate::Executor::Local
                .unsupported("tool isolation with tracing or read-only workspace"));
        }
        let (guard, child) = argv.split_at(invocation.guard_prefix);
        let (program, rest) = child.split_first().ok_or(Error::EmptyArgv)?;
        let mut command =
            tools::command(workspace_root, program, rest, &helpers, network, &mut env).map_err(
                |source| Error::Spawn {
                    program: program.to_owned(),
                    source,
                },
            )?;
        if let Some((guard, prefix)) = guard.split_first() {
            // Only the guard can read its private manifest and measure the installation.
            let sandbox = command.into_std();
            command = Command::new(guard);
            command
                .args(prefix)
                .arg(sandbox.get_program())
                .args(sandbox.get_args());
        }
        (command, None)
    } else if let Some(scratch) = scratch_path.filter(|_| read_only_workspace) {
        if trace.is_some() {
            return Err(
                crate::Executor::Local.unsupported("read-only-workspace with access tracing")
            );
        }
        read_only_command(program, rest, workspace_root, scratch, network, &mut env)?
    } else {
        match trace {
            Some(helper) => (
                isolation::traced_command(network, helper, program, rest)?,
                None,
            ),
            None => (isolation::command(network, program, rest)?, None),
        }
    };
    if !read_only_workspace {
        command.env_clear();
        for (k, v) in &env {
            command.env(k, v);
        }
    }
    command.stdin(Stdio::null());
    let (stdout, stderr) = open_redirects(
        if read_only_workspace {
            Redirect::default()
        } else {
            redirect
        },
        workspace_root,
        invocation.workspace_artifacts.is_some(),
    )?;
    let command_cwd = private_outputs::prepare(invocation, workspace_root, scratch_path, program)?;
    command.current_dir(&command_cwd);
    debug!(
        program = %program,
        arg_count = rest.len(),
        env_count = env.len(),
        cwd = %command_cwd.display(),
        timeout_ms,
        network_denied = network.is_denied(),
        "spawning local command"
    );

    let started = std::time::Instant::now();
    let lease_scope = invocation
        .lease
        .map(crate::ExecutionPermit::local_state_lease);
    let mut group = spawn_retrying_busy(
        &mut command,
        network,
        stdout,
        stderr,
        workspace_root,
        lease_scope,
        jobserver.as_ref(),
    )
    .await
    .map_err(|source| Error::Spawn {
        program: program.clone(),
        source,
    })?;
    let stdout_pipe = group.take_stdout();
    let stderr_pipe = group.take_stderr();
    // A remote upload can outlast the pipe drain deadline even after EOF.
    let local_cache = cache.local_tier();
    let pipes = capture::capture_pipes(
        capture,
        &local_cache,
        stdout_pipe,
        stderr_pipe,
        redirect,
        (!granted.is_empty()).then_some(&granted),
    );
    let (status, (mut stdout, mut stderr)) =
        Box::pin(supervise::supervise(group, program, timeout_ms, pipes)).await?;
    if let Some(lease) = invocation.lease {
        lease.rebalance_jobserver();
    }
    if let Some(scratch) = scratch_path {
        crate::access_trace::tracked::complete(reads, scratch);
    }
    if read_only_workspace {
        restore_redirects(redirect, &mut stdout, &mut stderr, workspace_root, cache).await?;
    }
    let exit_code = status.code().unwrap_or(-1);
    let captured_outputs = private_outputs::capture(
        invocation,
        scratch.as_ref().map(|(owner, _)| owner),
        workspace_root,
        cache,
        exit_code,
    )
    .await?;
    debug!(
        program = %program,
        exit_code,
        duration_ms = started.elapsed().as_millis(),
        "local command finished"
    );
    let digests: Vec<_> = [stdout, stderr].into_iter().flatten().collect();
    cache.publish_blobs(&digests).await?;
    Ok(ActionResult {
        exit_code,
        stdout,
        stderr,
        outputs: captured_outputs,
    })
}

fn read_only_scratch(
    program: &str,
) -> Result<(std::sync::Arc<tempfile::TempDir>, std::path::PathBuf)> {
    let spawn_error = |source| Error::Spawn {
        program: program.to_string(),
        source,
    };
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let scratch = builder.tempdir().map_err(spawn_error)?;
    let path = std::fs::canonicalize(scratch.path()).map_err(spawn_error)?;
    Ok((std::sync::Arc::new(scratch), path))
}

fn read_only_command(
    program: &str,
    arguments: &[String],
    workspace: &Path,
    scratch: &Path,
    network: NetworkPolicy,
    env: &mut BTreeMap<String, String>,
) -> Result<(Command, Option<crate::access_trace::tracked::TraceDir>)> {
    let path = scratch.to_string_lossy().into_owned();
    env.insert("TMPDIR".into(), path.clone());
    env.insert("TMP".into(), path.clone());
    env.insert("TEMP".into(), path.clone());
    env.entry("HOME".into()).or_insert(path);
    let reads = crate::access_trace::tracked::start(scratch).map_err(|source| Error::Spawn {
        program: program.to_string(),
        source,
    })?;
    let command = read_only::command(
        program,
        arguments,
        workspace,
        scratch,
        network,
        env,
        network == NetworkPolicy::BindOnly,
        reads.as_ref(),
    )?;
    Ok((command, reads))
}

async fn restore_redirects(
    redirect: Redirect<'_>,
    stdout: &mut Option<struo_cas::Digest>,
    stderr: &mut Option<struo_cas::Digest>,
    workspace_root: &Path,
    cache: &CacheProvider,
) -> Result<()> {
    let mut redirected = ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs: BTreeMap::new(),
    };
    for (destination, digest) in [(redirect.stdout, stdout), (redirect.stderr, stderr)] {
        if let (Some(destination), Some(value)) = (destination, *digest) {
            redirected.outputs.insert(destination.to_string(), value);
            *digest = None;
        }
    }
    crate::outputs::restore_streams(&redirected, workspace_root, cache).await
}

fn has_jobserver_flag(value: &str) -> bool {
    value.contains("--jobserver-auth") || value.contains("--jobserver-fds")
}

fn inject_jobserver_env(env: &mut BTreeMap<String, String>, auth: &str) {
    if env
        .get("MAKEFLAGS")
        .is_some_and(|value| has_jobserver_flag(value))
        || env
            .get("CARGO_MAKEFLAGS")
            .is_some_and(|value| has_jobserver_flag(value))
    {
        return;
    }
    match env.get_mut("MAKEFLAGS") {
        Some(existing) if !existing.is_empty() => {
            existing.push(' ');
            existing.push_str(auth);
        }
        Some(existing) => {
            existing.push_str(auth);
        }
        None => {
            env.insert("MAKEFLAGS".into(), auth.to_owned());
        }
    }
}
