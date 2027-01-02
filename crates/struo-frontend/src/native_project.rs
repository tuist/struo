use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use crate::error::{Error, Result};
use crate::target::{AttrValue, Target};
use serde::{Deserialize, Serialize};
use starlark::environment::Module;
use starlark::values::dict::DictRef;
use starlark::values::list::ListRef;

mod discovery;
mod export;
mod invocation;

pub use export::{export_native_projects, ExportedNativeProject, NativeProjectExport};
pub use invocation::{native_invocation, NativeInvocation};

/// Built-in native project seed kinds whose resolver requires this executable.
pub fn built_in_native_project_kinds_requiring_tool(tool: &str) -> Result<BTreeSet<String>> {
    let exports = crate::graph::built_in_prelude_exports();
    let schemas = exports
        .native_projects
        .as_ref()
        .map_err(|message| Error::Eval {
            path: crate::modules::BUILT_IN_MODULE_PATH.to_string(),
            message: message.clone(),
        })?;
    Ok(schemas
        .iter()
        .filter(|schema| {
            schema
                .requires_tools
                .iter()
                .any(|required| required == tool)
        })
        .map(|schema| schema.target_kind.clone())
        .collect())
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct NativeProjectSchema {
    pub(crate) name: String,
    pub(crate) docs: String,
    #[serde(deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) markers: Vec<String>,
    /// File-name patterns, in the marker segment grammar, that the primary
    /// marker never matches, such as companion files that share its prefix.
    #[serde(deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) marker_exclude: Vec<String>,
    #[serde(default)]
    pub(crate) primary_json_pointer: String,
    /// Seed target name. A `*` stands for the text the primary marker's
    /// wildcard matched, so each matching file seeds its own target.
    pub(crate) target_name: String,
    pub(crate) target_kind: String,
    #[serde(deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) inputs: Vec<String>,
    #[serde(deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) exclude: Vec<String>,
    /// Directory names to skip when gathering the project's resolver inputs.
    ///
    /// Separate from `exclude`, which says where not to look for a project at
    /// all. A vendored dependency's directory is excluded from discovery, so it
    /// is not mistaken for a project of its own, while its manifest is still an
    /// input to the project that vendored it. What belongs here is a directory
    /// that cannot hold an input under any reading: a build output tree, a
    /// version control directory.
    #[serde(deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) input_exclude: Vec<String>,
    /// Package-relative globs for files whose contents describe the project's
    /// structure rather than its implementation, such as package manifests and
    /// lockfiles. A graph export copies these and redacts every other file.
    /// Defaults to the markers.
    #[serde(deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) manifests: Vec<String>,
    #[serde(default)]
    pub(crate) export_roots: Vec<String>,
    #[serde(default)]
    pub(crate) export_workspace: bool,
    #[serde(default)]
    pub(crate) export_manifest_filter: Option<String>,
    /// Package-relative globs of the manifests `export_manifest_filter`
    /// rewrites. Empty means every manifest.
    #[serde(default)]
    pub(crate) export_filtered_manifests: Vec<String>,
    pub(crate) on_match: String,
    pub(crate) max_depth: usize,
    #[serde(deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) requires_tools: Vec<String>,
    pub(crate) owns_descendants: bool,
    #[serde(default, deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) owned_descendant_dirs: Vec<String>,
    #[serde(deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) workspace_markers: Vec<String>,
    /// Lets a command run inside a nested project load the enclosing projects
    /// of the same kind on demand, for ecosystems whose nested projects build
    /// against targets their enclosing project owns.
    pub(crate) enclosing_on_demand: bool,
    /// Directories below a match that hold more projects of this kind, as
    /// globs relative to it.
    #[serde(default, deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) members: Vec<String>,
    /// Authored target kinds that already describe the project: one whose
    /// sources cover the primary marker suppresses the discovered seed.
    #[serde(default)]
    pub(crate) claimed_by: Vec<String>,
    #[serde(default, deserialize_with = "crate::loading::bounded_strings")]
    pub(crate) package_claimed_by: Vec<String>,
}

impl NativeProjectSchema {
    /// The seed target name for a match whose primary marker resolved to
    /// `markers[0]`.
    pub(crate) fn seed_target_name(&self, markers: &[String]) -> String {
        if !self.target_name.contains('*') {
            return self.target_name.clone();
        }
        let capture = markers
            .first()
            .and_then(|marker| segment_capture(&self.markers[0], marker))
            .unwrap_or_default();
        self.target_name.replacen('*', capture, 1)
    }
}

/// Match a file or directory name against one marker segment and return the
/// text its wildcard matched. A literal segment matches only itself and
/// captures nothing. A wildcard matches at least one character.
pub(crate) fn segment_capture<'a>(segment: &str, name: &'a str) -> Option<&'a str> {
    let Some((prefix, suffix)) = segment.split_once('*') else {
        return (segment == name).then_some("");
    };
    name.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
        .filter(|capture| !capture.is_empty())
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct NativeProjectMatch {
    pub(crate) native_project: String,
    pub(crate) package: String,
    pub(crate) markers: Vec<String>,
    pub(crate) seed_target: String,
}

pub(crate) fn native_project_schemas_for_workspace_with_target_kinds(
    root: &Path,
    target_kinds: &[crate::graph::TargetKindSchema],
) -> Result<Vec<NativeProjectSchema>> {
    native_project_schemas_for_workspace_with_target_kinds_recorded(
        root,
        target_kinds,
        &mut crate::LoadingInputs::default(),
    )
}

pub(crate) fn native_project_schemas_for_workspace_with_target_kinds_recorded(
    root: &Path,
    target_kinds: &[crate::graph::TargetKindSchema],
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<NativeProjectSchema>> {
    let native_projects = crate::graph::workspace_prelude_exports(root, loading)?
        .native_projects
        .clone()
        .map_err(|message| Error::Eval {
            path: crate::modules::COMBINED_MODULE_PATH.to_string(),
            message,
        })?;
    let target_kinds = target_kinds
        .iter()
        .map(|schema| schema.kind.as_str())
        .collect::<BTreeSet<_>>();
    for native_project in &native_projects {
        if !target_kinds.contains(native_project.target_kind.as_str()) {
            return Err(native_project_error(
                &native_project.name,
                format!(
                    "native project `{}` references unknown target kind `{}`",
                    native_project.name, native_project.target_kind
                ),
            ));
        }
    }
    Ok(native_projects)
}

#[cfg(test)]
fn detect_native_projects(root: &Path) -> Result<Vec<NativeProjectMatch>> {
    let target_kinds = crate::graph::target_kind_schemas_for_workspace(root)?;
    let native_projects =
        native_project_schemas_for_workspace_with_target_kinds(root, &target_kinds)?;
    let boundary = crate::workspace::load_workspace_scan(root)?;
    let (matches, _) =
        discovery::detect_native_projects_with_schemas(root, &native_projects, &boundary)?;
    Ok(matches)
}

pub(crate) fn discover_recorded_membership(
    root: &Path,
    schemas: &[NativeProjectSchema],
    boundary: &crate::workspace::WorkspaceScan,
) -> Result<(Vec<NativeProjectMatch>, usize)> {
    discovery::detect_native_projects_with_schemas(root, schemas, boundary)
}

pub(crate) fn synthesized_workspace_seeds_recorded(
    root: &Path,
    schemas: &[NativeProjectSchema],
    boundary: &crate::workspace::WorkspaceScan,
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<(NativeProjectMatch, Target)>> {
    let schema_by_name = schemas
        .iter()
        .map(|schema| (schema.name.as_str(), schema))
        .collect::<BTreeMap<_, _>>();
    let mut targets = Vec::new();
    let mut ids = BTreeMap::<String, String>::new();
    let (matches, _) = discovery::detect_native_projects_with_schemas(root, schemas, boundary)?;
    loading.record_native_projects(root, boundary, schemas, &matches)?;
    for matched in matches {
        let schema = schema_by_name
            .get(matched.native_project.as_str())
            .ok_or_else(|| Error::Eval {
                path: crate::modules::COMBINED_MODULE_PATH.to_string(),
                message: format!(
                    "native project `{}` disappeared during discovery",
                    matched.native_project
                ),
            })?;
        let target = seed_target(schema, &matched.package, &matched.markers);
        if ids.contains_key(&target.id()) {
            continue;
        }
        ids.insert(target.id(), matched.native_project.clone());
        targets.push((matched, target));
    }
    Ok(targets)
}

/// Build the ephemeral seed for one match. `markers` are the marker paths as
/// they were resolved against the package, so a wildcard marker contributes the
/// concrete file it matched rather than the declared pattern.
fn seed_target(schema: &NativeProjectSchema, package: &str, markers: &[String]) -> Target {
    let resolver_inputs = markers
        .iter()
        .chain(schema.inputs.iter())
        .cloned()
        .map(AttrValue::String)
        .collect();
    Target {
        package: package.to_string(),
        kind: schema.target_kind.clone(),
        name: schema.seed_target_name(markers),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: markers.to_vec(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: BTreeMap::new(),
        attrs: BTreeMap::new(),
        typed_attrs: BTreeMap::from([(
            "resolver_inputs".to_string(),
            AttrValue::List(resolver_inputs),
        )]),
        resolver_input_exclude: schema.input_exclude.clone(),
        generated_by: None,
    }
}

/// Read the native project declarations out of an already-evaluated module.
///
/// Split from evaluation so one evaluation of a prelude source answers both
/// this and the target kind schemas, which is what an invocation asks for.
/// Errors come back as text because the caller knows which path to report them
/// under: the same source reaches here under more than one name.
pub(crate) fn native_project_schemas_from_module(
    module: &Module<'_>,
) -> std::result::Result<Vec<NativeProjectSchema>, String> {
    let exports = crate::modules::exported_native_project_values(module);
    let mut names = BTreeSet::new();
    exports
        .into_iter()
        .map(|export| {
            let dict = DictRef::from_value(export.value).ok_or_else(|| Error::Eval {
                path: crate::modules::COMBINED_MODULE_PATH.to_string(),
                message: format!("native project export `{}` should be a dict", export.name),
            })?;
            let name = optional_string(&dict, "name")?.unwrap_or_else(|| export.name.to_string());
            if name.is_empty() {
                return Err(native_project_error(
                    &name,
                    format!("native project export `{}` has an empty name", export.name),
                ));
            }
            if !names.insert(name.clone()) {
                return Err(native_project_error(
                    &name,
                    format!("native project `{name}` is declared more than once"),
                ));
            }
            let mut schema = native_project_schema(name, &dict)?;
            if let (Some(filter), Some(origin)) = (
                &mut schema.export_manifest_filter,
                module
                    .get(&format!("origin:{}", export.name))
                    .and_then(starlark::values::Value::unpack_str),
            ) {
                *filter = crate::modules::local_callback(origin, filter)
                    .map_err(|error| native_project_error(&schema.name, error.to_string()))?;
            }
            Ok(schema)
        })
        .collect::<Result<Vec<_>>>()
        .map_err(|error| error.to_string())
}

/// Validate one native project export and turn it into its schema.
///
/// The caller has already resolved the export's name, since that is
/// what deduplicates declarations across the prelude.
fn native_project_schema(name: String, dict: &DictRef<'_>) -> Result<NativeProjectSchema> {
    let markers = string_list(dict, "markers")?;
    if markers.is_empty() {
        return Err(native_project_error(
            &name,
            format!("native project `{name}` must declare markers"),
        ));
    }
    let target_kind = required_string(dict, "target_kind")?;
    if target_kind.is_empty() {
        return Err(native_project_error(
            &name,
            format!("native project `{name}` has an empty target kind"),
        ));
    }
    let target_name = optional_string(dict, "target_name")?.unwrap_or_else(|| name.clone());
    crate::target_ref::validate_target_name(&target_name.replacen('*', "x", 1))
        .map_err(|source| native_project_error(&name, source.to_string()))?;
    let inputs = string_list(dict, "inputs")?;
    let exclude = string_list(dict, "exclude")?;
    let input_exclude = string_list(dict, "input_exclude")?;
    let mut manifests = string_list(dict, "manifests")?;
    if manifests.is_empty() {
        manifests.clone_from(&markers);
    }
    let on_match = required_string(dict, "on_match")?;
    if on_match != "stop" && on_match != "descend" && on_match != "all" {
        return Err(native_project_error(
            &name,
            format!("native project `{name}` on_match must be `stop`, `descend`, or `all`"),
        ));
    }
    let max_depth = positive_usize(required_i32(dict, "max_depth")?, &name, "max_depth")?;
    let requires_tools = string_list(dict, "requires_tools")?;
    let owned_descendant_dirs = owned_descendant_dirs(&name, dict)?;
    let workspace_markers = string_list(dict, "workspace_markers")?;
    validate_native_markers(&name, &workspace_markers, &markers)?;
    let primary_json_pointer = optional_string(dict, "primary_json_pointer")?.unwrap_or_default();
    validate_primary_json_pointer(&name, &primary_json_pointer, &markers[0])?;
    let marker_exclude = string_list(dict, "marker_exclude")?;
    validate_marker_exclusions(&name, &marker_exclude)?;
    // Descend matching checks the primary marker against each file name
    // as the walk visits files, so a primary marker with a parent segment
    // can only be matched by the stop-mode directory pass.
    if markers[0].contains('/') && on_match != "stop" && on_match != "all" {
        return Err(native_project_error(
                        &name,
                        format!(
                            "native project `{name}` marker `{}` spans a directory, so it requires on_match = \"stop\" or \"all\"",
                            markers[0]
                        ),
                    ));
    }
    // Descend matching visits one file at a time, so each match has exactly
    // one primary marker to take the name from.
    if target_name.contains('*')
        && (on_match != "descend"
            || markers[0].contains('/')
            || !marker_is_pattern(&markers[0])
            || target_name.matches('*').count() != 1)
    {
        return Err(native_project_error(
            &name,
            format!(
                "native project `{name}` target name `{target_name}` may use one `*` only with a single-segment wildcard primary marker and on_match = \"descend\""
            ),
        ));
    }
    for excluded in exclude.iter().chain(input_exclude.iter()) {
        validate_relative_literal(&name, "excluded directory", excluded)?;
    }
    let members = string_list(dict, "members")?;
    for input in inputs.iter().chain(&manifests).chain(&members) {
        validate_source_pattern(&name, input)?;
    }
    Ok(NativeProjectSchema {
        export_roots: export_roots(&name, dict)?,
        export_workspace: dict
            .get_str("export_workspace")
            .map(|_| required_bool(dict, "export_workspace"))
            .transpose()?
            .unwrap_or_default(),
        export_manifest_filter: optional_string(dict, "export_manifest_filter")?,
        export_filtered_manifests: export_filtered_manifests(&name, dict)?,
        name,
        docs: required_string(dict, "docs")?,
        markers,
        marker_exclude,
        primary_json_pointer,
        target_name,
        target_kind,
        inputs,
        exclude,
        input_exclude,
        manifests,
        on_match,
        max_depth,
        requires_tools,
        owns_descendants: required_bool(dict, "owns_descendants")?,
        owned_descendant_dirs,
        workspace_markers,
        enclosing_on_demand: required_bool(dict, "enclosing_on_demand")?,
        members,
        claimed_by: string_list(dict, "claimed_by")?,
        package_claimed_by: string_list(dict, "package_claimed_by")?,
    })
}

fn validate_native_markers(
    name: &str,
    workspace_markers: &[String],
    markers: &[String],
) -> Result<()> {
    for marker in workspace_markers {
        validate_relative_literal(name, "workspace marker", marker)?;
    }
    for marker in markers {
        validate_marker(name, marker)?;
    }
    Ok(())
}

fn validate_primary_json_pointer(name: &str, pointer: &str, primary_marker: &str) -> Result<()> {
    if !pointer.is_empty() && (!pointer.starts_with('/') || primary_marker.contains('/')) {
        return Err(native_project_error(
            name,
            "primary_json_pointer must start with `/` and requires a single-segment primary marker"
                .to_string(),
        ));
    }
    Ok(())
}

fn validate_marker_exclusions(name: &str, patterns: &[String]) -> Result<()> {
    for pattern in patterns {
        if pattern.contains('/') {
            return Err(native_project_error(
                name,
                format!("native project marker exclusion `{pattern}` must be a file name pattern"),
            ));
        }
        validate_marker(name, pattern)?;
    }
    Ok(())
}

fn export_roots(name: &str, dict: &DictRef<'_>) -> Result<Vec<String>> {
    let roots = string_list(dict, "export_roots")?;
    for root in &roots {
        validate_relative_literal(name, "export root", root)?;
        if root.contains('*') || root.contains('?') || root.contains('[') {
            return Err(native_project_error(
                name,
                "native project export roots must be literal directories",
            ));
        }
    }
    Ok(roots)
}

fn export_filtered_manifests(name: &str, dict: &DictRef<'_>) -> Result<Vec<String>> {
    if dict.get_str("export_filtered_manifests").is_none() {
        return Ok(Vec::new());
    }
    let patterns = string_list(dict, "export_filtered_manifests")?;
    for pattern in &patterns {
        validate_source_pattern(name, pattern)?;
    }
    Ok(patterns)
}

fn owned_descendant_dirs(name: &str, dict: &DictRef<'_>) -> Result<Vec<String>> {
    if dict.get_str("owned_descendant_dirs").is_none() {
        return Ok(Vec::new());
    }
    let dirs = string_list(dict, "owned_descendant_dirs")?;
    for dir in &dirs {
        validate_relative_literal(name, "owned descendant directory", dir)?;
    }
    Ok(dirs)
}

fn validate_relative_literal(native_project: &str, field: &str, value: &str) -> Result<()> {
    let path = Path::new(value);
    if value.is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(native_project_error(
            native_project,
            format!("native project {field} `{value}` must be a normalized relative path"),
        ));
    }
    Ok(())
}

/// Validate one marker, which is a normalized relative path whose segments may
/// each be a literal name or a pattern with one wildcard, such as
/// `*.xcodeproj` or `project.*`. A wildcard segment matches the directory
/// entries that start and end with its literal parts, so a file or bundle
/// whose name varies by repository is still discoverable.
fn validate_marker(native_project: &str, marker: &str) -> Result<()> {
    validate_relative_literal(native_project, "marker", marker)?;
    for segment in marker.split('/') {
        if segment.contains('*') && (segment.len() == 1 || segment.matches('*').count() != 1) {
            return Err(native_project_error(
                native_project,
                format!(
                    "native project marker `{marker}` wildcard segment must hold one `*` and a literal prefix or suffix"
                ),
            ));
        }
    }
    Ok(())
}

/// Whether a marker needs directory expansion before it can be matched.
pub(crate) fn marker_is_pattern(marker: &str) -> bool {
    marker.contains('*')
}

fn validate_source_pattern(native_project: &str, value: &str) -> Result<()> {
    if value.is_empty() || Path::new(value).is_absolute() {
        return Err(native_project_error(
            native_project,
            format!("native project input `{value}` must be a non-empty relative glob"),
        ));
    }
    if Path::new(value).components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(native_project_error(
            native_project,
            format!("native project input `{value}` must stay inside its package"),
        ));
    }
    Ok(())
}

fn optional_string(dict: &DictRef<'_>, field: &str) -> Result<Option<String>> {
    let value = dict
        .get_str(field)
        .ok_or_else(|| native_project_error("", format!("native project is missing `{field}`")))?;
    if value.is_none() {
        return Ok(None);
    }
    value
        .unpack_str()
        .map(|value| Some(value.to_string()))
        .ok_or_else(|| {
            native_project_error(
                "",
                format!("native project `{field}` must be a string or None"),
            )
        })
}

fn required_string(dict: &DictRef<'_>, field: &str) -> Result<String> {
    optional_string(dict, field)?.ok_or_else(|| {
        native_project_error("", format!("native project `{field}` must be a string"))
    })
}

fn required_bool(dict: &DictRef<'_>, field: &str) -> Result<bool> {
    dict.get_str(field)
        .and_then(starlark::values::Value::unpack_bool)
        .ok_or_else(|| {
            native_project_error("", format!("native project `{field}` must be a boolean"))
        })
}

fn string_list(dict: &DictRef<'_>, field: &str) -> Result<Vec<String>> {
    let value = dict
        .get_str(field)
        .ok_or_else(|| native_project_error("", format!("native project is missing `{field}`")))?;
    let list = ListRef::from_value(value).ok_or_else(|| {
        native_project_error(
            "",
            format!("native project `{field}` must be a list of strings"),
        )
    })?;
    list.iter()
        .map(|value| {
            value.unpack_str().map(ToOwned::to_owned).ok_or_else(|| {
                native_project_error(
                    "",
                    format!("native project `{field}` entries must be strings"),
                )
            })
        })
        .collect()
}

fn required_i32(dict: &DictRef<'_>, field: &str) -> Result<i32> {
    dict.get_str(field)
        .and_then(starlark::values::Value::unpack_i32)
        .ok_or_else(|| {
            native_project_error("", format!("native project `{field}` must be an integer"))
        })
}

fn positive_usize(value: i32, name: &str, field: &str) -> Result<usize> {
    usize::try_from(value)
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            native_project_error(
                name,
                format!("native project `{name}` {field} must be positive"),
            )
        })
}

fn native_project_error(path: &str, message: impl Into<String>) -> Error {
    Error::Eval {
        path: path.to_string(),
        message: message.into(),
    }
}

fn display_relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Evaluate a module source and read its native project declarations.
    ///
    /// Production code reaches these through the shared prelude evaluation,
    /// which is keyed by the source text, so there is no path to name here.
    fn native_project_schemas_from_source(
        source: &str,
    ) -> std::result::Result<Vec<NativeProjectSchema>, String> {
        crate::graph::prelude_exports(source)
            .native_projects
            .clone()
    }

    #[test]
    fn parses_and_detects_a_native_project() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("native.project"), "project").unwrap();
        let source = format!(
            "{}\ndemo = native_project(target_kind = \"demo_workspace\", docs = \"Demo\", markers = [\"native.project\"])\n",
            crate::modules::common_module_source()
        );
        let schemas = native_project_schemas_from_source(&source).unwrap();
        assert_eq!(schemas[0].name, "demo");
        assert_eq!(schemas[0].target_kind, "demo_workspace");

        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();
        let (matches, _) =
            discovery::detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary)
                .unwrap();
        assert_eq!(matches.len(), 1);
        assert!(matches[0].package.is_empty());
    }

    #[test]
    fn wildcard_markers_resolve_to_the_files_they_matched() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temporary.path().join("Browser.xcodeproj")).unwrap();
        std::fs::write(
            temporary.path().join("Browser.xcodeproj/project.pbxproj"),
            "// !$*UTF8*$!\n",
        )
        .unwrap();
        let source = format!(
            "{}\ndemo = native_project(target_kind = \"demo_workspace\", docs = \"Demo\", markers = [\"*.xcodeproj/project.pbxproj\"], on_match = \"stop\")\n",
            crate::modules::common_module_source()
        );
        let schemas = native_project_schemas_from_source(&source).unwrap();

        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();
        let (matches, _) =
            discovery::detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary)
                .unwrap();

        assert_eq!(matches.len(), 1);
        assert!(matches[0].package.is_empty());
        // The match and its seed carry the concrete path, not the pattern, so
        // the resolver reads the project that was actually found.
        assert_eq!(
            matches[0].markers,
            vec!["Browser.xcodeproj/project.pbxproj".to_string()]
        );
        let seed = seed_target(&schemas[0], &matches[0].package, &matches[0].markers);
        assert_eq!(seed.srcs, vec!["Browser.xcodeproj/project.pbxproj"]);
    }

    #[test]
    fn wildcard_markers_do_not_match_a_bundle_without_its_manifest() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temporary.path().join("Browser.xcodeproj")).unwrap();
        let source = format!(
            "{}\ndemo = native_project(target_kind = \"demo_workspace\", docs = \"Demo\", markers = [\"*.xcodeproj/project.pbxproj\"], on_match = \"stop\")\n",
            crate::modules::common_module_source()
        );
        let schemas = native_project_schemas_from_source(&source).unwrap();

        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();
        let (matches, _) =
            discovery::detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary)
                .unwrap();

        assert!(matches.is_empty());
    }

    #[test]
    fn a_directory_spanning_marker_requires_stop_matching() {
        let source = format!(
            "{}\ndemo = native_project(target_kind = \"demo_workspace\", docs = \"Demo\", markers = [\"*.xcodeproj/project.pbxproj\"])\n",
            crate::modules::common_module_source()
        );
        let error = native_project_schemas_from_source(&source).unwrap_err();
        assert!(
            error.contains("on_match = \"stop\""),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn a_marker_segment_holds_at_most_one_wildcard() {
        let source = format!(
            "{}\ndemo = native_project(target_kind = \"demo_workspace\", docs = \"Demo\", markers = [\"*.*proj\"], on_match = \"stop\")\n",
            crate::modules::common_module_source()
        );
        let error = native_project_schemas_from_source(&source).unwrap_err();
        assert!(
            error.contains("must hold one `*`"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn a_root_xcode_project_owns_nested_xcode_projects() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(
            temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        )
        .unwrap();
        std::fs::create_dir_all(temporary.path().join("Browser.xcodeproj")).unwrap();
        std::fs::write(
            temporary.path().join("Browser.xcodeproj/project.pbxproj"),
            "// !$*UTF8*$!\n",
        )
        .unwrap();
        std::fs::create_dir_all(temporary.path().join("ios/Nested.xcodeproj")).unwrap();
        std::fs::write(
            temporary
                .path()
                .join("ios/Nested.xcodeproj/project.pbxproj"),
            "// !$*UTF8*$!\n",
        )
        .unwrap();

        let matches = detect_native_projects(temporary.path()).unwrap();

        let xcode = matches
            .iter()
            .filter(|matched| matched.native_project == "xcode")
            .collect::<Vec<_>>();
        assert_eq!(xcode.len(), 1);
        assert_eq!(xcode[0].package, "");
        assert_eq!(
            xcode[0].markers,
            vec!["Browser.xcodeproj/project.pbxproj".to_string()]
        );
    }

    #[test]
    fn a_root_xcode_workspace_owns_projects_in_subdirectories() {
        let temporary = tempfile::tempdir().unwrap();
        for file in [
            "App.xcworkspace/contents.xcworkspacedata",
            "Apps/App.xcodeproj/project.pbxproj",
            "Apps/App.xcodeproj/project.xcworkspace/contents.xcworkspacedata",
            "Tools/Demo/Demo.xcodeproj/project.pbxproj",
            "Standalone/Tool.xcodeproj/project.pbxproj",
            "Standalone/Tool.xcodeproj/project.xcworkspace/contents.xcworkspacedata",
        ] {
            let path = temporary.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }

        let seeds = |root: &Path| {
            detect_native_projects(root)
                .unwrap()
                .into_iter()
                .filter(|matched| matched.seed_target == "xcode")
                .map(|matched| matched.package)
                .collect::<BTreeSet<_>>()
        };

        assert_eq!(seeds(temporary.path()), BTreeSet::from([String::new()]));
        assert_eq!(
            seeds(&temporary.path().join("Standalone")),
            BTreeSet::from([String::new()])
        );
    }

    #[test]
    fn built_in_native_projects_detect_swift_packages_without_execution() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(
            temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        )
        .unwrap();
        std::fs::write(temporary.path().join("Package.swift"), "not Swift").unwrap();
        std::fs::create_dir_all(temporary.path().join("Examples/Nested")).unwrap();
        std::fs::write(
            temporary.path().join("Examples/Nested/Package.swift"),
            "not Swift",
        )
        .unwrap();
        std::fs::create_dir_all(temporary.path().join(".build/checkouts/Dependency")).unwrap();
        std::fs::write(
            temporary
                .path()
                .join(".build/checkouts/Dependency/Package.swift"),
            "not Swift",
        )
        .unwrap();

        let matches = detect_native_projects(temporary.path()).unwrap();

        assert!(matches.iter().any(|matched| {
            matched.native_project == "swift_package" && matched.package.is_empty()
        }));
        assert!(!matches.iter().any(|matched| {
            matched.native_project == "swift_package" && matched.package == "Examples/Nested"
        }));
        assert!(!matches.iter().any(|matched| {
            matched.native_project == "swift_package"
                && matched.package == ".build/checkouts/Dependency"
        }));
    }

    #[test]
    fn built_in_native_projects_detect_native_markers_without_execution() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(
            temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        )
        .unwrap();
        std::fs::write(temporary.path().join("mix.exs"), "raise \"not executed\"\n").unwrap();
        std::fs::create_dir_all(temporary.path().join("rust")).unwrap();
        std::fs::write(
            temporary.path().join("rust/Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(temporary.path().join("rust/member")).unwrap();
        std::fs::write(
            temporary.path().join("rust/member/Cargo.toml"),
            "[package]\nname = \"member\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let matches = detect_native_projects(temporary.path()).unwrap();

        assert!(matches
            .iter()
            .any(|matched| matched.native_project == "mix" && matched.package.is_empty()));
        assert!(matches
            .iter()
            .any(|matched| matched.native_project == "cargo" && matched.package == "rust"));
        assert!(!matches
            .iter()
            .any(|matched| matched.native_project == "cargo" && matched.package == "rust/member"));
    }

    #[test]
    fn built_in_native_projects_detect_nx_workspaces_and_skip_node_modules() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(
            temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        )
        .unwrap();
        std::fs::write(temporary.path().join("nx.json"), "{}\n").unwrap();
        std::fs::write(
            temporary.path().join("package.json"),
            "{\"name\":\"demo\"}\n",
        )
        .unwrap();
        std::fs::create_dir_all(temporary.path().join("node_modules/@nx/js")).unwrap();
        // A vendored dependency ships its own nx.json under node_modules.
        // The nx integration must not treat that as a second workspace.
        std::fs::write(temporary.path().join("node_modules/@nx/js/nx.json"), "{}\n").unwrap();

        let matches = detect_native_projects(temporary.path()).unwrap();

        let nx: Vec<_> = matches
            .iter()
            .filter(|matched| matched.native_project == "nx")
            .collect();
        assert_eq!(nx.len(), 1);
        assert!(nx[0].package.is_empty());
        assert_eq!(nx[0].markers, vec!["nx.json".to_string()]);
    }

    #[test]
    fn built_in_native_projects_detect_turborepo_roots_once() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(
            temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        )
        .unwrap();
        std::fs::write(temporary.path().join("turbo.json"), "{}\n").unwrap();
        std::fs::write(temporary.path().join("package.json"), "{}\n").unwrap();
        // Package configurations extend the root and are not workspaces.
        std::fs::create_dir_all(temporary.path().join("apps/web")).unwrap();
        std::fs::write(
            temporary.path().join("apps/web/turbo.json"),
            "{\"extends\":[\"//\"]}\n",
        )
        .unwrap();
        std::fs::create_dir_all(temporary.path().join("node_modules/turbo")).unwrap();
        std::fs::write(
            temporary.path().join("node_modules/turbo/turbo.json"),
            "{}\n",
        )
        .unwrap();

        let matches = detect_native_projects(temporary.path()).unwrap();

        let turbo: Vec<_> = matches
            .iter()
            .filter(|matched| matched.native_project == "turbo")
            .collect();
        assert_eq!(turbo.len(), 1, "{matches:?}");
        assert!(turbo[0].package.is_empty());
        assert_eq!(turbo[0].markers, vec!["turbo.json".to_string()]);
    }

    #[test]
    fn built_in_native_projects_ignore_generated_dependency_trees() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(
            temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        )
        .unwrap();
        std::fs::write(temporary.path().join("mix.exs"), "raise \"not executed\"\n").unwrap();
        std::fs::create_dir_all(temporary.path().join("deps/native")).unwrap();
        std::fs::write(
            temporary.path().join("deps/native/Cargo.toml"),
            "[package]\nname = \"native\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(temporary.path().join("target/tool")).unwrap();
        std::fs::write(
            temporary.path().join("target/tool/mix.exs"),
            "raise \"not executed\"\n",
        )
        .unwrap();

        let matches = detect_native_projects(temporary.path()).unwrap();

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].native_project, "mix");
        assert!(matches[0].package.is_empty());
    }
}
