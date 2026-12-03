use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;

pub(super) fn run(workspace: &Path, argv: &[String]) -> Result<ExitCode> {
    crate::commands::compatibility::run_passthrough(workspace, argv, "swift", "STRUO_SWIFT_PATH")
}
