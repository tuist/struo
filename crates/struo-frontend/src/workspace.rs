//! Disk-side loaders for single manifests and recursive workspace scans.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use glob::Pattern;
use walkdir::WalkDir;

use crate::cache_provider::{CacheProviderConfig, InfrastructureConfig};
use crate::error::{Error, Result};
use crate::manifest::{
    load_infrastructure_toml_str, load_local_cache_max_size_toml_str, load_toml_with,
    load_toml_with_configuration, load_workspace_toml_str, BuildConfiguration,
};
use crate::target::Target;
use crate::STARLARK_BUILD_FILE_NAME;

/// Load a single manifest from disk and return its targets.
pub fn load_file(path: &Path) -> Result<Vec<Target>> {
    let display = path.display().to_string();
    let src = std::fs::read_to_string(path).map_err(|source| Error::Read {
        path: display.clone(),
        source,
    })?;
    let workspace_root = path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    load_toml_with(&display, &src, &workspace_root, "")
}

/// Load every target the root `struo.star` declares and every native project
/// it finds.
pub fn load_workspace(root: &Path) -> Result<Vec<Target>> {
    let mut loading = crate::LoadingInputs::default();
    let configuration = crate::manifest::load_workspace_configuration_recorded(root, &mut loading)?;
    load_workspace_with_configuration_recorded(root, &configuration, &mut loading)
}

/// Load the workspace using an explicit configuration rather than the
/// one declared in `struo.star`. Invocation-time overrides flow through
/// here so dependency selection and Starlark analysis observe the same
/// configuration that scopes target identity.
pub fn load_workspace_with_configuration(
    root: &Path,
    configuration: &BuildConfiguration,
) -> Result<Vec<Target>> {
    load_workspace_with_configuration_recorded(
        root,
        configuration,
        &mut crate::LoadingInputs::default(),
    )
}

pub fn load_workspace_with_configuration_recorded(
    root: &Path,
    configuration: &BuildConfiguration,
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<Target>> {
    Ok(load_workspace_with_native_seeds(root, configuration, loading)?.0)
}

/// Load workspace targets and the IDs admitted by native discovery, recording
/// the inputs that establish both the targets and their ownership.
pub fn load_workspace_with_native_seeds(
    root: &Path,
    configuration: &BuildConfiguration,
    loading: &mut crate::LoadingInputs,
) -> Result<(Vec<Target>, BTreeSet<String>)> {
    let scan = load_workspace_scan_recorded(root, loading)?;
    let mut all = declared_targets(root, configuration, loading)?;
    let target_kind_schemas =
        crate::graph::target_kind_schemas_for_workspace_recorded(root, loading)?;
    let resolver_kinds = target_kind_schemas
        .iter()
        .filter(|schema| schema.expands_graph())
        .map(|schema| schema.kind.clone())
        .collect::<BTreeSet<_>>();
    let pinned_tool_kinds = target_kind_schemas
        .iter()
        .filter(|schema| {
            schema.lock_per_target
                && schema
                    .providers
                    .iter()
                    .any(|name| name == "struo_executable")
        })
        .map(|schema| schema.kind.as_str())
        .collect::<BTreeSet<_>>();
    let native_project_schemas =
        crate::native_project::native_project_schemas_for_workspace_with_target_kinds_recorded(
            root,
            &target_kind_schemas,
            loading,
        )?;
    let seeds = crate::native_project::synthesized_workspace_seeds_recorded(
        root,
        &native_project_schemas,
        &scan,
        loading,
    )?;
    let mut candidates = Vec::new();
    for (matched, target) in seeds {
        let schema = native_project_schemas
            .iter()
            .find(|schema| schema.name == matched.native_project)
            .unwrap();
        let marker_path = if matched.package.is_empty() {
            matched.markers[0].clone()
        } else {
            format!("{}/{}", matched.package, matched.markers[0])
        };
        if !all.iter().any(|explicit| {
            (explicit.package == target.package
                && (explicit.kind == target.kind
                    || (explicit.name == target.name
                        && !pinned_tool_kinds.contains(explicit.kind.as_str()))
                    || schema.package_claimed_by.contains(&explicit.kind)))
                || ((resolver_kinds.contains(&explicit.kind)
                    || schema.claimed_by.contains(&explicit.kind))
                    && target_covers_path(explicit, &marker_path))
        }) {
            candidates.push((target, schema, marker_path));
        }
    }
    let authored = all.len();
    let mut native_seeds = BTreeSet::new();
    for package in candidates.chunk_by(|left, right| left.0.package == right.0.package) {
        let local = package
            .iter()
            .filter(|(_, schema, marker)| {
                !all[authored..].iter().any(|owner| {
                    (resolver_kinds.contains(&owner.kind)
                        || schema.claimed_by.contains(&owner.kind))
                        && target_covers_path(owner, marker)
                })
            })
            .collect::<Vec<_>>();
        let selected = select_native_package_seeds(&local, &resolver_kinds)?;
        for id in selected {
            let (target, _, marker) = local[id];
            if let Some(tool) = all[..authored].iter().find(|tool| tool.id() == target.id()) {
                return Err(tool_hides_project(tool, marker));
            }
            native_seeds.insert(target.id());
            all.push(target.clone());
        }
    }
    crate::target_references::link_target_references(
        root,
        &mut all,
        &target_kind_schemas,
        loading,
    )?;
    loading.validate_current()?;
    Ok((all, native_seeds))
}

fn tool_hides_project(tool: &Target, marker: &str) -> Error {
    let (id, name) = (tool.id(), &tool.name);
    let mut diagnostic = crate::Diagnostic::new(
        "tool_hides_project",
        format!("the {} `{id}` has the same name as the project Struo found from `{marker}`, and would hide its targets", tool.kind),
    )
    .with_target(id)
    .with_attribute("name");
    diagnostic.repairs = vec![
        format!("Rename the tool, for example to `{name}-tool`, wherever `{STARLARK_BUILD_FILE_NAME}` uses it. If its program is still called `{name}`, set `executables = [\"{name}\"]`. Then run `struo lock`."),
        format!("If you don't want the project's targets, add `exclude = [\"{marker}\"]` to `workspace(...)`."),
    ];
    Error::Analysis {
        source: Box::new(crate::analysis::AnalysisFailure { diagnostic }),
    }
}

/// Targets written in workspace manifests, before native discovery or any
/// resolver runs.
pub fn load_declared_targets(root: &Path) -> Result<Vec<Target>> {
    let mut loading = crate::LoadingInputs::default();
    let configuration = crate::manifest::load_workspace_configuration_recorded(root, &mut loading)?;
    declared_targets(root, &configuration, &mut loading)
}

/// Targets a program declares instead of a `struo.star`, converted exactly as
/// the file's would be so both produce the same cache keys.
///
/// Each declaration holds the target's `kind` and the arguments its call takes
/// in `struo.star`. The part of `name` before its last `/` is the directory
/// that owns the target, which `directory()` names in the file.
pub fn targets_from_declarations(
    root: &Path,
    configuration: &BuildConfiguration,
    declarations: Vec<serde_json::Map<String, serde_json::Value>>,
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<Target>> {
    let schemas = crate::graph::target_kind_schemas_for_workspace_recorded(root, loading)?;
    let mut seen = BTreeSet::new();
    let mut packages = BTreeMap::<String, Vec<toml::Value>>::new();
    for declaration in declarations {
        let (package, target) = declared_table(declaration, &schemas)?;
        let id = crate::target_id(&package, target["name"].as_str().unwrap_or_default());
        if !seen.insert(id.clone()) {
            return Err(declaration_error(
                "duplicate_target",
                format!("target `{id}` is declared more than once"),
                Some(id),
                "Rename or remove one duplicate target declaration",
            ));
        }
        packages
            .entry(package)
            .or_default()
            .push(toml::Value::Table(target));
    }
    let mut targets = Vec::new();
    for (package, declared) in packages {
        let document =
            toml::Table::from_iter([("target".to_owned(), toml::Value::Array(declared))]);
        targets.extend(load_toml_with_configuration(
            "graph",
            &document.to_string(),
            root,
            &package,
            configuration,
        )?);
    }
    crate::target_references::link_target_references(root, &mut targets, &schemas, loading)?;
    loading.validate_current()?;
    Ok(targets)
}

/// The directory and the manifest table of one declaration.
fn declared_table(
    mut declaration: serde_json::Map<String, serde_json::Value>,
    schemas: &[crate::TargetKindSchema],
) -> Result<(String, toml::Table)> {
    let mut text = |key: &str| match declaration.remove(key) {
        Some(serde_json::Value::String(text)) if !text.is_empty() => Ok(text),
        _ => Err(declaration_error(
            "invalid_target",
            format!("a target needs a `{key}`"),
            None,
            "Give every target a `kind` and a `name`",
        )),
    };
    let id = text("name")?;
    let kind = text("kind")?;
    let (package, name) = id.rsplit_once('/').unwrap_or(("", &id));
    if !package.is_empty()
        && package
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || part.contains(['\\', ':']))
    {
        return Err(declaration_error(
            "invalid_target",
            format!("target name `{id}` must be a path below the graph's root"),
            Some(id.clone()),
            "Use a name such as `app` or `services/app`",
        ));
    }
    if !schemas.iter().any(|schema| schema.kind == kind) {
        let mut nearby = schemas
            .iter()
            .map(|schema| schema.kind.as_str())
            .filter(|known| known.contains(&kind) || kind.contains(known))
            .collect::<Vec<_>>();
        nearby.truncate(5);
        let repair = if nearby.is_empty() {
            "List the available kinds with `struo query target-kinds`".to_owned()
        } else {
            format!("Use one of `{}`", nearby.join("`, `"))
        };
        return Err(declaration_error(
            "unknown_target_kind",
            format!("target `{id}` has the unknown kind `{kind}`"),
            Some(id.clone()),
            &repair,
        ));
    }
    declaration.insert("name".into(), name.into());
    let table = crate::starlark_manifest::json_to_toml(declaration.into())
        .and_then(|fields| crate::starlark_manifest::target_table(&kind, fields))
        .map_err(|error| {
            declaration_error(
                "invalid_target",
                format!("target `{id}`: {error}"),
                Some(id.clone()),
                "Pass the arguments the kind takes in `struo.star`",
            )
        })?;
    Ok((package.to_owned(), table))
}

fn declaration_error(code: &str, message: String, target: Option<String>, repair: &str) -> Error {
    let mut diagnostic = crate::Diagnostic::new(code, message).with_repair(repair);
    diagnostic.target = target;
    Error::Analysis {
        source: Box::new(crate::analysis::AnalysisFailure { diagnostic }),
    }
}

fn declared_targets(
    root: &Path,
    configuration: &BuildConfiguration,
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<Target>> {
    let mut all = Vec::new();
    for (package, source) in
        crate::starlark_manifest::read_manifests(root, loading)?.unwrap_or_default()
    {
        all.extend(load_toml_with_configuration(
            STARLARK_BUILD_FILE_NAME,
            &source,
            root,
            &package,
            configuration,
        )?);
    }
    Ok(all)
}

fn select_native_package_seeds(
    candidates: &[&(Target, &crate::native_project::NativeProjectSchema, String)],
    resolver_kinds: &BTreeSet<String>,
) -> Result<BTreeSet<usize>> {
    let claims = |owner_id: usize, id: usize| {
        let (_, schema, marker) = candidates[id];
        let (owner, _, _) = candidates[owner_id];
        owner_id != id
            && (schema.claimed_by.contains(&owner.kind)
                || (owner_id < id && resolver_kinds.contains(&owner.kind)))
            && target_covers_path(owner, marker)
    };
    let mut selected = BTreeSet::new();
    let mut pending = (0..candidates.len()).collect::<BTreeSet<_>>();
    for (id, (_, schema, _)) in candidates.iter().enumerate() {
        if selected.iter().any(|&owner| claims(owner, id)) {
            pending.remove(&id);
            continue;
        }
        if pending.range(..id).any(|&owner| claims(owner, id))
            || (!schema.claimed_by.is_empty()
                && pending.range(id + 1..).any(|&owner| claims(owner, id)))
        {
            continue;
        }
        pending.remove(&id);
        selected.insert(id);
    }
    if pending.is_empty() {
        return Ok(selected);
    }

    pending.retain(|&id| !selected.iter().any(|&owner| claims(owner, id)));
    let mut incoming = vec![0; candidates.len()];
    let mut ready = BTreeSet::new();
    for &id in &pending {
        incoming[id] = pending.iter().filter(|&&owner| claims(owner, id)).count();
        if incoming[id] == 0 {
            ready.insert(id);
        }
    }
    while let Some(owner) = ready.pop_first() {
        pending.remove(&owner);
        selected.insert(owner);
        let suppressed = pending
            .iter()
            .copied()
            .filter(|&id| claims(owner, id))
            .collect::<Vec<_>>();
        for id in suppressed {
            pending.remove(&id);
            ready.remove(&id);
            for &dependent in &pending {
                if claims(id, dependent) {
                    incoming[dependent] -= 1;
                    if incoming[dependent] == 0 {
                        ready.insert(dependent);
                    }
                }
            }
        }
    }
    if let Some(&id) = pending.first() {
        return Err(Error::Eval {
            path: candidates[id].2.clone(),
            message: "cyclic native project ownership; remove a conflicting claimed_by declaration"
                .to_owned(),
        });
    }
    Ok(selected)
}

fn target_covers_path(target: &Target, path: &str) -> bool {
    let relative = if target.package.is_empty() {
        path
    } else {
        let prefix = format!("{}/", target.package);
        let Some(relative) = path.strip_prefix(&prefix) else {
            return false;
        };
        relative
    };
    let matches = |pattern: &str| {
        Pattern::new(pattern.trim_start_matches("./")).is_ok_and(|pattern| {
            pattern.matches_with(
                relative,
                glob::MatchOptions {
                    case_sensitive: true,
                    require_literal_separator: true,
                    require_literal_leading_dot: false,
                },
            )
        })
    };
    if crate::resolution::resolver_exclude_patterns(target)
        .iter()
        .any(|pattern| matches(pattern))
    {
        return false;
    }
    let source_excludes = target_attribute_patterns(target, "exclude_srcs");
    let source_matches = target.srcs.iter().any(|pattern| matches(pattern))
        && !source_excludes.iter().any(|pattern| matches(pattern));
    source_matches
        || target_attribute_patterns(target, "resolver_inputs")
            .iter()
            .any(|pattern| matches(pattern))
}

fn target_attribute_patterns(target: &Target, attribute: &str) -> Vec<String> {
    let Some(crate::AttrValue::List(values)) = target.typed_attrs.get(attribute) else {
        return Vec::new();
    };
    values
        .iter()
        .filter_map(crate::AttrValue::as_str)
        .map(ToOwned::to_owned)
        .collect()
}

/// Where a workspace looks for native projects, such as a `Cargo.toml`.
#[derive(Debug)]
pub(crate) struct WorkspaceScan {
    projects: Vec<Pattern>,
    exclude: Vec<Pattern>,
}

impl Default for WorkspaceScan {
    fn default() -> Self {
        Self::from_patterns(&[ROOT_PROJECT.to_owned()], &[]).expect("a literal pattern")
    }
}

/// The `projects` entry that names the workspace root itself.
const ROOT_PROJECT: &str = ".";

impl WorkspaceScan {
    /// Every directory below the root, for a caller that has to look.
    pub(crate) fn everywhere() -> Self {
        Self::from_patterns(&["**".to_owned()], &[]).expect("a valid pattern")
    }

    pub(crate) fn patterns(&self) -> (Vec<String>, Vec<String>) {
        let strings = |patterns: &[Pattern]| {
            patterns
                .iter()
                .map(|pattern| pattern.as_str().to_string())
                .collect()
        };
        (strings(&self.projects), strings(&self.exclude))
    }

    pub(crate) fn from_patterns(projects: &[String], exclude: &[String]) -> Result<Self> {
        for project in projects {
            let plain = project == ROOT_PROJECT
                || (!project.is_empty()
                    && Path::new(project)
                        .components()
                        .all(|component| matches!(component, Component::Normal(_))));
            if !plain {
                return Err(Error::Eval {
                    path: STARLARK_BUILD_FILE_NAME.to_owned(),
                    message: format!("`workspace(projects = ...)` takes directories relative to the workspace root, such as \"apps/ios\", or \".\" for the root itself; got `{project}`"),
                });
            }
        }
        Ok(Self {
            projects: compile_patterns("workspace.projects", projects)?,
            exclude: compile_patterns("workspace.exclude", exclude)?,
        })
    }

    /// The same exclusions, looking in `projects` instead.
    pub(crate) fn with_projects(&self, projects: &[String]) -> Result<Self> {
        Ok(Self {
            exclude: self.exclude.clone(),
            ..Self::from_patterns(projects, &[])?
        })
    }

    fn excludes(&self, path: &str) -> bool {
        Path::new(path)
            .ancestors()
            .filter_map(Path::to_str)
            .any(|ancestor| self.exclude.iter().any(|pattern| pattern.matches(ancestor)))
    }

    pub(crate) fn includes_native_project(&self, marker_path: &str) -> bool {
        !self.excludes(marker_path)
    }

    /// The directories to look for native projects in, workspace-relative and
    /// parents first. Only a `projects` pattern with a wildcard lists
    /// directories, starting at the part before the wildcard; `skip` names
    /// the ones it does not enter.
    pub(crate) fn project_directories(
        &self,
        root: &Path,
        skip: &dyn Fn(&str) -> bool,
    ) -> Result<BTreeSet<String>> {
        let mut directories = BTreeSet::new();
        for pattern in &self.projects {
            let text = pattern.as_str().trim_end_matches('/');
            if text == ROOT_PROJECT {
                directories.insert(String::new());
                continue;
            }
            let literal = text
                .split('/')
                .take_while(|part| !has_glob_syntax(part))
                .collect::<Vec<_>>();
            if literal.len() == text.split('/').count() {
                if root.join(text).is_dir() && !self.excludes(text) {
                    directories.insert(text.to_owned());
                }
                continue;
            }
            let start = root.join(literal.join("/"));
            if !start.is_dir() {
                continue;
            }
            let mut walker = WalkDir::new(&start).follow_links(false);
            if !text.split('/').any(|part| part == "**") {
                walker = walker.max_depth(text.split('/').count() - literal.len());
            }
            let relative = |path: &Path| {
                path.strip_prefix(root)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/")
            };
            let entries = walker.into_iter().filter_entry(|entry| {
                entry.depth() == 0
                    || (entry.file_type().is_dir()
                        && entry
                            .file_name()
                            .to_str()
                            .is_some_and(|name| !name.starts_with('.') && !skip(name))
                        && !self.excludes(&relative(entry.path())))
            });
            for entry in entries {
                let entry = entry.map_err(|source| Error::Walk {
                    root: root.display().to_string(),
                    source,
                })?;
                let path = relative(entry.path());
                if entry.file_type().is_dir()
                    && (text == "**"
                        || pattern.matches_with(
                            &path,
                            glob::MatchOptions {
                                require_literal_separator: true,
                                ..glob::MatchOptions::default()
                            },
                        ))
                {
                    directories.insert(path);
                }
            }
        }
        Ok(directories)
    }
}

pub(crate) fn load_workspace_scan(root: &Path) -> Result<WorkspaceScan> {
    load_workspace_scan_recorded(root, &mut crate::LoadingInputs::default())
}

pub(crate) fn load_workspace_scan_recorded(
    root: &Path,
    loading: &mut crate::LoadingInputs,
) -> Result<WorkspaceScan> {
    let Some(src) = crate::starlark_manifest::read_root(root, loading)? else {
        return Ok(WorkspaceScan::default());
    };
    let raw = load_workspace_toml_str(STARLARK_BUILD_FILE_NAME, &src)?;
    if raw.include.is_some() {
        return Err(Error::Eval {
            path: STARLARK_BUILD_FILE_NAME.to_owned(),
            message: "`workspace(include = ...)` has nothing to include, because this file declares every target; remove it, and name directories with a native project, such as a Cargo.toml, in `workspace(projects = [...])`".to_owned(),
        });
    }
    let projects = raw
        .projects
        .unwrap_or_else(|| vec![ROOT_PROJECT.to_owned()]);
    WorkspaceScan::from_patterns(&projects, &raw.exclude)
}

fn has_glob_syntax(value: &str) -> bool {
    value.bytes().any(|byte| matches!(byte, b'*' | b'?' | b'['))
}

fn compile_patterns(field: &str, values: &[String]) -> Result<Vec<Pattern>> {
    values
        .iter()
        .map(|value| {
            Pattern::new(value).map_err(|source| Error::Eval {
                path: STARLARK_BUILD_FILE_NAME.to_owned(),
                message: format!("invalid `{field}` glob `{value}`: {source}"),
            })
        })
        .collect()
}

/// Load the workspace-level cache provider config from the root
/// `struo.star`.
pub fn load_cache_provider_override(root: &Path) -> Result<Option<CacheProviderConfig>> {
    Ok(load_infrastructure_config(root)?.cache.clone())
}

/// Load the workspace-level infrastructure config from the root
/// `struo.star`, borrowing the command's immutable snapshot when scoped.
pub fn load_infrastructure_config(root: &Path) -> Result<Arc<InfrastructureConfig>> {
    match crate::infrastructure_snapshot::current(root) {
        Some(config) => Ok(config),
        None => read_infrastructure_config(root).map(Arc::new),
    }
}

pub(crate) fn read_infrastructure_config(root: &Path) -> Result<InfrastructureConfig> {
    match crate::starlark_manifest::read_root_unrecorded(root)? {
        Some(src) => load_infrastructure_toml_str(STARLARK_BUILD_FILE_NAME, &src),
        None => Ok(InfrastructureConfig::default()),
    }
}

/// The root manifest's `secret_provider(...)` entries. A missing
/// manifest declares none.
pub fn load_secret_providers(root: &Path) -> Result<crate::SecretProviders> {
    match crate::starlark_manifest::read_root_unrecorded(root)? {
        Some(src) => crate::load_secret_providers_toml_str(STARLARK_BUILD_FILE_NAME, &src),
        None => Ok(crate::SecretProviders::default()),
    }
}

/// The variable `[secret_fingerprints] key_env` in the root manifest names,
/// if it names one.
pub fn load_secret_fingerprint_key_env(root: &Path) -> Result<Option<String>> {
    match crate::starlark_manifest::read_root_unrecorded(root)? {
        Some(src) => {
            crate::load_secret_fingerprint_key_env_toml_str(STARLARK_BUILD_FILE_NAME, &src)
        }
        None => Ok(None),
    }
}

/// `local_cache(max_size = ...)` from the root `struo.star` in bytes, or `None`
/// when the file or setting is absent.
pub fn load_local_cache_max_size(root: &Path) -> Result<Option<u64>> {
    match crate::starlark_manifest::read_root_unrecorded(root)? {
        Some(src) => load_local_cache_max_size_toml_str(STARLARK_BUILD_FILE_NAME, &src),
        None => Ok(None),
    }
}

/// Load the workspace-level cache provider config from the root
/// `struo.star`. Missing files or missing config default to the local
/// on-disk provider.
pub fn load_cache_provider(root: &Path) -> Result<CacheProviderConfig> {
    Ok(load_cache_provider_override(root)?.unwrap_or(CacheProviderConfig::Local))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn literal_directory_exclusions_prune_manifests_and_native_projects() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.star"),
            "workspace(projects = [\"**\"], exclude = [\"Demos\"])\n",
        );
        write(
            &tmp.path().join("Demos/struo.star"),
            "only the root file is read",
        );
        write(&tmp.path().join("Demos/nested/mix.exs"), "native");
        write(&tmp.path().join("DemosOther/mix.exs"), "native");

        let targets = load_workspace(tmp.path()).unwrap();

        assert_eq!(
            targets.iter().map(Target::id).collect::<Vec<_>>(),
            ["DemosOther/mix"]
        );
    }

    #[test]
    fn native_project_supplies_a_seed_when_no_targets_are_declared() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("mix.exs"),
            "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
        );

        let targets = load_workspace(tmp.path()).unwrap();

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id(), "mix");
        assert_eq!(targets[0].kind, "mix_workspace");
    }

    #[test]
    fn an_explicit_target_shadows_a_discovered_seed_that_has_the_same_id() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.star"),
            r#"filegroup(
    name = "mix",
)
"#,
        );
        write(
            &tmp.path().join("mix.exs"),
            "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
        );

        let targets = load_workspace(tmp.path()).unwrap();

        assert_eq!(targets.len(), 1, "{targets:?}");
        assert_eq!(targets[0].id(), "mix");
        assert_eq!(targets[0].kind, "filegroup");
    }

    #[test]
    fn a_pinned_tool_cannot_hide_a_discovered_project() {
        let tool = "github_release(name = \"mix\", repository = \"acme/mix\")\n";
        let load = |manifest: &str| {
            let tmp = tempfile::tempdir().unwrap();
            write(&tmp.path().join("struo.star"), manifest);
            for package in ["", "apps/api"] {
                write(
                    &tmp.path().join(package).join("mix.exs"),
                    "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
                );
            }
            load_workspace(tmp.path()).map(|targets| {
                targets
                    .iter()
                    .map(|target| (target.id(), target.kind.clone()))
                    .collect::<BTreeSet<_>>()
            })
        };
        let kinds = |expected: &[(&str, &str)]| {
            expected
                .iter()
                .map(|(id, kind)| ((*id).to_owned(), (*kind).to_owned()))
                .collect::<BTreeSet<_>>()
        };

        let Error::Analysis { source } = load(tool).unwrap_err() else {
            panic!("expected a diagnostic");
        };
        assert_eq!(source.diagnostic.code, "tool_hides_project");
        assert_eq!(source.diagnostic.target.as_deref(), Some("mix"));
        assert!(source.diagnostic.message.contains("`mix.exs`"));

        let nested = load(&format!(
            "workspace(projects = [\"apps/*\"])\ndirectory(\"apps/api\", lambda: {tool})"
        ));
        assert!(nested
            .unwrap_err()
            .to_string()
            .contains("`apps/api/mix.exs`"));

        assert_eq!(
            load(&format!("workspace(exclude = [\"mix.exs\"])\n{tool}")).unwrap(),
            kinds(&[("mix", "github_release")])
        );
        assert_eq!(
            load(&format!(
                "{tool}mix_workspace(name = \"app\", srcs = [\"mix.exs\", \"apps/*/mix.exs\"])\n"
            ))
            .unwrap(),
            kinds(&[("app", "mix_workspace"), ("mix", "github_release")])
        );
        assert_eq!(
            load(&format!("workspace(projects = [\"apps/*\"])\n{tool}")).unwrap(),
            kinds(&[("apps/api/mix", "mix_workspace"), ("mix", "github_release")])
        );
    }

    #[test]
    fn configuration_only_manifest_still_allows_native_project_discovery() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.star"),
            r#"use_infrastructure(
    cache = {"provider": "local"},
)
"#,
        );
        write(
            &tmp.path().join("mix.exs"),
            "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
        );

        let targets = load_workspace(tmp.path()).unwrap();

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id(), "mix");
    }

    #[test]
    fn workspace_scan_can_exclude_a_native_project_marker() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.star"),
            r#"workspace(
    exclude = ["mix.exs"],
)

filegroup(
    name = "lint",
)
"#,
        );
        write(
            &tmp.path().join("mix.exs"),
            "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
        );

        let targets = load_workspace(tmp.path()).unwrap();

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id(), "lint");
    }

    #[test]
    fn unrelated_explicit_targets_do_not_hide_native_projects() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.star"),
            r#"filegroup(
    name = "explicit",
)
"#,
        );
        write(
            &tmp.path().join("mix.exs"),
            "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
        );

        let targets = load_workspace(tmp.path()).unwrap();

        let ids = targets
            .into_iter()
            .map(|target| target.id())
            .collect::<Vec<_>>();
        assert_eq!(ids, vec!["explicit", "mix"]);
    }

    #[test]
    fn explicit_target_in_one_package_does_not_hide_other_native_projects() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.star"),
            r#"workspace(
    projects = ["apps/*"],
)

filegroup(
    name = "docs",
)
"#,
        );
        for package in ["api", "web"] {
            write(
                &tmp.path().join(format!("apps/{package}/mix.exs")),
                "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
            );
        }

        let targets = load_workspace(tmp.path()).unwrap();
        let ids = targets
            .into_iter()
            .map(|target| target.id())
            .collect::<Vec<_>>();

        assert_eq!(ids, vec!["docs", "apps/api/mix", "apps/web/mix"]);
    }

    #[test]
    fn non_resolver_target_does_not_claim_nested_native_project_markers() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.star"),
            r#"workspace(projects = ["apps/*"])
filegroup(
    name = "sources",
    srcs = ["apps/**/mix.exs"],
)
"#,
        );
        write(
            &tmp.path().join("apps/api/mix.exs"),
            "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
        );

        let targets = load_workspace(tmp.path()).unwrap();
        let ids = targets
            .into_iter()
            .map(|target| target.id())
            .collect::<Vec<_>>();

        assert_eq!(ids, vec!["sources", "apps/api/mix"]);
    }

    #[test]
    fn package_claims_only_suppress_same_package_seeds_for_authored_owner_kinds() {
        for (owner_package, expected) in [
            (
                Some(""),
                vec![
                    "locked",
                    "ordinary",
                    "child/native",
                    "child/ordinary",
                    "sibling/native",
                    "sibling/ordinary",
                    "unrelated",
                ],
            ),
            (
                Some("child"),
                vec![
                    "native",
                    "ordinary",
                    "generated",
                    "child/locked",
                    "child/ordinary",
                    "sibling/native",
                    "sibling/ordinary",
                    "unrelated",
                ],
            ),
            (
                Some("sibling"),
                vec![
                    "native",
                    "ordinary",
                    "generated",
                    "child/native",
                    "child/ordinary",
                    "sibling/locked",
                    "sibling/ordinary",
                    "unrelated",
                ],
            ),
            (
                None,
                vec![
                    "native",
                    "ordinary",
                    "generated",
                    "child/native",
                    "child/ordinary",
                    "sibling/native",
                    "sibling/ordinary",
                    "unrelated",
                ],
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            write(
                &tmp.path().join("defs.star"),
                r#"owner = target_kind(attrs = [])
seed = target_kind(attrs = [])
project = native_project("seed", ["native.project"], target_name = "native", package_claimed_by = ["owner"])
ordinary = native_project("seed", ["other.project"], name = "ordinary", target_name = "ordinary", claimed_by = ["owner"])
generated = native_project("owner", ["generated.project"], target_name = "generated")
"#,
            );
            for package in ["", "child", "sibling"] {
                write(&tmp.path().join(package).join("native.project"), "marker");
                write(&tmp.path().join(package).join("other.project"), "marker");
            }
            write(&tmp.path().join("generated.project"), "marker");
            let locked = owner_package.map_or_else(String::new, |package| {
                let owner = "owner(name = \"locked\", srcs = [\"native.lock\"])";
                if package.is_empty() {
                    format!("{owner}\n")
                } else {
                    format!("directory(\"{package}\", lambda: {owner})\n")
                }
            });
            write(
                &tmp.path().join("struo.star"),
                &format!("load(\"defs.star\", \"owner\")\nworkspace(projects = [\"**\"])\nfilegroup(name = \"unrelated\")\n{locked}"),
            );

            let targets = load_workspace(tmp.path()).unwrap();
            let ids = targets.iter().map(Target::id).collect::<BTreeSet<_>>();
            assert_eq!(
                ids,
                expected.into_iter().map(str::to_owned).collect(),
                "owner package: {owner_package:?}"
            );
        }
    }

    #[test]
    fn native_seed_claims_require_a_surviving_owner_and_matching_inputs() {
        for (owner_input, owner_excludes, authored, mutual, expected) in [
            ("sub/a.marker", "[]", "", false, vec!["b"]),
            ("*.marker", "[]", "", false, vec!["a", "b"]),
            ("sub/a.marker", "['sub']", "", false, vec!["a", "b"]),
            (
                "sub/a.marker",
                "[]",
                "filegroup(name = 'b')",
                false,
                vec!["a", "b"],
            ),
            ("sub/a.marker", "[]", "", true, vec![]),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let owner_claims = if mutual { "['a_kind']" } else { "[]" };
            write(
                &root.join("defs.star"),
                &format!(
                    "a_kind = target_kind(attrs = [])\nb_kind = target_kind(attrs = [])\n\
                     a = native_project('a_kind', ['sub/a.marker'], target_name = 'a', inputs = ['b.marker'], claimed_by = ['b_kind'], on_match = 'stop')\n\
                     b = native_project('b_kind', ['b.marker'], target_name = 'b', inputs = ['{owner_input}'], input_exclude = {owner_excludes}, claimed_by = {owner_claims})\n"
                ),
            );
            write(
                &root.join("struo.star"),
                &format!("modules(paths = ['defs.star'])\n{authored}\n"),
            );
            write(&root.join("sub/a.marker"), "a");
            write(&root.join("b.marker"), "b");

            let result = load_workspace(root);
            if mutual {
                assert!(result
                    .unwrap_err()
                    .to_string()
                    .contains("cyclic native project ownership"));
                continue;
            }
            let mut ids = result
                .unwrap()
                .into_iter()
                .map(|target| target.id())
                .collect::<Vec<_>>();
            ids.sort();
            assert_eq!(ids, expected, "input: {owner_input}, excludes: {owner_excludes}, authored: {authored}, mutual: {mutual}");
        }
    }

    #[test]
    fn seed_suppressed_by_later_owner_cannot_claim_an_earlier_seed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(
            &root.join("struo.star"),
            r#"modules(
    paths = ["defs.star"],
)
"#,
        );
        write(
            &root.join("defs.star"),
            r"project_kind = target_kind(attrs = [])
a = native_project('project_kind', ['a.marker'], target_name = 'a', claimed_by = ['project_kind'])
b = native_project('project_kind', ['b.marker'], target_name = 'b', inputs = ['a.marker'], claimed_by = ['project_kind'])
c = native_project('project_kind', ['c.marker'], target_name = 'c', inputs = ['b.marker'], claimed_by = ['project_kind'])
d = native_project('project_kind', ['d.marker'], target_name = 'd', inputs = ['c.marker'], claimed_by = ['project_kind'])
",
        );
        for marker in ["a.marker", "b.marker", "c.marker", "d.marker"] {
            write(&root.join(marker), "");
        }
        let ids = load_workspace(root)
            .unwrap()
            .iter()
            .map(Target::id)
            .collect::<Vec<_>>();
        assert_eq!(ids, ["b", "d"]);
    }

    #[test]
    fn resolver_target_claims_nested_native_project_markers_it_covers() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.star"),
            r#"workspace(projects = ["apps/*"])
mix_workspace(
    name = "workspace",
    srcs = ["apps/**/mix.exs"],
)
"#,
        );
        write(
            &tmp.path().join("apps/api/mix.exs"),
            "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
        );

        let targets = load_workspace(tmp.path()).unwrap();
        let ids = targets
            .into_iter()
            .map(|target| target.id())
            .collect::<Vec<_>>();

        assert_eq!(ids, vec!["workspace"]);
    }
}
