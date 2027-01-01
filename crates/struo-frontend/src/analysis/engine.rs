use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use serde_json::Value as JsonValue;
use starlark::environment::{FrozenModule, Module};
use starlark::eval::Evaluator;
use starlark::values::dict::{AllocDict, DictRef};
use starlark::values::list::AllocList;
use starlark::values::Value;

use sha2::Digest as _;

use super::globals::UnchangedWorkspace;
use super::provider::{ProviderValue, SharedProvider};
use super::store::{
    with_active_store, with_store, AnalysisObservations, AnalysisStore, CachedToolCommand,
    CommandPolicy, DeclaredAction, HostCache, HostToolFailure, LocalStateUse,
};
use super::values::{attr_value_to_starlark, json_to_value, value_to_json};
use crate::graph::{Diagnostic, GraphTarget, TargetKindSchema};
use crate::{AttrValue, Target};

mod deferred_graph;
mod expansion;
mod loading;
mod planner;

pub use deferred_graph::ExpandedGraph;

/// Bump when the meaning of an analysis key or a stored analysis changes in a
/// way an older record would not notice.
const ANALYSIS_KEY_SCHEMA: &str = "struo.analysis.v2";

/// Resolve a workspace root to one spelling, so two paths naming the same tree
/// through a symlink or a relative prefix do not get separate records.
fn canonical_root(root: &Path) -> PathBuf {
    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

type ResolverCallback<'a> =
    dyn FnMut(&GraphTarget, &BTreeMap<String, String>) -> Result<Option<JsonValue>> + 'a;

/// Extra execution context supplied by command surfaces.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct AnalysisOptions {
    #[serde(skip_serializing_if = "LocalStateUse::is_never")]
    pub local_execution_state: LocalStateUse,
    /// Selected execution binding, independent of the coordinator platform.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution: Option<struo_foundation::RemoteExecution>,
    /// The event `struo run --event` runs the target for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<JsonValue>,
    /// Request a visible runtime surface for run verbs when the target
    /// kind supports one.
    pub run_visible: bool,
    /// Arguments supplied to the target's generic run verb.
    pub run_arguments: Vec<String>,
    /// Stable semantic test-unit identifiers requested for a test verb.
    pub test_filters: Vec<String>,
    /// Stable batch identifier used to isolate outputs for parallel test runs.
    pub test_batch_id: Option<String>,
    /// Target IDs requested by the current command, exposed to graph resolvers
    /// as `ctx["requested_targets"]`. Omitted from per-target `analysis_key`
    /// serialization because target `impl` functions never observe it, so
    /// unchanged target analyses and outcomes are reused across selections.
    #[serde(skip)]
    pub requested_targets: Vec<String>,
}

impl AnalysisOptions {
    /// The binding `target`'s commands run with.
    fn execution_for(&self, target: &GraphTarget) -> Option<struo_foundation::RemoteExecution> {
        self.execution
            .as_ref()
            .map(|execution| execution.with_exec_properties(&target.exec_properties))
    }
}

/// Returns a sorted, deduplicated list of requested target IDs.
#[must_use]
pub fn canonical_requested_targets(targets: &[String]) -> Vec<String> {
    let mut canonical = targets.to_vec();
    canonical.sort();
    canonical.dedup();
    canonical
}

/// Result of analyzing one target.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AnalysisResult {
    /// Declared command actions in the order the impl emitted them.
    pub actions: Vec<DeclaredAction>,
    /// Provider record returned by the impl (the impl's return value).
    pub provider: JsonValue,
    /// Workspace-relative outputs declared during this analysis.
    pub declared_outputs: Vec<String>,
    /// Everything the impl read from outside itself, retained on replay so
    /// downstream caches can validate the same host observations.
    #[serde(skip)]
    pub observations: AnalysisObservations,
}

#[derive(Debug)]
pub struct AnalysisFailure {
    pub diagnostic: Diagnostic,
}

impl AnalysisFailure {
    /// The analysis failure in `error`'s chain, if any.
    ///
    /// [`crate::Error::Analysis`] holds its failure boxed, and a chain yields
    /// the box, which a plain downcast to `AnalysisFailure` does not match.
    #[must_use]
    pub fn find(error: &anyhow::Error) -> Option<&Self> {
        error.chain().find_map(|cause| {
            cause
                .downcast_ref::<Self>()
                .or_else(|| cause.downcast_ref::<Box<Self>>().map(AsRef::as_ref))
        })
    }
}

impl fmt::Display for AnalysisFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.diagnostic.message)
    }
}

impl std::error::Error for AnalysisFailure {}

type ConfigurationJson = (Option<Vec<u8>>, Option<Vec<u8>>);

/// Command-scoped analysis helper.
///
/// Construct this once for a graph command and reuse it for every
/// target. It compiles the Starlark module once, caches target kind
/// metadata and generic host lookups (`host_which`, `host_command`), and
/// evaluates each target's impl in an isolated heap.
#[derive(Clone)]
pub struct AnalysisEngine {
    source_path: Arc<str>,
    source: Arc<str>,
    analysis_key_prefix: Arc<OnceLock<(String, sha2::Sha256)>>,
    options_json: Arc<OnceLock<Option<Vec<u8>>>>,
    graph_options_json: Arc<OnceLock<Option<Vec<u8>>>>,
    configuration_json: Arc<OnceLock<ConfigurationJson>>,
    portable_uses_built_in: bool,
    built_in_files: Option<Arc<BTreeSet<&'static str>>>,
    compiled: Arc<PreludeCell>,
    host_cache: HostCache,
    options: AnalysisOptions,
    configuration: crate::manifest::BuildConfiguration,
    configuration_path_suffix: String,
    constructor_loading: Option<crate::LoadingInputs>,
    loading: Option<crate::LoadingInputs>,
}

struct CompiledPrelude {
    module: FrozenModule,
    target_kind_callbacks: TargetKindCallbacks,
    target_kind_schemas: Vec<TargetKindSchema>,
}

/// A prelude compiled up front, or on first use.
///
/// A build whose analyses all replay from stored records never evaluates the
/// prelude, and compiling a megabyte of Starlark is most of what such a build
/// spends before its first action. Until something needs the module, target
/// kind schemas come from the ones persisted for the same source, which are
/// read out of the same exports.
#[derive(Default)]
struct PreludeCell {
    compiled: OnceLock<std::result::Result<Arc<CompiledPrelude>, String>>,
    exports: OnceLock<Arc<crate::graph::PreludeExports>>,
    warming: std::sync::atomic::AtomicBool,
}

impl PreludeCell {
    fn compiled(compiled: Arc<CompiledPrelude>) -> Arc<Self> {
        let cell = Self::default();
        let _ = cell.compiled.set(Ok(compiled));
        Arc::new(cell)
    }
}

impl fmt::Debug for AnalysisEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnalysisEngine")
            .field("source_path", &self.source_path)
            .field("source_len", &self.source.len())
            .field(
                "target_kind_callbacks",
                &self
                    .compiled_if_ready()
                    .map(|compiled| &compiled.target_kind_callbacks),
            )
            .field("host_cache", &self.host_cache)
            .field("options", &self.options)
            .field("configuration", &self.configuration)
            .field("configuration_path_suffix", &self.configuration_path_suffix)
            .finish_non_exhaustive()
    }
}

impl AnalysisEngine {
    /// Identity of the loaded implementation and effective build configuration,
    /// independent of checkout and host executable locations.
    pub fn implementation_fingerprint(&self) -> String {
        let mut hash = sha2::Sha256::new();
        let source = if self.portable_uses_built_in {
            crate::modules::built_in_module_source()
        } else {
            &self.source
        };
        hash.update(source.as_bytes());
        hash.update(self.configuration.canonical_bytes());
        hex::encode(hash.finalize())
    }

    /// Engine over the built-in prelude only, with no workspace on disk.
    pub fn new() -> Result<Self> {
        Self::from_source_with_path(
            crate::modules::BUILT_IN_MODULE_PATH,
            crate::modules::built_in_module_source(),
            AnalysisOptions::default(),
            false,
        )
    }

    /// Only the built-in prelude may select a mount and executables before graph loading.
    pub fn bootstrap_environment(
        root: &Path,
        targets: &str,
        requested: Option<Vec<String>>,
        owners: Vec<String>,
        complete: bool,
    ) -> Result<JsonValue> {
        let engine = Self::new()?;
        let callback = engine.compiled()?.module.get("bootstrap_environment")?;
        let store = AnalysisStore::new(root.to_owned(), String::new(), String::new());
        with_active_store(store, || {
            Module::with_temp_heap(|module| {
                let function = module.heap().access_owned_frozen_value(&callback);
                let mut eval = Evaluator::new(&module);
                let plan = eval
                    .eval_function(
                        function,
                        &[
                            module.heap().alloc(targets),
                            requested.map_or_else(Value::new_none, |ids| {
                                module.heap().alloc(AllocList(ids))
                            }),
                            module.heap().alloc(AllocList(owners)),
                            Value::new_bool(complete),
                        ],
                        &[],
                    )
                    .map_err(|error| {
                        let message = error.to_string();
                        match declared_diagnostic(None, &message) {
                            Some(diagnostic) => anyhow!(AnalysisFailure { diagnostic }),
                            None => anyhow!("resolving workspace toolchain: {message}"),
                        }
                    })?;
                plan.to_json_value()
            })
        })
        .1
    }

    /// Engine over a workspace's prelude and configuration, with default
    /// options.
    pub fn for_workspace(root: &Path) -> Result<Self> {
        Self::for_workspace_with_options(root, AnalysisOptions::default())
    }

    /// Canonical target IDs requested for graph resolution, empty for a full
    /// workspace load.
    #[must_use]
    pub fn requested_targets(&self) -> &[String] {
        &self.options.requested_targets
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resolve_workspace_targets<T>(
        root: &Path,
        resolver_kinds: &BTreeSet<String>,
        options: &AnalysisOptions,
        configuration: &crate::BuildConfiguration,
        mut loading: Option<&mut crate::LoadingInputs>,
        observations: &mut AnalysisObservations,
        engine: Option<&Self>,
        operation: impl FnOnce(&mut ResolverCallback<'_>) -> Result<T>,
    ) -> Result<T> {
        let source = {
            let mut unrecorded = crate::LoadingInputs::default();
            crate::modules::resolver_module_source(
                root,
                resolver_kinds,
                loading.as_deref_mut().unwrap_or(&mut unrecorded),
            )?
        };
        let host_cache = engine.map_or_default(|engine| engine.host_cache.for_resolution());
        // An engine compiled from the same source already holds every resolver
        // callback, so the megabyte of Starlark is not parsed a second time.
        let prelude = match engine.filter(|engine| *engine.source == *source) {
            Some(engine) => ResolverPrelude::Compiled(engine.compiled()?),
            None => ResolverPrelude::Source(&source),
        };
        resolve_targets_in_starlark(
            prelude,
            root,
            &host_cache,
            ResolverConfiguration {
                configuration,
                loading: loading.as_deref(),
            },
            options,
            observations,
            operation,
        )
    }

    /// [`for_workspace`](Self::for_workspace) with explicit options.
    pub fn for_workspace_with_options(root: &Path, options: AnalysisOptions) -> Result<Self> {
        Self::for_workspace_recorded(root, options, crate::LoadingInputs::default())
    }

    pub fn for_workspace_recorded(
        root: &Path,
        options: AnalysisOptions,
        mut loading: crate::LoadingInputs,
    ) -> Result<Self> {
        let source =
            crate::modules::combined_module_source_for_workspace_recorded(root, &mut loading)?;
        Self::from_workspace_source(root, options, loading, source)
    }

    /// Compile only the required built-in kinds for metadata, without changing the
    /// full-workspace implementation identity used by existing portable plans.
    /// For metadata inspection without dependency providers only.
    pub fn for_metadata_target_kinds_recorded(
        root: &Path,
        target_kinds: &BTreeSet<String>,
        mut loading: crate::LoadingInputs,
    ) -> Result<Self> {
        let source = crate::modules::resolver_module_source(root, target_kinds, &mut loading)?;
        let full_len = crate::modules::built_in_module_source_len();
        if source.len() >= full_len {
            let full = crate::modules::built_in_module_source();
            if source.starts_with(full) {
                let source = if source == full {
                    Cow::Borrowed(full)
                } else {
                    source
                };
                return Self::from_workspace_source(
                    root,
                    AnalysisOptions::default(),
                    loading,
                    source,
                );
            }
        }
        let Some((source, compiled)) = scoped_metadata_prelude(&source, full_len) else {
            return Self::from_workspace_source(
                root,
                AnalysisOptions::default(),
                loading,
                Cow::Borrowed(crate::modules::built_in_module_source()),
            );
        };
        let mut engine = Self::from_compiled_workspace(
            root,
            AnalysisOptions::default(),
            loading,
            source,
            compiled,
        )?;
        engine.portable_uses_built_in = true;
        Ok(engine)
    }

    fn from_workspace_source(
        root: &Path,
        options: AnalysisOptions,
        loading: crate::LoadingInputs,
        source: Cow<'static, str>,
    ) -> Result<Self> {
        static BUILT_IN_PRELUDE: OnceLock<Arc<CompiledPrelude>> = OnceLock::new();
        let path = crate::modules::COMBINED_MODULE_PATH;
        let compiled = if matches!(source, Cow::Borrowed(_)) {
            if let Some(compiled) = BUILT_IN_PRELUDE.get() {
                Arc::clone(compiled)
            } else {
                let compiled = Arc::new(compile_prelude(path, &source, true)?);
                Arc::clone(BUILT_IN_PRELUDE.get_or_init(|| compiled))
            }
        } else {
            Arc::new(compile_prelude(path, &source, true)?)
        };
        Self::from_compiled_workspace(root, options, loading, source.into(), compiled)
    }

    fn from_compiled_workspace(
        root: &Path,
        options: AnalysisOptions,
        mut loading: crate::LoadingInputs,
        source: Arc<str>,
        compiled: Arc<CompiledPrelude>,
    ) -> Result<Self> {
        let configuration =
            crate::manifest::load_workspace_configuration_recorded(root, &mut loading)?;
        loading.compact();
        Ok(Self {
            source_path: crate::modules::COMBINED_MODULE_PATH.into(),
            source,
            analysis_key_prefix: Arc::default(),
            options_json: Arc::default(),
            graph_options_json: Arc::default(),
            configuration_json: Arc::default(),
            portable_uses_built_in: false,
            built_in_files: None,
            compiled: PreludeCell::compiled(compiled),
            host_cache: HostCache::default(),
            options,
            configuration,
            configuration_path_suffix: String::new(),
            constructor_loading: Some(loading),
            loading: None,
        })
    }

    /// Like [`for_workspace_with_options`](Self::for_workspace_with_options)
    /// but loads only the prelude modules the given target kinds need.
    ///
    /// A workspace that uses two target kinds pays for two, not for every
    /// built-in module. Tool paths are layered on afterwards with
    /// [`with_tool_paths`](Self::with_tool_paths) rather than through a
    /// further constructor.
    pub fn for_target_kinds(
        root: &Path,
        options: AnalysisOptions,
        target_kinds: &BTreeSet<String>,
    ) -> Result<Self> {
        Self::for_target_kinds_recorded(
            root,
            options,
            target_kinds,
            crate::LoadingInputs::default(),
        )
    }

    pub fn for_target_kinds_recorded(
        root: &Path,
        options: AnalysisOptions,
        target_kinds: &BTreeSet<String>,
        mut loading: crate::LoadingInputs,
    ) -> Result<Self> {
        let (source, built_in_files) =
            crate::modules::combined_analysis_module_source_for_workspace_recorded(
                root,
                target_kinds,
                &mut loading,
            )?;
        if let Some((source, compiled)) = cached_scoped_prelude(&SCOPED_METADATA_PRELUDES, &source)
            .or_else(|| cached_scoped_prelude(&ENGINE_PRELUDES, &source))
        {
            return Self::from_compiled_workspace(root, options, loading, source, compiled);
        }
        let mut engine = Self::uncompiled(crate::modules::COMBINED_MODULE_PATH, source, options);
        if let Some(cell) = shared_prelude_cell(&engine.source) {
            engine.compiled = cell;
        }
        engine.built_in_files = built_in_files.map(Arc::new);
        engine.configuration =
            crate::manifest::load_workspace_configuration_recorded(root, &mut loading)?;
        engine.configuration_json = Arc::default();
        loading.compact();
        engine.constructor_loading = Some(loading);
        Ok(engine)
    }

    /// Engine over Starlark source held in memory. Mainly for tests and
    /// for evaluating a module without a workspace behind it.
    pub fn from_source(source: impl Into<Arc<str>>) -> Result<Self> {
        Self::from_source_with_path(
            crate::modules::BUILT_IN_MODULE_PATH,
            source,
            AnalysisOptions::default(),
            false,
        )
    }

    pub fn from_source_with_options(
        source: impl Into<Arc<str>>,
        options: AnalysisOptions,
    ) -> Result<Self> {
        Self::from_source_with_path(crate::modules::BUILT_IN_MODULE_PATH, source, options, false)
    }

    fn from_source_with_path(
        source_path: impl Into<Arc<str>>,
        source: impl Into<Arc<str>>,
        options: AnalysisOptions,
        extract_target_kind_schemas: bool,
    ) -> Result<Self> {
        let mut engine = Self::uncompiled(source_path, source, options);
        engine.compiled = PreludeCell::compiled(Arc::new(compile_prelude(
            &engine.source_path,
            &engine.source,
            extract_target_kind_schemas,
        )?));
        Ok(engine)
    }

    fn uncompiled(
        source_path: impl Into<Arc<str>>,
        source: impl Into<Arc<str>>,
        options: AnalysisOptions,
    ) -> Self {
        Self {
            source_path: source_path.into(),
            source: source.into(),
            analysis_key_prefix: Arc::default(),
            options_json: Arc::default(),
            graph_options_json: Arc::default(),
            configuration_json: Arc::default(),
            portable_uses_built_in: false,
            built_in_files: None,
            compiled: Arc::default(),
            host_cache: HostCache::default(),
            options,
            configuration: crate::manifest::BuildConfiguration::default(),
            configuration_path_suffix: String::new(),
            constructor_loading: None,
            loading: None,
        }
    }

    /// Begin compiling the prelude on a background thread so graph loading can
    /// overlap with Starlark compilation instead of stalling the first uncached
    /// target.
    pub fn warm_compiled_in_background(&self) {
        if self.compiled.compiled.get().is_some()
            || self
                .compiled
                .warming
                .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        let cell = Arc::clone(&self.compiled);
        let source_path = Arc::clone(&self.source_path);
        let source = Arc::clone(&self.source);
        let _ = std::thread::Builder::new()
            .name("struo-prelude-warm".to_string())
            .stack_size(crate::graph::EVALUATOR_STACK_BYTES)
            .spawn(move || {
                let _ = cell.compiled.get_or_init(|| {
                    let compiled = compile_prelude(&source_path, &source, true)
                        .map(Arc::new)
                        .map_err(|error| format!("{error:#}"))?;
                    retain_scoped_prelude(&source, &compiled);
                    Ok(compiled)
                });
            });
    }

    /// The compiled prelude, compiling it now if no one has needed it yet.
    fn compiled(&self) -> Result<&CompiledPrelude> {
        self.compiled
            .compiled
            .get_or_init(|| {
                // The first caller may be a worker thread with a small stack.
                let compiled = std::thread::scope(|scope| {
                    std::thread::Builder::new()
                        .name("struo-prelude".to_string())
                        .stack_size(crate::graph::EVALUATOR_STACK_BYTES)
                        .spawn_scoped(scope, || {
                            compile_prelude(&self.source_path, &self.source, true)
                        })
                        .map_err(anyhow::Error::from)?
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
                .map(Arc::new)
                .map_err(|error| format!("{error:#}"))?;
                retain_scoped_prelude(&self.source, &compiled);
                Ok(compiled)
            })
            .as_deref()
            .map_err(|message| anyhow!("{message}"))
    }

    fn compiled_if_ready(&self) -> Option<&CompiledPrelude> {
        self.compiled.compiled.get()?.as_deref().ok()
    }

    /// Target kind schemas, without compiling the prelude when persisted ones
    /// for the same source describe them.
    pub(crate) fn target_kind_schemas(&self) -> Result<&[TargetKindSchema]> {
        if let Some(compiled) = self.compiled_if_ready() {
            return Ok(&compiled.target_kind_schemas);
        }
        let exports = self.compiled.exports.get_or_init(|| {
            if let Some(files) = &self.built_in_files {
                let full = crate::graph::built_in_prelude_exports();
                if let Ok(schemas) = &full.target_kinds {
                    let filtered = schemas
                        .iter()
                        .filter(|schema| {
                            crate::modules::target_kind_in_built_in_files(&schema.kind, files)
                        })
                        .cloned()
                        .collect();
                    return Arc::new(crate::graph::PreludeExports {
                        built_in_target_kinds: None,
                        target_kinds: Ok(filtered),
                        native_projects: full.native_projects.clone(),
                    });
                }
            }
            crate::graph::prelude_exports(&self.source)
        });
        match &exports.target_kinds {
            Ok(schemas) => Ok(schemas),
            Err(_) => Ok(&self.compiled()?.target_kind_schemas),
        }
    }

    fn target_kind_schema(&self, kind: &str) -> Option<&TargetKindSchema> {
        self.target_kind_schemas()
            .ok()?
            .iter()
            .find(|schema| schema.kind == kind)
    }

    /// Check the resolved definition before execution. Undeclared attributes
    /// can still be consumed by implementations, so return them as warnings.
    pub fn check_attributes(&self, target: &GraphTarget) -> Result<Vec<Diagnostic>> {
        let mut diagnostics = Vec::new();
        if let Some(schema) = self.target_kind_schema(&target.kind) {
            crate::target_validator::validate_required_attrs(
                &target.label.id,
                &|name| target.attrs.contains_key(name),
                schema,
                &mut diagnostics,
            );
            if !diagnostics.is_empty() {
                return Err(anyhow!(AnalysisFailure {
                    diagnostic: diagnostics.remove(0),
                }));
            }
            for name in target.attrs.keys() {
                let _ = crate::target_validator::declared_attr(
                    &target.label.id,
                    name,
                    schema,
                    &mut diagnostics,
                );
            }
        }
        Ok(diagnostics)
    }

    #[must_use]
    pub fn module_source(&self) -> &str {
        &self.source
    }

    #[must_use]
    pub fn target_kind_has_impl(&self, kind: &str) -> bool {
        match self.compiled_if_ready() {
            Some(compiled) => compiled.target_kind_callbacks.has_impl(kind),
            None => self
                .target_kind_schema(kind)
                .is_some_and(|schema| schema.has_impl),
        }
    }

    /// The `(kind, role)` pairs whose dependencies their target does not
    /// wait for.
    #[must_use]
    pub fn roles_without_waiting(&self) -> std::collections::HashSet<(String, String)> {
        self.target_kind_schemas()
            .into_iter()
            .flatten()
            .flat_map(|schema| {
                schema
                    .deps
                    .iter()
                    .filter(|dep| !dep.waits)
                    .map(|dep| (schema.kind.clone(), dep.name.clone()))
            })
            .collect()
    }

    pub fn target_kind_accepts_ready_dependencies(&self, kind: &str) -> bool {
        match self.compiled_if_ready() {
            Some(compiled) => compiled
                .target_kind_callbacks
                .by_kind
                .get(kind)
                .is_some_and(|flags| flags.accepts_ready_dependencies),
            None => self
                .target_kind_schema(kind)
                .is_some_and(|schema| schema.accepts_ready_dependencies),
        }
    }

    #[must_use]
    pub fn target_kind_has_resolver(&self, kind: &str) -> bool {
        self.target_kind_schema(kind)
            .is_some_and(TargetKindSchema::has_resolver)
    }

    #[must_use]
    pub fn target_kind_expands_graph(&self, kind: &str) -> bool {
        self.target_kind_schema(kind)
            .is_some_and(TargetKindSchema::expands_graph)
    }

    pub fn load_graph_workspace(&self, root: &Path) -> Result<Vec<GraphTarget>> {
        super::with_analysis_resources_blocking(Arc::clone(&self.host_cache.resources), || {
            crate::graph::load_graph_workspace_with_compiled_schemas(
                root,
                &self.compiled()?.target_kind_schemas,
                &self.options,
                &self.configuration,
                self.graph_loading_inputs(false)?,
                Some(self),
            )
            .map_err(anyhow::Error::new)
        })
    }

    pub fn load_graph_workspace_from_targets(
        &self,
        root: &Path,
        targets: Vec<Target>,
    ) -> Result<Vec<GraphTarget>> {
        Ok(self
            .load_graph_workspace_from_targets_recorded(root, targets)?
            .0)
    }

    /// Load the graph and report what deriving it read.
    ///
    /// The record is what lets a caller decide, next time, whether deriving it
    /// again could produce anything different.
    pub fn load_graph_workspace_from_targets_recorded(
        &self,
        root: &Path,
        targets: Vec<Target>,
    ) -> Result<(Vec<GraphTarget>, crate::ResolutionRecord)> {
        self.load_graph_workspace_from_seeds_recorded(root, targets, Vec::new())
    }

    /// Load the graph from `targets`, adding a `deferred` seed only once a
    /// loaded target depends on a target in its package other than the seed
    /// itself. A deferred seed's default test roots stay out of the graph.
    pub fn load_graph_workspace_from_seeds_recorded(
        &self,
        root: &Path,
        targets: Vec<Target>,
        deferred: Vec<Target>,
    ) -> Result<(Vec<GraphTarget>, crate::ResolutionRecord)> {
        super::with_analysis_resources_blocking(Arc::clone(&self.host_cache.resources), || {
            crate::graph::load_graph_workspace_with_context(
                root,
                &self.compiled()?.target_kind_schemas,
                targets,
                deferred,
                &self.options,
                &self.configuration,
                self.graph_loading_inputs(true)?,
                Some(self),
            )
            .map_err(anyhow::Error::new)
        })
    }

    /// Trust the caller's assertion that supplied targets came from this snapshot.
    ///
    /// Preserve the exact targets/snapshot pairing returned by a recorded loader.
    /// This setter cannot verify that association: an empty, unrelated, or
    /// mismatched snapshot does not prove the origin of arbitrary targets.
    /// Passing `None` clears that assertion. Constructor observations remain
    /// retained and are reconciled separately.
    #[must_use]
    pub fn with_loading_inputs(mut self, loading: Option<crate::LoadingInputs>) -> Self {
        self.loading = loading;
        self
    }

    #[must_use]
    pub fn with_resource_pool(mut self, resources: Arc<struo_foundation::ResourcePool>) -> Self {
        self.host_cache.resources = resources;
        self
    }

    #[must_use]
    pub fn with_tool_paths(self, tool_paths: BTreeMap<String, String>) -> Self {
        self.with_tool_cache(tool_paths, Vec::new())
    }

    /// Set the effective configuration and its output-path suffix.
    ///
    /// The configuration drives Starlark analysis and dependency selection;
    /// the suffix scopes analysis output directories so two invocations
    /// with different configurations never share build outputs. An empty
    /// suffix keeps paths identical to the workspace-default case.
    #[must_use]
    pub fn with_configuration(
        mut self,
        configuration: crate::manifest::BuildConfiguration,
        configuration_path_suffix: String,
    ) -> Self {
        self.configuration = configuration;
        self.configuration_path_suffix = configuration_path_suffix;
        self.configuration_json = Arc::default();
        self
    }

    /// The effective configuration analysis runs in.
    #[must_use]
    pub fn configuration(&self) -> &crate::manifest::BuildConfiguration {
        &self.configuration
    }

    #[must_use]
    pub fn with_tool_cache(
        mut self,
        tool_paths: BTreeMap<String, String>,
        commands: Vec<CachedToolCommand>,
    ) -> Self {
        let mut host_cache = HostCache::with_tool_cache(tool_paths, commands);
        host_cache.resources = Arc::clone(&self.host_cache.resources);
        host_cache.retain_host_observations(&self.host_cache);
        host_cache.retain_command_results(&self.host_cache);
        self.host_cache = host_cache;
        self
    }

    #[must_use]
    pub fn cacheable_tool_commands(&self) -> Vec<CachedToolCommand> {
        self.host_cache.cacheable_tool_commands()
    }

    /// This engine for one target, whose analysis can outlive the build that
    /// asked for it. It keeps today's answers about the disk after
    /// [`Self::forget_disk`].
    #[must_use]
    pub fn pinned(mut self) -> Self {
        self.host_cache = self.host_cache.pinned();
        self
    }

    /// Forget what this engine and its clones learned about files and from
    /// host commands, because the build is about to change the disk again.
    pub fn forget_disk(&self) {
        self.host_cache.forget_disk();
    }

    pub fn transitive_sets(&self) -> super::TransitiveSets {
        self.host_cache.transitive_sets.clone()
    }

    pub fn observed_host_environment(&self) -> BTreeMap<String, Option<String>> {
        self.host_cache.observed_environment()
    }

    pub fn observed_host_paths(&self) -> BTreeSet<OsString> {
        self.host_cache.observed_paths()
    }

    pub fn receipt_host_observations(&self) -> super::ReceiptHostObservations {
        self.host_cache
            .receipt_observations
            .lock()
            .expect("receipt observations lock")
            .clone()
    }

    pub fn retain_resolver_observations(&self, observations: &AnalysisObservations) {
        if !observations.is_complete() {
            self.host_cache.mark_receipt_incomplete();
        }
        for observation in observations.entries() {
            super::globals::observe_recorded_paths(&self.host_cache, observation);
            self.host_cache
                .record_receipt_observation(observation, CommandPolicy::TrustDeclaredInputs);
        }
    }

    /// Run a single target's target kind impl and collect its declared
    /// actions and provider record.
    ///
    /// `dep_providers` supplies the provider record each in-graph
    /// dependency already returned; impls iterate it to gather
    /// whatever transitive state their target kind family carries (search
    /// paths, archives, linker flags, and so on).
    pub fn analyze_target(
        &self,
        target: &GraphTarget,
        workspace_root: &Path,
        dep_providers: &[JsonValue],
    ) -> Result<AnalysisResult> {
        self.analyze_target_verb(target, workspace_root, dep_providers, "build")
    }

    pub fn analyze_target_verb(
        &self,
        target: &GraphTarget,
        workspace_root: &Path,
        dep_providers: &[JsonValue],
        verb: &str,
    ) -> Result<AnalysisResult> {
        self.analyze_target_verb_with_dependency_roles(
            target,
            workspace_root,
            dep_providers,
            &BTreeMap::new(),
            verb,
        )
    }

    pub fn analyze_target_verb_with_dependency_roles(
        &self,
        target: &GraphTarget,
        workspace_root: &Path,
        dep_providers: &[JsonValue],
        dependency_providers: &BTreeMap<String, Vec<JsonValue>>,
        verb: &str,
    ) -> Result<AnalysisResult> {
        self.analyze_target_verb_with_providers(
            target,
            workspace_root,
            dep_providers,
            dependency_providers,
            verb,
        )
    }

    pub fn analyze_target_verb_with_shared_dependency_roles(
        &self,
        target: &GraphTarget,
        workspace_root: &Path,
        dep_providers: &[SharedProvider],
        dependency_providers: &BTreeMap<String, Vec<SharedProvider>>,
        verb: &str,
    ) -> Result<AnalysisResult> {
        self.analyze_target_verb_with_providers(
            target,
            workspace_root,
            dep_providers,
            dependency_providers,
            verb,
        )
    }

    /// Name for one analysis: the same name means the same call, so a stored
    /// result under it describes this exact question.
    ///
    /// Everything that reaches the impl has to be in here. The target
    /// definition and its dependencies' providers are the arguments; the
    /// verb, the options, and the configuration select which branch it
    /// takes; the workspace root and the module source say which code runs
    /// against which tree. The running executable is in it too, because the
    /// globals the impl calls are implemented here, in Rust, and their
    /// behaviour can change with no Starlark edit to show for it.
    ///
    /// What is deliberately absent is the resolved tool paths and any cached
    /// discovery command output: those reach the impl only through globals,
    /// whose answers are recorded as observations and checked on replay.
    pub fn analysis_key(
        &self,
        target: &GraphTarget,
        workspace_root: &Path,
        dep_providers: &[SharedProvider],
        dependency_providers: &BTreeMap<String, Vec<SharedProvider>>,
        verb: &str,
        executable_identity: &str,
    ) -> Option<String> {
        let options_bytes = self
            .options_json
            .get_or_init(|| serde_json::to_vec(&self.options).ok())
            .as_deref()?;
        self.analysis_key_with_options(
            target,
            workspace_root,
            dep_providers,
            dependency_providers,
            verb,
            executable_identity,
            options_bytes,
        )
    }

    /// Key for graph-resolution caches and deferred-graph replay.
    ///
    /// Graph resolvers cannot read `local_execution_state`, so excluding it
    /// lets local builds, CI builds, sandboxed builds, and read-only queries
    /// share the same settled graph identity.
    pub fn graph_analysis_key(
        &self,
        target: &GraphTarget,
        workspace_root: &Path,
        dep_providers: &[SharedProvider],
        dependency_providers: &BTreeMap<String, Vec<SharedProvider>>,
        verb: &str,
        executable_identity: &str,
    ) -> Option<String> {
        let options_bytes = self
            .graph_options_json
            .get_or_init(|| {
                let mut options = self.options.clone();
                options.local_execution_state = LocalStateUse::Never;
                serde_json::to_vec(&options).ok()
            })
            .as_deref()?;
        self.analysis_key_with_options(
            target,
            workspace_root,
            dep_providers,
            dependency_providers,
            verb,
            executable_identity,
            options_bytes,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn analysis_key_with_options(
        &self,
        target: &GraphTarget,
        workspace_root: &Path,
        dep_providers: &[SharedProvider],
        dependency_providers: &BTreeMap<String, Vec<SharedProvider>>,
        verb: &str,
        executable_identity: &str,
        options_bytes: &[u8],
    ) -> Option<String> {
        let make_prefix = || {
            let mut hasher = sha2::Sha256::new();
            for bytes in [
                ANALYSIS_KEY_SCHEMA.as_bytes(),
                executable_identity.as_bytes(),
                self.source_path.as_bytes(),
                self.source.as_bytes(),
            ] {
                hasher.update((bytes.len() as u64).to_le_bytes());
                hasher.update(bytes);
            }
            (executable_identity.to_owned(), hasher)
        };
        let (identity, prefix) = self.analysis_key_prefix.get_or_init(make_prefix);
        let mut hasher = if identity == executable_identity {
            prefix.clone()
        } else {
            make_prefix().1
        };
        let mut part = |bytes: &[u8]| {
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        part(canonical_root(workspace_root).to_string_lossy().as_bytes());
        part(verb.as_bytes());
        let buffer = serde_json::to_vec(target).ok()?;
        part(&buffer);
        part(options_bytes);
        let (target_config_bytes, host_config_bytes) = self.configuration_json.get_or_init(|| {
            (
                serde_json::to_vec(&self.configuration).ok(),
                serde_json::to_vec(&self.configuration.for_host()).ok(),
            )
        });
        let config_bytes = if target.label.is_host_variant() {
            host_config_bytes.as_deref()?
        } else {
            target_config_bytes.as_deref()?
        };
        part(config_bytes);
        part(self.configuration_path_suffix.as_bytes());
        part(&(dep_providers.len() as u64).to_le_bytes());
        for provider in dep_providers {
            part(provider.fingerprint()?);
        }
        part(&(dependency_providers.len() as u64).to_le_bytes());
        for (role, providers) in dependency_providers {
            part(role.as_bytes());
            part(&(providers.len() as u64).to_le_bytes());
            for provider in providers {
                part(provider.fingerprint()?);
            }
        }
        Some(hex::encode(hasher.finalize()))
    }

    /// Whether every answer a stored analysis recorded is still the answer the
    /// host gives, in which case replaying it produces what re-running would.
    ///
    /// Runs against this engine's own host cache, so a lookup shared by many
    /// targets is paid once for the invocation rather than once per target.
    pub fn observations_hold(
        &self,
        workspace_root: &Path,
        observations: &AnalysisObservations,
        policy: CommandPolicy,
        unchanged: &UnchangedWorkspace,
    ) -> bool {
        self.validate_observations(workspace_root, observations, policy, unchanged)
            .is_ok()
    }

    /// Validate replay once, returning a borrowed reason without formatting it.
    pub fn validate_observations<'a>(
        &self,
        workspace_root: &Path,
        observations: &'a AnalysisObservations,
        policy: CommandPolicy,
        unchanged: &UnchangedWorkspace,
    ) -> std::result::Result<(), super::StaleObservation<'a>> {
        super::globals::validate_observations(
            workspace_root,
            &self.host_cache,
            observations,
            policy,
            unchanged,
        )
    }

    /// The first recorded answer that no longer matches, for diagnosing why a
    /// stored analysis was not reused. Use `validate_observations` when the
    /// caller also needs the replay decision.
    pub fn first_stale_observation(
        &self,
        workspace_root: &Path,
        observations: &AnalysisObservations,
        policy: CommandPolicy,
        unchanged: &UnchangedWorkspace,
    ) -> Option<String> {
        self.validate_observations(workspace_root, observations, policy, unchanged)
            .err()
            .map(|stale| stale.to_string())
    }

    /// Like [`Self::first_stale_observation`], without spawning inner worker
    /// threads, for callers that already parallelize across observation sets.
    pub fn first_stale_observation_serial(
        &self,
        workspace_root: &Path,
        observations: &AnalysisObservations,
        policy: CommandPolicy,
        unchanged: &UnchangedWorkspace,
    ) -> Option<String> {
        super::globals::validate_observations_serial(
            workspace_root,
            &self.host_cache,
            observations,
            policy,
            unchanged,
        )
        .err()
        .map(|stale| stale.to_string())
    }

    fn target_configuration(&self, target: &GraphTarget) -> Cow<'_, crate::BuildConfiguration> {
        if target.label.is_host_variant() {
            Cow::Owned(self.configuration.for_host())
        } else {
            Cow::Borrowed(&self.configuration)
        }
    }

    fn analyze_target_verb_with_providers<P: ProviderValue>(
        &self,
        target: &GraphTarget,
        workspace_root: &Path,
        dep_providers: &[P],
        dependency_providers: &BTreeMap<String, Vec<P>>,
        verb: &str,
    ) -> Result<AnalysisResult> {
        self.validate_loading_resource_pool()?;
        let analysis = TargetAnalysis {
            target,
            workspace_root,
            dep_providers,
            dependency_providers,
            verb,
            options: &self.options,
            configuration: &self.target_configuration(target),
            configuration_path_suffix: &self.configuration_path_suffix,
        };
        let compiled = self.compiled()?;
        analyze_target_with_host_cache(
            &compiled.module,
            &compiled.target_kind_callbacks,
            self.host_cache.clone(),
            &analysis,
        )
    }
}

/// Cached view of which target kinds declare executable impls.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TargetKindCallbacks {
    by_kind: BTreeMap<String, TargetKindCallbackFlags>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TargetKindCallbackFlags {
    export_name: String,
    has_impl: bool,
    accepts_ready_dependencies: bool,
}

impl TargetKindCallbacks {
    #[must_use]
    pub fn has_impl(&self, kind: &str) -> bool {
        self.by_kind.get(kind).is_some_and(|flags| flags.has_impl)
    }

    fn export_name(&self, kind: &str) -> Result<&str> {
        self.by_kind
            .get(kind)
            .map(|flags| flags.export_name.as_str())
            .ok_or_else(|| anyhow!("no target kind found for kind `{kind}`"))
    }
}

/// Run a single target's target kind impl and collect its declared actions
/// and provider record.
///
/// `dep_providers` supplies the provider record each in-graph
/// dependency already returned; impls iterate it to gather declared
/// provider fields.
pub fn analyze_target(
    target: &GraphTarget,
    workspace_root: &Path,
    dep_providers: &[JsonValue],
) -> Result<AnalysisResult> {
    AnalysisEngine::new()?.analyze_target(target, workspace_root, dep_providers)
}

struct TargetAnalysis<'a, P> {
    target: &'a GraphTarget,
    workspace_root: &'a Path,
    dep_providers: &'a [P],
    dependency_providers: &'a BTreeMap<String, Vec<P>>,
    verb: &'a str,
    options: &'a AnalysisOptions,
    configuration: &'a crate::manifest::BuildConfiguration,
    configuration_path_suffix: &'a str,
}

fn analyze_target_with_host_cache<P: ProviderValue>(
    module: &FrozenModule,
    target_kind_callbacks: &TargetKindCallbacks,
    host_cache: HostCache,
    analysis: &TargetAnalysis<'_, P>,
) -> Result<AnalysisResult> {
    let build_dir = format!(
        ".struo/out/{}{}",
        analysis.target.label.id, analysis.configuration_path_suffix
    );
    let scratch_dir = format!(
        ".struo/tmp/analysis/{}{}",
        analysis.target.label.id, analysis.configuration_path_suffix
    );
    let mut store = AnalysisStore::with_host_cache(
        analysis.workspace_root.to_path_buf(),
        analysis.target.label.package.clone(),
        build_dir.clone(),
        host_cache,
    );
    store.execution = analysis.options.execution_for(analysis.target);
    store.local_execution_state = analysis.options.local_execution_state;

    let (store, result) = with_active_store(store, || {
        analyze_in_starlark(
            module,
            target_kind_callbacks,
            analysis,
            &build_dir,
            &scratch_dir,
        )
    });
    let provider = result?;
    super::local_state::validate_actions(&store)?;
    Ok(AnalysisResult {
        actions: store.actions,
        provider,
        declared_outputs: store.declared_outputs,
        observations: store.observations,
    })
}

/// Returns true if the target kind declares an `impl` callable in the
/// prelude. The driver consults this before walking deps so
/// verb-only target kinds don't trigger analysis of their deps.
pub fn target_kind_has_impl(kind: &str) -> Result<bool> {
    Ok(AnalysisEngine::new()?.target_kind_has_impl(kind))
}

type ScopedMetadataPreludes = BTreeMap<Arc<str>, Option<Arc<CompiledPrelude>>>;
static SCOPED_METADATA_PRELUDES: OnceLock<Mutex<ScopedMetadataPreludes>> = OnceLock::new();
/// Preludes compiled for target kind engines, bounded separately so they do
/// not consume the room metadata inspection relies on.
static ENGINE_PRELUDES: OnceLock<Mutex<ScopedMetadataPreludes>> = OnceLock::new();
static SHARED_PRELUDE_CELLS: OnceLock<Mutex<BTreeMap<Arc<str>, Arc<PreludeCell>>>> =
    OnceLock::new();

fn shared_prelude_cell(source: &Arc<str>) -> Option<Arc<PreludeCell>> {
    let mut cells = SHARED_PRELUDE_CELLS
        .get_or_init(Mutex::default)
        .lock()
        .ok()?;
    if let Some(existing) = cells.get(source) {
        return Some(Arc::clone(existing));
    }
    let budget = crate::modules::built_in_module_source_len();
    if cells.len() >= 8 || cells.keys().map(|key| key.len()).sum::<usize>() + source.len() > budget
    {
        return None;
    }
    let cell = Arc::new(PreludeCell::default());
    cells.insert(Arc::clone(source), Arc::clone(&cell));
    Some(cell)
}

fn cached_scoped_prelude(
    cache: &OnceLock<Mutex<ScopedMetadataPreludes>>,
    source: &str,
) -> Option<(Arc<str>, Arc<CompiledPrelude>)> {
    let preludes = cache.get()?.try_lock().ok()?;
    let (source, compiled) = preludes.get_key_value(source)?;
    Some((Arc::clone(source), Arc::clone(compiled.as_ref()?)))
}

/// Keep a prelude compiled for one engine while the bounded cache has room.
///
/// A later engine over the same source reuses it, and a command that ends
/// while holding the only engine does not spend its exit freeing a compiled
/// module one object at a time.
fn retain_scoped_prelude(source: &Arc<str>, compiled: &Arc<CompiledPrelude>) {
    let Ok(mut preludes) = ENGINE_PRELUDES.get_or_init(Mutex::default).try_lock() else {
        return;
    };
    let budget = crate::modules::built_in_module_source_len();
    if preludes.contains_key(source)
        || preludes.len() >= 8
        || preludes.keys().map(|key| key.len()).sum::<usize>() + source.len() > budget
    {
        return;
    }
    preludes.insert(Arc::clone(source), Some(Arc::clone(compiled)));
}

fn scoped_metadata_prelude(
    source: &str,
    source_budget: usize,
) -> Option<(Arc<str>, Arc<CompiledPrelude>)> {
    let mut preludes = SCOPED_METADATA_PRELUDES
        .get_or_init(Mutex::default)
        .lock()
        .ok()?;
    if let Some((source, compiled)) = preludes.get_key_value(source) {
        return Some((Arc::clone(source), Arc::clone(compiled.as_ref()?)));
    }
    // Reuse the full prelude after the scoped cache fills. This bounds both
    // retained modules and compilation work with many distinct closures.
    if preludes.len() >= 8
        || preludes.keys().map(|key| key.len()).sum::<usize>() + source.len() > source_budget
    {
        return None;
    }
    let source: Arc<str> = source.into();
    let compiled = compile_prelude(crate::modules::COMBINED_MODULE_PATH, &source, true)
        .ok()
        .map(Arc::new);
    preludes.insert(Arc::clone(&source), compiled.clone());
    Some((source, compiled?))
}

fn compile_prelude(
    path: &str,
    source: &str,
    extract_target_kind_schemas: bool,
) -> Result<CompiledPrelude> {
    Module::with_temp_heap(|module| {
        crate::modules::evaluate_source(&module, path, source)?;
        let mut by_kind = BTreeMap::new();
        let target_kinds = crate::modules::exported_target_kind_values(&module);
        let target_kind_schemas = if extract_target_kind_schemas {
            crate::graph::target_kind_schemas_from_compiled_exports(&target_kinds)
                .map_err(|error| anyhow!(error))?
        } else {
            Vec::new()
        };
        for export in target_kinds {
            let dict = DictRef::from_value(export.value)
                .ok_or_else(|| anyhow!("target kind export `{}` is not a dict", export.name))?;
            let target_kind = crate::modules::target_kind(export.value, export.name)
                .map_err(|message| anyhow!(message))?;
            let impl_value = dict.get_str("impl");
            if by_kind
                .insert(
                    target_kind.clone(),
                    TargetKindCallbackFlags {
                        export_name: export.name.to_string(),
                        has_impl: impl_value.is_some_and(|value| !value.is_none()),
                        accepts_ready_dependencies: dict
                            .get_str("accepts_ready_dependencies")
                            .and_then(Value::unpack_bool)
                            .unwrap_or(false),
                    },
                )
                .is_some()
            {
                return Err(anyhow!(
                    "target kind `{target_kind}` is declared more than once"
                ));
            }
        }
        if path == crate::modules::COMBINED_MODULE_PATH {
            crate::graph::remember_compiled_prelude_schemas(source, &target_kind_schemas, &module);
        }
        let module = module
            .freeze()
            .map_err(|error| anyhow!("prelude freeze failed: {error:?}"))?;
        Ok(CompiledPrelude {
            module,
            target_kind_callbacks: TargetKindCallbacks { by_kind },
            target_kind_schemas,
        })
    })
}

fn analyze_in_starlark<P: ProviderValue>(
    compiled_module: &FrozenModule,
    target_kind_callbacks: &TargetKindCallbacks,
    analysis: &TargetAnalysis<'_, P>,
    build_dir: &str,
    scratch_dir: &str,
) -> Result<JsonValue> {
    Module::with_temp_heap(|module| {
        let export_name = target_kind_callbacks.export_name(&analysis.target.kind)?;
        let target_kind = compiled_module
            .get(export_name)
            .with_context(|| format!("reading target kind export `{export_name}`"))?;
        let target_kind = module.heap().access_owned_frozen_value(&target_kind);
        let dict = DictRef::from_value(target_kind)
            .ok_or_else(|| anyhow!("target kind export `{export_name}` is not a dict"))?;
        let impl_value = dict.get_str("impl").ok_or_else(|| {
            anyhow!(
                "target kind `{}` is missing `impl` field",
                analysis.target.kind
            )
        })?;
        if impl_value.is_none() {
            return Ok(JsonValue::Null);
        }
        let mut eval = Evaluator::new(&module);
        let ctx = build_ctx(&eval, analysis, build_dir, scratch_dir)?;
        let provider = eval
            .eval_function(impl_value, &[ctx], &[])
            .map_err(|error| {
                analysis_failure(analysis.target, "implementation", &error.to_string())
            })?;
        Ok(value_to_json(provider))
    })
}

#[derive(Clone, Copy)]
struct ResolverConfiguration<'a> {
    configuration: &'a crate::BuildConfiguration,
    loading: Option<&'a crate::LoadingInputs>,
}

/// Where resolver callbacks come from: source to evaluate, or a prelude that
/// was already compiled from that source.
#[derive(Clone, Copy)]
enum ResolverPrelude<'a> {
    Source(&'a str),
    Compiled(&'a CompiledPrelude),
}

fn resolve_targets_in_starlark<T>(
    prelude: ResolverPrelude<'_>,
    workspace_root: &Path,
    host_cache: &HostCache,
    context: ResolverConfiguration<'_>,
    options: &AnalysisOptions,
    observations: &mut AnalysisObservations,
    operation: impl FnOnce(&mut ResolverCallback<'_>) -> Result<T>,
) -> Result<T> {
    let recorded = std::cell::RefCell::new(AnalysisObservations::default());
    let result = Module::with_temp_heap(|module| {
        let mut eval = Evaluator::new(&module);
        let target_kinds = match prelude {
            ResolverPrelude::Source(source) => {
                crate::modules::evaluate_source(
                    &module,
                    crate::modules::COMBINED_MODULE_PATH,
                    source,
                )?;
                crate::modules::exported_target_kind_values(&module)
            }
            ResolverPrelude::Compiled(_) => Vec::new(),
        };
        let mut fallback_budget = 64 * 1024 * 1024;
        let mut resolve = |target: &GraphTarget,
                           files: &BTreeMap<String, String>|
         -> Result<Option<JsonValue>> {
            let resolver = match prelude {
                ResolverPrelude::Source(_) => {
                    find_callback_for_kind(&target_kinds, &target.kind, "resolver")?
                }
                ResolverPrelude::Compiled(compiled) => {
                    compiled_resolver(compiled, &module, &target.kind)?
                }
            };
            let Some(resolver) = resolver else {
                return Ok(None);
            };
            let build_dir = format!(".struo/out/{}", target.label.id);
            let mut store = AnalysisStore::with_host_cache(
                workspace_root.to_path_buf(),
                target.label.package.clone(),
                build_dir,
                host_cache.clone(),
            );
            store.resolving_graph = true;
            store.execution = options.execution_for(target);
            store.event.clone_from(&options.event);
            // Graph resolution cannot read local_execution_state so settled
            // graphs share one replay key across local, CI, and query runs.
            let (store, result) = with_active_store(store, || -> Result<Option<JsonValue>> {
                let ctx = build_resolver_ctx(
                    &eval,
                    target,
                    files,
                    context.configuration,
                    context.loading,
                    workspace_root,
                    &options.requested_targets,
                )?;
                let graph_data = eval
                    .eval_function(resolver, &[ctx], &[])
                    .map_err(|error| analysis_failure(target, "resolver", &error.to_string()))?;
                let mut output =
                    super::values::resolver_output_to_json(graph_data, &mut fallback_budget);
                if output.get("deferred").is_some() {
                    let key = format!("rule:{}", target.kind);
                    let origin = match prelude {
                        ResolverPrelude::Source(_) => module.get(&key),
                        ResolverPrelude::Compiled(compiled) => compiled
                            .module
                            .get_option(&key)?
                            .map(|value| module.heap().access_owned_frozen_value(&value)),
                    };
                    if let Some(path) = origin.and_then(Value::unpack_str) {
                        deferred_graph::bind_callbacks(&mut output, path)?;
                    }
                }
                Ok(Some(output))
            });
            let value = result?;
            if !store.actions.is_empty() || !store.declared_outputs.is_empty() {
                return Err(anyhow!(
                    "resolver for {} declared actions or outputs; resolvers may only return graph data",
                    target.label.id
                ));
            }
            // One ledger for the whole expansion: the resolvers run in sequence
            // against one host, and what any of them read is what the derived
            // graph depends on.
            recorded.borrow_mut().absorb(store.observations);
            Ok(value)
        };
        operation(&mut resolve)
    });
    *observations = recorded.into_inner();
    result
}

/// The host tool failure behind `message`, when one explains it.
///
/// A resolver stops at its first failure, so the last recorded one is the
/// candidate. Requiring the executable to appear in `message` is what ties the
/// two together: without it a stale record from an earlier target could
/// describe a failure it had nothing to do with.
fn causing_tool_failure(message: &str) -> Option<HostToolFailure> {
    let failure = with_store(|store| store.and_then(|store| store.host_cache.last_tool_failure()))?;
    message.contains(&failure.program).then_some(failure)
}

/// Report a host tool that ran and refused, leading with the executable and
/// the reason rather than the Starlark traceback that wraps them.
///
/// The traceback names the prelude function that reached for the tool, which
/// reads as a fault in Struo. The fault is in the tool: Struo ran whatever the
/// host resolves for that name, so the repair is to fix that executable, and
/// the way to see it plainly is to run it outside Struo.
fn tool_failure_diagnostic(
    target: &GraphTarget,
    stage: &str,
    failure: &HostToolFailure,
) -> anyhow::Error {
    let name = failure.name();
    let mut message = format!(
        "target kind {stage} failed for `{target}`: `{name}` is not usable\n\n  resolved to  {program}\n  exited with  {status}",
        target = target.label.id,
        program = failure.program,
        status = failure.status,
    );
    if !failure.stderr.is_empty() {
        message.push_str("\n  stderr       ");
        message.push_str(&failure.stderr.replace('\n', "\n               "));
    }
    // Carried in the message, not only in the repair: the repair reaches
    // structured consumers, and this is the line a person needs to read.
    let repair = format!(
        "Struo runs the `{name}` the host resolves, not one of its own. Run `{name}` yourself from the workspace root to see the same failure, then repair that installation."
    );
    message.push_str("\n\n");
    message.push_str(&repair);
    let diagnostic = Diagnostic::new("host_tool_not_usable", message)
        .with_target(&target.label.id)
        .with_repair(repair);
    anyhow!(AnalysisFailure { diagnostic })
}

/// A target kind reports its own structured diagnostic by failing with
/// `struo.diagnostic.v1 ` followed by a JSON object holding `code`, `message`,
/// and optionally `attribute` and `repairs`. The engine attaches the target.
fn declared_diagnostic(target: Option<&str>, message: &str) -> Option<Diagnostic> {
    const MARKER: &str = "struo.diagnostic.v1 ";
    message.match_indices(MARKER).find_map(|(index, _)| {
        let rest = &message[index + MARKER.len()..];
        let value = serde_json::Deserializer::from_str(rest)
            .into_iter::<serde_json::Value>()
            .next()?
            .ok()?;
        let code = value.get("code")?.as_str()?;
        let text = value
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or(code);
        let mut diagnostic = Diagnostic::new(code, text);
        if let Some(target) = value.get("target").and_then(|v| v.as_str()).or(target) {
            diagnostic = diagnostic.with_target(target);
        }
        if let Some(attribute) = value.get("attribute").and_then(|v| v.as_str()) {
            diagnostic = diagnostic.with_attribute(attribute);
        }
        for repair in value
            .get("repairs")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
        {
            diagnostic = diagnostic.with_repair(repair);
        }
        Some(diagnostic)
    })
}

fn analysis_failure(target: &GraphTarget, stage: &str, message: &str) -> anyhow::Error {
    if let Some(diagnostic) = declared_diagnostic(Some(&target.label.id), message) {
        return anyhow!(AnalysisFailure { diagnostic });
    }
    if let Some(failure) = causing_tool_failure(message) {
        return tool_failure_diagnostic(target, stage, &failure);
    }
    let (code, repair) = if message.contains("select()") && message.contains("no") {
        (
            "select_no_matching_branch",
            "Add a branch matching the target configuration or add a `default` branch",
        )
    } else if message.contains("not found on PATH") {
        (
            "required_tool_not_found",
            "Install the required tool or configure the target kind to use an available executable",
        )
    } else if message.contains("not implemented") {
        (
            "unimplemented_attr",
            "Remove the unavailable attribute or choose a target kind that implements it",
        )
    } else {
        (
            "target_kind_analysis_failed",
            "Inspect the target kind schema, correct the target attributes or toolchain configuration, and retry",
        )
    };
    let id = &target.label.id;
    let text = match failed_with(message) {
        Some(reason) => {
            tracing::info!(target_id = %id, stage, traceback = message, "target kind failed");
            let reason = reason
                .strip_prefix(id.as_str())
                .and_then(|rest| rest.strip_prefix(": "))
                .unwrap_or(reason);
            format!("`{id}`: {reason}")
        }
        None => format!("target kind {stage} failed for `{id}`: {message}"),
    };
    let mut diagnostic = Diagnostic::new(code, text)
        .with_target(&target.label.id)
        .with_repair(repair);
    if let Some(attribute) = quoted_attribute(message) {
        diagnostic = diagnostic.with_attribute(attribute);
    }
    anyhow!(AnalysisFailure { diagnostic })
}

/// What a target kind passed to `fail`, without the traceback around it.
///
/// The author of the target kind wrote that text for whoever uses the target,
/// and the traceback only shows how the target kind reached it.
fn failed_with(message: &str) -> Option<&str> {
    let (_, reason) = message.split_once("\nerror: fail: ")?;
    let end = reason
        .match_indices('\n')
        .find(|(index, _)| reason[index + 1..].trim_start().starts_with("--> "))
        .map(|(index, _)| index)?;
    Some(reason[..end].trim_end())
}

fn quoted_attribute(message: &str) -> Option<String> {
    let rest = message.split_once("attribute `")?.1;
    let (attribute, _) = rest.split_once('`')?;
    (!attribute.is_empty()).then(|| attribute.to_string())
}

fn compiled_resolver<'v>(
    compiled: &CompiledPrelude,
    module: &Module<'v>,
    kind: &str,
) -> Result<Option<Value<'v>>> {
    let export_name = compiled.target_kind_callbacks.export_name(kind)?;
    let target_kind = compiled
        .module
        .get(export_name)
        .with_context(|| format!("reading target kind export `{export_name}`"))?;
    let target_kind = module.heap().access_owned_frozen_value(&target_kind);
    let resolver = DictRef::from_value(target_kind)
        .ok_or_else(|| anyhow!("target kind export `{export_name}` is not a dict"))?
        .get_str("resolver")
        .ok_or_else(|| anyhow!("target kind `{kind}` is missing `resolver` field"))?;
    Ok((!resolver.is_none()).then_some(resolver))
}

fn find_callback_for_kind<'v>(
    target_kinds: &[crate::modules::TargetKindExport<'v>],
    kind: &str,
    field: &str,
) -> Result<Option<Value<'v>>> {
    for export in target_kinds {
        let dict = DictRef::from_value(export.value)
            .ok_or_else(|| anyhow!("target kind export `{}` is not a dict", export.name))?;
        let target_kind = crate::modules::target_kind(export.value, export.name)
            .map_err(|message| anyhow!(message))?;
        if target_kind != kind {
            continue;
        }
        let value = dict
            .get_str(field)
            .ok_or_else(|| anyhow!("target kind `{kind}` is missing `{field}` field"))?;
        return Ok((!value.is_none()).then_some(value));
    }
    Err(anyhow!("no target kind found for kind `{kind}`"))
}

fn build_resolver_ctx<'v>(
    eval: &Evaluator<'v, '_, '_>,
    target: &GraphTarget,
    files: &BTreeMap<String, String>,
    configuration: &crate::manifest::BuildConfiguration,
    loading: Option<&crate::LoadingInputs>,
    workspace_root: &Path,
    requested_targets: &[String],
) -> Result<Value<'v>> {
    let heap = eval.heap();
    let label = heap.alloc(AllocDict([
        ("package", heap.alloc(&target.label.package)),
        ("name", heap.alloc(&target.label.name)),
        ("id", heap.alloc(&target.label.id)),
    ]));
    let attr_pairs = target
        .attrs
        .iter()
        .map(|(key, value)| (key, attr_value_to_starlark(eval, value)));
    let attr = heap.alloc(AllocDict(attr_pairs));
    let file_pairs = files
        .iter()
        .map(|(path, contents)| (path, heap.alloc(contents)));
    let file_values = heap.alloc(AllocDict(file_pairs));
    let configuration = configuration_value(eval, configuration);
    let preimages = match loading {
        Some(loading) => {
            let preimages = loading.configuration_preimages(workspace_root)?;
            heap.alloc(AllocDict(preimages.iter().map(|(path, digest)| {
                (
                    path,
                    digest
                        .as_ref()
                        .map_or_else(Value::new_none, |digest| heap.alloc(digest)),
                )
            })))
        }
        None => Value::new_none(),
    };
    let requested = canonical_requested_targets(requested_targets);
    Ok(heap.alloc(AllocDict([
        ("label", label),
        ("attr", attr),
        ("attrs", attr),
        ("srcs", heap.alloc(AllocList(&target.srcs))),
        ("files", file_values),
        ("configuration", configuration),
        ("configuration_preimages", preimages),
        (
            "execution",
            super::globals::selected_execution_context(eval),
        ),
        ("event", super::globals::run_event(eval)),
        ("requested_targets", heap.alloc(AllocList(&requested))),
    ])))
}

fn build_ctx<'v, P: ProviderValue>(
    eval: &Evaluator<'v, '_, '_>,
    analysis: &TargetAnalysis<'_, P>,
    build_dir: &str,
    scratch_dir: &str,
) -> Result<Value<'v>> {
    let heap = eval.heap();
    let label = heap.alloc(AllocDict([
        ("package", heap.alloc(&analysis.target.label.package)),
        ("name", heap.alloc(&analysis.target.label.name)),
        ("id", heap.alloc(analysis.target.label.declared_id())),
    ]));
    let attr_pairs = analysis
        .target
        .attrs
        .iter()
        .filter(|(key, _)| *key != crate::SOURCES_ORDER_ATTR)
        .map(|(key, value)| (key, attr_value_to_starlark(eval, value)));
    let attr = heap.alloc(AllocDict(attr_pairs));
    let dep_values = analysis
        .dep_providers
        .iter()
        .map(|provider| provider.materialize(eval))
        .collect::<Result<Vec<Value<'v>>>>()?;
    let deps = heap.alloc(dep_values);
    let mut providers_by_role = Vec::with_capacity(analysis.dependency_providers.len() + 1);
    providers_by_role.push(("deps", deps));
    let mut srcs = analysis.target.srcs.clone();
    for (role, providers) in analysis.dependency_providers {
        let values = providers
            .iter()
            .map(|provider| provider.materialize(eval))
            .collect::<Result<Vec<_>>>()?;
        if role == crate::SOURCES_ROLE {
            let generated = provided_files(&values)?;
            super::store::with_store_mut(|store| {
                if let Some(store) = store {
                    store.generated_sources.extend(generated.iter().cloned());
                }
            });
            srcs = ordered_sources(analysis.target, &values, generated)?;
        }
        providers_by_role.push((role.as_str(), heap.alloc(values)));
    }
    let srcs_value = heap.alloc(AllocList(&srcs));
    let deps_by_role = heap.alloc(AllocDict(providers_by_role));
    let is_run = analysis.verb == "run";
    let run = heap.alloc(AllocDict([
        (
            "visible",
            Value::new_bool(is_run && analysis.options.run_visible),
        ),
        (
            "args",
            heap.alloc(AllocList(if is_run {
                analysis.options.run_arguments.as_slice()
            } else {
                &[]
            })),
        ),
    ]));
    let test = heap.alloc(AllocDict([
        (
            "filters",
            heap.alloc(AllocList(&analysis.options.test_filters)),
        ),
        (
            "batch_id",
            analysis
                .options
                .test_batch_id
                .as_ref()
                .map_or(Value::new_none(), |id| heap.alloc(id)),
        ),
    ]));
    let configuration = configuration_value(eval, analysis.configuration);
    Ok(heap.alloc(AllocDict([
        ("label", label),
        ("attr", attr),
        ("srcs", srcs_value),
        ("deps", deps),
        ("deps_by_role", deps_by_role),
        ("build_dir", heap.alloc(build_dir)),
        ("scratch_dir", heap.alloc(scratch_dir)),
        ("verb", heap.alloc(analysis.verb)),
        ("capability", heap.alloc(analysis.verb)),
        ("run", run),
        ("test", test),
        ("configuration", configuration),
        (
            "execution",
            super::globals::selected_execution_context(eval),
        ),
    ])))
}

/// The target's source patterns with the files of the targets it names in
/// `srcs` spliced in where each was named, as Bazel orders `srcs`.
fn ordered_sources(
    target: &GraphTarget,
    providers: &[Value<'_>],
    generated: Vec<String>,
) -> Result<Vec<String>> {
    let Some(AttrValue::List(order)) = target.attrs.get(crate::SOURCES_ORDER_ATTR) else {
        let mut srcs = target.srcs.clone();
        srcs.extend(generated);
        return Ok(srcs);
    };
    let mut patterns = target.srcs.iter();
    let mut srcs = Vec::with_capacity(target.srcs.len() + generated.len());
    for entry in order {
        let files = match entry {
            AttrValue::String(_) => {
                srcs.extend(patterns.next().cloned());
                continue;
            }
            AttrValue::Map(map) => {
                let id = map.get("target").and_then(AttrValue::as_str);
                match providers.iter().find(|provider| {
                    DictRef::from_value(**provider)
                        .and_then(|dict| dict.get_str("label_id"))
                        .and_then(starlark::values::Value::unpack_str)
                        == id
                }) {
                    Some(provider) => provided_files(std::slice::from_ref(provider))?,
                    None => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        for file in files {
            if !srcs.contains(&file) {
                srcs.push(file);
            }
        }
    }
    srcs.extend(patterns.cloned());
    for file in generated {
        if !srcs.contains(&file) {
            srcs.push(file);
        }
    }
    Ok(srcs)
}

/// The `files` of each provider, in order, as `ctx["srcs"]` receives them.
fn provided_files(providers: &[Value<'_>]) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for provider in providers {
        let dict = DictRef::from_value(*provider);
        let label = dict
            .as_ref()
            .and_then(|dict| dict.get_str("label_id"))
            .and_then(|value| value.unpack_str().map(str::to_owned))
            .unwrap_or_default();
        let value = dict
            .and_then(|dict| dict.get_str(crate::FILES_PROVIDER))
            .ok_or_else(|| {
                anyhow!(
                    "`srcs` dependency `{label}` returns no `files`; name a target whose kind provides `files`, such as a `genrule` or `filegroup`"
                )
            })?;
        let list = starlark::values::list::ListRef::from_value(value).ok_or_else(|| {
            anyhow!("`srcs` dependency `{label}` returns `files` that is not a list of paths")
        })?;
        for path in list.iter() {
            let path = path.unpack_str().ok_or_else(|| {
                anyhow!("`srcs` dependency `{label}` returns `files` that is not a list of paths")
            })?;
            if !files.iter().any(|seen| seen == path) {
                files.push(path.to_string());
            }
        }
    }
    Ok(files)
}

fn configuration_value<'v>(
    eval: &Evaluator<'v, '_, '_>,
    configuration: &crate::manifest::BuildConfiguration,
) -> Value<'v> {
    let heap = eval.heap();
    heap.alloc(AllocDict([
        ("os", heap.alloc(&configuration.os)),
        ("arch", heap.alloc(&configuration.arch)),
        ("tokens", heap.alloc(AllocList(&configuration.tokens))),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_keys_preserve_the_uncached_encoding_across_executable_identities() {
        let root = tempfile::tempdir().unwrap();
        let source = "def example():\n    return 1\n";
        let engine = AnalysisEngine::from_source(source).unwrap();
        let target: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"id": "app", "name": "app", "package": ""},
            "kind": "example",
            "verbs": [],
        }))
        .unwrap();
        for identity in ["binary-a", "binary-b", "binary-a"] {
            for verb in ["build", "run"] {
                let parts = [
                    ANALYSIS_KEY_SCHEMA.as_bytes().to_vec(),
                    identity.as_bytes().to_vec(),
                    crate::modules::BUILT_IN_MODULE_PATH.as_bytes().to_vec(),
                    source.as_bytes().to_vec(),
                    root.path()
                        .canonicalize()
                        .unwrap()
                        .to_string_lossy()
                        .as_bytes()
                        .to_vec(),
                    verb.as_bytes().to_vec(),
                    serde_json::to_vec(&target).unwrap(),
                    serde_json::to_vec(&AnalysisOptions::default()).unwrap(),
                    serde_json::to_vec(&crate::BuildConfiguration::default()).unwrap(),
                    Vec::new(),
                    0_u64.to_le_bytes().to_vec(),
                    0_u64.to_le_bytes().to_vec(),
                ];
                let mut encoded = Vec::new();
                for part in parts {
                    encoded.extend_from_slice(&(part.len() as u64).to_le_bytes());
                    encoded.extend(part);
                }
                let expected = hex::encode(sha2::Sha256::digest(encoded));
                assert_eq!(
                    engine.clone().analysis_key(
                        &target,
                        root.path(),
                        &[],
                        &BTreeMap::new(),
                        verb,
                        identity
                    ),
                    Some(expected)
                );
            }
        }
    }

    #[test]
    fn scoped_prelude_lookup_requires_an_exact_successful_entry_and_never_waits() {
        let cache = OnceLock::<Mutex<ScopedMetadataPreludes>>::new();
        let fixture = "def _impl(ctx):\n    return {}\nexample_kind = target_kind(impl = _impl)\n";
        let source = &format!("{}\n{fixture}", crate::modules::common_module_source());
        assert!(cached_scoped_prelude(&cache, source).is_none());
        assert!(cache.get().is_none());

        let compiled = compile_prelude(crate::modules::COMBINED_MODULE_PATH, source, true).unwrap();
        let entries = cache.get_or_init(Mutex::default);
        {
            let mut entries = entries.lock().unwrap();
            entries.insert(source.as_str().into(), Some(Arc::new(compiled)));
            entries.insert("invalid source".into(), None);
            assert!(cached_scoped_prelude(&cache, source).is_none());
        }

        let (matched, compiled) = cached_scoped_prelude(&cache, source).unwrap();
        assert_eq!(&*matched, source.as_str());
        assert!(compiled.target_kind_callbacks.has_impl("example_kind"));
        assert!(cached_scoped_prelude(&cache, source.trim_end()).is_none());
        assert!(cached_scoped_prelude(&cache, "invalid source").is_none());
    }

    #[test]
    fn scoped_metadata_preserves_full_workspace_identity() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        std::fs::write(
            root.join("struo.star"),
            r#"workspace(
    configuration = {"tokens": ["metadata"]},
)
"#,
        )
        .unwrap();
        let scoped = |kinds: &[&str]| {
            AnalysisEngine::for_metadata_target_kinds_recorded(
                root,
                &kinds.iter().map(|kind| (*kind).into()).collect(),
                crate::LoadingInputs::default(),
            )
            .unwrap()
        };
        let full = AnalysisEngine::for_workspace(root).unwrap();
        let built_in = scoped(&["jest_test", "shellspec_test"]);
        assert!(built_in.target_kind_has_impl("jest_test"));
        assert!(built_in.target_kind_has_impl("shellspec_test"));
        assert!(!built_in.target_kind_has_impl("swift_package"));
        assert!(built_in.module_source().len() < full.module_source().len());
        assert_eq!(
            built_in.implementation_fingerprint(),
            full.implementation_fingerprint()
        );
        assert_eq!(
            scoped(&["unknown_kind"]).module_source(),
            full.module_source()
        );
        let with_definitions = scoped(&["jest_test", "cargo_graph_definitions"]);
        assert!(with_definitions.target_kind_has_impl("cargo_graph_definitions"));
        assert_eq!(
            with_definitions.implementation_fingerprint(),
            full.implementation_fingerprint()
        );

        std::fs::write(
            root.join("struo.star"),
            r#"modules(
    paths = ["local.star"],
)
"#,
        )
        .unwrap();
        std::fs::write(
            root.join("local.star"),
            "def _impl(ctx):\n    return {}\nlocal = target_kind(impl = _impl)\n",
        )
        .unwrap();
        let with_modules = scoped(&["jest_test"]);
        let full = AnalysisEngine::for_workspace(root).unwrap();
        assert!(with_modules.target_kind_has_impl("local"));
        assert_eq!(with_modules.module_source(), full.module_source());
        assert_eq!(
            with_modules.implementation_fingerprint(),
            full.implementation_fingerprint()
        );
    }

    #[test]
    fn target_kind_metadata_does_not_compile_the_prelude() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(
            workspace.path().join("struo.star"),
            r#"modules(
    paths = ["local.star"],
)
"#,
        )
        .unwrap();
        std::fs::write(
            workspace.path().join("local.star"),
            "def _impl(ctx):\n    return {}\nlocal = target_kind(impl = _impl, accepts_ready_dependencies = True)\nbare = target_kind()\n",
        )
        .unwrap();
        let kinds = BTreeSet::from(["local".into(), "bare".into(), "rust_binary".into()]);
        let engine = AnalysisEngine::for_target_kinds_recorded(
            workspace.path(),
            AnalysisOptions::default(),
            &kinds,
            crate::LoadingInputs::default(),
        )
        .unwrap();
        let flags = |engine: &AnalysisEngine| {
            ["local", "bare", "rust_binary", "cargo_workspace", "missing"].map(|kind| {
                (
                    engine.target_kind_has_impl(kind),
                    engine.target_kind_accepts_ready_dependencies(kind),
                    engine.target_kind_has_resolver(kind),
                )
            })
        };
        let lazy_flags = flags(&engine);
        let lazy_schemas = engine.target_kind_schemas().unwrap().to_vec();
        assert!(engine.validate_graph(workspace.path(), &[]).is_empty());
        assert!(engine.compiled_if_ready().is_none());
        assert_eq!(lazy_flags[0], (true, true, false));
        assert_eq!(lazy_flags[1], (false, false, false));
        assert!(lazy_flags[2].0);

        let compiled = engine.compiled().unwrap();
        assert_eq!(lazy_schemas, compiled.target_kind_schemas);
        assert_eq!(lazy_flags, flags(&engine));
    }

    #[test]
    fn unrecorded_resolver_releases_loading_memory_before_expanding() {
        let workspace = tempfile::tempdir().unwrap();
        let capacity = 256 * 1024 * 1024;
        let pool = Arc::new(struo_foundation::ResourcePool::new(
            struo_foundation::ResourceLimits::new(1, capacity + 1024),
        ));
        super::super::with_analysis_resources_blocking(Arc::clone(&pool), || {
            AnalysisEngine::resolve_workspace_targets(
                workspace.path(),
                &BTreeSet::from(["cmake_native_workspace".into()]),
                &AnalysisOptions::default(),
                &crate::BuildConfiguration::default(),
                None,
                &mut AnalysisObservations::default(),
                None,
                |_| {
                    assert!(pool.try_reserve_memory(capacity).is_some());
                    Ok(())
                },
            )
            .unwrap();
        });
    }

    #[test]
    fn a_resolver_sees_the_machine_its_target_asks_for() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(
            workspace.path().join("struo.star"),
            "modules(paths = [\"local.star\"])\n",
        )
        .unwrap();
        std::fs::write(
            workspace.path().join("local.star"),
            "def _resolve(ctx):\n    return execution_platform()\ndef _impl(ctx):\n    return {}\nlocal = target_kind(impl = _impl, resolver = _resolve)\n",
        )
        .unwrap();
        let mut execution = struo_foundation::RemoteExecution::provider("workers");
        execution.executor = Some("reapi".into());
        execution.properties.insert(
            "platform".into(),
            serde_json::json!({"OSFamily": "Linux", "Arch": "amd64"}),
        );
        let mut linux = super::super::tests::target("local");
        let mut mac = linux.clone();
        linux.exec_properties.clear();
        mac.exec_properties = BTreeMap::from([
            ("OSFamily".to_string(), "Darwin".to_string()),
            ("Arch".to_string(), "arm64".to_string()),
        ]);
        let seen = AnalysisEngine::resolve_workspace_targets(
            workspace.path(),
            &BTreeSet::from(["local".into()]),
            &AnalysisOptions {
                execution: Some(execution),
                ..Default::default()
            },
            &crate::BuildConfiguration::default(),
            None,
            &mut AnalysisObservations::default(),
            None,
            |resolve| {
                Ok([
                    resolve(&linux, &BTreeMap::new())?.unwrap(),
                    resolve(&mac, &BTreeMap::new())?.unwrap(),
                ])
            },
        )
        .unwrap();
        assert_eq!(seen[0]["os"], "linux");
        assert_eq!(seen[1]["os"], "macos");
    }

    #[test]
    fn workspace_analysis_refreshes_configuration_and_modules() {
        let workspace = tempfile::tempdir().unwrap();
        let manifest = workspace.path().join("struo.star");
        std::fs::write(
            &manifest,
            "workspace(configuration = {\"tokens\": [\"first\"]})\n",
        )
        .unwrap();
        let first = AnalysisEngine::for_workspace(workspace.path()).unwrap();

        std::fs::write(
            &manifest,
            "workspace(configuration = {\"tokens\": [\"second\"]})\n",
        )
        .unwrap();
        let second = AnalysisEngine::for_workspace(workspace.path()).unwrap();
        assert!(std::ptr::eq(
            first.compiled().unwrap(),
            second.compiled().unwrap()
        ));
        assert_ne!(
            first.implementation_fingerprint(),
            second.implementation_fingerprint()
        );

        std::fs::write(&manifest, "modules(paths = [\"local.star\"])\n").unwrap();
        std::fs::write(
            workspace.path().join("local.star"),
            "def _impl(ctx):\n    return {}\nlocal = target_kind(impl = _impl)\n",
        )
        .unwrap();
        let local = AnalysisEngine::for_workspace(workspace.path()).unwrap();
        assert!(local.target_kind_has_impl("local"));
        assert!(!second.target_kind_has_impl("local"));
    }
}
