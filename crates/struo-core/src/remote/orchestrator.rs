//! A machine that runs whole Struo commands next to a provider's workers.
//!
//! An executor adapter places one prepared action on a machine. An orchestrator is the
//! machine Struo itself runs on, so the round trips between a build and its
//! workers stay inside the provider's network. This module names no provider:
//! an adapter implements [`Orchestrator`], and everything above it, such as
//! mirroring a worktree, uses only that trait.

use std::collections::BTreeMap;
use std::path::Path;

use futures::future::BoxFuture;

use crate::{ActionOutputStream, Result};

/// A command to run on an orchestrator, without a shell in between.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrchestratorCommand {
    pub argv: Vec<String>,
    /// Absolute directory on the orchestrator. The adapter's default when absent.
    pub cwd: Option<String>,
    /// Variables added to the orchestrator's own. Adapters must not store them.
    pub env: BTreeMap<String, String>,
}

/// How a command on an orchestrator ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrchestratorExit {
    Code(i32),
    /// Stopped by [`Orchestrator::cancel`] before it exited by itself.
    Cancelled,
    TimedOut,
}

/// Receives a command's output in order, as it arrives.
pub type OrchestratorOutput<'a> =
    &'a mut (dyn FnMut(ActionOutputStream, &[u8]) -> Result<()> + Send);

/// One running machine that a provider created for this user.
///
/// Implementations own transport concerns: resuming a dropped output stream
/// without losing or repeating bytes, and never starting a command twice when
/// a response is lost.
pub trait Orchestrator: Send + Sync {
    /// The provider's identifier, which reaches the same machine later.
    fn id(&self) -> &str;

    /// Start `command` and return an identifier for the calls below. The
    /// provider hands the command its own short-lived credentials.
    fn start<'a>(&'a self, command: &'a OrchestratorCommand) -> BoxFuture<'a, Result<String>>;

    /// Pass on the output of a started command until it ends.
    fn follow<'a>(
        &'a self,
        command: &'a str,
        output: OrchestratorOutput<'a>,
    ) -> BoxFuture<'a, Result<OrchestratorExit>>;

    /// Ask a command to stop, as an interrupt would. Stopping one that has
    /// already ended succeeds.
    fn cancel<'a>(&'a self, command: &'a str) -> BoxFuture<'a, Result<()>>;

    /// Write a local file to an absolute path on the orchestrator.
    fn upload<'a>(&'a self, local: &'a Path, path: &'a str) -> BoxFuture<'a, Result<()>>;

    /// Read a file on the orchestrator into a local file.
    fn download<'a>(&'a self, path: &'a str, local: &'a Path) -> BoxFuture<'a, Result<()>>;

    /// Whether the provider says the machine no longer exists. A paused or
    /// unreachable one still does.
    fn is_gone(&self) -> BoxFuture<'_, Result<bool>>;

    /// Delete the machine. Deleting one that is gone succeeds.
    fn delete(&self) -> BoxFuture<'_, Result<()>>;
}
