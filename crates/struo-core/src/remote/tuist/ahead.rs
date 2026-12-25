//! Executing an action whose inputs may still be downloading.

use std::path::Path;

use futures::FutureExt as _;
use struo_cas::{reapi, CacheProvider};

use crate::remote::ahead::{ExecutedAhead, RemoteOutputs};
use crate::remote::{CommandFilesystemSetup, PreparedCommand};
use crate::{Action, Executor, RemoteIoLimits, Result, WorkspacePath};

use super::{connect, output_entries, prepare, tree, upload_missing, Entry, EAGER_INPUT_BYTES};

/// Workspace input an action started ahead may hash, which the build hashes
/// again when it reaches the action.
const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;

/// What `entries` make available to a later action, or `None` when they hold
/// a link, which only an installed tree can resolve.
pub(super) fn outputs(roots: &[WorkspacePath], entries: &[Entry]) -> Option<RemoteOutputs> {
    let mut outputs = RemoteOutputs {
        roots: roots.iter().map(|root| root.as_str().into()).collect(),
        ..RemoteOutputs::default()
    };
    for entry in entries {
        match entry {
            Entry::File(path, digest, executable) => {
                outputs
                    .files
                    .insert(path.clone(), (digest.clone(), *executable));
            }
            Entry::Directory(path) => {
                outputs.directories.insert(path.clone());
            }
            Entry::Link(..) => return None,
        }
    }
    Some(outputs)
}

#[allow(clippy::too_many_lines)]
pub(in crate::remote) async fn execute_ahead(
    action: &Action,
    workspace: &Path,
    cache: &CacheProvider,
    setup: CommandFilesystemSetup<'_>,
    known: &RemoteOutputs,
) -> Result<Option<ExecutedAhead>> {
    let Action::RunCommand {
        argv,
        env,
        cwd,
        inputs,
        outputs: declared_outputs,
        resources,
        timeout_ms,
        success_exit_codes,
        remote: Some(remote),
        stdout_path,
        stderr_path,
        toolchain_guard: None,
        ..
    } = action
    else {
        return Ok(None);
    };
    if !matches!(
        crate::resolve_executor(action)?,
        Executor::Tuist | Executor::Reapi
    ) || env.contains_key(crate::local::tools::POLICY)
        || inputs
            .iter()
            .any(|input| known.within(Path::new(input.as_str())))
    {
        return Ok(None);
    }
    action.validate_execution_policy()?;
    let execution = connect(remote, cache).await?;
    let command = PreparedCommand {
        lease: None,
        argv,
        env,
        cwd: cwd.as_ref(),
        inputs,
        outputs: declared_outputs,
        resources,
        redirect: crate::local::Redirect {
            stdout: stdout_path.as_deref(),
            stderr: stderr_path.as_deref(),
        },
        timeout_ms: *timeout_ms,
        success_exit_codes,
        state_root: None,
    };
    let limits = RemoteIoLimits {
        max_archive_bytes: MAX_INPUT_BYTES,
        ..RemoteIoLimits::default()
    };
    let (digest, input_tree, timeout) = prepare(
        &execution, remote, &command, setup, workspace, limits, false, known,
    )
    .await?;
    // No transfer permit covers this upload, so it only sends what always
    // fits one small request.
    let unsent = input_tree
        .blobs
        .values()
        .filter(|(digest, _)| !execution.holds(digest))
        .map(|(digest, _)| u64::try_from(digest.size_bytes).unwrap_or(u64::MAX))
        .fold(0_u64, u64::saturating_add);
    if unsent > EAGER_INPUT_BYTES {
        return Ok(None);
    }
    let Some(slot) = execution.try_admit() else {
        return Ok(None);
    };
    let run = {
        let (execution, digest) = (execution.clone(), digest.clone());
        let workspace = workspace.to_path_buf();
        async move {
            let _slot = slot;
            let executed = async {
                upload_missing(&execution, &input_tree, &workspace, None, false).await?;
                Ok::<_, crate::Error>(execution.execute(&digest, timeout, false).await?)
            };
            match executed.await {
                Ok(executed) => Some(executed),
                Err(error) => {
                    tracing::debug!(%error, "execution ahead failed");
                    // The build runs the action next and must not trust what
                    // the service held before it lost an input.
                    if matches!(&error, crate::Error::Cas(error) if error.is_not_found()) {
                        execution.forget_present();
                    }
                    None
                }
            }
        }
        .boxed()
    };
    let Some(run) = execution.offer_ahead(&digest, run) else {
        return Ok(None);
    };
    tracing::debug!(action_digest = %digest.hash, "executing remote action ahead of the build");
    let Some(executed) = run.clone().await else {
        return Ok(None);
    };
    let mut ahead = ExecutedAhead {
        outputs: None,
        _execution: run,
        downloads: Vec::new(),
    };
    if executed.timed_out || executed.result.exit_code != 0 {
        return Ok(Some(ahead));
    }
    let result = &executed.result;
    let trees = result
        .output_directories
        .iter()
        .filter_map(|directory| directory.tree_digest.clone())
        .collect::<Vec<_>>();
    if !trees.is_empty() {
        let download = execution.download_ahead(trees);
        download.clone().await;
        ahead.downloads.push(download);
    }
    let limits = RemoteIoLimits::default();
    let entries = output_entries(&execution, cache, &command, result, limits).await?;
    let Some(outputs) = outputs(&super::command::output_roots(declared_outputs), &entries) else {
        return Ok(Some(ahead));
    };
    let files = outputs
        .files
        .values()
        .map(|(digest, _)| digest)
        .collect::<Vec<_>>();
    if total(&files) > limits.max_archive_bytes {
        return Ok(Some(ahead));
    }
    execution.remember(files.iter().copied());
    let logs = [&result.stdout_digest, &result.stderr_digest]
        .into_iter()
        .flatten()
        .filter(|digest| total(&[*digest]) <= limits.max_capture_bytes);
    ahead
        .downloads
        .push(execution.download_ahead(files.into_iter().chain(logs).cloned().collect()));
    ahead.outputs = Some(outputs);
    Ok(Some(ahead))
}

fn total(digests: &[&reapi::Digest]) -> u64 {
    digests
        .iter()
        .map(|digest| u64::try_from(digest.size_bytes).unwrap_or(u64::MAX))
        .fold(0, u64::saturating_add)
}

/// Add the parts of `known` that the declared inputs name to an input tree.
pub(super) fn add_known(
    inputs: &[WorkspacePath],
    known: &RemoteOutputs,
    mut add: impl FnMut(&Path, Option<&(reapi::Digest, bool)>) -> Result<()>,
) -> Result<()> {
    for input in inputs {
        let input = Path::new(input.as_str());
        if !known.contains(input) {
            continue;
        }
        let files = known
            .files
            .iter()
            .filter(|(path, _)| path.starts_with(input));
        let directories = known
            .directories
            .iter()
            .filter(|path| path.starts_with(input));
        let mut found = false;
        for path in directories {
            add(path, None)?;
            found = true;
        }
        for (path, file) in files {
            add(path, Some(file))?;
            found = true;
        }
        if !found {
            return Err(tree::api_error(format!(
                "input `{}` is not among the outputs that contain it",
                input.display()
            )));
        }
    }
    Ok(())
}
