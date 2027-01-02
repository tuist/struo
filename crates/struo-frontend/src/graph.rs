//! Typed build graph model and built-in target kind metadata.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::manifest::BuildConfiguration;
use crate::target::{AttrValue, Target};

mod host;
mod prelude_schemas;

pub(crate) use prelude_schemas::{
    built_in_prelude_exports, prelude_exports, remember_compiled_prelude_schemas,
    target_kind_schemas_from_compiled_exports, PreludeExports, EVALUATOR_STACK_BYTES,
};
use prelude_schemas::{
    parse_target_kind_schemas_with_context, prelude_message, starlark_prelude_target_kind_schemas,
    validate_unique_target_kinds, TargetKindSchemaSource,
};

/// Fully qualified graph target label.
#[derive(Deserialize, Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TargetLabel {
    /// Package path that owns the target.
    pub package: String,
    /// Target name inside the package manifest.
    pub name: String,
    /// Canonical target id, formed from package and name.
    pub id: String,
}

/// Target record after manifest loading and target kind metadata attachment.
#[derive(Deserialize, Debug, Clone, Serialize)]
pub struct GraphTarget {
    /// Canonical target label.
    pub label: TargetLabel,
    /// Target kind declared by the target manifest. Matched against exported
    /// Starlark target kind symbols to attach schema, verbs, and
    /// providers.
    pub kind: String,
    /// Canonical dependency target ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deps: Vec<String>,
    /// Provider-checked dependency ids grouped by target-kind-defined role.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependency_edges: BTreeMap<String, Vec<String>>,
    /// Producers required to derive this definition, without provider injection.
    /// Shared because deferred expansions give many targets the same list.
    #[serde(default, skip_serializing_if = "is_empty_shared")]
    pub definition_deps: Arc<Vec<Arc<String>>>,
    /// Source file patterns declared by the target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub srcs: Vec<String>,
    /// Targets and packages allowed to depend on this target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub visibility: Vec<String>,
    /// Tokens of `target_compatible_with` the configuration leaves
    /// inactive. Empty when the target itself is compatible; see
    /// [`crate::incompatible_targets`] for incompatibility inherited from
    /// dependencies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmet_compatibility: Vec<String>,
    /// What the machine that runs this target's commands must provide, as
    /// the platform properties of the Remote Execution API.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub exec_properties: BTreeMap<String, String>,
    /// Typed target attributes parsed from the manifest.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attrs: BTreeMap<String, AttrValue>,
    /// Operations exposed by the target kind schema.
    #[serde(alias = "capabilities")]
    pub verbs: Vec<Verb>,
    /// Providers emitted by this target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<String>,
    /// Tools required to analyze or execute this target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolRequirement>,
    /// Non-fatal graph loading diagnostics for this target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
    /// Deferred producer of this target's final definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred: Option<Arc<crate::deferred_graph::DeferredExpansion>>,
    /// The resolver seed that emitted this target, if any. Provenance only:
    /// never serialized, so it stays out of analysis keys, graph
    /// fingerprints, and query output.
    #[serde(skip)]
    pub generated_by: Option<String>,
}

impl GraphTarget {
    /// Every dependency id, including provider roles and definition producers.
    pub fn dependency_ids(&self) -> impl Iterator<Item = &String> {
        self.deps
            .iter()
            .chain(self.dependency_edges.values().flatten())
            .chain(self.definition_ids())
    }

    /// Definition producers can occur in many distinct, overlapping lists.
    pub fn definition_ids(&self) -> impl Iterator<Item = &String> {
        self.definition_deps.iter().map(Arc::as_ref)
    }

    /// Compare two targets on every field except `definition_deps` and the
    /// `generated_by` provenance, without
    /// cloning either target.
    #[must_use]
    pub fn eq_ignoring_definition_deps(&self, other: &Self) -> bool {
        let Self {
            label,
            kind,
            deps,
            dependency_edges,
            definition_deps: _,
            srcs,
            visibility,
            unmet_compatibility,
            exec_properties,
            attrs,
            verbs,
            providers,
            tools,
            diagnostics,
            deferred,
            generated_by: _,
        } = self;
        *label == other.label
            && *kind == other.kind
            && *deps == other.deps
            && *dependency_edges == other.dependency_edges
            && *srcs == other.srcs
            && *visibility == other.visibility
            && *unmet_compatibility == other.unmet_compatibility
            && *exec_properties == other.exec_properties
            && *attrs == other.attrs
            && *verbs == other.verbs
            && *providers == other.providers
            && *tools == other.tools
            && *diagnostics == other.diagnostics
            && *deferred == other.deferred
    }
}

/// Provenance is not part of a target's definition: a target restored from a
/// record that does not keep it equals the same target emitted fresh.
impl PartialEq for GraphTarget {
    fn eq(&self, other: &Self) -> bool {
        self.definition_deps == other.definition_deps && self.eq_ignoring_definition_deps(other)
    }
}

/// Operation exposed by a target kind, such as build, lint, run, or test.
#[derive(Deserialize, Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Verb {
    /// Verb name.
    pub name: String,
    /// Output groups produced by this verb.
    pub output_groups: Vec<String>,
    /// Output groups that must already exist before this verb runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires_outputs: Vec<String>,
}

/// A tool made available to a target through the workspace tool environment.
#[derive(Deserialize, Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ToolRequirement {
    /// Logical tool name declared by the workspace.
    pub name: String,
    /// Executable names the target kind may invoke from this tool.
    pub executables: Vec<String>,
    /// Subpaths of the tool's install root that a sandboxed step may read,
    /// such as `bin` and `lib`. The install root is the directory above the
    /// one holding the resolved executable. Empty exposes only the
    /// executable itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expose: Vec<String>,
}

/// Diagnostic emitted while constructing the typed graph.
#[derive(Deserialize, Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Diagnostic {
    /// Stable diagnostic code.
    pub code: String,
    /// Human-readable diagnostic message.
    pub message: String,
    /// Canonical target id this diagnostic is scoped to, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Attribute name this diagnostic is scoped to, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute: Option<String>,
    /// Suggested repairs that an agent can apply or present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repairs: Vec<String>,
}

impl Diagnostic {
    /// Create a diagnostic with no target, attribute, or repairs.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            target: None,
            attribute: None,
            repairs: Vec::new(),
        }
    }

    /// Scope this diagnostic to a target.
    #[must_use]
    pub fn with_target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    /// Scope this diagnostic to an attribute.
    #[must_use]
    pub fn with_attribute(mut self, attribute: impl Into<String>) -> Self {
        self.attribute = Some(attribute.into());
        self
    }

    /// Add one suggested repair.
    #[must_use]
    pub fn with_repair(mut self, repair: impl Into<String>) -> Self {
        self.repairs.push(repair.into());
        self
    }
}

/// Target kind metadata used for schema queries and graph target enrichment.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag describes an independent target-kind verb"
)]
pub struct TargetKindSchema {
    /// Target kind matched by `target.kind`.
    pub kind: String,
    /// Human-readable target kind description.
    pub docs: String,
    /// Attribute schema for this target kind.
    pub attrs: Vec<AttrSchema>,
    /// Whether this target kind expands locked graph data before validation.
    #[serde(skip)]
    pub(crate) has_resolver: bool,
    pub resolver_metadata_only: bool,
    /// Ecosystem directory under `struo.lock` whose files this kind's
    /// resolver proposes. Kinds without one are not locked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<String>,
    /// Whether each target of this kind owns the one lock file named after
    /// it, so several can share a package.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lock_per_target: bool,
    /// Separators folded to the first character in lowercase lock selectors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_name_fold: Option<String>,
    /// Whether this target kind declares an analysis `impl`.
    #[serde(skip)]
    pub(crate) has_impl: bool,
    #[serde(default)]
    pub accepts_ready_dependencies: bool,
    /// Dependency expectations for this target kind.
    pub deps: Vec<DepSchema>,
    /// Providers emitted by targets of this kind.
    pub providers: Vec<String>,
    /// Verbs exposed by targets of this kind.
    #[serde(alias = "capabilities")]
    pub verbs: Vec<Verb>,
    /// Tools required by implementations of this target kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolRequirement>,
    /// External build-system concepts that this target kind can replace or
    /// reproduce during incremental adoption.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_references: Vec<SourceReference>,
    /// Runnable starter workspaces. Each example is a lightweight
    /// descriptor; callers load the file bundle only when they choose
    /// a starter to materialize.
    pub examples: Vec<TargetKindExample>,
}

impl TargetKindSchema {
    /// Whether this target kind runs a load-time resolver.
    pub fn has_resolver(&self) -> bool {
        self.has_resolver
    }

    /// Whether this target kind can expand an authoritative project graph.
    pub fn expands_graph(&self) -> bool {
        self.has_resolver && !self.resolver_metadata_only
    }
}

/// External build-system concept related to a target kind.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct SourceReference {
    /// Name of the source build system or rule set.
    pub system: String,
    /// Rule, plug-in, task family, or other source symbol.
    pub symbol: String,
    /// Primary documentation for the source concept.
    pub url: String,
    /// Selection guidance for partial graph adoption.
    pub use_when: String,
    /// Digest returned when the authoritative source was fetched. A missing
    /// value indicates a documentation-only reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
}

/// A runnable starter descriptor for a target kind.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TargetKindExample {
    /// Human-readable example title.
    pub name: String,
    /// Stable identifier used to reference this example.
    pub slug: String,
    /// One-line "use this when..." hint that helps callers choose
    /// between examples for the same target kind.
    pub use_when: String,
    /// Host platforms whose toolchain the starter's resolver needs to load.
    /// Empty means the starter loads on any platform. Named platforms use
    /// [`std::env::consts::OS`] values such as `macos`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
    /// Kind of the concrete starter target to build when the documented kind
    /// is only materialized by deferred execution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<String>,
    /// Where the starter file tree lives. The wire schema omits this so
    /// discovery remains independent from local package layout.
    #[serde(skip_serializing)]
    pub source: TargetKindExampleSource,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct TargetKindExampleSource {
    pub root: TargetKindExampleRoot,
    pub path: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub enum TargetKindExampleRoot {
    BuiltInPrelude,
    Workspace { root: PathBuf },
}

/// A materialized starter workspace for a target kind.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TargetKindExampleBundle {
    /// Human-readable example title.
    pub name: String,
    /// Stable identifier used to reference this example.
    pub slug: String,
    /// One-line "use this when..." hint that helps callers choose
    /// between examples for the same target kind.
    pub use_when: String,
    /// Every file in the example bundle, sorted by path.
    pub files: Vec<TargetKindExampleFile>,
}

/// A single file inside a [`TargetKindExample`].
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TargetKindExampleFile {
    /// Path relative to the example workspace root.
    pub path: String,
    /// File contents as a UTF-8 string.
    pub contents: String,
    /// Binary file contents encoded as Base64. This is absent for text files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents_base64: Option<String>,
}

impl TargetKindExampleFile {
    pub fn decoded_contents(&self) -> std::result::Result<Vec<u8>, String> {
        use base64::Engine as _;

        match &self.contents_base64 {
            Some(contents) => base64::engine::general_purpose::STANDARD
                .decode(contents)
                .map_err(|error| format!("invalid Base64 contents for `{}`: {error}", self.path)),
            None => Ok(self.contents.as_bytes().to_vec()),
        }
    }
}

/// Attribute metadata exposed by a target kind schema.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct AttrSchema {
    /// Attribute name under `[target.attrs]`.
    pub name: String,
    /// Human-readable type name.
    pub ty: String,
    /// Whether the attribute must be present.
    pub required: bool,
    /// Alternative attribute whose presence makes this attribute optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_unless: Option<String>,
    /// Default value rendered as target kind metadata.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// Human-readable attribute description.
    pub docs: String,
    /// Whether the value can vary by configuration.
    pub configurable: bool,
    /// Whether the target kind currently implements the attribute.
    pub implemented: bool,
    /// Accepted string values. An empty list accepts every value of the type.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_values: Vec<String>,
    /// Rejected string values. Surrounding whitespace is ignored during validation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disallowed_values: Vec<String>,
    /// Verb exposed only when this boolean attribute is true.
    #[serde(
        default,
        alias = "enables_capability",
        skip_serializing_if = "Option::is_none"
    )]
    pub enables_verb: Option<String>,
    /// Provider exposed only when this attribute is a true boolean or a
    /// non-empty string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enables_provider: Option<String>,
}

/// Dependency metadata exposed by a target kind schema.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag describes an independent dependency role option"
)]
pub struct DepSchema {
    /// Dependency attribute name.
    pub name: String,
    /// Providers accepted by this dependency edge.
    pub expected_providers: Vec<String>,
    /// Human-readable dependency description.
    pub docs: String,
    /// Minimum number of dependencies accepted by this edge.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub min_count: usize,
    /// Maximum number of dependencies accepted by this edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_count: Option<usize>,
    /// Whether the target waits for these dependencies before it builds.
    /// When false, a build that reaches the target still builds them and
    /// succeeds only after they do, but the target starts without them and
    /// receives neither their providers nor their outputs.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub waits: bool,
    /// Whether the role is written as the attribute of the same name. Each
    /// entry of that attribute names a target and becomes a dependency in
    /// this role; the attribute keeps its value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub attribute: bool,
    /// Whether the target stands for the targets in this role: selecting it
    /// on the command line selects them, and depending on it depends on them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forwards: bool,
    /// Whether the target also depends on the dependencies of the targets in
    /// this role, in every role its own kind declares. Graph loading adds
    /// those edges one level deep, before the target's own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inherits: bool,
    /// Build this dependency and its dependencies for the local host.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub host: bool,
    /// When the role's attribute is empty, the role takes every target of
    /// the same package whose kind has this verb, except those whose
    /// `labels` include `manual`.
    #[serde(
        default,
        alias = "default_capability",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_verb: Option<String>,
    /// An attribute of the same kind listing label filters, such as
    /// `["small", "-flaky"]`. The role keeps only the targets whose `labels`
    /// hold every plain or `+` entry and no `-` entry. Targets whose kind
    /// forwards to others are kept as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_filter: Option<String>,
}

fn default_true() -> bool {
    true
}

fn is_empty_shared(value: &Arc<Vec<Arc<String>>>) -> bool {
    value.is_empty()
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_true(value: &bool) -> bool {
    *value
}

pub fn load_graph_workspace(root: &Path) -> Result<Vec<GraphTarget>> {
    let mut loading = crate::LoadingInputs::default();
    let configuration = crate::load_workspace_configuration_recorded(root, &mut loading)?;
    Ok(load_graph_workspace_with_native_seeds(root, &configuration, loading)?.0)
}

/// Load the expanded graph and the IDs of seeds admitted by native discovery
/// before resolver expansion.
pub fn load_graph_workspace_with_native_seeds(
    root: &Path,
    configuration: &BuildConfiguration,
    mut loading: crate::LoadingInputs,
) -> Result<(Vec<GraphTarget>, BTreeSet<String>)> {
    let (targets, native_seeds) =
        crate::workspace::load_workspace_with_native_seeds(root, configuration, &mut loading)?;
    let schemas = target_kind_schemas_for_workspace_recorded(root, &mut loading)?;
    let (graph, _) = load_graph_workspace_recorded_with_context(
        root,
        targets,
        Vec::new(),
        &schemas,
        &crate::analysis::AnalysisOptions::default(),
        configuration,
        Some(loading),
        None,
    )?;
    Ok((graph, native_seeds))
}

/// Load the graph using an explicit configuration, layered over the
/// workspace-declared one. Mirrors [`load_graph_workspace`] for callers
/// that carry invocation-time overrides.
pub fn load_graph_workspace_with_configuration(
    root: &Path,
    configuration: &BuildConfiguration,
) -> Result<Vec<GraphTarget>> {
    let mut loading = crate::LoadingInputs::default();
    let targets =
        crate::load_workspace_with_configuration_recorded(root, configuration, &mut loading)?;
    let schemas = target_kind_schemas_for_workspace_recorded(root, &mut loading)?;
    Ok(load_graph_workspace_recorded_with_context(
        root,
        targets,
        Vec::new(),
        &schemas,
        &crate::analysis::AnalysisOptions::default(),
        configuration,
        Some(loading),
        None,
    )?
    .0)
}

pub(crate) fn load_graph_workspace_with_compiled_schemas(
    root: &Path,
    compiled_schemas: &[TargetKindSchema],
    options: &crate::analysis::AnalysisOptions,
    configuration: &BuildConfiguration,
    loading: Option<crate::LoadingInputs>,
    engine: Option<&crate::analysis::AnalysisEngine>,
) -> Result<Vec<GraphTarget>> {
    let mut loading = loading.unwrap_or_default();
    let targets =
        crate::load_workspace_with_configuration_recorded(root, configuration, &mut loading)?;
    Ok(load_graph_workspace_with_context(
        root,
        compiled_schemas,
        targets,
        Vec::new(),
        options,
        configuration,
        Some(loading),
        engine,
    )?
    .0)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn load_graph_workspace_with_context(
    root: &Path,
    compiled_schemas: &[TargetKindSchema],
    targets: Vec<Target>,
    deferred: Vec<Target>,
    options: &crate::analysis::AnalysisOptions,
    configuration: &BuildConfiguration,
    mut loading: Option<crate::LoadingInputs>,
    engine: Option<&crate::analysis::AnalysisEngine>,
) -> Result<(Vec<GraphTarget>, crate::ResolutionRecord)> {
    if let Some(loading) = &loading {
        loading.validate_current()?;
    }
    let workspace_schemas = match loading.as_mut() {
        Some(loading) => workspace_module_target_kind_schemas_recorded(root, loading)?,
        None => workspace_module_target_kind_schemas(root)?,
    };
    let schemas = merge_workspace_schemas(compiled_schemas, workspace_schemas)?;
    load_graph_workspace_recorded_with_context(
        root,
        targets,
        deferred,
        &schemas,
        options,
        configuration,
        loading,
        engine,
    )
}

/// Load the graph and report what deriving it read, so a caller that can tell
/// whether any of it moved may skip deriving it next time.
#[allow(clippy::too_many_arguments)]
fn load_graph_workspace_recorded_with_context(
    root: &Path,
    targets: Vec<Target>,
    deferred: Vec<Target>,
    schemas: &[TargetKindSchema],
    options: &crate::analysis::AnalysisOptions,
    configuration: &BuildConfiguration,
    loading: Option<crate::LoadingInputs>,
    engine: Option<&crate::analysis::AnalysisEngine>,
) -> Result<(Vec<GraphTarget>, crate::ResolutionRecord)> {
    let mut expanded = crate::resolution::expand_workspace_targets(
        root,
        targets,
        deferred,
        schemas,
        options,
        configuration,
        loading,
        engine,
    )?;
    let mut record = std::mem::take(&mut expanded.record);
    let mut graph = graph_from_owned_targets_with_schemas(expanded.targets, schemas);
    for target in &mut graph {
        target.deferred = expanded.deferred.remove(&target.label.id);
        let Some(diagnostics) = expanded.diagnostics.remove(&target.label.id) else {
            continue;
        };
        for diagnostic in diagnostics {
            if !target.diagnostics.contains(&diagnostic) {
                target.diagnostics.push(diagnostic);
            }
        }
    }
    host::configure_tools(
        root,
        &mut graph,
        schemas,
        configuration,
        &mut record.loading,
    )?;
    crate::workspace_validator::attach_visibility_diagnostics(&mut graph, schemas);
    Ok((graph, record))
}

/// Why a target is incompatible with the configuration it was loaded in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incompatibility {
    /// Inactive `target_compatible_with` tokens: the target's own, or those
    /// of the dependency it inherits its incompatibility from.
    pub unmet: Vec<String>,
    /// The dependency chain to the incompatible target, nearest first. Empty
    /// when the target's own `target_compatible_with` is unmet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub through: Vec<String>,
    /// How to satisfy the constraints, when the resolver that decided the
    /// target is incompatible says so, because `--config` cannot change it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<String>,
}

/// Hidden attribute a resolver sets on a target it emits as incompatible:
/// the repair Struo reports instead of `--config` values, which cannot
/// change a resolver's decision.
pub const COMPATIBILITY_REPAIR_ATTR: &str = "_compatibility_repair";

impl Incompatibility {
    /// A short reason for a skip report or diagnostic.
    #[must_use]
    pub fn reason(&self) -> String {
        let unmet = self
            .unmet
            .iter()
            .map(|token| format!("`{token}`"))
            .collect::<Vec<_>>()
            .join(", ");
        if self
            .unmet
            .iter()
            .all(|token| token == crate::NEVER_ACTIVE_TOKEN)
            && self.through.is_empty()
        {
            return "target_compatible_with selects `incompatible`, which is never active"
                .to_owned();
        }
        match self.through.last() {
            None => format!("target_compatible_with needs inactive {unmet}"),
            Some(dependency) => format!(
                "depends on incompatible `{dependency}`, whose target_compatible_with needs inactive {unmet}"
            ),
        }
    }

    /// The `incompatible_target` diagnostic for naming target `id` directly,
    /// with the `--config` values that satisfy it when Struo can tell.
    #[must_use]
    pub fn diagnostic(&self, id: &str, configuration: &BuildConfiguration) -> Diagnostic {
        let mut diagnostic = Diagnostic::new(
            "incompatible_target",
            format!(
                "target `{id}` is incompatible with this configuration: {}",
                self.reason()
            ),
        )
        .with_target(id)
        .with_attribute("target_compatible_with");
        let owner = self.through.last().map_or(id, String::as_str);
        if let Some(repair) = &self.repair {
            return diagnostic.with_repair(repair.clone());
        }
        match configuration.overrides_activating(&self.unmet) {
            Some(values) => {
                let flags = values
                    .iter()
                    .map(|value| format!("--config {value}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                diagnostic = diagnostic
                    .with_repair(format!("rerun with `{flags}`"))
                    .with_repair(format!(
                        "or change the target_compatible_with of `{owner}` if it should build here"
                    ));
            }
            None => {
                diagnostic = diagnostic.with_repair(format!(
                    "no --config activates these tokens; change the target_compatible_with of `{owner}` if it should build here"
                ));
            }
        }
        diagnostic
    }
}

/// Every incompatible target in `graph`, by id: those whose own
/// `target_compatible_with` is unmet, and those that depend on one
/// transitively. Dependencies outside `graph` are treated as compatible.
#[must_use]
pub fn incompatible_targets<'a>(
    graph: impl IntoIterator<Item = &'a GraphTarget>,
) -> BTreeMap<String, Incompatibility> {
    let targets = graph.into_iter().collect::<Vec<_>>();
    if targets
        .iter()
        .all(|target| target.unmet_compatibility.is_empty())
    {
        return BTreeMap::new();
    }
    let by_id = targets
        .into_iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<rustc_hash::FxHashMap<_, _>>();
    let mut ids = by_id.keys().copied().collect::<Vec<_>>();
    ids.sort_unstable();
    let mut memo: rustc_hash::FxHashMap<&'a str, Option<Incompatibility>> =
        rustc_hash::FxHashMap::with_capacity_and_hasher(by_id.len(), rustc_hash::FxBuildHasher);
    let mut in_progress: rustc_hash::FxHashSet<&'a str> = rustc_hash::FxHashSet::default();
    let mut def_deps_memo: rustc_hash::FxHashMap<usize, Option<(String, Incompatibility)>> =
        rustc_hash::FxHashMap::default();
    for id in ids {
        visit_incompatibility(id, &by_id, &mut memo, &mut in_progress, &mut def_deps_memo);
    }
    memo.into_iter()
        .filter_map(|(id, incompatibility)| incompatibility.map(|value| (id.to_owned(), value)))
        .collect()
}

fn visit_incompatibility<'a>(
    id: &'a str,
    by_id: &rustc_hash::FxHashMap<&'a str, &'a GraphTarget>,
    memo: &mut rustc_hash::FxHashMap<&'a str, Option<Incompatibility>>,
    in_progress: &mut rustc_hash::FxHashSet<&'a str>,
    def_deps_memo: &mut rustc_hash::FxHashMap<usize, Option<(String, Incompatibility)>>,
) -> (Option<Incompatibility>, bool) {
    if in_progress.contains(id) {
        return (None, true);
    }
    if let Some(known) = memo.get(id) {
        return (known.clone(), false);
    }
    let Some(target) = by_id.get(id).copied() else {
        memo.insert(id, None);
        return (None, false);
    };
    in_progress.insert(id);
    let mut hit_cycle = false;
    let result = if target.unmet_compatibility.is_empty() {
        let mut found = None;
        for dependency in target
            .deps
            .iter()
            .chain(target.dependency_edges.values().flatten())
        {
            let (inherited, dep_cycle) =
                visit_incompatibility(dependency.as_str(), by_id, memo, in_progress, def_deps_memo);
            hit_cycle |= dep_cycle;
            if let Some(inherited) = inherited {
                let mut through = vec![dependency.clone()];
                through.extend(inherited.through);
                found = Some(Incompatibility {
                    unmet: inherited.unmet,
                    through,
                    repair: inherited.repair,
                });
                break;
            }
        }
        if found.is_none() && !target.definition_deps.is_empty() {
            let ptr = Arc::as_ptr(&target.definition_deps) as usize;
            if let Some(cached) = def_deps_memo.get(&ptr) {
                if let Some((dependency, inherited)) = cached {
                    let mut through = Vec::with_capacity(1 + inherited.through.len());
                    through.push(dependency.clone());
                    through.extend(inherited.through.iter().cloned());
                    found = Some(Incompatibility {
                        unmet: inherited.unmet.clone(),
                        through,
                        repair: inherited.repair.clone(),
                    });
                }
            } else {
                let mut slice_cycle = false;
                let mut slice_found: Option<(String, Incompatibility)> = None;
                for dependency in target.definition_ids() {
                    let (inherited, dep_cycle) = visit_incompatibility(
                        dependency.as_str(),
                        by_id,
                        memo,
                        in_progress,
                        def_deps_memo,
                    );
                    slice_cycle |= dep_cycle;
                    if let Some(inherited) = inherited {
                        slice_found = Some((dependency.clone(), inherited));
                        break;
                    }
                }
                hit_cycle |= slice_cycle;
                if let Some((dependency, inherited)) = &slice_found {
                    let mut through = Vec::with_capacity(1 + inherited.through.len());
                    through.push(dependency.clone());
                    through.extend(inherited.through.iter().cloned());
                    found = Some(Incompatibility {
                        unmet: inherited.unmet.clone(),
                        through,
                        repair: inherited.repair.clone(),
                    });
                }
                if !slice_cycle {
                    def_deps_memo.insert(ptr, slice_found);
                }
            }
        }
        found
    } else {
        Some(Incompatibility {
            unmet: target.unmet_compatibility.clone(),
            through: Vec::new(),
            repair: match target.attrs.get(COMPATIBILITY_REPAIR_ATTR) {
                Some(AttrValue::String(repair)) => Some(repair.clone()),
                _ => None,
            },
        })
    };
    in_progress.remove(id);
    memo.insert(id, result.clone());
    (result, hit_cycle)
}

#[must_use]
pub fn graph_from_targets(targets: &[Target]) -> Vec<GraphTarget> {
    let schemas = built_in_target_kind_schemas();
    graph_from_targets_with_schemas(targets, &schemas)
}

pub fn graph_from_targets_result(targets: &[Target]) -> Result<Vec<GraphTarget>> {
    let schemas = built_in_target_kind_schemas_result()?;
    Ok(graph_from_targets_with_schemas(targets, &schemas))
}

fn graph_from_targets_with_schemas(
    targets: &[Target],
    schemas: &[TargetKindSchema],
) -> Vec<GraphTarget> {
    targets
        .iter()
        .map(|target| graph_target_from_schema(target, schemas))
        .collect()
}

fn graph_from_owned_targets_with_schemas(
    targets: Vec<Target>,
    schemas: &[TargetKindSchema],
) -> Vec<GraphTarget> {
    targets
        .into_iter()
        .map(|target| graph_target_from_owned_schema(target, schemas))
        .collect()
}

#[must_use]
pub fn built_in_target_kind_schemas() -> Vec<TargetKindSchema> {
    built_in_target_kind_schemas_result().unwrap_or_default()
}

pub fn built_in_target_kind_schemas_result() -> Result<Vec<TargetKindSchema>> {
    starlark_prelude_target_kind_schemas()
}

pub fn target_kind_schemas_for_workspace(root: &Path) -> Result<Vec<TargetKindSchema>> {
    target_kind_schemas_for_workspace_recorded(root, &mut crate::LoadingInputs::default())
}

pub(crate) fn workspace_prelude_exports(
    root: &Path,
    loading: &mut crate::LoadingInputs,
) -> Result<Arc<PreludeExports>> {
    let files = crate::modules::load_module_files_recorded(root, loading)?;
    if files.is_empty() {
        return Ok(built_in_prelude_exports());
    }
    let source =
        crate::modules::combine_module_sources(crate::modules::built_in_module_source(), &files);
    Ok(prelude_exports(&source))
}

pub(crate) fn target_kind_schemas_for_workspace_recorded(
    root: &Path,
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<TargetKindSchema>> {
    let exports = workspace_prelude_exports(root, loading)?;
    let mut schemas = exports
        .built_in_target_kinds
        .as_ref()
        .unwrap_or(&exports.target_kinds)
        .clone()
        .map_err(|message| prelude_message(crate::modules::BUILT_IN_MODULE_PATH, &message))?;
    schemas.extend(workspace_module_target_kind_schemas_recorded(
        root, loading,
    )?);
    validate_unique_target_kinds(&schemas)
        .map_err(|message| prelude_message(crate::modules::COMBINED_MODULE_PATH, &message))?;
    Ok(schemas)
}

fn merge_workspace_schemas(
    compiled_schemas: &[TargetKindSchema],
    workspace_schemas: Vec<TargetKindSchema>,
) -> Result<Vec<TargetKindSchema>> {
    let workspace_kinds = workspace_schemas
        .iter()
        .map(|schema| schema.kind.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut schemas = compiled_schemas
        .iter()
        .filter(|schema| !workspace_kinds.contains(schema.kind.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    schemas.extend(workspace_schemas);
    validate_unique_target_kinds(&schemas)
        .map_err(|message| prelude_message(crate::modules::COMBINED_MODULE_PATH, &message))?;
    Ok(schemas)
}

fn workspace_module_target_kind_schemas(root: &Path) -> Result<Vec<TargetKindSchema>> {
    workspace_module_target_kind_schemas_recorded(root, &mut crate::LoadingInputs::default())
}

fn workspace_module_target_kind_schemas_recorded(
    root: &Path,
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<TargetKindSchema>> {
    let mut schemas = Vec::new();
    for module_file in crate::modules::load_module_files_recorded(root, loading)? {
        let source_context = TargetKindSchemaSource::workspace(root, &module_file.display_path);
        schemas.extend(parse_target_kind_schemas_with_context(
            &module_file.display_path,
            &module_file.source,
            &source_context,
        )?);
    }
    Ok(schemas)
}

pub fn validate_module_source(
    root: &Path,
    path: &str,
    source: &str,
) -> Result<Vec<TargetKindSchema>> {
    parse_target_kind_schemas_with_context(
        path,
        source,
        &TargetKindSchemaSource::workspace(root, path),
    )
}

#[must_use]
pub fn built_in_target_kind_schema(kind: &str) -> Option<TargetKindSchema> {
    built_in_target_kind_schemas()
        .into_iter()
        .find(|schema| schema.kind == kind)
}

impl From<&Target> for GraphTarget {
    fn from(target: &Target) -> Self {
        graph_target_from_schema(target, &built_in_target_kind_schemas())
    }
}

const UNKNOWN_KIND_REPAIR: &str = "check `struo query target-kinds` for the kind's name; a \
kind defined in a .star file is registered when `struo.star` loads it, or lists the file in \
`modules(paths = [...])`";

fn unknown_kind(kind: &str, schemas: &[TargetKindSchema]) -> Diagnostic {
    // Loading keeps only the schemas its targets name, so look in all of them.
    let built_in = built_in_target_kind_schemas();
    let nearest = crate::nearest_name(
        kind,
        schemas
            .iter()
            .chain(&built_in)
            .map(|schema| schema.kind.as_str()),
    );
    let suggestion = nearest.map_or_default(|nearest| format!("; did you mean `{nearest}`?"));
    Diagnostic::new(
        "unknown_target_kind",
        format!("target kind `{kind}` has no target kind schema{suggestion}"),
    )
    .with_repair(nearest.map_or_else(
        || UNKNOWN_KIND_REPAIR.to_owned(),
        |nearest| format!("Change `kind` to `{nearest}`"),
    ))
}

pub(crate) fn graph_target_from_schema(
    target: &Target,
    schemas: &[TargetKindSchema],
) -> GraphTarget {
    let schema = schemas.iter().find(|schema| schema.kind == target.kind);
    let target_id = target.id();
    let mut diagnostics = if schema.is_some() {
        Vec::new()
    } else {
        vec![unknown_kind(&target.kind, schemas).with_target(target_id.as_str())]
    };
    let attrs = graph_attrs(target);
    if let Some(schema) = schema {
        for attr_schema in &schema.attrs {
            if attr_schema.configurable {
                continue;
            }
            if let Some(value) = attrs.get(&attr_schema.name) {
                if crate::analysis::is_configured_value(value) {
                    diagnostics.push(
                        Diagnostic::new(
                            "select_on_non_configurable_attr",
                            format!(
                                "attribute `{}` is not configurable but uses `select()`",
                                attr_schema.name
                            ),
                        )
                        .with_target(target_id.as_str())
                        .with_attribute(attr_schema.name.as_str()),
                    );
                }
            }
        }
    }
    diagnostics.extend(unsupported_source_target(
        &target_id,
        &target.kind,
        &target.dependency_edges,
        schema,
        schemas,
    ));
    let tools = graph_tools_from_parts(&target.kind, &attrs, schema);
    let (verbs, providers) = graph_exports(schema, &attrs);
    GraphTarget {
        deferred: None,
        definition_deps: Arc::default(),
        generated_by: target.generated_by.clone(),
        label: TargetLabel {
            package: target.package.clone(),
            name: target.name.clone(),
            id: target_id,
        },
        kind: target.kind.clone(),
        deps: target.deps.clone(),
        dependency_edges: target.dependency_edges.clone(),
        srcs: target.srcs.clone(),
        visibility: target.visibility.clone(),
        unmet_compatibility: target.unmet_compatibility.clone(),
        exec_properties: target.exec_properties.clone(),
        attrs,
        verbs,
        providers,
        tools,
        diagnostics,
    }
}

fn graph_target_from_owned_schema(target: Target, schemas: &[TargetKindSchema]) -> GraphTarget {
    let Target {
        // Only meaningful while gathering resolver inputs, which has already
        // happened by the time a target becomes a graph target.
        resolver_input_exclude: _,
        generated_by,
        package,
        kind,
        name,
        deps,
        dependency_edges,
        srcs,
        visibility,
        unmet_compatibility,
        exec_properties,
        attrs,
        typed_attrs,
    } = target;
    let schema = schemas.iter().find(|schema| schema.kind == kind);
    let target_id = crate::target_ref::target_id(&package, &name);
    let mut diagnostics = if schema.is_some() {
        Vec::new()
    } else {
        vec![unknown_kind(&kind, schemas).with_target(target_id.as_str())]
    };
    let attrs = graph_attrs_from_parts(attrs, typed_attrs);
    if let Some(schema) = schema {
        for attr_schema in &schema.attrs {
            if attr_schema.configurable {
                continue;
            }
            if let Some(value) = attrs.get(&attr_schema.name) {
                if crate::analysis::is_configured_value(value) {
                    diagnostics.push(
                        Diagnostic::new(
                            "select_on_non_configurable_attr",
                            format!(
                                "attribute `{}` is not configurable but uses `select()`",
                                attr_schema.name
                            ),
                        )
                        .with_target(target_id.as_str())
                        .with_attribute(attr_schema.name.as_str()),
                    );
                }
            }
        }
    }
    diagnostics.extend(unsupported_source_target(
        &target_id,
        &kind,
        &dependency_edges,
        schema,
        schemas,
    ));
    let tools = graph_tools_from_parts(&kind, &attrs, schema);
    let (verbs, providers) = graph_exports(schema, &attrs);
    GraphTarget {
        deferred: None,
        definition_deps: Arc::default(),
        generated_by,
        label: TargetLabel {
            package,
            name,
            id: target_id,
        },
        kind,
        deps,
        dependency_edges,
        srcs,
        visibility,
        unmet_compatibility,
        exec_properties,
        attrs,
        verbs,
        providers,
        tools,
        diagnostics,
    }
}

impl AttrSchema {
    pub(crate) fn enabled(&self, attrs: &BTreeMap<String, AttrValue>) -> bool {
        match attrs.get(&self.name) {
            Some(AttrValue::Bool(value)) => *value,
            Some(AttrValue::String(value)) => self.ty == "string" && !value.is_empty(),
            Some(_) => false,
            None if self.ty == "string" => self.default.as_ref().is_some_and(|v| !v.is_empty()),
            None => self.default.as_deref() == Some("true"),
        }
    }
}

fn graph_exports(
    schema: Option<&TargetKindSchema>,
    attrs: &BTreeMap<String, AttrValue>,
) -> (Vec<Verb>, Vec<String>) {
    let Some(schema) = schema else {
        return Default::default();
    };
    let mut verbs = schema.verbs.clone();
    let mut providers = schema.providers.clone();
    for attr in &schema.attrs {
        if attr.enables_verb.is_none() && attr.enables_provider.is_none() {
            continue;
        }
        if !attr.enabled(attrs) {
            if let Some(name) = &attr.enables_verb {
                verbs.retain(|cap| cap.name != *name);
            }
            if let Some(name) = &attr.enables_provider {
                providers.retain(|provider| provider != name);
            }
        }
    }
    (verbs, providers)
}

/// A target that names targets in `srcs` when its kind declares no `srcs`
/// dependency role, so it cannot receive the files they generate.
fn unsupported_source_target(
    target_id: &str,
    kind: &str,
    dependency_edges: &BTreeMap<String, Vec<String>>,
    schema: Option<&TargetKindSchema>,
    schemas: &[TargetKindSchema],
) -> Option<Diagnostic> {
    let schema = schema?;
    let referenced = dependency_edges.get(crate::SOURCES_ROLE)?;
    if referenced.is_empty()
        || schema
            .deps
            .iter()
            .any(|role| role.name == crate::SOURCES_ROLE)
    {
        return None;
    }
    let listed = referenced
        .iter()
        .map(|id| format!("`{id}`"))
        .collect::<Vec<_>>()
        .join(", ");
    // Graph loading for one command may hold only the kinds it needs, so the
    // built-in kinds are listed too.
    let built_in = built_in_target_kind_schemas();
    let mut kinds = schemas
        .iter()
        .chain(&built_in)
        .filter(|schema| {
            schema
                .deps
                .iter()
                .any(|role| role.name == crate::SOURCES_ROLE)
        })
        .map(|schema| format!("`{}`", schema.kind))
        .collect::<Vec<_>>();
    kinds.sort();
    kinds.dedup();
    let mut diagnostic = Diagnostic::new(
        "unsupported_source_target",
        format!(
            "target `{target_id}` names {listed} in `srcs`, but target kind `{kind}` does not accept targets in `srcs`, so it cannot receive the files they generate"
        ),
    )
    .with_target(target_id)
    .with_attribute(crate::SOURCES_ROLE)
    .with_repair(format!(
        "Remove {listed} from `srcs` and list source files instead"
    ));
    if !kinds.is_empty() {
        diagnostic = diagnostic.with_repair(format!(
            "Target kinds that accept targets in `srcs`: {}",
            kinds.join(", ")
        ));
    }
    Some(diagnostic)
}

fn graph_tools_from_parts(
    kind: &str,
    attrs: &BTreeMap<String, AttrValue>,
    schema: Option<&TargetKindSchema>,
) -> Vec<ToolRequirement> {
    let mut tools = schema.map_or_else(Vec::new, |schema| schema.tools.clone());
    if kind == crate::script_target::SCRIPT_FILE_KIND {
        if let Some(AttrValue::String(runtime)) = attrs.get("runtime") {
            if !runtime.contains('/') && !runtime.contains('\\') {
                tools.push(ToolRequirement {
                    name: runtime.clone(),
                    executables: vec![runtime.clone()],
                    expose: Vec::new(),
                });
            }
        }
    }
    tools
}

fn graph_attrs(target: &Target) -> BTreeMap<String, AttrValue> {
    if !target.typed_attrs.is_empty() {
        return target.typed_attrs.clone();
    }
    target
        .attrs
        .iter()
        .map(|(key, value)| (key.clone(), AttrValue::String(value.clone())))
        .collect()
}

fn graph_attrs_from_parts(
    attrs: BTreeMap<String, String>,
    typed_attrs: BTreeMap<String, AttrValue>,
) -> BTreeMap<String, AttrValue> {
    if !typed_attrs.is_empty() {
        return typed_attrs;
    }
    attrs
        .into_iter()
        .map(|(key, value)| (key, AttrValue::String(value)))
        .collect()
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[cfg(test)]
mod tests;
