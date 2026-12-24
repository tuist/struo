use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;
use struo_cas::ActionResult;

use super::{append_captured_output, read_tail, DeclaredActionContext};

/// Fails when the action left something other than a report at the path its
/// lint provider names. A linter can stop with the exit code it also uses for
/// findings, and what it printed is then the only explanation.
pub(super) async fn check(
    context: &DeclaredActionContext<'_>,
    result: &ActionResult,
) -> Result<()> {
    let Some(path) = context.lint_report else {
        return Ok(());
    };
    let Some((output, digest)) = result
        .outputs
        .iter()
        .find(|(output, _)| Path::new(path).starts_with(output))
    else {
        return Ok(());
    };
    // A remote worker's outputs may not be in the workspace yet, where an
    // older report can still be.
    let directory = tempfile::tempdir()?;
    let only_report = ActionResult {
        outputs: [(output.clone(), *digest)].into(),
        ..result.clone()
    };
    if let Err(error) =
        struo_core::materialize_outputs(&only_report, directory.path(), context.cache).await
    {
        tracing::debug!(target = context.target_id, path, %error,
            "could not read the lint report to check it");
        return Ok(());
    }
    let report = directory.path().join(path);
    if !report.is_file() {
        return Ok(());
    }
    let checked = tokio::task::spawn_blocking({
        let report = report.clone();
        move || struo_core::check_sarif_report(&report)
    })
    .await?;
    let Err(error) = checked else {
        return Ok(());
    };
    let mut message = format!("the linter left no valid report at `{path}`");
    let contents = read_tail(&report).await?;
    if !contents.is_empty() {
        let _ = write!(
            message,
            "\n\nreport:\n{}",
            String::from_utf8_lossy(&contents)
        );
    }
    for (name, digest) in [("stdout", &result.stdout), ("stderr", &result.stderr)] {
        append_captured_output(context.cache, &mut message, name, digest.as_ref(), None).await;
    }
    Err(error.context(message))
}
