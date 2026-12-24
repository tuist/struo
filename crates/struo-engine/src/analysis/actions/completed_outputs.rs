use anyhow::Result;
use struo_cas::ActionResult;
use struo_core::{Action, ExecutionPermit, OutputSymlinkMode, SandboxMode};
use struo_frontend::analysis::DeclaredAction;

use super::DeclaredActionContext;

pub(super) fn enabled(
    context: &DeclaredActionContext<'_>,
    action: &Action,
    declared: &DeclaredAction,
) -> bool {
    context.producers.workspace_target(context.target_id)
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
    let paths = outputs
        .iter()
        .filter(|path| pipeline.can_publish_completed(context.target_id, path.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let workspace = context.workspace.to_path_buf();
    let digests = lease
        .run_blocking(move || {
            paths
                .into_iter()
                .filter_map(|path| {
                    struo_core::digest_output_file(&path.resolve(&workspace))
                        .transpose()
                        .map(|digest| digest.map(|digest| (path, digest)))
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .await??;
    for (path, digest) in &digests {
        if let Some(cache) = context.source_digest_cache {
            cache.record_session_output(context.workspace, path.as_str(), *digest);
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

#[allow(clippy::too_many_lines)]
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
    let mut pre_published = std::collections::BTreeMap::new();
    let publish_paths = outputs
        .iter()
        .filter(|path| {
            pipeline.can_publish_completed(context.target_id, path.as_str())
                && !result.outputs.contains_key(path.as_str())
        })
        .cloned()
        .collect::<Vec<_>>();
    if !publish_paths.is_empty() {
        let workspace = context.workspace.to_path_buf();
        let digests = lease
            .run_blocking(move || {
                publish_paths
                    .into_iter()
                    .filter_map(|path| {
                        struo_core::digest_output_file(&path.resolve(&workspace))
                            .transpose()
                            .map(|digest| digest.map(|digest| (path, digest)))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .await??;
        for (path, digest) in digests {
            if let Some(cache) = context.source_digest_cache {
                cache.record_session_output(context.workspace, path.as_str(), digest);
            }
            pipeline
                .ready(context.target_id, path.as_str(), digest)
                .await?;
            tracing::debug!(
                target = context.target_id,
                path = path.as_str(),
                "published completed action output before capture"
            );
            pre_published.insert(path.as_str().to_owned(), digest);
        }
    }
    let (completed, rest): (Vec<_>, Vec<_>) = outputs
        .iter()
        .cloned()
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
        let digest = if let Some(digest) =
            struo_core::capture_output_file_uncompressed_with_workers(
                &path,
                context.workspace,
                context.cache,
                lease,
                2,
            )
            .await?
        {
            digest
        } else {
            let captured = struo_core::capture_outputs_admitted(
                std::slice::from_ref(&path),
                context.workspace,
                &context.cache.local_tier(),
                OutputSymlinkMode::default(),
                Some(lease),
            )
            .await?;
            captured[path.as_str()]
        };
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
