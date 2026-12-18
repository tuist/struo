use std::io::Read as _;
use std::path::Path;

use anyhow::Result;
use struo_cas::{ActionResult, CacheProvider};
use struo_core::{Action, ActionOutputObserver, ActionOutputStream, ExecutionPermit};

#[allow(clippy::too_many_arguments)]
pub(super) async fn execute(
    action: &Action,
    workspace: &Path,
    cache: &CacheProvider,
    observer: Option<&dyn ActionOutputObserver>,
    lease: ExecutionPermit,
    clean_paths: &[String],
    create_dirs: &[String],
    arg_files: &[struo_frontend::analysis::DeclaredArgFile],
    capture: struo_core::OutputCapture<'_>,
    leave_outputs: bool,
    remote_cacheable: bool,
) -> Result<ActionResult> {
    let result = if (matches!(
        capture,
        struo_core::OutputCapture::WorkspacePrivateArtifacts { .. }
    ) || struo_core::Executor::resolve(action)? != struo_core::Executor::Local
        || matches!(
            action,
            Action::RunCommand {
                sandbox: struo_core::SandboxMode::Inputs | struo_core::SandboxMode::CopiedInputs,
                ..
            }
        ))
        && matches!(action, Action::RunCommand { .. })
    {
        let clean_paths = clean_paths
            .iter()
            .map(|path| super::workspace_path(path, "clean_paths entry"))
            .collect::<Result<Vec<_>>>()?;
        let create_dirs = create_dirs
            .iter()
            .map(|path| super::workspace_path(path, "create_dirs entry"))
            .collect::<Result<Vec<_>>>()?;
        let private_args = super::preparation::private_arg_files(action)?;
        let post_setup_inputs = arg_files
            .iter()
            .filter(|_| !private_args)
            .map(|file| super::workspace_path(&file.path, "arg_files path"))
            .collect::<Result<Vec<_>>>()?;
        let inline_files = arg_files
            .iter()
            .filter(|_| private_args)
            .map(|file| {
                Ok((
                    super::workspace_path(&file.path, "arg_files path")?,
                    super::lowering::declared_arg_file_content(file)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        struo_core::Runner::run_uncached_admitted_with_setup(
            action,
            workspace,
            cache,
            false,
            observer,
            lease,
            &clean_paths,
            &create_dirs,
            &post_setup_inputs,
            &inline_files,
            capture,
            remote_cacheable,
        )
        .await
    } else if leave_outputs {
        struo_core::run_uncached_admitted_leaving_outputs(
            action,
            workspace,
            cache,
            observer,
            Some(lease),
        )
        .await
    } else {
        struo_core::run_uncached_admitted(action, workspace, cache, false, observer, lease).await
    };
    match result {
        Ok(result) => Ok(result),
        Err(error) => Err(super::render_execution_error(error, cache).await),
    }
}

pub(super) async fn replay_output(
    result: &ActionResult,
    cache: &CacheProvider,
    observer: Option<&dyn ActionOutputObserver>,
    workspace: &Path,
    lease: &ExecutionPermit,
    ready_outputs: &[struo_frontend::analysis::DeclaredReadyOutput],
) -> Result<()> {
    let Some(observer) = observer else {
        return Ok(());
    };
    let (observer, _) = super::readiness::Observer::new(ready_outputs, Some(observer));
    let parent = workspace.join(".struo/tmp");
    tokio::fs::create_dir_all(&parent).await?;
    for (digest, stream) in [
        (result.stdout, ActionOutputStream::Stdout),
        (result.stderr, ActionOutputStream::Stderr),
    ] {
        let Some(digest) = digest else { continue };
        let mut reader = cache
            .stage_blob_guarded(&digest, &parent, lease.clone())
            .await?
            .into_reader()?;
        loop {
            let (next, bytes) = lease
                .run_blocking(move || {
                    let mut bytes = vec![0; 64 * 1024];
                    let count = reader.read(&mut bytes)?;
                    bytes.truncate(count);
                    Ok::<_, std::io::Error>((reader, bytes))
                })
                .await??;
            reader = next;
            if bytes.is_empty() {
                break;
            }
            observer.observe(stream, &bytes);
        }
    }
    observer.finish();
    Ok(())
}
