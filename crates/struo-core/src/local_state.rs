//! Workspace-private mutable execution state, with Unix writer-lifetime leases.
//!
//! Acquire an exclusive [`WorkspaceExecutionLease`] before opening state, and
//! retain it through output capture. Stateless readers acquire a shared lease.
//! The local executor passes the gate and active family leases to commands.
//! Commands are trusted: they must not close these descriptors, mark them
//! close-on-exec, or delegate writes to an unmanaged service. Descendants must
//! finish before committing a transaction. These are not sandbox guarantees.
//!
//! Unlike the RFC's supervisor, an inherited kernel lock waits for orphan
//! writers after client SIGKILL instead of eagerly cancelling them. No recovery
//! or eviction can pass the gate until those writers close their descriptors.
//! Linux and macOS are supported, with a local filesystem supporting flock and fsync.
//! Retention and growth reservations are not a hard filesystem quota. Callers
//! poll [`LocalStateTransaction::check_capacity`] during execution and stop and
//! reap writers on failure. This module does not spawn or cancel commands.

mod capacity;
mod donors;
mod lease;
mod manager;
mod records;

pub use lease::WorkspaceExecutionLease;
pub use manager::{LocalExecutionState, LocalStateTransaction};

pub(crate) use lease::{attach, inheritance, inheritance_scoped, KernelLease};

/// Controls which local-state family leases a spawned command inherits.
///
/// Storing a `Weak` handle ensures clones of an [`crate::ExecutionPermit`] can
/// never keep a family lease alive past [`LocalStateTransaction::commit`].
#[derive(Debug, Clone, Default)]
pub(crate) enum LeaseInheritance {
    #[default]
    AllActive,
    Scoped(Option<std::sync::Weak<KernelLease>>),
}

/// Attach registered workspace and active family leases to a direct local
/// command. Call before spawning and drop the command builder before committing
/// state. Unregistered workspaces are unchanged. Trusted children must preserve
/// inherited descriptors for as long as they or their descendants can write.
pub fn inherit_workspace_execution_lease(
    workspace: &std::path::Path,
    command: &mut tokio::process::Command,
) -> std::io::Result<()> {
    attach(command, inheritance(workspace)?);
    Ok(())
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;
