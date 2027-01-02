use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{Action, ExecutionPermit, OutputSymlinkMode, SandboxMode, WorkspacePath};
use struo_frontend::analysis::DeclaredAction;

use super::super::pipeline::Pipeline;
use super::super::source_digest_cache::SessionStamp;
use super::DeclaredActionContext;

pub(super) fn enabled(
    context: &DeclaredActionContext<'_>,
    action: &Action,
    declared: &DeclaredAction,
) -> bool {
    context.private
        && matches!(
            action,
            Action::RunCommand {
                sandbox: SandboxMode::Off,
                ..
            }
        )
        && context.pipeline.is_some_and(|pipeline| {
            declared
                .outputs
                .iter()
                .any(|path| pipeline.can_publish_completed(context.target_id, path))
        })
}

/// Capture a single output uncompressed when it is a regular file, falling back
/// to standard local-tier capture for directories or symlinks.
pub(super) async fn capture_raw_or_local(
    path: &WorkspacePath,
    workspace: &Path,
    cache: &CacheProvider,
    lease: &ExecutionPermit,
) -> std::result::Result<Digest, struo_core::Error> {
    if let Some(digest) =
        struo_core::capture_output_file_uncompressed_with_workers(path, workspace, cache, lease, 2)
            .await?
    {
        return Ok(digest);
    }
    let captured = struo_core::capture_outputs_admitted(
        std::slice::from_ref(path),
        workspace,
        &cache.local_tier(),
        OutputSymlinkMode::default(),
        Some(lease),
    )
    .await?;
    Ok(captured[path.as_str()])
}

async fn pre_publish_completed(
    context: &DeclaredActionContext<'_>,
    pipeline: &Pipeline,
    paths: Vec<WorkspacePath>,
    lease: &ExecutionPermit,
) -> Result<Vec<(WorkspacePath, Digest)>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let workspace = context.workspace.to_path_buf();
    let digests = lease
        .run_blocking(move || {
            paths
                .into_iter()
                .filter_map(|path| {
                    let file = path.resolve(&workspace);
                    let stamp = SessionStamp::of_path(&file);
                    struo_core::digest_output_file(&file)
                        .transpose()
                        .map(|digest| digest.map(|digest| (path, stamp, digest)))
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .await??;
    for (path, stamp, digest) in &digests {
        if let Some(cache) = context.source_digest_cache {
            cache.record_session_output(path.as_str(), *stamp, *digest);
        }
        pipeline
            .ready(context.target_id, path.as_str(), *digest)
            .await?;
        tracing::debug!(
            target = context.target_id,
            path = path.as_str(),
            "published completed action output before capture"
        );
    }
    Ok(digests
        .into_iter()
        .map(|(path, _, digest)| (path, digest))
        .collect())
}

pub(super) async fn capture(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
    result: &mut ActionResult,
    lease: &ExecutionPermit,
) -> Result<()> {
    let pipeline = context.pipeline.expect("completed-output pipeline");
    let outputs = declared
        .outputs
        .iter()
        .map(|path| super::workspace_path(path, "completed output"))
        .collect::<Result<Vec<_>>>()?;
    let publish_paths = outputs
        .iter()
        .filter(|path| pipeline.can_publish_completed(context.target_id, path.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let digests = pre_publish_completed(context, pipeline, publish_paths, lease).await?;
    let captured = struo_core::capture_outputs_admitted(
        &outputs,
        context.workspace,
        context.cache,
        OutputSymlinkMode::default(),
        Some(lease),
    )
    .await?;
    for (path, digest) in digests {
        anyhow::ensure!(
            captured.get(path.as_str()) == Some(&digest),
            "completed output `{}` changed during capture",
            path.as_str()
        );
    }
    result.outputs.extend(captured);
    Ok(())
}

pub(super) async fn capture_uncompressed(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
    result: &mut ActionResult,
    lease: &ExecutionPermit,
) -> Result<()> {
    let pipeline = context.pipeline.expect("completed-output pipeline");
    let outputs = declared
        .outputs
        .iter()
        .map(|path| super::workspace_path(path, "completed output"))
        .collect::<Result<Vec<_>>>()?;
    let publish_paths = outputs
        .iter()
        .filter(|path| {
            pipeline.can_publish_completed(context.target_id, path.as_str())
                && !result.outputs.contains_key(path.as_str())
        })
        .cloned()
        .collect::<Vec<_>>();
    let pre_published: BTreeMap<String, Digest> =
        pre_publish_completed(context, pipeline, publish_paths, lease)
            .await?
            .into_iter()
            .map(|(path, digest)| (path.as_str().to_owned(), digest))
            .collect();
    let (completed, rest): (Vec<_>, Vec<_>) = outputs
        .into_iter()
        .partition(|path| pipeline.can_publish_completed(context.target_id, path.as_str()));
    for path in completed.into_iter().chain(rest) {
        if let Some(&existing) = result.outputs.get(path.as_str()) {
            if pipeline.can_publish_completed(context.target_id, path.as_str()) {
                pipeline
                    .ready(context.target_id, path.as_str(), existing)
                    .await?;
            }
            continue;
        }
        let publish = pipeline.can_publish_completed(context.target_id, path.as_str())
            && !pre_published.contains_key(path.as_str());
        let digest = capture_raw_or_local(&path, context.workspace, context.cache, lease).await?;
        if let Some(&expected) = pre_published.get(path.as_str()) {
            anyhow::ensure!(
                digest == expected,
                "completed output `{}` changed during capture",
                path.as_str()
            );
        } else if publish {
            pipeline
                .ready(context.target_id, path.as_str(), digest)
                .await?;
            tracing::debug!(
                target = context.target_id,
                path = path.as_str(),
                "published completed action output"
            );
        }
        result.outputs.insert(path.as_str().to_owned(), digest);
    }
    pipeline.validate(context.target_id, &result.outputs)?;
    Ok(())
}
