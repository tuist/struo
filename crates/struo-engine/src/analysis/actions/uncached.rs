use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result};
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{
    resolve_execution_argv, resolve_execution_env, Action, ActionOutputObserver, SandboxMode,
    WorkspacePath,
};
use tokio::process::Command;

use super::{
    capture_step, explain_missing_output, legacy_outputs, render_execution_error, uncached_process,
    Producers,
};

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_declared(
    context: &super::DeclaredActionContext<'_>,
    action: &Action,
    declared: &struo_frontend::analysis::DeclaredAction,
    lease: &struo_core::ExecutionPermit,
    requested: &BTreeMap<String, u32>,
    artifacts: &mut BTreeMap<String, Digest>,
) -> Result<ActionResult> {
    let touched = super::touched_paths(declared);
    context
        .producers
        .invalidate_verified_outputs(touched.iter().map(super::TouchedPath::path));
    if let Some(cache) = context.source_digest_cache {
        cache.forget_outputs(touched.iter().map(super::TouchedPath::path));
    }
    if let Some(machine) = &declared.machine {
        return Box::pin(execute_on_machine(
            machine, context, action, declared, lease,
        ))
        .await;
    }
    if !declared.secrets.is_empty() {
        return execute_with_secrets(context, action, declared, lease, requested).await;
    }
    if !requested.is_empty() {
        let limits = requested
            .iter()
            .map(|(path, &limit)| Ok((WorkspacePath::try_from(path.as_str())?, limit)))
            .collect::<Result<_>>()?;
        let receipts = std::sync::OnceLock::new();
        let capture = if declared.private_artifact_outputs {
            struo_core::OutputCapture::WorkspacePrivateArtifacts {
                limits: &limits,
                receipts: &receipts,
            }
        } else {
            struo_core::OutputCapture::PrivateArtifacts {
                limits: &limits,
                receipts: &receipts,
            }
        };
        let result = super::provider::execute(
            action,
            context.workspace,
            context.cache,
            context.output_observer,
            lease.clone(),
            &declared.clean_paths,
            &declared.create_dirs,
            &declared.arg_files,
            capture,
            false,
            declared.cacheable,
        )
        .await?;
        if let Some(receipts) = receipts.into_inner() {
            artifacts.extend(
                receipts
                    .into_iter()
                    .map(|(path, digest)| (path.as_str().to_owned(), digest)),
            );
        }
        return Ok(result);
    }
    if matches!(
        action,
        Action::RunCommand {
            sandbox: SandboxMode::Inputs | SandboxMode::CopiedInputs,
            ..
        }
    ) && (!declared.clean_paths.is_empty()
        || !declared.create_dirs.is_empty()
        || !declared.arg_files.is_empty())
    {
        let mut result = super::provider::execute(
            action,
            context.workspace,
            context.cache,
            context.output_observer,
            lease.clone(),
            &declared.clean_paths,
            &declared.create_dirs,
            &declared.arg_files,
            if declared.intermediate {
                struo_core::OutputCapture::Leave
            } else {
                struo_core::OutputCapture::Store
            },
            false,
            declared.cacheable,
        )
        .await?;
        if declared.intermediate && result.exit_code == 0 {
            let Action::RunCommand { outputs, .. } = action else {
                unreachable!()
            };
            result.outputs = capture_uncached_outputs_admitted(
                outputs,
                context.workspace,
                context.cache,
                Some(lease),
                Some((context.producers, context.identifier)),
            )
            .await?;
        }
        return Ok(result);
    }
    if struo_core::resolve_executor(action)? == struo_core::Executor::Local {
        return struo_core::with_execution_permit(
            lease.clone(),
            Box::pin(run_uncached_action_admitted(
                action,
                context.workspace,
                context.cache,
                context.output_observer,
                declared.inherit_parent_env,
                declared.intermediate,
                Some(lease.clone()),
                Some((context.producers, context.identifier)),
                requested,
                artifacts,
            )),
        )
        .await;
    }
    let result = super::provider::execute(
        action,
        context.workspace,
        context.cache,
        None,
        lease.clone(),
        &declared.clean_paths,
        &declared.create_dirs,
        &declared.arg_files,
        struo_core::OutputCapture::Store,
        false,
        declared.cacheable,
    )
    .await?;
    super::provider::replay_output(
        &result,
        context.cache,
        context.output_observer,
        context.workspace,
        lease,
        &declared.ready_outputs,
    )
    .await?;
    Ok(result)
}

async fn execute_on_machine(
    machine: &struo_core::MachineUse,
    context: &super::DeclaredActionContext<'_>,
    action: &Action,
    declared: &struo_frontend::analysis::DeclaredAction,
    lease: &struo_core::ExecutionPermit,
) -> Result<ActionResult> {
    // Machines run at the same time, so each command reports as its own target.
    let own = context.producers.output_of(context.target_id);
    let forward = match &own {
        Some(own) => Some(own.as_ref() as &dyn ActionOutputObserver),
        None => context.output_observer,
    };
    let (observer, _) = super::readiness::Observer::new(&declared.ready_outputs, forward);
    let ran = context
        .producers
        .machines()
        .run(
            machine,
            action,
            context.workspace,
            context.cache,
            Some(&observer),
            lease.clone(),
        )
        .await;
    observer.finish();
    let mut result = match ran {
        Ok(result) => result,
        Err(error) => return Err(render_execution_error(error, context.cache).await),
    };
    if let Err(error) = action.normalize_result(&mut result) {
        return Err(render_execution_error(error, context.cache).await);
    }
    if result.exit_code == 0 {
        let Action::RunCommand { outputs, .. } = action else {
            unreachable!("only commands run on a machine")
        };
        result.outputs = capture_uncached_outputs_admitted(
            outputs,
            context.workspace,
            context.cache,
            Some(lease),
            Some((context.producers, context.identifier)),
        )
        .await?;
    }
    Ok(result)
}

/// Runs an action that declared secrets on this machine, through the one
/// path that asks its observer for each value when the process starts. The
/// executor redacts the output it stores and reports; this also redacts an
/// error message.
async fn execute_with_secrets(
    context: &super::DeclaredActionContext<'_>,
    action: &Action,
    declared: &struo_frontend::analysis::DeclaredAction,
    lease: &struo_core::ExecutionPermit,
    requested: &BTreeMap<String, u32>,
) -> Result<ActionResult> {
    anyhow::ensure!(
        requested.is_empty() && !declared.private_artifact_outputs,
        "an action that uses secrets can't produce private artifacts; split the step that needs the secret into its own action"
    );
    anyhow::ensure!(
        !declared.inherit_parent_env,
        "an action that uses secrets can't inherit this process's environment; declare the variables it needs in env"
    );
    anyhow::ensure!(
        struo_core::resolve_executor(action)? == struo_core::Executor::Local,
        "actions that use secrets run only on this machine, so their values never leave it; run this target without a remote execution provider"
    );
    let broker = context
        .producers
        .secret_broker(context.workspace)
        .map_err(|reason| anyhow::anyhow!("secrets are unavailable in this run: {reason}"))?;
    let observer = super::secret_grants::SecretObserver::new(
        broker,
        &declared.secrets.by_variable,
        struo_core::AccessSubject::Action {
            target_id: context.target_id.to_owned(),
            verb: context.verb.to_owned(),
            action_index: u32::try_from(context.index).unwrap_or(u32::MAX),
            attempt: 1,
        },
        context.output_observer,
    );
    let result = super::provider::execute(
        action,
        context.workspace,
        context.cache,
        Some(&observer),
        lease.clone(),
        &declared.clean_paths,
        &declared.create_dirs,
        &declared.arg_files,
        struo_core::OutputCapture::Store,
        false,
        false,
    )
    .await;
    result.map_err(|error| {
        // Keep the error's type when it quotes no value, so callers can
        // still tell, for example, an unavailable toolchain apart.
        let message = format!("{error:#}");
        let redacted = observer.redact(&message);
        if redacted == message {
            error
        } else {
            anyhow::anyhow!("{redacted}")
        }
    })
}

#[cfg(test)]
pub(super) async fn run_uncached_action(
    action: &Action,
    workspace: &Path,
    cache: &CacheProvider,
    inherit_parent_env: bool,
) -> Result<ActionResult> {
    run_uncached_action_admitted(
        action,
        workspace,
        cache,
        None,
        inherit_parent_env,
        false,
        None,
        None,
        &BTreeMap::new(),
        &mut BTreeMap::new(),
    )
    .await
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn run_uncached_action_admitted(
    action: &Action,
    workspace: &Path,
    cache: &CacheProvider,
    observer: Option<&dyn ActionOutputObserver>,
    inherit_parent_env: bool,
    intermediate: bool,
    lease: Option<struo_core::ExecutionPermit>,
    producers: Option<(&Producers, &str)>,
    requested: &BTreeMap<String, u32>,
    artifacts: &mut BTreeMap<String, Digest>,
) -> Result<ActionResult> {
    match action {
        Action::RunCommand {
            argv,
            env,
            cwd,
            timeout_ms,
            outputs,
            stdout_path,
            stderr_path,
            sandbox,
            network,
            ..
        } => {
            // Network denial is enforced only by the core runner, so a command
            // that asks for it must not take the direct spawn below.
            if *sandbox != SandboxMode::Off
                || network.is_denied()
                || struo_core::resolve_executor(action)? != struo_core::Executor::Local
            {
                if inherit_parent_env {
                    anyhow::bail!(if network.is_denied() {
                        "inherit_parent_env cannot be combined with network = \"deny\"; remove one of them"
                    } else {
                        "inherit_parent_env is available only when the action sandbox is off"
                    });
                }
                // Intermediate outputs are read only by later actions of the
                // same target, so they need no restorable copy in the cache.
                if intermediate
                    && struo_core::resolve_executor(action)? == struo_core::Executor::Local
                {
                    return run_sandboxed(
                        action, outputs, workspace, cache, observer, lease, producers,
                    )
                    .await;
                }
                return run_core_admitted(action, workspace, cache, observer, lease).await;
            }
            let argv = resolve_execution_argv(argv, workspace);
            let env = resolve_execution_env(env, workspace);
            let (program, rest) = argv
                .split_first()
                .ok_or_else(|| anyhow::anyhow!("declared action has empty argv"))?;
            let mut command = Command::new(program);
            command.args(rest);
            if !inherit_parent_env {
                command.env_clear();
            }
            for (key, value) in &env {
                command.env(key, value);
            }
            command.stdin(Stdio::null());
            command.current_dir(
                cwd.as_ref()
                    .map_or_else(|| workspace.to_path_buf(), |path| path.resolve(workspace)),
            );
            struo_core::inherit_workspace_execution_lease(workspace, &mut command)?;
            command.kill_on_drop(true);

            if !requested.is_empty() {
                let workspace = workspace.to_path_buf();
                let paths = requested.keys().cloned().collect::<Vec<_>>();
                capture_step(lease.as_ref(), move || {
                    for path in paths {
                        validate_artifact_parent(&workspace, &path)?;
                        match std::fs::symlink_metadata(workspace.join(&path)) {
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(error) => return Err(error).with_context(|| format!("checking planner output `{path}` before launch")),
                            Ok(_) => anyhow::bail!("planner output `{path}` already exists before launch; declare it in clean_paths"),
                        }
                    }
                    Ok(())
                })
                .await??;
            }
            let mut result = if stdout_path.is_some() || stderr_path.is_some() {
                run_uncached_redirected(
                    command,
                    stdout_path.as_deref(),
                    stderr_path.as_deref(),
                    *timeout_ms,
                    workspace,
                    cache,
                    observer,
                )
                .await?
            } else {
                run_uncached_unredirected(command, *timeout_ms, cache, observer).await?
            };
            if let Err(error) = action.normalize_result(&mut result) {
                return Err(render_execution_error(error, cache).await);
            }
            if result.exit_code == 0 {
                let captured = capture_outputs(
                    outputs,
                    workspace,
                    cache,
                    lease.as_ref(),
                    producers,
                    requested,
                    artifacts,
                )
                .await;
                result.outputs = match captured {
                    Ok(outputs) => outputs,
                    Err(error) => {
                        return Err(explain_missing_output(error, result.stderr, cache).await)
                    }
                };
            }
            Ok(result)
        }
        Action::WriteFile { .. }
        | Action::CopyPath { .. }
        | Action::LinkPath { .. }
        | Action::MaterializeHostFile { .. }
        | Action::MaterializeHostTree { .. }
        | Action::PreparePath { .. }
        | Action::WriteTreeDigest { .. }
        | Action::MergeTestCoverage { .. }
        | Action::WriteArchive { .. }
        | Action::ExtractArchive { .. }
        | Action::ExtractZip { .. }
        | Action::GitAcquire { .. }
        | Action::FetchResponse { .. }
        | Action::Download { .. }
        | Action::DownloadFile { .. } => {
            run_core_admitted(action, workspace, cache, observer, lease).await
        }
    }
}

/// Run a local sandboxed command with intermediate outputs and record them the
/// way unsandboxed uncached commands do, instead of storing them in the cache.
async fn run_sandboxed(
    action: &Action,
    outputs: &[WorkspacePath],
    workspace: &Path,
    cache: &CacheProvider,
    observer: Option<&dyn ActionOutputObserver>,
    lease: Option<struo_core::ExecutionPermit>,
    producers: Option<(&Producers, &str)>,
) -> Result<ActionResult> {
    let mut result = match struo_core::run_uncached_admitted_leaving_outputs(
        action,
        workspace,
        cache,
        observer,
        lease.clone(),
    )
    .await
    {
        Ok(result) => result,
        Err(error) => return Err(render_execution_error(error, cache).await),
    };
    if result.exit_code == 0 {
        result.outputs =
            capture_uncached_outputs_admitted(outputs, workspace, cache, lease.as_ref(), producers)
                .await?;
    }
    Ok(result)
}

async fn run_core_admitted(
    action: &Action,
    workspace: &Path,
    cache: &CacheProvider,
    observer: Option<&dyn ActionOutputObserver>,
    lease: Option<struo_core::ExecutionPermit>,
) -> Result<ActionResult> {
    let result = match lease {
        Some(lease) => {
            struo_core::run_uncached_admitted(action, workspace, cache, false, observer, lease)
                .await
        }
        None => struo_core::run_uncached(action, workspace, cache, false).await,
    };
    match result {
        Ok(result) => Ok(result),
        Err(error) => Err(render_execution_error(error, cache).await),
    }
}

/// Run an uncacheable command that writes no stream to a file. Stdout goes to
/// the observer as it is printed and is never kept; only stderr is retained,
/// for failure diagnostics.
async fn run_uncached_unredirected(
    mut command: Command,
    timeout_ms: Option<u64>,
    cache: &CacheProvider,
    observer: Option<&dyn ActionOutputObserver>,
) -> Result<ActionResult> {
    command.stdout(observer.map_or_else(Stdio::null, |_| Stdio::piped()));
    command.stderr(Stdio::piped());
    let mut group =
        uncached_process::ProcessGroup::spawn(&mut command, "spawning declared action")?;
    let stdout_pipe = group.take_stdout();
    let stderr_pipe = group
        .take_stderr()
        .context("capturing declared action stderr")?;
    let wait = group.wait(stdout_pipe, Some(stderr_pipe), cache, observer);
    let (status, stderr) = match timeout_ms {
        Some(ms) => tokio::time::timeout(Duration::from_millis(ms), wait)
            .await
            .with_context(|| format!("declared action timed out after {ms}ms"))??,
        None => wait.await?,
    };
    Ok(ActionResult {
        exit_code: status.code().unwrap_or(-1),
        stdout: None,
        stderr: Some(stderr.context("capturing declared action stderr")?),
        outputs: BTreeMap::new(),
    })
}

/// Run an uncacheable command whose stdout and/or stderr are redirected
/// into declared output files. Redirected streams go straight to disk and
/// are captured later as ordinary outputs; a non-redirected stderr is
/// still piped and retained for failure diagnostics.
async fn run_uncached_redirected(
    mut command: Command,
    stdout_path: Option<&WorkspacePath>,
    stderr_path: Option<&WorkspacePath>,
    timeout_ms: Option<u64>,
    workspace: &Path,
    cache: &CacheProvider,
    observer: Option<&dyn ActionOutputObserver>,
) -> Result<ActionResult> {
    let stdout_file = match stdout_path {
        Some(path) => Some(open_redirect_file(path, workspace)?),
        None => None,
    };
    let stderr_file = match stderr_path {
        Some(path) => Some(if stdout_path == Some(path) {
            stdout_file
                .as_ref()
                .expect("stdout redirect open when stderr merges into it")
                .try_clone()
                .with_context(|| format!("cloning redirect handle for `{}`", path.as_str()))?
        } else {
            open_redirect_file(path, workspace)?
        }),
        None => None,
    };
    // A redirected stdout goes to its file, otherwise to the observer.
    command.stdout(match stdout_file {
        Some(file) => Stdio::from(file),
        None => observer.map_or_else(Stdio::null, |_| Stdio::piped()),
    });
    let capture_stderr = stderr_file.is_none();
    command.stderr(stderr_file.map_or_else(Stdio::piped, Stdio::from));

    let mut group =
        uncached_process::ProcessGroup::spawn(&mut command, "spawning redirected declared action")?;
    let stdout_pipe = group.take_stdout();
    let stderr_pipe = group.take_stderr();
    let wait = group.wait(stdout_pipe, stderr_pipe, cache, observer);
    let (status, stderr_blob) = match timeout_ms {
        Some(ms) => tokio::time::timeout(Duration::from_millis(ms), wait)
            .await
            .with_context(|| format!("declared action timed out after {ms}ms"))??,
        None => wait.await?,
    };
    debug_assert_eq!(capture_stderr, stderr_blob.is_some());
    Ok(ActionResult {
        exit_code: status.code().unwrap_or(-1),
        stdout: None,
        stderr: stderr_blob,
        outputs: BTreeMap::new(),
    })
}

fn open_redirect_file(path: &WorkspacePath, workspace: &Path) -> Result<std::fs::File> {
    let absolute = path.resolve(workspace);
    if let Some(parent) = absolute.parent() {
        std::fs::create_dir_all(parent).with_context(|| {
            format!("creating parent directory for redirect `{}`", path.as_str())
        })?;
    }
    std::fs::File::create(&absolute)
        .with_context(|| format!("creating redirect output `{}`", path.as_str()))
}

#[cfg(test)]
pub(super) async fn capture_uncached_outputs(
    outputs: &[WorkspacePath],
    workspace: &Path,
    cache: &CacheProvider,
) -> Result<BTreeMap<String, Digest>> {
    capture_uncached_outputs_admitted(outputs, workspace, cache, None, None).await
}

pub(super) async fn capture_uncached_outputs_admitted(
    outputs: &[WorkspacePath],
    workspace: &Path,
    cache: &CacheProvider,
    lease: Option<&struo_core::ExecutionPermit>,
    producers: Option<(&Producers, &str)>,
) -> Result<BTreeMap<String, Digest>> {
    capture_outputs(
        outputs,
        workspace,
        cache,
        lease,
        producers,
        &BTreeMap::new(),
        &mut BTreeMap::new(),
    )
    .await
}

pub(super) fn validate_artifact_parent(workspace: &Path, path: &str) -> Result<()> {
    let mut parent = workspace.to_path_buf();
    let (components, _) = path.rsplit_once('/').unwrap_or(("", path));
    for component in Path::new(components).components() {
        parent.push(component);
        match std::fs::symlink_metadata(&parent) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => anyhow::bail!("planner output `{path}` has a symlink or non-directory parent"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("checking parent of planner output `{path}`"))
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
async fn capture_outputs(
    outputs: &[WorkspacePath],
    workspace: &Path,
    cache: &CacheProvider,
    lease: Option<&struo_core::ExecutionPermit>,
    producers: Option<(&Producers, &str)>,
    requested: &BTreeMap<String, u32>,
    artifacts: &mut BTreeMap<String, Digest>,
) -> Result<BTreeMap<String, Digest>> {
    let mut captured = BTreeMap::new();
    for output in outputs {
        let absolute = output.resolve(workspace);
        let limit = requested.get(output.as_str()).copied();
        let artifact_parent = limit.map(|_| (workspace.to_path_buf(), output.as_str().to_owned()));
        let metadata = match capture_step(lease, {
            let absolute = absolute.clone();
            let artifact_parent = artifact_parent.clone();
            move || {
                if let Some((workspace, path)) = artifact_parent {
                    validate_artifact_parent(&workspace, &path)?;
                }
                Ok::<_, anyhow::Error>(std::fs::symlink_metadata(absolute))
            }
        })
        .await??
        {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(struo_core::Error::MissingOutput {
                    path: output.as_str().to_string(),
                    stderr: None,
                }
                .into());
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("reading declared action output `{}`", output.as_str())
                });
            }
        };
        if artifact_parent.is_some() {
            anyhow::ensure!(
                metadata.is_file(),
                "planner output `{}` is not a regular file",
                output.as_str()
            );
        }
        if metadata.file_type().is_symlink() || metadata.is_dir() {
            let fingerprint = capture_step(lease, {
                let absolute = absolute.clone();
                move || legacy_outputs::fingerprint(&absolute)
            })
            .await??
            .with_context(|| {
                format!(
                    "declared output `{}` changed type during capture",
                    output.as_str()
                )
            })?;
            let digest = cache.put_blob(&fingerprint.bytes).await?;
            if let Some((producers, identifier)) = producers {
                producers.record_fingerprint(output.as_str(), digest, fingerprint.kind, identifier);
            }
            captured.insert(output.as_str().to_string(), digest);
            continue;
        }
        anyhow::ensure!(
            metadata.is_file(),
            "declared output `{}` is not a regular file",
            output.as_str()
        );
        let file = capture_step(lease, move || {
            if let Some((workspace, path)) = artifact_parent {
                validate_artifact_parent(&workspace, &path)?;
            }
            let mut options = std::fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            let file = options.open(absolute)?;
            anyhow::ensure!(file.metadata()?.is_file(), "output is not a regular file");
            Ok::<_, anyhow::Error>(file)
        })
        .await?
        .with_context(|| format!("opening declared action output `{}`", output.as_str()))?;
        let digest = if let Some(limit) = limit {
            let bytes = capture_step(lease, move || {
                let mut bytes = Vec::new();
                file.take(u64::from(limit) + 1).read_to_end(&mut bytes)?;
                Ok::<_, std::io::Error>(bytes)
            })
            .await??;
            anyhow::ensure!(
                bytes.len() <= limit as usize,
                "planner output `{}` exceeds its {limit} byte limit",
                output.as_str()
            );
            std::str::from_utf8(&bytes).context("planner output is not UTF-8")?;
            let digest = cache.local_tier().put_blob(&bytes).await?;
            artifacts.insert(output.as_str().to_owned(), digest);
            digest
        } else {
            cache.put_stream(tokio::fs::File::from_std(file)).await?
        };
        if let Some((producers, _)) = producers {
            #[cfg(unix)]
            let mode = std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o777;
            #[cfg(not(unix))]
            let mode = 0;
            producers.record_raw_file(output.as_str(), digest, mode);
        }
        captured.insert(output.as_str().to_string(), digest);
    }
    Ok(captured)
}
