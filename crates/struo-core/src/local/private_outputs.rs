use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use struo_cas::{CacheProvider, Digest};

use super::Invocation;
use crate::{Action, Error, Executor, Result, SandboxMode, WorkspacePath};

pub(crate) type WorkspaceArtifacts<'a> = (
    &'a BTreeMap<WorkspacePath, u32>,
    &'a std::sync::OnceLock<BTreeMap<WorkspacePath, Digest>>,
);

const PRIVATE_ROOT: &str = "{{struo.private_root}}";

fn suffix(value: &str) -> Option<&str> {
    value.strip_prefix(PRIVATE_ROOT)?.strip_prefix('/')
}

fn overlaps(left: &WorkspacePath, right: &WorkspacePath) -> bool {
    let (left, right) = (Path::new(left.as_str()), Path::new(right.as_str()));
    left.starts_with(right) || right.starts_with(left)
}

pub(crate) fn validate_workspace_artifacts(
    action: &Action,
    setup: crate::remote::CommandFilesystemSetup<'_>,
    limits: &BTreeMap<WorkspacePath, u32>,
) -> Result<()> {
    let Action::RunCommand {
        argv,
        env,
        cwd,
        inputs,
        outputs,
        sandbox,
        network,
        remote,
        stdout_path,
        stderr_path,
        success_exit_codes,
        ..
    } = action
    else {
        return Err(Executor::Local
            .unsupported("workspace private artifacts on a non-command action")
            .into());
    };
    if *sandbox != SandboxMode::Off
        || remote.is_some()
        || network.is_denied()
        || !setup.inline_files.is_empty()
        || !setup.post_setup_inputs.is_empty()
        || limits.is_empty()
    {
        return Err(Executor::Local
            .unsupported(
                "workspace private artifacts require local sandbox off and no argument files",
            )
            .into());
    }
    if success_exit_codes != &[0] {
        return Err(Executor::Local
            .unsupported("workspace private artifacts require success_exit_codes = [0]")
            .into());
    }
    let redirects = stdout_path
        .iter()
        .chain(stderr_path.iter())
        .map(Box::as_ref);
    if redirects
        .clone()
        .any(|pipe| limits.keys().any(|path| overlaps(path, pipe)))
        || stdout_path
            .as_deref()
            .zip(stderr_path.as_deref())
            .is_some_and(|(out, err)| out != err && overlaps(out, err))
    {
        return Err(Executor::Local
            .unsupported("workspace private artifact and redirect paths overlap")
            .into());
    }
    if argv
        .first()
        .is_some_and(|value| value.contains(PRIVATE_ROOT))
        || env
            .keys()
            .chain(env.values())
            .any(|value| value.contains(PRIVATE_ROOT))
        || cwd
            .iter()
            .chain(inputs)
            .chain(outputs)
            .chain(redirects.clone())
            .chain(setup.clean_paths)
            .chain(setup.create_dirs)
            .any(|path| path.as_str().contains(PRIVATE_ROOT))
        || argv.iter().skip(1).any(|value| {
            value.contains(PRIVATE_ROOT)
                && !suffix(value)
                    .is_some_and(|value| limits.keys().any(|path| path.as_str() == value))
        })
    {
        return Err(Executor::Local
            .unsupported("private paths must be whole declared report arguments")
            .into());
    }
    if limits.iter().any(|(path, limit)| {
        *limit == 0
            || *limit > 8 * 1024 * 1024
            || path.as_str().is_empty()
            || !outputs.contains(path)
            || !argv
                .iter()
                .skip(1)
                .any(|arg| suffix(arg) == Some(path.as_str()))
            || limits
                .keys()
                .any(|other| other != path && Path::new(other.as_str()).starts_with(path.as_str()))
    }) || redirects.clone().any(|path| !outputs.contains(path))
        || outputs
            .iter()
            .any(|path| !limits.contains_key(path) && !redirects.clone().any(|pipe| pipe == path))
    {
        return Err(Executor::Local.unsupported("workspace private artifacts require bounded, non-overlapping report outputs and declared redirects").into());
    }
    Ok(())
}

pub(super) fn prepare_scratch(
    invocation: Invocation<'_>,
    argv: &mut [String],
) -> Result<Option<(Arc<tempfile::TempDir>, PathBuf)>> {
    if !invocation.read_only_workspace && invocation.workspace_artifacts.is_none() {
        return Ok(None);
    }
    let (owner, scratch) = super::read_only_scratch(argv.first().ok_or(Error::EmptyArgv)?)?;
    if let Some((limits, _)) = invocation.workspace_artifacts {
        for (raw, arg) in invocation.argv.iter().zip(argv.iter_mut()).skip(1) {
            if let Some(path) = suffix(raw) {
                let path = limits
                    .keys()
                    .find(|key| key.as_str() == path)
                    .ok_or_else(|| Executor::Local.unsupported("unknown private report path"))?;
                *arg = crate::command_path(&path.resolve(&scratch));
            }
        }
    }
    Ok(Some((owner, scratch)))
}

pub(crate) fn validate_redirect(path: &WorkspacePath, workspace: &Path) -> Result<()> {
    let validate = || {
        let absolute = path.resolve(workspace);
        let mut components = Path::new(path.as_str()).components().peekable();
        let mut candidate = workspace.to_path_buf();
        while let Some(part) = components.next() {
            candidate.push(part);
            match candidate.symlink_metadata() {
                Ok(metadata) if components.peek().is_none() => {
                    return check_redirect_file(&metadata)
                }
                Ok(metadata) if metadata.is_dir() => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error),
                Ok(_) => return Err(std::io::Error::other("redirect parent is not a directory")),
            }
        }
        check_redirect_file(&absolute.symlink_metadata()?)
    };
    validate().map_err(|source| Error::FileAction {
        action: "validate_redirect",
        path: path.as_str().to_owned(),
        source,
    })
}

pub(super) fn check_redirect_file(metadata: &std::fs::Metadata) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(std::io::Error::other("redirect must not be a hard link"));
        }
    }
    if !metadata.is_file() {
        return Err(std::io::Error::other(
            "redirect must be a regular unlinked file",
        ));
    }
    Ok(())
}

pub(super) fn prepare(
    invocation: Invocation<'_>,
    workspace: &Path,
    scratch: Option<&PathBuf>,
    program: &str,
) -> Result<PathBuf> {
    let spawn_error = |source| Error::Spawn {
        program: program.to_owned(),
        source,
    };
    let cwd = match (invocation.cwd, scratch) {
        (Some(cwd), Some(scratch)) if cwd.as_str().starts_with("{{struo.private_root}}") => {
            let path = super::read_only::private_cwd(Path::new(cwd.as_str()), scratch)
                .map_err(spawn_error)?;
            std::fs::create_dir_all(&path).map_err(spawn_error)?;
            path
        }
        _ => invocation
            .cwd
            .map_or_else(|| workspace.to_path_buf(), |cwd| cwd.resolve(workspace)),
    };
    if let Some(scratch) = scratch {
        for output in invocation.outputs {
            if invocation.redirect.stdout == Some(output)
                || invocation.redirect.stderr == Some(output)
            {
                continue;
            }
            if let Some(parent) = output.resolve(scratch).parent() {
                std::fs::create_dir_all(parent).map_err(spawn_error)?;
            }
        }
    }
    Ok(cwd)
}

pub(super) async fn capture(
    invocation: Invocation<'_>,
    scratch: Option<&Arc<tempfile::TempDir>>,
    workspace: &Path,
    cache: &CacheProvider,
    exit_code: i32,
) -> Result<BTreeMap<String, Digest>> {
    let Some(scratch) = scratch.filter(|_| invocation.success_exit_codes.contains(&exit_code))
    else {
        return Ok(BTreeMap::new());
    };
    let redirect = invocation.redirect;
    let files: Vec<_> = invocation
        .outputs
        .iter()
        .filter(|path| redirect.stdout != Some(*path) && redirect.stderr != Some(*path))
        .cloned()
        .collect();
    if let Some((limits, receipts)) = invocation.workspace_artifacts {
        let mut outputs = capture_redirects(invocation, workspace, cache).await?;
        let (reports, digests) = crate::remote::import_workspace_private_outputs(
            Arc::clone(scratch),
            &files,
            workspace,
            cache,
            invocation.lease,
            Some(limits),
        )
        .await?;
        outputs.extend(reports);
        let _ = receipts.set(digests);
        return Ok(outputs);
    }
    let mut outputs = crate::remote::import_private_outputs(
        Arc::clone(scratch),
        &files,
        workspace,
        cache,
        invocation.lease,
    )
    .await?;
    outputs.extend(capture_redirects(invocation, workspace, cache).await?);
    Ok(outputs)
}

async fn capture_redirects(
    invocation: Invocation<'_>,
    workspace: &Path,
    cache: &CacheProvider,
) -> Result<BTreeMap<String, Digest>> {
    let pipes: Vec<_> = [invocation.redirect.stdout, invocation.redirect.stderr]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    crate::outputs::capture_admitted(
        &pipes,
        workspace,
        cache,
        crate::OutputSymlinkMode::default(),
        invocation.lease,
    )
    .await
}
