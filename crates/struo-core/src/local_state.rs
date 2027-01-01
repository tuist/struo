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
mod manager;
mod records;
mod warm_up;

#[cfg(target_os = "linux")]
pub use manager::StagedOutputs;
pub use manager::{LocalExecutionState, LocalStateTransaction};
pub use struo_foundation::local_state::{
    inherit_workspace_execution_lease, WorkspaceExecutionLease,
};
pub(crate) use struo_foundation::local_state::{lease, LeaseInheritance};
pub use warm_up::{
    expect_warm_up, interrupt_warm_up, request_warm_up, warm_up_pending, StoreRequest, WarmUp,
};
pub(crate) use warm_up::{request_store, warm_up_follows};

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;

#[cfg(all(test, not(unix)))]
mod non_unix_tests {
    #[tokio::test]
    async fn unsupported_hosts_reject_local_execution_state() {
        let workspace = tempfile::tempdir().unwrap();
        assert!(crate::LocalExecutionState::open(workspace.path(), 1024).is_err());
    }
}
