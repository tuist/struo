//! Struo manifest frontend.
//!
//! Loads declarative `struo.toml` package files into a shared
//! [`Target`] IR. TOML keeps target declarations literal and
//! straightforward for humans and agents to patch.

pub mod analysis;
mod build_settings;
mod cache_provider;
mod cache_resolution;
pub mod deferred_graph;
mod error;
mod examples;
mod graph;
mod infrastructure_editor;
mod infrastructure_snapshot;
mod loading;
pub mod loops;
mod toolchain_editor;
mod toolchain_family;
mod toolchain_record;
pub use loading::{LoadingInputs, WorkspaceReading};
mod manifest;
mod manifest_editor;
mod module_contract;
mod modules;
mod native_project;
pub use native_project::{
    built_in_native_project_kinds_requiring_tool, export_native_projects, native_invocation,
    ExportedNativeProject, NativeInvocation, NativeProjectExport,
};
pub use resolution::{BareBuild, BareBuildVariant, ResolutionRecord, ResolverInputs};
mod resolution;
mod script;
mod secret_providers;
mod starlark_manifest;
mod target;
mod target_ref;
mod target_references;
mod target_validator;
pub use secret_providers::{SecretProvider, SecretProviders};
mod toolchains;
mod triggers;
mod workspace;
mod workspace_validator;

/// The declarative per-package manifest file.
pub const TOML_BUILD_FILE_NAME: &str = "struo.toml";

/// The Starlark per-package manifest file. It declares what a
/// `struo.toml` in the same directory would, and a package has one or the
/// other.
pub const STARLARK_BUILD_FILE_NAME: &str = "struo.star";

pub const BUILD_FILE_NAME: &str = TOML_BUILD_FILE_NAME;

/// The root manifest as `struo.toml` source: the file itself, or what the
/// root `struo.star` evaluates to. `None` when the root has neither.
pub fn read_root_manifest(root: &std::path::Path) -> Result<Option<String>> {
    starlark_manifest::read_manifest_unrecorded(root, "")
}

/// The manifest file at the root: `struo.star` when it exists, otherwise
/// `struo.toml`, which may not exist.
#[must_use]
pub fn root_manifest_path(root: &std::path::Path) -> std::path::PathBuf {
    let starlark = root.join(STARLARK_BUILD_FILE_NAME);
    if starlark.is_file() {
        starlark
    } else {
        root.join(TOML_BUILD_FILE_NAME)
    }
}

pub use analysis::flush_host_tree_digest_caches;
pub use build_settings::{BUILT_IN_CONFIGURATION_KEYS, NEVER_ACTIVE_TOKEN};
pub use cache_provider::{
    BlaxelExecutionProviderConfig, BoatExecutionProviderConfig, CacheProviderConfig,
    CloudflareExecutionProviderConfig, DaytonaExecutionProviderConfig,
    DockerExecutionProviderConfig, E2bExecutionProviderConfig, ExecutionProviderConfig,
    HttpCacheProviderConfig, InfrastructureAuthConfig, InfrastructureConfig,
    InfrastructureProviderConfig, LangSmithExecutionProviderConfig,
    MicrosandboxExecutionProviderConfig, NamedCacheProviderConfig,
    NorthflankExecutionProviderConfig, ObjectStoreCacheProviderConfig, OidcAuthConfig,
    OidcGrantConfig, OpenSandboxExecutionProviderConfig, ReapiProviderConfig,
    RunloopExecutionProviderConfig, SpritesProviderConfig, TogetherExecutionProviderConfig,
    TuistCacheProviderConfig, VercelExecutionProviderConfig, DEFAULT_TUIST_URL,
};
pub use cache_resolution::{
    bind_execution_environment, resolve_cache_provider, resolve_execution_provider,
    user_secret_sources, ResolvedCacheProviderConfig, ResolvedHttpCacheProviderConfig,
    ResolvedObjectStoreCacheProviderConfig, ResolvedReapiProviderConfig,
    ResolvedTuistCacheProviderConfig,
};
pub use error::{CacheProviderError, Error, ManifestSchemaError, Result, ScriptHeaderError};
pub use examples::{load_example_bundle, load_target_kind_example};
pub use graph::{
    built_in_target_kind_schema, built_in_target_kind_schemas, built_in_target_kind_schemas_result,
    graph_from_targets, graph_from_targets_result, incompatible_targets, load_graph_workspace,
    load_graph_workspace_with_configuration, load_graph_workspace_with_native_seeds,
    target_kind_schemas_for_workspace, validate_module_source, AttrSchema, DepSchema, Diagnostic,
    GraphTarget, Incompatibility, SourceReference, TargetKindExample, TargetKindExampleBundle,
    TargetKindExampleFile, TargetKindExampleRoot, TargetKindExampleSource, TargetKindSchema,
    TargetLabel, ToolRequirement, Verb, COMPATIBILITY_REPAIR_ATTR,
};
pub use infrastructure_editor::{apply_infrastructure_binding, InfrastructureBinding};
pub use infrastructure_snapshot::InfrastructureSnapshot;
pub use manifest::{
    load_cache_provider_toml_str, load_coverage_selection, load_infrastructure_toml_str,
    load_local_execution_state, load_secret_fingerprint_key_env_toml_str,
    load_secret_providers_toml_str, load_toml_str, load_toolchains_toml_str,
    load_workspace_configuration, load_workspace_configuration_recorded, parse_size,
    BuildConfiguration, ConfigurationOverrides, CoverageSelectionConfig, LocalExecutionStateConfig,
};
pub use manifest_editor::{
    apply_operations, apply_operations_with_schemas, EditOperation, TargetSpec, TargetUpdate,
    EDIT_ATTRS_HINT,
};
pub use module_contract::{module_authoring_contract, ContractEntry, ModuleAuthoringContract};
pub use script::{parse_script_annotations, script_has_struo_directives, ScriptAnnotations};
pub use starlark_manifest::{
    convert_example_manifests_to_starlark, starlark_loads, EditableManifest,
};
pub use target::{AttrValue, Target};
pub use target_ref::{
    absolutize, normalize_cli_target, normalize_cli_target_from, normalize_manifest_target,
    target_id, validate_target_name, TargetIdError,
};
pub use target_references::{
    forwarded_in_graph, forwarded_selection, FILES_PROVIDER, SOURCES_ORDER_ATTR, SOURCES_ROLE,
};
pub use target_validator::validate_target;
pub use toolchain_editor::{apply_toolchain_edit, ToolchainEdit};
pub use toolchain_family::{
    host_toolchain_platform, FamilyFailure, FamilyRefresh, HostProbe, InstallationProbe,
    NoProducerActions, ProducedFacts, ProducerAction, ProducerRunner,
};
pub use toolchain_record::{
    canonical_json, canonical_sha256, evidence_digest, refresh_command, scope_guard_roots,
    seal_scope_evidence, toolchain_facts_status, ToolchainFactsStatus, TOOLCHAIN_FACTS_FORMAT,
};
pub use toolchains::{select_instance, ToolchainInstance, TOOLCHAIN_PLATFORMS};
pub use triggers::{
    apply_trigger_operations, load_triggers_toml_str, ref_matches, validate_triggers,
    TriggerConfiguration, TriggerEditOperation, TriggerInvocation, TriggerOn, TriggerSpec,
    TRIGGER_EVENTS,
};
pub use workspace::{
    load_cache_provider, load_cache_provider_override, load_declared_targets, load_file,
    load_infrastructure_config, load_local_cache_max_size, load_package_targets,
    load_secret_fingerprint_key_env, load_secret_providers, load_workspace,
    load_workspace_with_configuration, load_workspace_with_configuration_recorded,
    load_workspace_with_native_seeds, WORKFLOWS_PACKAGE,
};
pub use workspace_validator::{
    edit_distance, missing_dependency_diagnostic, nearest_name, validate_workspace,
    validate_workspace_graph,
};
