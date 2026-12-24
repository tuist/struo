//! The orchestrator's side of a run: update the copy of the worktree, then become
//! the command.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use super::worktree::{apply, pack, Applied, Snapshot};
use super::{INLINE_ARCHIVE, MAX_INLINE_ARCHIVE, ORCHESTRATED};

/// Inputs to [`receive`].
pub(crate) struct ReceiveArgs {
    /// Where the archive is, when it was too large for the environment.
    pub archive: Option<PathBuf>,
    pub root: PathBuf,
    pub nonce: String,
    pub argv: Vec<String>,
}

/// What the orchestrator prints instead of running the command when its copy is not
/// the one the changes apply to. The nonce keeps a command's own output from
/// being mistaken for it.
pub(super) fn stale_marker(nonce: &str) -> String {
    format!("struo-orchestrator-stale {nonce}\n")
}

pub(crate) fn receive(args: &ReceiveArgs) -> Result<ExitCode> {
    let archive: Box<dyn std::io::Read> = if let Some(path) = &args.archive {
        let file = std::fs::File::open(path).context("opening the worktree archive")?;
        // The open file stays readable, and nothing is left if this stops.
        let _ = std::fs::remove_file(path);
        Box::new(std::io::BufReader::new(file))
    } else {
        let encoded = std::env::var(INLINE_ARCHIVE).context("no worktree archive was sent")?;
        Box::new(std::io::Cursor::new(STANDARD.decode(encoded)?))
    };
    let state = args.root.with_extension("held.json");
    let applied =
        apply(archive, &args.root, &state).context("updating the sandbox's copy of the worktree");
    if applied? == Applied::Stale {
        eprint!("{}", stale_marker(&args.nonce));
        return Ok(ExitCode::FAILURE);
    }
    become_command(args)
}

/// Archive the build outputs that changed since the caller last took them, and
/// print the archive in base64, or the path of one too large for that.
/// `have` identifies the outputs the caller still holds.
pub(crate) fn collect(root: &Path, have: Option<&str>) -> Result<ExitCode> {
    let outputs = root.join(super::OUTPUTS);
    let state = root.with_extension("returned.json");
    let base = std::fs::read(&state)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Snapshot>(&bytes).ok())
        .filter(|returned| have == Some(returned.identity().as_str()));
    let current = Snapshot::walk(&outputs).context("reading the build outputs")?;
    let path = root.with_file_name(format!("{}.tar.zst", uuid::Uuid::new_v4().simple()));
    pack(
        &outputs,
        &current,
        base.as_ref(),
        std::fs::File::create(&path)?,
    )?;
    std::fs::write(&state, serde_json::to_vec(&current)?)?;
    if std::fs::metadata(&path)?.len() <= MAX_INLINE_ARCHIVE {
        println!("inline {}", STANDARD.encode(std::fs::read(&path)?));
        std::fs::remove_file(&path)?;
    } else {
        println!("file {}", path.display());
    }
    Ok(ExitCode::SUCCESS)
}

/// Replace this process, so signals and the exit status are the command's.
#[cfg(unix)]
fn become_command(args: &ReceiveArgs) -> Result<ExitCode> {
    use std::os::unix::process::CommandExt as _;

    let (program, rest) = args.argv.split_first().context("no command to run")?;
    let mut command = if program == "struo" {
        // The build the caller runs, not one the machine came with.
        std::process::Command::new(std::env::current_exe()?)
    } else {
        std::process::Command::new(program)
    };
    let error = command
        .args(rest)
        .current_dir(&args.root)
        .env_remove(INLINE_ARCHIVE)
        .env(ORCHESTRATED, "1")
        .exec();
    Err(error).with_context(|| format!("starting `{program}` in the sandbox"))
}

#[cfg(not(unix))]
fn become_command(_: &ReceiveArgs) -> Result<ExitCode> {
    anyhow::bail!("an orchestrator cannot run on this platform")
}
