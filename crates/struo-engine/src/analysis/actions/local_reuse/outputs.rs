use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{ensure, Context, Result};
use struo_frontend::analysis::DeclaredLocalState;

use super::super::{completed_outputs, workspace_path, DeclaredActionContext};
use crate::analysis::source_digest_cache::SessionStamp;

pub(in crate::analysis::actions) async fn complete(
    context: &DeclaredActionContext<'_>,
    action: &struo_core::Action,
    declared: &struo_frontend::analysis::DeclaredAction,
    result: &mut struo_cas::ActionResult,
    lease: &struo_core::ExecutionPermit,
    expected: struo_cas::Digest,
) -> Result<()> {
    if uncompressed_capture(context, action, declared)? {
        let capture = async {
            if context.producers.state_is_optional() {
                leave_large(context, declared, result, lease).await?;
            }
            if completed_outputs::enabled(context, action, declared) {
                completed_outputs::capture_uncompressed(context, declared, result, lease).await
            } else {
                let captured =
                    capture_uncompressed(context, declared, &result.outputs, lease).await?;
                result.outputs.extend(captured);
                Ok(())
            }
        };
        let ((), ()) = tokio::try_join!(
            capture,
            super::validate_inputs(context, declared, expected, lease),
        )?;
        return Ok(());
    }
    super::validate_inputs(context, declared, expected, lease).await?;
    if let Some(state) = &declared.local_state {
        publish(context.workspace, state).await?;
    }
    if struo_core::resolve_executor(action)? == struo_core::Executor::Local
        && completed_outputs::enabled(context, action, declared)
    {
        completed_outputs::capture(context, declared, result, lease).await?;
        super::validate_inputs(context, declared, expected, lease).await?;
    } else if declared
        .local_state
        .as_ref()
        .is_some_and(|state| !state.outputs.is_empty())
    {
        let outputs = declared
            .outputs
            .iter()
            .map(|path| workspace_path(path, "local state output"))
            .collect::<Result<Vec<_>>>()?;
        result.outputs.extend(
            struo_core::capture_outputs_admitted(
                &outputs,
                context.workspace,
                context.cache,
                struo_core::OutputSymlinkMode::default(),
                Some(lease),
            )
            .await?,
        );
        super::validate_inputs(context, declared, expected, lease).await?;
    }
    Ok(())
}

/// Whether a stateful workspace action stores its outputs uncompressed.
///
/// These outputs stay in the local tier and nothing in this build reads them
/// before the action completes, so compressing them, such as a large debug
/// executable after every edit, only delays the build. The uncompressed blob
/// has the same digest and still restores a deleted, changed or reverted file.
pub(in crate::analysis::actions) fn uncompressed_capture(
    context: &DeclaredActionContext<'_>,
    action: &struo_core::Action,
    declared: &struo_frontend::analysis::DeclaredAction,
) -> Result<bool> {
    Ok(declared
        .local_state
        .as_ref()
        .is_some_and(|state| state.outputs.is_empty())
        && context.private
        && matches!(
            action,
            struo_core::Action::RunCommand {
                sandbox: struo_core::SandboxMode::Off,
                ..
            }
        )
        && struo_core::resolve_executor(action)? == struo_core::Executor::Local)
}

/// Hash large outputs and leave storing them to the warm-up after this build.
async fn leave_large(
    context: &DeclaredActionContext<'_>,
    declared: &struo_frontend::analysis::DeclaredAction,
    result: &mut struo_cas::ActionResult,
    lease: &struo_core::ExecutionPermit,
) -> Result<()> {
    for path in &declared.outputs {
        if result.outputs.contains_key(path) {
            continue;
        }
        let output = workspace_path(path, "local state output")?;
        let stamp = SessionStamp::of_path(&output.resolve(context.workspace));
        let left = struo_core::store_output_later(&output, context.workspace, context.cache, lease)
            .await?;
        if let Some(digest) = left {
            if let Some(cache) = context.source_digest_cache {
                cache.record_session_output(path, stamp, digest);
            }
            result.outputs.insert(path.clone(), digest);
        }
    }
    Ok(())
}

/// Store regular-file outputs via the fast local path; anything else is captured.
async fn capture_uncompressed(
    context: &DeclaredActionContext<'_>,
    declared: &struo_frontend::analysis::DeclaredAction,
    existing: &BTreeMap<String, struo_cas::Digest>,
    lease: &struo_core::ExecutionPermit,
) -> Result<BTreeMap<String, struo_cas::Digest>> {
    let outputs = declared
        .outputs
        .iter()
        .map(|path| workspace_path(path, "local state output"))
        .collect::<Result<Vec<_>>>()?;
    let mut digests = BTreeMap::new();
    for path in &outputs {
        if existing.contains_key(path.as_str()) {
            continue;
        }
        let Some(digest) = struo_core::capture_output_file_uncompressed(
            path,
            context.workspace,
            context.cache,
            lease,
        )
        .await?
        else {
            return Ok(struo_core::capture_outputs_admitted(
                &outputs,
                context.workspace,
                &context.cache.local_tier(),
                struo_core::OutputSymlinkMode::default(),
                Some(lease),
            )
            .await?);
        };
        digests.insert(path.as_str().to_owned(), digest);
    }
    Ok(digests)
}

async fn publish(workspace: &Path, state: &DeclaredLocalState) -> Result<()> {
    if state.outputs.is_empty() {
        return Ok(());
    }
    let root = tokio::fs::canonicalize(workspace.join(&state.path)).await?;
    for (output, source) in &state.outputs {
        let source = root.join(source);
        let destination = workspace.join(output);
        let metadata = tokio::fs::symlink_metadata(&source)
            .await
            .with_context(|| format!("reading local state output source for `{output}`"))?;
        ensure!(
            metadata.is_file() && tokio::fs::canonicalize(&source).await?.starts_with(&root),
            "local state output source must be a regular file inside its state family"
        );
        let parent = destination.parent().context("state output has no parent")?;
        tokio::fs::create_dir_all(parent).await?;
        let file = tempfile::NamedTempFile::new_in(parent)?;
        tokio::fs::copy(&source, file.path()).await?;
        file.persist(&destination)
            .context("publishing local state output")?;
    }
    Ok(())
}
