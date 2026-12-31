//! Shared lightweight value types, resource admission, secrets, events,
//! paths, and host command helpers used across Struo crates without pulling
//! in CAS storage, SQLite, HTTP, or archive codecs.

pub mod access_trace;
mod action_types;
mod attribution;
mod dependencies;
mod error;
mod events;
#[doc(hidden)]
pub mod execution_path;
pub mod execution_tool;
mod executor_types;
#[doc(hidden)]
pub mod local;
#[doc(hidden)]
pub mod local_state;
mod loop_events;
#[doc(hidden)]
pub mod path;
#[doc(hidden)]
pub mod resource_scope;
pub mod resources;
#[doc(hidden)]
pub mod secrets;
mod source_state;
mod test_results;
pub mod toolchain_path;
mod xdg;

pub use access_trace::tracked::{track_reads, TrackedAccess};
pub use access_trace::{
    run_helper as run_access_trace_helper, Op as AccessKind, HELPER_VERB as ACCESS_TRACE_VERB,
};
pub use action_types::{
    copy_files_destinations, file_sha256_hex, validate_download_executables, ExtractFormat,
    Integrity, IntegrityAlgorithm, MachineUse, NetworkPolicy, RemoteExecution,
};
pub use attribution::{AccessSubject, Attribution};
pub use dependencies::{
    DeclaredLicense, DependencyInventory, OsvCoordinate, ResolvedDependency,
    DECLARED_LICENSE_FEATURE, DEPENDENCY_INVENTORY_FEATURE,
};
pub use error::{Error, Result};
pub use events::{
    LogStream, Phase, PlannedTarget, RunEvent, RunEventBus, TargetResult, TestCaseResult,
    TestTotals, GRAPH_PLAN_FEATURE,
};
pub use execution_path::{
    command_path, portable_host_value, portable_tool_value, resolve_execution_argv,
    resolve_execution_env, resolve_execution_value, EXECUTION_ROOT_MARKER, HOME_MARKER,
    PATH_MARKER,
};
pub use executor_types::{
    requested_platform, static_executor_limits, tuist_limits, tuist_platform, Executor,
    ExecutorLimits, Platform, ResourceDomain,
};
#[cfg(target_os = "linux")]
pub use local::process_group::kill_actions_with_process;
pub use local::process_group::prepare_embedding;
#[doc(hidden)]
pub use local::process_group::spawn_sandboxed_command;
#[cfg(unix)]
pub use local::process_group::{pause_action_process_groups, signal_action_process_groups};
pub use local::process_group::{wait_bounded_command, GroupChild as ActionProcessGroup};
pub use local::read_only::capture_read_only_command;
pub use local::read_only::maybe_run_helper as maybe_run_read_only_helper;
pub use local::read_only::{private_empty_file, private_path};
pub use local::tools::{tool_runtime_files, POLICY as TOOL_SANDBOX_POLICY};
pub use local_state::{inherit_workspace_execution_lease, WorkspaceExecutionLease};
pub use loop_events::{LoopEvent, LoopEventKind, LoopReason, LoopWait, LOOP_RUNS_FEATURE};
pub use path::{WorkspacePath, WorkspacePathError};
pub use resource_scope::{with_resource_permit, with_scheduling_priority};
pub use resources::{
    memory_headroom, transfer_slot, CpuDemand, EvictableCache, ResourceLimits, ResourcePermit,
    ResourcePool, ResourceRequest, TransferSlot, DEFAULT_ACTION_MEMORY_BYTES,
};
pub use secrets::{
    contains_secret_marker, resolve_secret, secret_marker, secret_marker_name,
    secret_marker_with_fingerprint, valid_provider_name, validate_user_secret_sources,
    AccessOutcome, FingerprintScope, Fingerprinter, Redactor, ResolvedSecret, SecretAccess,
    SecretAccessEvent, SecretBroker, SecretContext, SecretEnvironment, SecretError,
    SecretProviders, SecretSource, SecretSpec, SecretValue, StreamRedactor,
    MIN_FINGERPRINT_KEY_BYTES, MIN_SECRET_BYTES, SECRET_ACCESS_FEATURE,
};
pub use source_state::SourceState;
pub use struo_host_tree::tree_stat_fingerprint;
pub use struo_presentation::{
    ActionContext, ActionHistoryKey, ActionPackage, ActionPlatform, ActionPresentation,
};
pub use struo_toolchain_guard as toolchain_guard;
pub use test_results::{
    merge_test_coverage, test_identity, validate_test_results, validate_test_results_for_units,
    TEST_RESULTS_SCHEMA,
};
pub use xdg::Xdg;
