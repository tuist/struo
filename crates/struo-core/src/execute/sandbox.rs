//! Per-execution input sandboxes for local command actions.
//!
//! Each execution stages its inputs into a fresh directory under
//! `.struo/sandboxes`, named after the action digest plus a unique suffix, so
//! two concurrent runs of the same action never share, clear, or remove each
//! other's execroot. The directory is owned by a [`SandboxDir`] guard that
//! moves into whichever blocking task is using it, so cleanup only runs once
//! that work has stopped, even when the awaiting future is cancelled. The
//! guard and every blocking task also own a clone of the action's admission
//! lease, so a cancelled action keeps its reservation until its filesystem
//! work and cleanup have finished.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use struo_cas::{ActionResult, CacheProvider};

use super::{
    copy_sandbox_output_blocking, create_symlink_blocking, remove_path_blocking, spawn_admitted,
};
use crate::stream::ActionOutputObserver;
use crate::{
    access_trace, contract, local, outputs, Action, Error, ExecutionPermit, OutputSymlinkMode,
    Result, WorkspacePath,
};

/// The filesystem contract a sandboxed run is held to.
///
/// Separate from the command itself because these describe the policy
/// around the run rather than what is executed, and because three bare
/// `bool`s in a positional argument list were unreadable at the call
/// site.
pub(super) struct SandboxPolicy<'a> {
    /// Paths the action declared it reads.
    pub inputs: &'a [WorkspacePath],
    /// Paths the action declared it writes.
    pub outputs: &'a [WorkspacePath],
    pub output_symlink_mode: OutputSymlinkMode,
    /// Copy inputs into the execroot instead of linking them.
    pub copy_inputs: bool,
    /// Audit the execroot against the declaration once the child exits.
    pub validate_contract: bool,
    /// Whether outputs are stored in the cache before they are copied back.
    pub capture: super::OutputCapture<'a>,
    /// The action's admission, held by the sandbox's blocking work.
    pub lease: Option<&'a ExecutionPermit>,
    pub setup: crate::remote::CommandFilesystemSetup<'a>,
}

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_sandboxed_command(
    action: &Action,
    invocation: local::Invocation<'_>,
    policy: SandboxPolicy<'_>,
    workspace_root: &Path,
    cache: &CacheProvider,
    stream_to_parent: bool,
    observer: Option<&dyn ActionOutputObserver>,
) -> Result<ActionResult> {
    let trace = if policy.validate_contract {
        access_trace::current()
    } else {
        None
    };
    let sandbox = prepare_input_sandbox(
        action,
        &policy,
        invocation.cwd,
        workspace_root,
        trace.is_some() && access_trace::stages_undeclared_files(),
    )
    .await?;
    let execroot = sandbox.execroot.clone();
    let wrapper = match &trace {
        Some(request) => Some(write_trace_spec(
            request,
            &policy,
            &execroot,
            workspace_root,
            invocation.network,
        )?),
        None => None,
    };
    let mut invocation = invocation;
    invocation.trace = wrapper.as_ref();
    if let super::OutputCapture::PrivateArtifacts { limits, .. } = policy.capture {
        for path in limits.keys() {
            let absolute =
                checked_setup_path(&execroot, path, false).map_err(|source| Error::ReadOutput {
                    path: path.as_str().to_owned(),
                    source,
                })?;
            match absolute.symlink_metadata() {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                _ => {
                    return Err(Error::ReadOutput {
                        path: path.as_str().to_owned(),
                        source: std::io::Error::other(
                            "private artifact must be absent before execution",
                        ),
                    })
                }
            }
        }
    }
    let result = if let Some(observer) = observer {
        local::execute_command_observed(invocation, &execroot, cache, stream_to_parent, observer)
            .await
    } else if stream_to_parent {
        local::execute_command_streaming(invocation, &execroot, cache).await
    } else {
        local::execute_command(invocation, &execroot, cache).await
    };

    let mut result = result?;
    let mut private_digests = None;
    let mut sandbox = sandbox;
    if let super::OutputCapture::PrivateArtifacts { limits, receipts } = policy.capture {
        if action.accepts_exit_code(result.exit_code) {
            let limits = limits.clone();
            let outputs = policy.outputs.to_vec();
            let capture_root = execroot.clone();
            let (dir, captured) = spawn_admitted(policy.lease, move || {
                let captured = limits
                    .into_iter()
                    .map(|(path, limit)| {
                        let bytes = read_private_artifact(&capture_root, &path, limit)?;
                        Ok((path, bytes))
                    })
                    .collect::<Result<Vec<_>>>()
                    .and_then(|captured| {
                        for path in outputs {
                            let check = || {
                                let absolute = checked_setup_path(&capture_root, &path, false)?;
                                if !absolute.symlink_metadata()?.is_file() {
                                    return Err(std::io::Error::other(
                                        "private capture co-output is not a regular file",
                                    ));
                                }
                                Ok(())
                            };
                            check().map_err(|source| Error::ReadOutput {
                                path: path.as_str().to_owned(),
                                source,
                            })?;
                        }
                        Ok(captured)
                    });
                (sandbox.dir, captured)
            })
            .await
            .map_err(|source| Error::FileAction {
                action: "capture_private_artifacts",
                path: execroot.display().to_string(),
                source: std::io::Error::other(source),
            })?;
            let mut digests = std::collections::BTreeMap::new();
            let local = cache.local_tier();
            for (path, bytes) in captured? {
                #[cfg(test)]
                let capture_path = path.resolve(&execroot);
                let digest = local
                    .put_produced_sized(
                        policy.lease.cloned(),
                        Some(bytes.len() as u64),
                        move |writer| {
                            #[cfg(test)]
                            outputs::producer_tests::before_capture(&capture_path);
                            writer.write_all(&bytes)
                        },
                    )
                    .await?;
                digests.insert(path, digest);
            }
            sandbox.dir = dir;
            private_digests = Some((receipts, digests));
        }
    }
    if policy.validate_contract {
        let violations = contract::audit_filesystem(
            &execroot,
            workspace_root,
            policy.inputs,
            policy.outputs,
            &sandbox.before_execroot,
            &sandbox.before_workspace,
            &result,
            cache,
        )
        .await
        .map_err(|source| Error::FileAction {
            action: "audit_sandbox",
            path: execroot.display().to_string(),
            source,
        })?;
        if !violations.is_empty() {
            return Err(Error::ContractViolation { violations });
        }
        return Ok(result);
    }
    if action.accepts_exit_code(result.exit_code) && policy.capture == super::OutputCapture::Leave {
        copy_sandbox_outputs(policy.outputs, sandbox.dir, workspace_root, policy.lease).await?;
    } else if action.accepts_exit_code(result.exit_code) {
        let output_paths = policy.outputs.to_vec();
        let output_symlink_mode = policy.output_symlink_mode;
        let capture_root = execroot.clone();
        let cache = cache.clone();
        let lease = policy.lease.cloned();
        let permit = crate::resource_scope::current();
        // Capture workers may outlive a cancelled caller. Keep their execroot
        // and admission alive until capture finishes, before publishing anything.
        let capture = async move {
            let captured = outputs::capture_admitted(
                &output_paths,
                &capture_root,
                &cache,
                output_symlink_mode,
                lease.as_ref(),
            )
            .await;
            (sandbox.dir, captured)
        };
        let (dir, captured) = tokio::spawn(async move {
            match permit {
                Some(permit) => crate::with_resource_permit((*permit).clone(), capture).await,
                None => capture.await,
            }
        })
        .await
        .map_err(|source| Error::FileAction {
            action: "capture_sandbox_outputs",
            path: execroot.display().to_string(),
            source: std::io::Error::other(source.to_string()),
        })?;
        result.outputs = captured?;
        copy_sandbox_outputs(policy.outputs, dir, workspace_root, policy.lease).await?;
        if let Some((receipts, digests)) = private_digests {
            let _ = receipts.set(digests);
        }
    }
    Ok(result)
}

fn read_private_artifact(root: &Path, path: &WorkspacePath, limit: u32) -> Result<Vec<u8>> {
    let read = || {
        let absolute = checked_setup_path(root, path, false)?;
        if !absolute.symlink_metadata()?.is_file() {
            return Err(std::io::Error::other(
                "private artifact is not a regular file",
            ));
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(absolute)?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::other(
                "private artifact is not a regular file",
            ));
        }
        let mut bytes = Vec::new();
        file.take(u64::from(limit) + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = read().map_err(|source| Error::ReadOutput {
        path: path.as_str().to_owned(),
        source,
    })?;
    if bytes.len() > limit as usize {
        return Err(Error::PrivateArtifactSize {
            path: path.as_str().to_owned(),
            limit,
        });
    }
    Ok(bytes)
}

/// Owns one execution's sandbox directory and removes it when dropped.
///
/// Dropping it inside a runtime hands removal to the blocking pool so an async
/// worker never walks a tree; blocking code that owns it calls
/// [`SandboxDir::remove_now`] instead.
struct SandboxDir {
    root: Option<PathBuf>,
    keep: bool,
    lease: Option<ExecutionPermit>,
}

impl SandboxDir {
    fn create(
        sandboxes: &Path,
        digest: &str,
        keep: bool,
        lease: Option<ExecutionPermit>,
    ) -> std::io::Result<Self> {
        std::fs::create_dir_all(sandboxes)?;
        let root = tempfile::Builder::new()
            .prefix(&format!("{digest}-"))
            .tempdir_in(sandboxes)?
            .keep();
        Ok(Self {
            root: Some(root),
            keep,
            lease,
        })
    }

    fn root(&self) -> &Path {
        self.root
            .as_deref()
            .expect("sandbox root is present until drop")
    }

    /// Remove the sandbox on the current thread. For blocking code that
    /// already owns it.
    fn remove_now(mut self) {
        if let Some(root) = self.root.take() {
            if !self.keep {
                remove_sandbox(&root);
            }
        }
    }
}

impl Drop for SandboxDir {
    fn drop(&mut self) {
        let Some(root) = self.root.take() else {
            return;
        };
        if self.keep {
            tracing::info!(sandbox = %root.display(), "keeping action sandbox");
            return;
        }
        let lease = self.lease.take();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => drop(handle.spawn_blocking(move || {
                let _lease = lease;
                remove_sandbox(&root);
            })),
            Err(_) => remove_sandbox(&root),
        }
    }
}

/// Remove a sandbox tree. Processes killed with their action can still be
/// exiting when this runs, so a failure gets a few short retries.
fn remove_sandbox(root: &Path) {
    let mut attempt = 0;
    loop {
        match remove_path_blocking(root) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) if attempt >= 3 => {
                tracing::warn!(
                    sandbox = %root.display(),
                    %error,
                    "failed to remove action sandbox"
                );
                return;
            }
            Err(_) => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

struct PreparedSandbox {
    dir: SandboxDir,
    execroot: PathBuf,
    before_execroot: contract::ContractSnapshot,
    before_workspace: contract::ContractSnapshot,
}

#[allow(clippy::too_many_lines)]
async fn prepare_input_sandbox(
    action: &Action,
    policy: &SandboxPolicy<'_>,
    cwd: Option<&WorkspacePath>,
    workspace_root: &Path,
    stage_undeclared: bool,
) -> Result<PreparedSandbox> {
    let SandboxPolicy {
        inputs,
        outputs,
        copy_inputs,
        validate_contract,
        lease,
        ..
    } = *policy;
    let sandboxes = workspace_root.join(".struo").join("sandboxes");
    let digest = action.digest().to_string();
    let input_paths = inputs.to_vec();
    let output_paths = outputs.to_vec();
    let clean_paths = policy.setup.clean_paths.to_vec();
    let create_dirs = policy.setup.create_dirs.to_vec();
    let post_setup_inputs = policy.setup.post_setup_inputs.to_vec();
    let inline_files = policy.setup.inline_files.to_vec();
    let cwd_path = cwd.cloned();
    let workspace = workspace_root.to_path_buf();
    let keep = keep_sandbox();
    // Contract validation stages copies rather than symlinks so a probe that
    // writes one of its declared inputs mutates the private execroot copy (where
    // the audit still flags the write) instead of reaching through a symlink and
    // corrupting the real workspace source the docs promise to leave untouched.
    let copy_inputs = validate_contract || copy_inputs;
    let staging_root = sandboxes.clone();
    let dir_lease = lease.cloned();
    let dir = spawn_admitted(lease, move || {
        let dir = SandboxDir::create(&staging_root, &digest, keep, dir_lease)?;
        let execroot = dir.root().join("execroot");
        let staged = (|| {
            std::fs::create_dir_all(&execroot)?;
            for input in &input_paths {
                if inline_files.iter().any(|(path, _)| path == input) {
                    continue;
                }
                stage_sandbox_input_blocking(&workspace, &execroot, input, copy_inputs)?;
            }
            for path in &clean_paths {
                let destination = checked_setup_path(&execroot, path, false)?;
                remove_path_blocking(&destination)?;
            }
            for path in &create_dirs {
                std::fs::create_dir_all(checked_setup_path(&execroot, path, true)?)?;
            }
            for output in &output_paths {
                if let Some(parent) = output.resolve(&execroot).parent() {
                    checked_setup_path(&execroot, output, false)?;
                    std::fs::create_dir_all(parent)?;
                }
            }
            if let Some(cwd) = &cwd_path {
                checked_setup_path(&execroot, cwd, true)?;
                std::fs::create_dir_all(cwd.resolve(&execroot))?;
            }
            for input in &post_setup_inputs {
                checked_setup_path(&execroot, input, false)?;
                stage_sandbox_input_blocking(&workspace, &execroot, input, copy_inputs)?;
            }
            for (path, bytes) in &inline_files {
                let destination = checked_setup_path(&execroot, path, false)?;
                remove_path_blocking(&destination)?;
                if let Some(parent) = destination.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(destination, bytes)?;
            }
            if copy_inputs {
                let keep_writable = output_paths
                    .iter()
                    .map(|output| PathBuf::from(output.as_str()))
                    .chain(cwd_path.iter().map(|cwd| PathBuf::from(cwd.as_str())))
                    .collect::<Vec<_>>();
                mirror_ancestor_permissions(&workspace, &execroot, &input_paths, &keep_writable)?;
            }
            Ok::<_, std::io::Error>(())
        })();
        match staged {
            Ok(()) => Ok(dir),
            Err(error) => {
                dir.remove_now();
                Err(error)
            }
        }
    })
    .await
    .map_err(|source| Error::FileAction {
        action: "prepare_sandbox",
        path: sandboxes.display().to_string(),
        source: std::io::Error::other(source.to_string()),
    })?
    .map_err(|source| Error::FileAction {
        action: "prepare_sandbox",
        path: sandboxes.display().to_string(),
        source,
    })?;
    let execroot = dir.root().join("execroot");

    let before_workspace = if validate_contract {
        contract::snapshot_tree(workspace_root, &[".struo"]).map_err(|source| {
            Error::FileAction {
                action: "snapshot_workspace",
                path: workspace_root.display().to_string(),
                source,
            }
        })?
    } else {
        contract::ContractSnapshot(std::collections::BTreeMap::new())
    };
    if stage_undeclared {
        stage_undeclared_files(
            &before_workspace,
            workspace_root,
            &execroot,
            inputs,
            outputs,
        )
        .map_err(|source| Error::FileAction {
            action: "stage_undeclared_files",
            path: execroot.display().to_string(),
            source,
        })?;
    }
    let before_execroot = if validate_contract {
        contract::snapshot_tree(&execroot, &[]).map_err(|source| Error::FileAction {
            action: "snapshot_sandbox",
            path: execroot.display().to_string(),
            source,
        })?
    } else {
        contract::ContractSnapshot(std::collections::BTreeMap::new())
    };
    Ok(PreparedSandbox {
        dir,
        execroot,
        before_execroot,
        before_workspace,
    })
}

/// Write the trace helper's spec for this execroot.
fn write_trace_spec(
    request: &access_trace::Request,
    policy: &SandboxPolicy<'_>,
    execroot: &Path,
    workspace_root: &Path,
    network: crate::NetworkPolicy,
) -> Result<access_trace::Wrapper> {
    let spec = access_trace::Spec {
        log: request.log_path(),
        execroot: execroot.to_path_buf(),
        workspace: workspace_root.to_path_buf(),
        readable: policy
            .inputs
            .iter()
            .chain(policy.outputs)
            .map(|path| path.as_str().to_string())
            .collect(),
        deny_network: network.is_denied(),
    };
    let path = request.spec_path();
    let bytes = serde_json::to_vec(&spec).map_err(std::io::Error::other);
    bytes
        .and_then(|bytes| std::fs::write(&path, bytes))
        .map_err(|source| Error::FileAction {
            action: "write_trace_spec",
            path: path.display().to_string(),
            source,
        })?;
    Ok(access_trace::Wrapper {
        program: request.helper.clone(),
        spec: path,
    })
}

/// Stage every workspace file no declared input or output covers, so a
/// backend that observes reads only by denying them sees reads of files the
/// action did not declare. Regular files are cloned where the filesystem
/// supports it, which `std::fs::copy` does on APFS.
fn stage_undeclared_files(
    workspace: &contract::ContractSnapshot,
    workspace_root: &Path,
    execroot: &Path,
    inputs: &[WorkspacePath],
    outputs: &[WorkspacePath],
) -> std::io::Result<()> {
    let covered = |relative: &str| {
        inputs.iter().chain(outputs).any(|declared| {
            let declared = declared.as_str().trim_end_matches('/');
            relative == declared || relative.starts_with(&format!("{declared}/"))
        })
    };
    for (relative, fingerprint) in &workspace.0 {
        let destination = execroot.join(relative);
        if covered(relative) || std::fs::symlink_metadata(&destination).is_ok() {
            continue;
        }
        if fingerprint == "dir" {
            std::fs::create_dir_all(&destination)?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let source = workspace_root.join(relative);
        if fingerprint.starts_with("link:") {
            copy_sandbox_output_blocking(&source, &destination)?;
        } else if fingerprint.starts_with("file:") {
            std::fs::copy(&source, &destination)?;
        }
    }
    Ok(())
}

fn keep_sandbox() -> bool {
    std::env::var("STRUO_KEEP_SANDBOX")
        .is_ok_and(|value| matches!(value.as_str(), "1" | "true" | "yes"))
}

fn checked_setup_path(
    root: &Path,
    path: &WorkspacePath,
    include_leaf: bool,
) -> std::io::Result<PathBuf> {
    let destination = path.resolve(root);
    if destination == root && !include_leaf {
        return Err(std::io::Error::other("cannot clean the sandbox root"));
    }
    let checked = if include_leaf {
        destination.as_path()
    } else {
        destination.parent().unwrap_or(root)
    };
    for ancestor in checked.ancestors().take_while(|path| *path != root) {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(std::io::Error::other(
                    "sandbox setup cannot traverse a symlink",
                ))
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(destination)
}

fn stage_sandbox_input_blocking(
    workspace_root: &Path,
    sandbox_execroot: &Path,
    input: &WorkspacePath,
    copy: bool,
) -> std::io::Result<()> {
    let source = input.resolve(workspace_root);
    let destination = input.resolve(sandbox_execroot);
    if copy {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        remove_path_blocking(&destination)?;
        return copy_sandbox_output_blocking(&source, &destination);
    }
    let metadata = std::fs::symlink_metadata(&source)?;
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        stage_sandbox_directory_blocking(&source, &destination)
    } else {
        link_sandbox_input_blocking(&source, &destination)
    }
}

fn stage_sandbox_directory_blocking(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    let mut children = std::fs::read_dir(source)?.collect::<std::io::Result<Vec<_>>>()?;
    children.sort_by_key(std::fs::DirEntry::file_name);
    for child in children {
        let child_source = child.path();
        let child_destination = destination.join(child.file_name());
        let metadata = std::fs::symlink_metadata(&child_source)?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            stage_sandbox_directory_blocking(&child_source, &child_destination)?;
        } else {
            link_sandbox_input_blocking(&child_source, &child_destination)?;
        }
    }
    Ok(())
}

fn link_sandbox_input_blocking(source: &Path, destination: &Path) -> std::io::Result<()> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }
    remove_path_blocking(destination)?;
    create_symlink_blocking(source, destination, source)
}

/// Move declared outputs back into the workspace. Takes ownership of the
/// sandbox so it is removed only after the move finishes, even if the caller
/// stops waiting for it. A sandbox kept for inspection keeps its outputs, so
/// they are copied instead.
async fn copy_sandbox_outputs(
    outputs: &[WorkspacePath],
    sandbox: SandboxDir,
    workspace_root: &Path,
    lease: Option<&ExecutionPermit>,
) -> Result<()> {
    let output_paths = outputs.to_vec();
    let execroot = sandbox.root().join("execroot");
    let label = execroot.display().to_string();
    let workspace = workspace_root.to_path_buf();
    let failure = label.clone();
    let move_outputs = !sandbox.keep;
    spawn_admitted(lease, move || {
        let copied =
            copy_outputs_blocking(&output_paths, &execroot, &workspace, &label, move_outputs);
        sandbox.remove_now();
        copied
    })
    .await
    .map_err(|source| Error::FileAction {
        action: "copy_sandbox_outputs",
        path: failure,
        source: std::io::Error::other(source.to_string()),
    })?
}

/// Move or copy every declared output out of the execroot, after checking
/// that the command produced all of them, so a missing output names itself
/// and leaves the workspace untouched.
fn copy_outputs_blocking(
    outputs: &[WorkspacePath],
    execroot: &Path,
    workspace: &Path,
    label: &str,
    move_outputs: bool,
) -> Result<()> {
    for output in outputs {
        match std::fs::symlink_metadata(output.resolve(execroot)) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::MissingOutput {
                    path: output.as_str().to_string(),
                    stderr: None,
                });
            }
            Err(source) => {
                return Err(Error::ReadOutput {
                    path: output.as_str().to_string(),
                    source,
                });
            }
        }
    }
    let result = if move_outputs {
        // An output nested in another declared output moves with it.
        crate::remote::output_roots(outputs)
            .iter()
            .try_for_each(|output| {
                move_sandbox_output_blocking(&output.resolve(execroot), &output.resolve(workspace))
            })
    } else {
        outputs.iter().try_for_each(|output| {
            copy_sandbox_output_blocking(&output.resolve(execroot), &output.resolve(workspace))
        })
    };
    result.map_err(|source| Error::FileAction {
        action: "copy_sandbox_outputs",
        path: label.to_string(),
        source,
    })
}

/// Rename an output out of a sandbox that is about to be removed, so its
/// bytes are not written a second time. Falls back to a copy when the rename
/// fails, such as across filesystems or for a directory without owner write
/// access, and when the output holds a file with another hard link: staged
/// inputs are symlinks into the workspace, so that link may be a workspace
/// file the output must not share an inode with.
fn move_sandbox_output_blocking(source: &Path, destination: &Path) -> std::io::Result<()> {
    if solely_linked(source)? {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        remove_path_blocking(destination)?;
        if std::fs::rename(source, destination).is_ok() {
            return Ok(());
        }
    }
    copy_sandbox_output_blocking(source, destination)
}

/// Whether every entry under `path` is a directory, a symlink, or a regular
/// file with no other hard link. Special files take the copy path, which
/// skips them.
fn solely_linked(path: &Path) -> std::io::Result<bool> {
    let metadata = std::fs::symlink_metadata(path)?;
    let kind = metadata.file_type();
    if kind.is_symlink() {
        return Ok(true);
    }
    if kind.is_file() {
        #[cfg(unix)]
        return Ok(std::os::unix::fs::MetadataExt::nlink(&metadata) == 1);
        #[cfg(not(unix))]
        return Ok(false);
    }
    if !kind.is_dir() {
        return Ok(false);
    }
    for child in std::fs::read_dir(path)? {
        if !solely_linked(&child?.path())? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Give the directories above each staged input the permissions they have in
/// the workspace. Directories created on the way to an input otherwise take
/// default modes, so a `0700` directory would arrive as `0755`. Runs after
/// every input is staged, deepest directories first, so a restrictive parent
/// cannot block staging its siblings.
fn mirror_ancestor_permissions(
    workspace_root: &Path,
    sandbox_execroot: &Path,
    inputs: &[WorkspacePath],
    keep_writable: &[PathBuf],
) -> std::io::Result<()> {
    let mut directories = std::collections::BTreeSet::new();
    for input in inputs {
        for ancestor in Path::new(input.as_str()).ancestors().skip(1) {
            if !ancestor.as_os_str().is_empty() {
                directories.insert(ancestor.to_path_buf());
            }
        }
    }
    let mut ordered = directories.into_iter().collect::<Vec<_>>();
    ordered.sort_by_key(|directory| std::cmp::Reverse(directory.components().count()));
    for directory in ordered {
        if keep_writable
            .iter()
            .any(|kept| kept.starts_with(&directory))
        {
            continue;
        }
        let source = std::fs::symlink_metadata(workspace_root.join(&directory));
        let destination = std::fs::symlink_metadata(sandbox_execroot.join(&directory));
        if let (Ok(source), Ok(destination)) = (source, destination) {
            if source.is_dir()
                && destination.is_dir()
                && !source.file_type().is_symlink()
                && !destination.file_type().is_symlink()
            {
                std::fs::set_permissions(sandbox_execroot.join(&directory), source.permissions())?;
            }
        }
    }
    Ok(())
}
