//! Action types and cache-aware execution.
//!
//! Exposes command actions, portable file actions, and an async
//! executor ([`Runner`]) that consults a cache provider before doing
//! work. Subprocess output is streamed through the CAS rather than
//! buffered.

pub use struo_foundation::access_trace;
pub use struo_foundation::{
    run_access_trace_helper, track_reads, AccessKind, TrackedAccess, ACCESS_TRACE_VERB,
};
mod action;
pub mod artifacts;
pub use struo_presentation::ActionHistoryKey;
mod archive;
mod contract;
mod coverage_io;
pub use struo_foundation::{
    DeclaredLicense, DependencyInventory, OsvCoordinate, ResolvedDependency,
    DECLARED_LICENSE_FEATURE, DEPENDENCY_INVENTORY_FEATURE,
};
mod digest_writer;
mod directory_blob;
mod env;
mod error;
pub use struo_presentation::{ActionContext, ActionPackage, ActionPlatform, ActionPresentation};
mod evidence;
mod execute;
pub use execute::OutputCapture;
pub use struo_foundation::execution_tool;
mod executor;
mod file_blob;
pub use file_blob::file_blob_prefetch_header;
mod fingerprint_store;
mod input_digest;
mod lint_results;
mod local;
pub use struo_foundation::wait_bounded_command;
mod local_state;
#[cfg(target_os = "linux")]
pub use local_state::StagedOutputs;
pub use local_state::{
    expect_warm_up, inherit_workspace_execution_lease, interrupt_warm_up, request_warm_up,
    warm_up_pending, LocalExecutionState, LocalStateTransaction, StoreRequest, WarmUp,
    WorkspaceExecutionLease,
};
pub use struo_foundation::{LoopEvent, LoopEventKind, LoopReason, LoopWait, LOOP_RUNS_FEATURE};
#[cfg(target_os = "linux")]
mod network;
mod observation;
pub use observation::{
    establish_retained_observation, lookup_retained_observation, recall_retained_observation,
    remember_retained_observation,
};
mod output_locks;
pub use output_locks::{
    action_output_lock_paths, output_lock_paths, reserve_output_locks, reserve_validation_locks,
    validation_batches, OutputLockAccess,
};
mod outputs;
pub use outputs::capture_admitted as capture_outputs_admitted;
#[cfg(unix)]
pub use outputs::share_read_only_outputs;
pub use outputs::{
    capture_output_file_uncompressed, capture_output_file_uncompressed_with_workers,
    digest_output_file, existing_directory_output_matches_digest, existing_output_matches_digest,
    store_output_later,
};
pub use struo_foundation::{AccessSubject, Attribution};
pub mod persistent_worker;
mod plan;
mod proxy;
mod remote;
pub use remote::ahead::{execute_ahead, with_remote_outputs, ExecutedAhead, RemoteOutputs};
pub use remote::orchestrator::{
    Orchestrator, OrchestratorCommand, OrchestratorExit, OrchestratorOutput,
};
pub use remote::toolchain::{
    exclude_toolchain_placement, start_invocation, toolchain_placements, GuardSession,
};
pub use remote::{
    bind_execution_image, executor_limits, requested_platform, static_executor_limits,
    with_operation_supervision, with_state_root, ExecutorLimits, Platform, TuistOrchestrator,
    TuistOrchestratorSpec,
};
mod repository_state;
mod reproducibility;
mod resource_scope;
pub(crate) use struo_foundation::resources;
mod restore_file;
mod runner;
pub(crate) use struo_foundation::execution_path;
pub(crate) use struo_foundation::path;
pub(crate) use struo_foundation::secrets;
mod source_check;
mod source_transaction;
mod store;
#[doc(hidden)]
pub mod stream;
mod test_manifest;
mod test_plan;
mod test_schedule;
/// What `struo-sandboxes` builds its executors from. Not a stable API.
#[doc(hidden)]
pub mod sandbox_support {
    pub use crate::env::asset_for;
    pub use crate::executor::staging::CapturePermit;
    pub use crate::local::Redirect;
    pub use crate::remote::{
        archive, http, install_sandboxes, join_path, output_install, path, phase, phase_permit,
        CommandFilesystemSetup, Guest, PhasePermit, PreparedCommand, Sandboxes,
    };
    pub use crate::resources::DEFAULT_ACTION_MEMORY_BYTES;
    pub use crate::stream;
    pub use struo_host_tree::program::helper as helper_program;
}
pub mod toolchain_path;
pub use struo_toolchain_guard as toolchain_guard;
pub mod worker;
pub use struo_foundation::Xdg;

pub use action::{
    copy_files_destinations, Action, ArchiveEntry, ArchiveEntryKind, ArchiveFormat, CopyPathMode,
    ExtractFormat, Integrity, IntegrityAlgorithm, NetworkPolicy, OutputSymlinkMode,
    PreparePathMode, RemoteExecution, SandboxMode,
};
pub use contract::{
    validate_action_contract, validate_action_contract_with_options, ActionContractDiagnostic,
    ActionContractOptions, ActionContractReport, FilesystemOperation,
};
pub use contract::{ContractViolation, ContractViolationKind};
pub use env::{
    is_mise_shim, managed_mise, managed_mise_path, select_tool_env, tool_env, workspace_executable,
    workspace_has_mise_config, workspace_mise_command, workspace_mise_env, workspace_prepare_tools,
    workspace_prepared_tool_env, workspace_tool, workspace_tool_command, workspace_tool_env,
    workspace_tool_env_with_executables, workspace_tool_var, ToolEnvError, WorkerPoolSpec,
    MANAGED_MISE_VERSION,
};
pub use error::{Error, Result};
pub use evidence::{
    EvidenceCacheState, EvidenceRecord, EvidenceStatus, EvidenceStore, EvidenceSubject,
};
/// Review findings and the Git coverage that decides whether they still apply.
pub mod evidence_findings {
    pub use crate::evidence::{
        exclusions_are_normalized, normalize_exclusions, sort_findings, About, ChangedPaths,
        ConcludedBy, ConcluderKind, Exclusion, Finding, FindingLocation, FindingsFilter,
        FindingsGroup, FindingsRecord, FindingsStatus, Freshness, FreshnessCheck, GitObject,
        ImportOutcome, RecordedBy, Repository, Severity, CHANGED_PATHS_LIMIT, FINDINGS_SCHEMA,
        FINDINGS_TYPE, MAX_FINDINGS_RECORD_BYTES,
    };
}
pub use execute::{
    file_sha256_hex, unpack_nar_member, validate_download_executables, validate_local_zip_paths,
};
pub use executor::{
    resolve_executor, ExecutionPermit, Executor, ExecutorResources, RemoteIoLimits, ResourceDomain,
};
pub use fingerprint_store::{
    decode_fingerprint, encode_fingerprint, fingerprint_components_digest, FingerprintStore,
};
pub use input_digest::{
    digest_source, digest_source_path, follows_link, symlink_resolves_inside, InputDigestBuilder,
    InputFingerprintComponent, InputFingerprintManifest, SourceDigest, INPUT_FINGERPRINT_SCHEMA,
};
pub use lint_results::{
    check_sarif_report, read_sarif_results, LintArtifacts, LintFinding, LintLocation, LintResults,
    LintSeverity, LintSummary, LINT_RESULTS_SCHEMA,
};
#[doc(hidden)]
pub use local::agent_sandbox::{
    maybe_run_helper as maybe_run_agent_sandbox_helper, reap_sandboxed_processes,
    sandboxed_command, system_paths, toolchain_sandbox_paths, CacheLayer, SandboxProfile,
    SandboxProxy,
};
pub use plan::{BuiltPlan, NodeInfo, Plan, PlanError, PlanNode, PlanOutcome};
pub use proxy::{
    AllowedHost, BodyPolicy, BodyValueRule, ProxyAuditRecord, ProxyBudgets, ProxyError,
    ProxyPolicy, ProxyRequestKind, StepProxy, UpstreamPolicy,
};
pub use remote::{MachineUse, Machines};
pub use repository_state::{is_outside_name, outside_name, repository_state_name, source_path};
pub use reproducibility::{
    verify_reproducible, ReproducibilityDifference, ReproducibilityReport, ReproducibilityTrial,
};
pub use resource_scope::{with_execution_permit, with_resource_permit, with_scheduling_priority};
pub use runner::{
    materialize_outputs, materialize_outputs_admitted, run, run_uncached, run_uncached_admitted,
    run_uncached_admitted_leaving_outputs, run_uncached_contract, run_uncached_observed,
    run_with_cache, run_with_cache_streaming, CacheState, Outcome, RunOpts, Runner,
};
pub use source_check::{
    unrepeatable_digest, writes_move_metadata, KeyedSources, SourceCheck, SourceStamp,
};
pub use source_transaction::{
    SourceChange, SourceDirectory, SourceGuard, SourceProposal, SourceRead, SourceState,
    SourceTransaction, SourceTransactionError, SourceTransactionResult, SourceUpdate,
};
pub use store::{ignore_state_directory, WorkspaceStore};
pub use stream::{ActionOutputObserver, ActionOutputStream, SecretGrant};
#[cfg(target_os = "linux")]
pub use struo_foundation::kill_actions_with_process;
pub use struo_foundation::local::tools::program_libraries;
pub use struo_foundation::{
    capture_read_only_command, command_path, contains_secret_marker, maybe_run_read_only_helper,
    memory_headroom, portable_host_value, portable_tool_value, prepare_embedding,
    private_empty_file, private_path, resolve_execution_argv, resolve_execution_env,
    resolve_execution_value, resolve_secret, secret_marker, secret_marker_name,
    secret_marker_with_fingerprint, spawn_sandboxed_command, tool_runtime_files, transfer_slot,
    valid_provider_name, validate_user_secret_sources, AccessOutcome, ActionProcessGroup,
    CpuDemand, EvictableCache, FingerprintScope, Fingerprinter, LogStream, Phase, PlannedTarget,
    Redactor, ResolvedSecret, ResourceLimits, ResourcePermit, ResourcePool, ResourceRequest,
    RunEvent, RunEventBus, SecretAccess, SecretAccessEvent, SecretBroker, SecretContext,
    SecretEnvironment, SecretError, SecretProviders, SecretSource, SecretSpec, SecretValue,
    TargetResult, TestCaseResult, TestTotals, TransferSlot, WorkspacePath, WorkspacePathError,
    EXECUTION_ROOT_MARKER, GRAPH_PLAN_FEATURE, MIN_FINGERPRINT_KEY_BYTES, MIN_SECRET_BYTES,
    PATH_MARKER, SECRET_ACCESS_FEATURE, TOOL_SANDBOX_POLICY,
};
pub use struo_foundation::{
    merge_test_coverage, test_identity, validate_test_results, validate_test_results_for_units,
    TEST_RESULTS_SCHEMA,
};
#[cfg(unix)]
pub use struo_foundation::{pause_action_process_groups, signal_action_process_groups};
/// Describe a directory tree by the metadata of everything in it, so a caller
/// can tell whether the tree is still the one it hashed without reading it
/// again. See the module documentation for what the description does and does
/// not settle.
pub use struo_host_tree::tree_stat_fingerprint;
pub use test_manifest::{TestManifest, TestSharding, TestUnit, TEST_MANIFEST_SCHEMA};
pub use test_plan::{
    SelectedTest, TestBatch, TestPlan, TestSelectionPolicy, TestSelectionReport, TEST_PLAN_SCHEMA,
    TEST_SELECTION_SCHEMA,
};
pub use test_schedule::{
    TestBatchAttempt, TestBatchAttemptSpec, TestBatchStatus, TestSchedule, TestTimingStore,
    TEST_BATCH_ATTEMPT_SCHEMA, TEST_SCHEDULE_SCHEMA,
};
