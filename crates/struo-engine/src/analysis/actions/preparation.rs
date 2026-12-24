use anyhow::{Context, Result};
use struo_frontend::analysis::DeclaredAction;

use super::{pending_outputs, DeclaredActionContext};

pub(super) async fn restore_generated_directories(
    repair: &super::Repair<'_>,
    declared: &DeclaredAction,
    available: &std::collections::BTreeMap<String, super::AvailableInput>,
) -> Result<()> {
    let mut outputs = std::collections::BTreeMap::new();
    for input in &declared.inputs {
        if super::resolve_available_input(available, input).is_some() {
            continue;
        }
        for (path, value) in super::generated_input_children(available, input) {
            if !value.materialized {
                outputs.insert(path.clone(), value.blob_digest);
            }
        }
    }
    if !outputs.is_empty() {
        // A directory assembled by earlier actions has no single producer.
        // Hash its complete children, not a partially materialized cache hit.
        repair
            .restore(&struo_cas::ActionResult {
                exit_code: 0,
                stdout: None,
                stderr: None,
                outputs,
            })
            .await?;
    }
    Ok(())
}

pub(super) async fn restore(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
) -> Result<pending_outputs::Restoration> {
    pending_outputs::restore_admitted(
        &context.repair(),
        context.prior_cached_results,
        context.available_inputs,
        declared,
    )
    .await
    .with_context(|| {
        format!(
            "materializing prerequisites for action {} for {} ({})",
            context.index, context.target_id, context.identifier
        )
    })
}

pub(super) async fn setup(
    context: &DeclaredActionContext<'_>,
    action: &struo_core::Action,
    declared: &DeclaredAction,
    lease: &struo_core::ExecutionPermit,
) -> Result<()> {
    if matches!(
        action,
        struo_core::Action::RunCommand {
            sandbox: struo_core::SandboxMode::Off,
            ..
        }
    ) && struo_core::Executor::resolve(action)? == struo_core::Executor::Local
    {
        super::prepare_command_setup_admitted(
            context.workspace,
            &declared.clean_paths,
            &declared.create_dirs,
            lease,
        )
        .await?;
    }
    if !matches!(
        action,
        struo_core::Action::ExtractArchive { .. }
            | struo_core::Action::RunCommand {
                sandbox: struo_core::SandboxMode::ReadOnlyWorkspace,
                ..
            }
    ) {
        output_parents(context.workspace, action, &declared.outputs, lease).await?;
    }
    if !private_arg_files(action)? {
        write_args(context.workspace, &declared.arg_files, lease).await?;
    }
    Ok(())
}

pub(super) fn private_arg_files(action: &struo_core::Action) -> Result<bool> {
    Ok(matches!(
        action,
        struo_core::Action::RunCommand {
            sandbox: struo_core::SandboxMode::Inputs | struo_core::SandboxMode::CopiedInputs,
            ..
        }
    ) && struo_core::Executor::resolve(action)? == struo_core::Executor::Local)
}

pub(super) async fn output_parents(
    workspace: &std::path::Path,
    action: &struo_core::Action,
    outputs: &[String],
    lease: &struo_core::ExecutionPermit,
) -> Result<()> {
    if let struo_core::Action::ExtractZip {
        source,
        destination,
        ..
    } = action
    {
        struo_core::validate_local_zip_paths(workspace, source, destination)?;
    }
    let workspace = workspace.to_path_buf();
    let outputs = outputs
        .iter()
        .map(|path| super::workspace_path(path, "declared output path"))
        .collect::<Result<Vec<_>>>()?;
    lease
        .run_blocking(move || super::ensure_output_parent_dirs(&workspace, &outputs))
        .await??;
    Ok(())
}

pub(super) async fn write_args(
    workspace: &std::path::Path,
    arg_files: &[struo_frontend::analysis::DeclaredArgFile],
    lease: &struo_core::ExecutionPermit,
) -> Result<()> {
    let workspace = workspace.to_path_buf();
    let arg_files = arg_files.to_vec();
    lease
        .run_blocking(move || super::materialize_declared_arg_files(&workspace, &arg_files))
        .await??;
    Ok(())
}
