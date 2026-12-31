//! Execution through a Tuist project's Remote Execution API service.
//!
//! Inputs become a content-addressed tree in the project's CAS; only blobs the
//! CAS is missing are uploaded. Outputs are read back from that CAS by digest
//! and installed through the same validated staging as other adapters.
//!
//! The service may run an action more than once, so only duplicate-safe
//! actions should be placed here.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::{FutureExt as _, StreamExt as _, TryStreamExt as _};
use struo_cas::{
    reapi, reapi_protobuf, ActionResult, CacheProvider, ReapiMessage as _, TuistExecution,
    DEFAULT_EXECUTION_TIMEOUT,
};
use tracing::Instrument as _;

use super::output_install::OutputStaging;
use super::path::Directory;
use super::{CommandFilesystemSetup, PreparedCommand};
use crate::{
    resolve_execution_env, Error, Executor, RemoteExecution, RemoteIoLimits, Result, WorkspacePath,
};

mod ahead;
mod command;
mod tree;

pub(super) use ahead::execute_ahead;

pub(super) const PROVIDER: &str = "tuist";
const PARALLEL_TRANSFERS: usize = 8;
/// Inputs at most this large are uploaded in groups rather than streamed.
const SMALL_INPUT_BYTES: u64 = 512 * 1024;
/// Bytes of small inputs one upload request carries, the cache's batch size.
const BATCH_INPUT_BYTES: u64 = 2 * 1024 * 1024;
/// Inputs not yet known to be in the CAS are sent without asking first when
/// they total at most this much: sending them costs less than the question.
const EAGER_INPUT_BYTES: u64 = 64 * 1024;
/// Tuist workers refuse actions that declare a longer timeout.
const MAX_TIMEOUT: Duration = Duration::from_millis(super::limits::tuist_limits::MAX_TIMEOUT_MS);
/// Largest output tree a Tuist worker returns.
const MAX_OUTPUT_TREE_BYTES: u64 = 4 * 1024 * 1024;
/// Search path for commands whose environment declares none. Workers resolve
/// a bare program name only through the action's own `PATH`.
const DEFAULT_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
/// Platform property that sizes the worker VM, in GB of guest memory.
const MEMORY_PROPERTY: &str = "tuist-memory-gb";
use super::limits::tuist_limits::VM_MEMORY_SIZES_GB;
const GIB: u64 = 1024 * 1024 * 1024;

/// The smallest VM that holds the action's declared CPU slots and memory, or
/// `None` for the default size, which keeps undeclared actions' digests. A
/// request beyond the account's limits gets the largest VM they hold: one VM
/// of `gb` takes `gb / 4` of the concurrency the account advertises.
fn vm_memory_gb(request: &crate::ResourceRequest, max_concurrency: usize) -> Option<u64> {
    let fits_account = |gb: &u64| usize::try_from(gb / 4).is_ok_and(|vms| vms <= max_concurrency);
    let sizes = VM_MEMORY_SIZES_GB.iter().copied().filter(fits_account);
    let needed = sizes.clone().find(|gb| {
        u64::try_from(request.cpu_slots).is_ok_and(|cpus| cpus <= gb / 2)
            && request.memory_bytes <= gb * GIB
    });
    needed
        .or_else(|| sizes.clone().next_back())
        .filter(|gb| *gb > VM_MEMORY_SIZES_GB[0])
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(super) async fn execute_command(
    remote: &RemoteExecution,
    command: PreparedCommand<'_>,
    workspace: &Path,
    cache: &CacheProvider,
    parent: bool,
    setup: CommandFilesystemSetup<'_>,
    bypass_cache: bool,
) -> Result<ActionResult> {
    let prepare_started = Instant::now();
    let executor = Executor::from_binding(remote)?.name();
    let execution = connect(remote, cache).await?;
    let limits = command
        .lease
        .as_ref()
        .map_or_else(RemoteIoLimits::default, crate::ExecutionPermit::io_limits);
    let (action_digest, input_tree, timeout) = prepare(
        &execution,
        remote,
        &command,
        setup,
        workspace,
        limits,
        bypass_cache,
        &super::ahead::RemoteOutputs::default(),
    )
    .await?;
    let prepare_ms = elapsed_ms(prepare_started);
    let lease = command.lease.as_ref();
    // The build may have started this action while its inputs downloaded.
    let started = (!bypass_cache)
        .then(|| execution.reach(&action_digest))
        .flatten();
    let joined = match started {
        Some(started) => started.await,
        None => None,
    };
    let ran_ahead = joined.is_some();
    let execute_started = Instant::now();
    let executed = match joined {
        Some(executed) => executed,
        None => {
            submit(
                &execution,
                &action_digest,
                &input_tree,
                workspace,
                lease,
                timeout,
                bypass_cache,
            )
            .await?
        }
    };
    let execute_ms = elapsed_ms(execute_started);
    let download_started = Instant::now();
    let result = executed.result;
    check_log(result.stdout_digest.as_ref(), &result.stdout_raw, limits)?;
    check_log(result.stderr_digest.as_ref(), &result.stderr_raw, limits)?;
    let mut logs = Logs::default();
    let outputs = if command.outputs.is_empty() || executed.timed_out {
        Ok(std::collections::BTreeMap::new())
    } else {
        install_outputs(
            &execution,
            cache,
            workspace,
            &command,
            &result,
            limits,
            !bypass_cache,
            &mut logs,
        )
        .instrument(tracing::debug_span!("remote_outputs", action_digest = %action_digest.hash))
        .await
    };
    let (stdout, stderr) = logs.finish(&execution, cache, &result).await?;
    if parent || executed.timed_out {
        for (digest, stream) in [(&stdout, Stream::Stdout), (&stderr, Stream::Stderr)] {
            if let Some(digest) = digest {
                forward(cache, workspace, digest, stream).await?;
            }
        }
    }
    if executed.timed_out {
        return Err(Error::Timeout(timeout.unwrap_or(DEFAULT_EXECUTION_TIMEOUT)));
    }
    let outputs = outputs?;
    tracing::debug!(
        executor,
        action_digest = %action_digest.hash,
        exit_code = result.exit_code,
        prepare_ms,
        execute_ms,
        ran_ahead,
        output_download_ms = elapsed_ms(download_started),
        "remote action completed"
    );
    Ok(ActionResult {
        exit_code: result.exit_code,
        stdout,
        stderr,
        outputs,
    })
}

/// Upload the inputs the service lacks and run the action, holding one of the
/// account's execution slots.
async fn submit(
    execution: &TuistExecution,
    action_digest: &reapi::Digest,
    input_tree: &tree::InputTree,
    workspace: &Path,
    lease: Option<&crate::ExecutionPermit>,
    timeout: Option<Duration>,
    bypass_cache: bool,
) -> Result<struo_cas::Executed> {
    let admission_started = Instant::now();
    // No capture reservation: results arrive as digests, and their files are
    // staged under a transfer permit sized to the real bytes. Reserving the
    // per-action capture allowance here capped remote work at a handful of
    // actions regardless of the account's concurrency. The slot is released
    // before the results download, which occupies no execution capacity.
    let _slot = execution.admit().await;
    let admission_ms = elapsed_ms(admission_started);
    let upload_started = Instant::now();
    upload_missing(execution, input_tree, workspace, lease, false).await?;
    tracing::debug!(
        executor = PROVIDER,
        action_digest = %action_digest.hash,
        admission_ms,
        input_upload_ms = elapsed_ms(upload_started),
        "executing remote action"
    );
    match execution
        .execute(action_digest, timeout, bypass_cache)
        .await
    {
        Err(error) if error.is_not_found() => {
            tracing::debug!(
                executor = PROVIDER,
                "inputs left the execution CAS before the action ran; uploading them again"
            );
            execution.forget_present();
            upload_missing(execution, input_tree, workspace, lease, true).await?;
            Ok(execution
                .execute(action_digest, timeout, bypass_cache)
                .await?)
        }
        executed => Ok(executed?),
    }
}

async fn connect(remote: &RemoteExecution, cache: &CacheProvider) -> Result<TuistExecution> {
    let config_error = |message: String| Error::RemoteProviderConfig {
        provider: remote.provider.clone(),
        message,
    };
    let generic = Executor::from_binding(remote)? == Executor::Reapi;
    // A cache without a credential cannot run anything remotely; say why.
    if let Some(error) = cache.missing_credential() {
        return Err(Error::Cas(error));
    }
    let CacheProvider::Tuist(tuist) = cache else {
        return Err(config_error(if generic {
            "REAPI remote execution needs a grpc:// or grpcs:// service, and reads inputs from its CAS; set infrastructure.cache to the same reapi infrastructure".into()
        } else {
            "Tuist remote execution reads inputs from the project's Tuist cache; set infrastructure.cache to the same Tuist infrastructure".into()
        }));
    };
    match (generic, tuist.reapi_config()) {
        (true, Some(config)) => {
            if config.provider_name != remote.provider {
                return Err(config_error(format!(
                    "execution uses reapi infrastructure `{}` but the cache uses `{}`; bind infrastructure.cache and infrastructure.execution to the same reapi infrastructure",
                    remote.provider, config.provider_name
                )));
            }
            return Ok(tuist.execution().await?);
        }
        (true, None) => {
            return Err(config_error(
                "REAPI remote execution needs a grpc:// or grpcs:// service, and reads inputs from its CAS; set infrastructure.cache to the same reapi infrastructure".into(),
            ));
        }
        (false, Some(_)) => {
            return Err(config_error(
                "Tuist remote execution reads inputs from the project's Tuist cache; set infrastructure.cache to the same Tuist infrastructure".into(),
            ));
        }
        (false, None) => {}
    }
    for (field, expected, actual) in [
        ("account", &remote.account, &tuist.config().account),
        ("project", &remote.project, &tuist.config().project),
    ] {
        if let Some(expected) = expected {
            if actual.as_ref() != Some(expected) {
                return Err(config_error(format!(
                    "execution targets {field} `{expected}` but the cache uses {field} `{}`; both must name the same Tuist {field}",
                    actual.as_deref().unwrap_or("none")
                )));
            }
        }
    }
    let execution = tuist.execution().await?;
    let image = remote.environment.as_deref().unwrap_or_default();
    if image != execution.image() {
        return Err(config_error(format!(
            "execution_image `{image}` does not match the image `{}` the project's execution service runs; remove execution_image to follow the service's image, or set execution_image = \"{}\"",
            execution.image(),
            execution.image()
        )));
    }
    Ok(execution)
}

/// Encode the action and its input tree; returns the action digest, every
/// blob the action references, and its timeout.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
async fn prepare(
    execution: &TuistExecution,
    remote: &RemoteExecution,
    command: &PreparedCommand<'_>,
    setup: CommandFilesystemSetup<'_>,
    workspace: &Path,
    limits: RemoteIoLimits,
    bypass_cache: bool,
    known: &super::ahead::RemoteOutputs,
) -> Result<(reapi::Digest, tree::InputTree, Option<Duration>)> {
    let generic = Executor::from_binding(remote)? == Executor::Reapi;
    let image = remote.environment.as_deref().unwrap_or_default();
    // The root Tuist advertises is its Linux workers'. A macOS VM gives each
    // action a directory of its own.
    let fixed_root = execution
        .execution_root()
        .filter(|_| generic || struo_foundation::tuist_platform(remote).os == "linux");
    // Without a fixed root, workers start each command in its input root, so
    // paths resolve relative to it. A command that changes directory first
    // cannot name the root that way.
    let root = Path::new(fixed_root.unwrap_or("."));
    if fixed_root.is_none()
        && command.cwd.is_some()
        && command
            .argv
            .iter()
            .chain(command.env.values())
            .any(|value| value.contains(crate::EXECUTION_ROOT_MARKER))
    {
        return Err(Executor::from_binding(remote)?.unsupported(
            "execution-root paths with a working directory unless the infrastructure sets execution_root",
        ).into());
    }
    let output_paths = command::output_roots(command.outputs)
        .iter()
        .map(|output| output.as_str().to_string())
        .collect::<Vec<_>>();
    let arguments = command::arguments(command, root)?;
    let mut environment = resolve_execution_env(command.env, root);
    environment
        .entry("PATH".into())
        .or_insert_with(|| DEFAULT_PATH.into());
    let remote_command = reapi::Command {
        arguments,
        environment_variables: environment
            .into_iter()
            .map(|(name, value)| reapi::command::EnvironmentVariable { name, value })
            .collect(),
        output_paths,
        ..Default::default()
    };

    let mut directories = setup
        .create_dirs
        .iter()
        .map(|path| path.as_str().to_string())
        .collect::<Vec<_>>();
    directories.extend(command.cwd.map(|cwd| cwd.as_str().to_string()));
    for path in [command.redirect.stdout, command.redirect.stderr]
        .into_iter()
        .flatten()
    {
        if let Some(parent) = Path::new(path.as_str())
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            directories.push(parent.to_string_lossy().into_owned());
        }
    }
    let (inputs, clean_paths, restored) = (
        command.inputs.to_vec(),
        setup.clean_paths.to_vec(),
        setup.post_setup_inputs.to_vec(),
    );
    let tree_workspace = workspace.to_path_buf();
    let known = known.clone();
    let platform = generic.then(|| configured_platform(remote)).transpose()?;
    let worker_os = platform.as_ref().map_or_else(
        || Some(struo_foundation::tuist_platform(remote).os),
        |properties| {
            properties
                .iter()
                .find(|(name, _)| name == "OSFamily")
                .map(|(_, value)| value.clone())
        },
    );
    let mut input_tree = tokio::task::spawn_blocking(move || {
        tree::build(
            &tree_workspace,
            &tree::Layout {
                inputs: &inputs,
                clean_paths: &clean_paths,
                restored_inputs: &restored,
                directories: directories.iter().map(String::as_str).collect(),
                known: &known,
                worker_os: worker_os.as_deref(),
            },
            limits,
        )
    })
    .await
    .map_err(|source| tree::api_error(format!("input tree task failed: {source}")))??;

    let timeout = command.timeout_ms.map(Duration::from_millis);
    if !generic && timeout.is_some_and(|timeout| timeout > MAX_TIMEOUT) {
        return Err(Executor::Tuist
            .unsupported("action timeouts longer than ten minutes")
            .into());
    }
    let command_bytes = remote_command.encode_to_vec();
    let command_digest = tree::digest_bytes(&command_bytes);
    let action = reapi::Action {
        do_not_cache: bypass_cache,
        command_digest: Some(command_digest.clone()),
        input_root_digest: Some(input_tree.root.clone()),
        timeout: timeout.map(|timeout| reapi_protobuf::Duration {
            seconds: i64::try_from(timeout.as_secs()).unwrap_or(i64::MAX),
            nanos: i32::try_from(timeout.subsec_nanos()).unwrap_or_default(),
        }),
        platform: Some(reapi::Platform {
            properties: if let Some(platform) = platform {
                platform
            } else {
                tuist_platform(
                    remote,
                    image,
                    vm_memory_gb(command.resources, execution.max_concurrency()),
                )?
            }
            .into_iter()
            .map(|(name, value)| reapi::platform::Property { name, value })
            .collect(),
        }),
        ..Default::default()
    };
    let action_bytes = action.encode_to_vec();
    let action_digest = tree::digest_bytes(&action_bytes);
    for (digest, bytes) in [
        (command_digest, command_bytes),
        (action_digest.clone(), action_bytes),
    ] {
        input_tree
            .blobs
            .insert(tree::key(&digest), (digest, tree::Blob::Bytes(bytes)));
    }
    Ok((action_digest, input_tree, timeout))
}

/// Platform properties of a Tuist action: a Linux VM of the project's image,
/// unless the target asks for macOS, and whatever else the target asks for.
/// macOS VMs have no image property.
fn tuist_platform(
    remote: &RemoteExecution,
    image: &str,
    mut memory_gb: Option<u64>,
) -> Result<Vec<(String, String)>> {
    let linux = crate::Platform::new("linux", "x86_64");
    let macos = crate::Platform::new("macos", "aarch64");
    let declared = configured_platform(remote)?
        .into_iter()
        .filter(|(name, _)| {
            !name.eq_ignore_ascii_case("OSFamily") && !name.eq_ignore_ascii_case("Arch")
        });
    let platform = struo_foundation::tuist_platform(remote);
    let mut properties = std::collections::BTreeMap::new();
    if platform == linux {
        properties.insert("Arch".to_string(), "amd64".to_string());
        properties.insert("OSFamily".to_string(), "Linux".to_string());
        properties.insert("tuist-image".to_string(), image.to_string());
    } else if platform == macos {
        properties.insert("Arch".to_string(), "arm64".to_string());
        properties.insert("OSFamily".to_string(), "Darwin".to_string());
        // The largest action a macOS VM takes.
        memory_gb = memory_gb.map(|gb| gb.min(8));
    } else {
        return Err(Error::RemoteProviderConfig {
            provider: remote.provider.clone(),
            message: format!("Tuist runs {linux} and {macos}, not {platform}"),
        });
    }
    if let Some(gb) = memory_gb {
        properties.insert(MEMORY_PROPERTY.to_string(), gb.to_string());
    }
    properties.extend(declared);
    Ok(properties.into_iter().collect())
}

/// Platform properties a generic REAPI infrastructure requests, carried in
/// the binding's `platform` property so they partition the action key. REAPI
/// requires them sorted by name.
fn configured_platform(remote: &RemoteExecution) -> Result<Vec<(String, String)>> {
    let Some(platform) = remote.properties.get("platform") else {
        return Ok(Vec::new());
    };
    let invalid = || Error::RemoteProviderConfig {
        provider: remote.provider.clone(),
        message: "platform must map property names to strings".into(),
    };
    let mut properties = platform
        .as_object()
        .ok_or_else(invalid)?
        .iter()
        .map(|(name, value)| {
            Ok((
                name.clone(),
                value.as_str().ok_or_else(invalid)?.to_string(),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    properties.sort();
    Ok(properties)
}

/// Upload the inputs the execution CAS lacks. With `recheck`, ignores what is
/// remembered about it, since the service just reported an input missing.
async fn upload_missing(
    execution: &TuistExecution,
    tree: &tree::InputTree,
    workspace: &Path,
    lease: Option<&crate::ExecutionPermit>,
    recheck: bool,
) -> Result<()> {
    let unknown = tree
        .blobs
        .values()
        .filter(|(digest, _)| recheck || !execution.holds(digest))
        .collect::<Vec<_>>();
    let bytes = |blobs: &[&(reapi::Digest, tree::Blob)]| {
        blobs
            .iter()
            .map(|(digest, _)| u64::try_from(digest.size_bytes).unwrap_or(u64::MAX))
            .fold(0_u64, u64::saturating_add)
    };
    // The action itself is always new here, and its command and directories
    // usually are, so they never wait for an answer about the files.
    let (eager, asked) = if bytes(&unknown) <= EAGER_INPUT_BYTES {
        (unknown, Vec::new())
    } else {
        let (generated, files) = unknown
            .into_iter()
            .partition::<Vec<_>, _>(|(_, blob)| matches!(blob, tree::Blob::Bytes(_)));
        if bytes(&generated) <= EAGER_INPUT_BYTES {
            (generated, files)
        } else {
            (Vec::new(), generated.into_iter().chain(files).collect())
        }
    };
    let asked = async {
        if asked.is_empty() {
            return Ok(());
        }
        let digests = asked.iter().map(|(digest, _)| digest.clone()).collect();
        let missing = execution
            .find_missing(digests)
            .await?
            .iter()
            .filter_map(|digest| tree.blobs.get(&tree::key(digest)))
            .collect();
        upload_blobs(execution, workspace, lease, missing).await?;
        execution.remember(asked.iter().map(|(digest, _)| digest));
        Ok(())
    };
    let eager = async {
        let sent = eager.iter().map(|(digest, _)| digest).collect::<Vec<_>>();
        upload_blobs(execution, workspace, lease, eager.clone()).await?;
        execution.remember(sent);
        Ok(())
    };
    tokio::try_join!(asked, eager).map(|_| ())
}

async fn upload_blobs(
    execution: &TuistExecution,
    workspace: &Path,
    lease: Option<&crate::ExecutionPermit>,
    pending: Vec<&(reapi::Digest, tree::Blob)>,
) -> Result<()> {
    tracing::debug!(
        executor = PROVIDER,
        blobs = pending.len(),
        "uploading remote inputs"
    );
    // Directory and command blobs are small; files are only paths.
    let pending = pending.into_iter().cloned().collect::<Vec<_>>();
    // Small blobs travel together, one request per group, so an action's
    // dozen small inputs cost one round trip and one transfer slot rather
    // than one each. Larger files keep streaming on their own.
    let (small, large): (Vec<_>, Vec<_>) = pending.into_iter().partition(|(digest, _)| {
        u64::try_from(digest.size_bytes).unwrap_or(u64::MAX) <= SMALL_INPUT_BYTES
    });
    let mut groups = Vec::<Vec<(reapi::Digest, tree::Blob)>>::new();
    let mut group_bytes = 0;
    for (digest, blob) in small {
        let size = u64::try_from(digest.size_bytes).unwrap_or(u64::MAX);
        match groups.last_mut() {
            Some(_) if group_bytes + size <= BATCH_INPUT_BYTES => group_bytes += size,
            _ => {
                groups.push(Vec::new());
                group_bytes = size;
            }
        }
        groups
            .last_mut()
            .expect("a group was just ensured")
            .push((digest, blob));
    }
    let uploads =
        groups
            .into_iter()
            .map(|group| upload_group(execution, workspace, lease, group).boxed())
            .chain(large.into_iter().map(|(digest, blob)| {
                upload_one(execution, workspace, lease, digest, blob).boxed()
            }))
            .collect::<Vec<_>>();
    futures::stream::iter(uploads)
        .buffer_unordered(PARALLEL_TRANSFERS)
        .try_collect::<()>()
        .await
}

async fn upload_group(
    execution: &TuistExecution,
    workspace: &Path,
    lease: Option<&crate::ExecutionPermit>,
    group: Vec<(reapi::Digest, tree::Blob)>,
) -> Result<()> {
    let size = group
        .iter()
        .map(|(digest, _)| u64::try_from(digest.size_bytes).unwrap_or(u64::MAX))
        .fold(0_u64, u64::saturating_add);
    let _phase = super::phase_permit(lease, size).await?;
    let mut blobs = Vec::with_capacity(group.len());
    for (digest, blob) in group {
        let bytes = match blob {
            tree::Blob::File(relative) => verified_bytes(workspace, relative, &digest).await?,
            tree::Blob::Bytes(bytes) => bytes,
        };
        blobs.push((digest, bytes));
    }
    Ok(execution.upload_blobs(&blobs).await?)
}

async fn upload_one(
    execution: &TuistExecution,
    workspace: &Path,
    lease: Option<&crate::ExecutionPermit>,
    digest: reapi::Digest,
    blob: tree::Blob,
) -> Result<()> {
    match blob {
        tree::Blob::File(relative) => {
            let size = u64::try_from(digest.size_bytes).unwrap_or(u64::MAX);
            let _phase = super::phase_permit(lease, size).await?;
            let copy = verified_copy(workspace, relative, &digest).await?;
            Ok(execution.upload_file(&digest, copy.path()).await?)
        }
        tree::Blob::Bytes(bytes) => Ok(execution.upload_blob(&digest, &bytes).await?),
    }
}

/// Read a small input through a handle that never follows links, and refuse
/// it if its bytes no longer match the digest the input tree was built from.
async fn verified_bytes(
    workspace: &Path,
    relative: PathBuf,
    digest: &reapi::Digest,
) -> Result<Vec<u8>> {
    let workspace = workspace.to_path_buf();
    let expected = digest.clone();
    tokio::task::spawn_blocking(move || {
        let mut bytes = Vec::new();
        Directory::open(&workspace)
            .and_then(|directory| directory.open_file(&relative))
            .and_then(|mut file| std::io::Read::read_to_end(&mut file, &mut bytes))
            .map_err(|source| file_error("open_remote_input", &relative, source))?;
        if tree::digest_bytes(&bytes) != expected {
            return Err(tree::api_error(format!(
                "input `{}` changed while it was uploaded; build again once it is stable",
                relative.display()
            )));
        }
        Ok(bytes)
    })
    .await
    .map_err(|source| tree::api_error(format!("input staging task failed: {source}")))?
}

/// Copy an input through a handle that never follows links, and refuse it if
/// its bytes no longer match the digest the input tree was built from.
async fn verified_copy(
    workspace: &Path,
    relative: PathBuf,
    digest: &reapi::Digest,
) -> Result<tempfile::NamedTempFile> {
    let workspace = workspace.to_path_buf();
    let expected = digest.clone();
    tokio::task::spawn_blocking(move || {
        let io = |action, source| file_error(action, &relative, source);
        let mut source = Directory::open(&workspace)
            .and_then(|directory| directory.open_file(&relative))
            .map_err(|source| io("open_remote_input", source))?;
        let scratch = workspace.join(".struo/tmp");
        std::fs::create_dir_all(&scratch).map_err(|source| io("stage_remote_input", source))?;
        let mut copy = tempfile::NamedTempFile::new_in(scratch)
            .map_err(|source| io("stage_remote_input", source))?;
        let mut tee = Tee(&mut source, copy.as_file_mut());
        let actual =
            tree::hash_reader(&mut tee).map_err(|source| io("stage_remote_input", source))?;
        if actual != expected {
            return Err(tree::api_error(format!(
                "input `{}` changed while it was uploaded; build again once it is stable",
                relative.display()
            )));
        }
        Ok(copy)
    })
    .await
    .map_err(|source| tree::api_error(format!("input staging task failed: {source}")))?
}

/// Reads from the first, writing everything read into the second.
struct Tee<'a, R, W>(&'a mut R, &'a mut W);

impl<R: std::io::Read, W: std::io::Write> std::io::Read for Tee<'_, R, W> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.0.read(buffer)?;
        self.1.write_all(&buffer[..read])?;
        Ok(read)
    }
}

#[derive(Default)]
struct Logs {
    stdout: Option<struo_cas::Digest>,
    stderr: Option<struo_cas::Digest>,
    fetched: bool,
}

impl Logs {
    async fn download(
        &mut self,
        execution: &TuistExecution,
        result: &reapi::ActionResult,
        mut files: Vec<reapi::Digest>,
    ) -> Result<Vec<struo_cas::Digest>> {
        files.extend(
            result
                .stdout_digest
                .iter()
                .chain(&result.stderr_digest)
                .cloned(),
        );
        let mut local = execution.mirror_blobs(&files).await?;
        self.stderr = result.stderr_digest.as_ref().and_then(|_| local.pop());
        self.stdout = result.stdout_digest.as_ref().and_then(|_| local.pop());
        self.fetched = true;
        Ok(local)
    }

    async fn finish(
        mut self,
        execution: &TuistExecution,
        cache: &CacheProvider,
        result: &reapi::ActionResult,
    ) -> Result<(Option<struo_cas::Digest>, Option<struo_cas::Digest>)> {
        // An invalid or missing output must not hide the worker's diagnostics.
        if !self.fetched {
            self.download(execution, result, Vec::new()).await?;
        }
        tokio::try_join!(
            finish_log(cache, self.stdout, &result.stdout_raw),
            finish_log(cache, self.stderr, &result.stderr_raw),
        )
    }
}

fn check_log(digest: Option<&reapi::Digest>, raw: &[u8], limits: RemoteIoLimits) -> Result<()> {
    let size = digest.map_or(raw.len() as u64, |digest| {
        u64::try_from(digest.size_bytes).unwrap_or(u64::MAX)
    });
    if size > limits.max_capture_bytes {
        return Err(Error::ExecutorResourceLimit {
            executor: PROVIDER.into(),
            resource: "captured output",
            limit: limits.max_capture_bytes,
        });
    }
    Ok(())
}

async fn finish_log(
    cache: &CacheProvider,
    digest: Option<struo_cas::Digest>,
    raw: &[u8],
) -> Result<Option<struo_cas::Digest>> {
    if digest.is_some() {
        return Ok(digest);
    }
    if raw.is_empty() {
        return Ok(None);
    }
    Ok(Some(cache.put_blob(raw).await?))
}

#[derive(Clone, Copy)]
enum Stream {
    Stdout,
    Stderr,
}

async fn forward(
    cache: &CacheProvider,
    workspace: &Path,
    digest: &struo_cas::Digest,
    stream: Stream,
) -> Result<()> {
    let scratch = workspace.join(".struo/tmp");
    tokio::fs::create_dir_all(&scratch)
        .await
        .map_err(|source| file_error("forward_remote_output", &scratch, source))?;
    let mut reader = cache.stage_blob(digest, &scratch).await?.into_reader()?;
    tokio::task::spawn_blocking(move || {
        match stream {
            Stream::Stdout => std::io::copy(&mut reader, &mut std::io::stdout().lock()),
            Stream::Stderr => std::io::copy(&mut reader, &mut std::io::stderr().lock()),
        }
        .and_then(|_| match stream {
            Stream::Stdout => std::io::stdout().flush(),
            Stream::Stderr => std::io::stderr().flush(),
        })
    })
    .await
    .map_err(|source| tree::api_error(format!("output forwarding task failed: {source}")))?
    .map_err(|source| file_error("forward_remote_output", Path::new(""), source))
}

enum Entry {
    Directory(PathBuf),
    File(PathBuf, reapi::Digest, bool),
    Link(PathBuf, String),
}

/// Every entry the result's outputs contain, refusing undeclared paths and
/// reporting a declared output the worker did not produce.
async fn output_entries(
    execution: &TuistExecution,
    cache: &CacheProvider,
    command: &PreparedCommand<'_>,
    result: &reapi::ActionResult,
    limits: RemoteIoLimits,
) -> Result<Vec<Entry>> {
    let at = |path: &str| -> Result<PathBuf> {
        let joined = WorkspacePath::try_from(path)?;
        if !command
            .outputs
            .iter()
            .any(|output| Path::new(joined.as_str()).starts_with(output.as_str()))
        {
            return Err(tree::api_error(format!(
                "the worker returned undeclared output `{}`",
                joined.as_str()
            )));
        }
        Ok(PathBuf::from(joined.as_str()))
    };
    let mut entries = Vec::new();
    for file in &result.output_files {
        let digest = file
            .digest
            .clone()
            .ok_or_else(|| tree::api_error("output file without a digest".into()))?;
        entries.push(Entry::File(at(&file.path)?, digest, file.is_executable));
    }
    for link in &result.output_symlinks {
        entries.push(Entry::Link(at(&link.path)?, link.target.clone()));
    }
    let mut trees = Vec::with_capacity(result.output_directories.len());
    for directory in &result.output_directories {
        let digest = directory
            .tree_digest
            .as_ref()
            .ok_or_else(|| tree::api_error("output directory without a tree".into()))?;
        if u64::try_from(digest.size_bytes).map_or(true, |size| size > MAX_OUTPUT_TREE_BYTES) {
            return Err(tree::api_error("output tree exceeds 4 MiB".into()));
        }
        trees.push(digest.clone());
    }
    let locals = execution.mirror_blobs(&trees).await?;
    for (directory, local) in result.output_directories.iter().zip(locals) {
        let (bytes, truncated) = cache
            .read_blob_limited(&local, MAX_OUTPUT_TREE_BYTES, false)
            .await?;
        if truncated {
            return Err(tree::api_error("output tree exceeds 4 MiB".into()));
        }
        let output_tree = reapi::Tree::decode(bytes.as_slice())
            .map_err(|_| tree::api_error("malformed output tree".into()))?;
        tree_entries(&output_tree, at(&directory.path)?, &mut entries, limits)?;
    }
    if command.accepts_exit_code(result.exit_code) {
        let produced = entries
            .iter()
            .map(|entry| match entry {
                Entry::File(path, ..) | Entry::Directory(path) | Entry::Link(path, _) => {
                    path.as_path()
                }
            })
            .collect::<std::collections::BTreeSet<_>>();
        if let Some(missing) = command
            .outputs
            .iter()
            .find(|output| !produced.contains(Path::new(output.as_str())))
        {
            return Err(Error::MissingOutput {
                path: missing.as_str().to_string(),
                stderr: None,
            });
        }
    }
    Ok(entries)
}

#[allow(clippy::too_many_arguments)]
async fn install_outputs(
    execution: &TuistExecution,
    cache: &CacheProvider,
    workspace: &Path,
    command: &PreparedCommand<'_>,
    result: &reapi::ActionResult,
    limits: RemoteIoLimits,
    announced: bool,
    logs: &mut Logs,
) -> Result<std::collections::BTreeMap<String, struo_cas::Digest>> {
    let metadata_started = Instant::now();
    let entries = output_entries(execution, cache, command, result, limits).await?;
    let digests = entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::File(_, digest, _) => Some(digest.clone()),
            Entry::Directory(_) | Entry::Link(..) => None,
        })
        .collect::<Vec<_>>();
    // The worker stored them, so an action that reads them sends nothing.
    // Recorded before the next action can start: if that one finds an output
    // evicted, it clears the record, and a later write would restore it.
    execution.remember(&digests);
    if announced && result.exit_code == 0 {
        super::ahead::announce(|| {
            ahead::outputs(&command::output_roots(command.outputs), &entries)
        });
    }
    let metadata_ms = elapsed_ms(metadata_started);
    let outputs = command::output_roots(command.outputs)
        .into_iter()
        .filter(|output| {
            entries.iter().any(|entry| {
                let path = match entry {
                    Entry::File(path, ..) | Entry::Directory(path) | Entry::Link(path, _) => path,
                };
                path == Path::new(output.as_str())
            })
        })
        .collect::<Vec<_>>();
    // Digests carry every size, so an oversized result is refused before any
    // of it is downloaded.
    let bytes = entries
        .iter()
        .map(|entry| match entry {
            Entry::File(_, digest, _) => u64::try_from(digest.size_bytes).unwrap_or(u64::MAX),
            Entry::Directory(_) | Entry::Link(..) => 0,
        })
        .fold(0_u64, u64::saturating_add);
    if bytes > limits.max_archive_bytes {
        return Err(Error::ExecutorResourceLimit {
            executor: PROVIDER.into(),
            resource: "output bytes",
            limit: limits.max_archive_bytes,
        });
    }
    // Download every file into the local store before reserving staging, so
    // the reservation is not held across the network.
    let download_started = Instant::now();
    let file_count = digests.len();
    let mut mirrored = logs.download(execution, result, digests).await?.into_iter();
    let entries = entries
        .into_iter()
        .map(|entry| {
            let local = match &entry {
                Entry::File(..) => Some(mirrored.next().expect("mirrored output file")),
                Entry::Directory(_) | Entry::Link(..) => None,
            };
            (entry, local)
        })
        .collect::<Vec<_>>();
    let files_ms = elapsed_ms(download_started);
    let staging_started = Instant::now();
    // The staged copy and the backup of any outputs it replaces.
    let phase = super::phase_permit(command.lease.as_ref(), bytes.saturating_mul(2)).await?;
    let mut staging = OutputStaging::create_limited(workspace, limits)?;
    let files = staging.files_directory().clone();
    let scratch = workspace.join(".struo/tmp");
    futures::stream::iter(entries)
        .map(|(entry, local)| {
            let (files, scratch) = (files.clone(), scratch.clone());
            async move { write_entry(cache, files, &scratch, entry, local).await }.boxed()
        })
        .buffer_unordered(PARALLEL_TRANSFERS)
        .try_collect::<()>()
        .await?;
    let captured_outputs = if command.accepts_exit_code(result.exit_code) {
        command.outputs
    } else {
        &outputs
    };
    let staging_ms = elapsed_ms(staging_started);
    let capture_started = Instant::now();
    let captured = staging.capture(&outputs, captured_outputs, cache).await?;
    let capture_ms = elapsed_ms(capture_started);
    let publish_started = Instant::now();
    staging.install_admitted(&outputs, workspace, phase).await?;
    tracing::debug!(
        files = file_count,
        bytes,
        metadata_ms,
        files_ms,
        staging_ms,
        capture_ms,
        publish_ms = elapsed_ms(publish_started),
        "remote outputs restored"
    );
    Ok(captured)
}

fn tree_entries(
    tree: &reapi::Tree,
    base: PathBuf,
    entries: &mut Vec<Entry>,
    limits: RemoteIoLimits,
) -> Result<()> {
    let children = tree
        .children
        .iter()
        .map(|child| {
            (
                tree::key(&tree::digest_bytes(&child.encode_to_vec())),
                child,
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    let root = tree
        .root
        .as_ref()
        .ok_or_else(|| tree::api_error("output tree without a root".into()))?;
    let mut pending = vec![(base, root)];
    while let Some((path, directory)) = pending.pop() {
        if entries.len() >= limits.max_archive_entries {
            return Err(Error::ExecutorResourceLimit {
                executor: PROVIDER.into(),
                resource: "output entries",
                limit: limits.max_archive_entries as u64,
            });
        }
        entries.push(Entry::Directory(path.clone()));
        for file in &directory.files {
            let digest = file
                .digest
                .clone()
                .ok_or_else(|| tree::api_error("output file without a digest".into()))?;
            entries.push(Entry::File(
                path.join(name(&file.name)?),
                digest,
                file.is_executable,
            ));
        }
        for link in &directory.symlinks {
            entries.push(Entry::Link(
                path.join(name(&link.name)?),
                link.target.clone(),
            ));
        }
        for child in &directory.directories {
            let digest = child
                .digest
                .as_ref()
                .ok_or_else(|| tree::api_error("output directory without a digest".into()))?;
            let child_directory = children.get(&tree::key(digest)).ok_or_else(|| {
                tree::api_error("output tree omits a referenced directory".into())
            })?;
            pending.push((path.join(name(&child.name)?), child_directory));
        }
    }
    Ok(())
}

fn name(value: &str) -> Result<&str> {
    if value.is_empty() || value == "." || value == ".." || value.contains(['/', '\0']) {
        return Err(tree::api_error(format!(
            "invalid output entry name `{value}`"
        )));
    }
    Ok(value)
}

async fn write_entry(
    cache: &CacheProvider,
    files: Directory,
    scratch: &Path,
    entry: Entry,
    local: Option<struo_cas::Digest>,
) -> Result<()> {
    let reader = match &local {
        Some(local) => Some(cache.stage_blob(local, scratch).await?.into_reader()?),
        None => None,
    };
    tokio::task::spawn_blocking(move || {
        let (path, written) = match entry {
            Entry::Directory(path) => {
                let written = files.descend(&path, true).map(drop);
                (path, written)
            }
            Entry::Link(path, target) => {
                let written = files.symlink(&path, Path::new(&target));
                (path, written)
            }
            Entry::File(path, _, executable) => {
                let mut reader = reader.expect("files are staged");
                let written = files
                    .create_file(&path, if executable { 0o755 } else { 0o644 })
                    .and_then(|mut file| std::io::copy(&mut reader, &mut file).map(drop));
                (path, written)
            }
        };
        written.map_err(|source| file_error("stage_remote_output", &path, source))
    })
    .await
    .map_err(|source| tree::api_error(format!("output staging task failed: {source}")))?
}

fn file_error(action: &'static str, path: &Path, source: std::io::Error) -> Error {
    Error::FileAction {
        action,
        path: path.display().to_string(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_resources_pick_the_smallest_worker_vm_the_account_holds() {
        let request = |cpu_slots, memory_bytes| crate::ResourceRequest {
            cpu_slots,
            memory_bytes,
            ..Default::default()
        };
        let cases = [
            (crate::ResourceRequest::default(), 32, None),
            (request(2, 4 * GIB), 32, None),
            (request(3, 0), 32, Some(8)),
            (request(1, 4 * GIB + 1), 32, Some(8)),
            (request(4, 8 * GIB), 32, Some(8)),
            (request(5, 0), 32, Some(16)),
            (request(64, 64 * GIB), 32, Some(16)),
            (request(8, 0), 3, Some(8)),
            (request(8, 0), 1, None),
        ];
        for (request, max_concurrency, expected) in cases {
            assert_eq!(
                vm_memory_gb(&request, max_concurrency),
                expected,
                "{request:?} with concurrency {max_concurrency}"
            );
        }
    }

    #[tokio::test]
    async fn uploads_refuse_inputs_that_changed_or_moved_behind_a_link() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(workspace.path().join("src")).unwrap();
        std::fs::write(workspace.path().join("src/lib.rs"), b"pub fn a() {}").unwrap();
        std::fs::write(outside.path().join("lib.rs"), b"pub fn a() {}").unwrap();
        let digest = tree::digest_bytes(b"pub fn a() {}");
        let relative = PathBuf::from("src/lib.rs");
        let copy = verified_copy(workspace.path(), relative.clone(), &digest)
            .await
            .unwrap();
        assert_eq!(std::fs::read(copy.path()).unwrap(), b"pub fn a() {}");
        assert_eq!(
            verified_bytes(workspace.path(), relative.clone(), &digest)
                .await
                .unwrap(),
            b"pub fn a() {}"
        );

        std::fs::write(workspace.path().join("src/lib.rs"), b"pub fn b() {}").unwrap();
        assert!(verified_bytes(workspace.path(), relative.clone(), &digest)
            .await
            .is_err());
        assert!(verified_copy(workspace.path(), relative.clone(), &digest)
            .await
            .is_err());

        std::fs::remove_dir_all(workspace.path().join("src")).unwrap();
        std::os::unix::fs::symlink(outside.path(), workspace.path().join("src")).unwrap();
        assert!(verified_bytes(workspace.path(), relative.clone(), &digest)
            .await
            .is_err());
        assert!(verified_copy(workspace.path(), relative, &digest)
            .await
            .is_err());
    }
}
