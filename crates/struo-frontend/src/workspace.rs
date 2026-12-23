//! Disk-side loaders for single manifests and recursive workspace scans.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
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
use crate::{STARLARK_BUILD_FILE_NAME, TOML_BUILD_FILE_NAME};

/// The package every workspace keeps its loops in. Its manifest loads even
/// when `[workspace] include` names only other packages.
pub const WORKFLOWS_PACKAGE: &str = "workflows";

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

/// Recursively scan `root` for `struo.toml` files and return every
/// script-like target they declare.
pub fn load_workspace(root: &Path) -> Result<Vec<Target>> {
    let mut loading = crate::LoadingInputs::default();
    let configuration = crate::manifest::load_workspace_configuration_recorded(root, &mut loading)?;
    load_workspace_with_configuration_recorded(root, &configuration, &mut loading)
}

/// Load the workspace using an explicit configuration rather than the
/// one declared in `struo.toml`. Invocation-time overrides flow through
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
    let mut scan = load_workspace_scan_recorded(root, loading)?;
    scan.configuration = configuration.clone();
    let mut all = declared_targets(root, &scan, loading)?;
    let target_kind_schemas =
        crate::graph::target_kind_schemas_for_workspace_recorded(root, loading)?;
    let resolver_kinds = target_kind_schemas
        .iter()
        .filter(|schema| schema.expands_graph())
        .map(|schema| schema.kind.clone())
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
                    || explicit.name == target.name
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
            let target = &local[id].0;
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

/// Targets written in workspace manifests, before native discovery or any
/// resolver runs.
pub fn load_declared_targets(root: &Path) -> Result<Vec<Target>> {
    let mut loading = crate::LoadingInputs::default();
    let scan = load_workspace_scan_recorded(root, &mut loading)?;
    declared_targets(root, &scan, &mut loading)
}

/// The targets the manifest of `package` declares, read without looking at
/// any other package. `None` when the workspace loads no manifest there.
pub fn load_package_targets(root: &Path, package: &str) -> Result<Option<Vec<Target>>> {
    let mut directory = root.to_path_buf();
    for name in package.split('/').filter(|_| !package.is_empty()) {
        directory.push(name);
        if name.is_empty()
            || name.starts_with('.')
            || !std::fs::symlink_metadata(&directory).is_ok_and(|metadata| metadata.is_dir())
        {
            return Ok(None);
        }
    }
    let scan = load_workspace_scan(root)?;
    let Some(display) = [STARLARK_BUILD_FILE_NAME, TOML_BUILD_FILE_NAME]
        .into_iter()
        .filter(|name| {
            std::fs::symlink_metadata(directory.join(name)).is_ok_and(|metadata| metadata.is_file())
        })
        .map(|name| {
            if package.is_empty() {
                name.to_owned()
            } else {
                format!("{package}/{name}")
            }
        })
        .find(|path| scan.includes(path))
    else {
        return Ok(None);
    };
    let source =
        crate::starlark_manifest::read_manifest_unrecorded(root, package)?.unwrap_or_default();
    load_toml_with_configuration(&display, &source, root, package, &scan.configuration).map(Some)
}

fn declared_targets(
    root: &Path,
    scan: &WorkspaceScan,
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<Target>> {
    let entries = manifest_entries(root, scan)?;
    loading.record_manifests(root, scan, &entries)?;
    let mut all = Vec::new();
    for (pkg, path) in entries {
        loading.record_configuration_ancestors(root, &pkg)?;
        let src =
            crate::starlark_manifest::read_manifest(root, &pkg, loading)?.ok_or_else(|| {
                Error::Read {
                    path: path.display().to_string(),
                    source: std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "manifest vanished during loading",
                    ),
                }
            })?;
        let filename = path.file_name().unwrap().to_string_lossy();
        let display = if pkg.is_empty() {
            filename.to_string()
        } else {
            format!("{pkg}/{filename}")
        };
        all.extend(load_toml_with_configuration(
            &display,
            &src,
            root,
            &pkg,
            &scan.configuration,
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

#[derive(Debug, Default)]
pub(crate) struct WorkspaceScan {
    include: Vec<Pattern>,
    include_roots: Option<BTreeSet<String>>,
    exclude: Vec<Pattern>,
    configuration: BuildConfiguration,
}

impl WorkspaceScan {
    pub(crate) fn patterns(&self) -> (Vec<String>, Vec<String>) {
        (
            self.include
                .iter()
                .map(|pattern| pattern.as_str().to_string())
                .collect(),
            self.exclude
                .iter()
                .map(|pattern| pattern.as_str().to_string())
                .collect(),
        )
    }

    pub(crate) fn from_patterns(include: &[String], exclude: &[String]) -> Result<Self> {
        Ok(Self {
            include_roots: literal_include_roots(include),
            include: compile_patterns(TOML_BUILD_FILE_NAME, "workspace.include", include)?,
            exclude: compile_patterns(TOML_BUILD_FILE_NAME, "workspace.exclude", exclude)?,
            ..Self::default()
        })
    }

    fn excludes(&self, path: &str) -> bool {
        Path::new(path)
            .ancestors()
            .filter_map(Path::to_str)
            .any(|ancestor| self.exclude.iter().any(|pattern| pattern.matches(ancestor)))
    }

    fn includes(&self, path: &str) -> bool {
        if self.excludes(path) {
            return false;
        }
        self.include.is_empty()
            || is_workflows_manifest(path)
            || self.include.iter().any(|pattern| pattern.matches(path))
    }

    pub(crate) fn includes_native_project(&self, manifest_path: &str, marker_path: &str) -> bool {
        if self.excludes(manifest_path) || self.excludes(marker_path) {
            return false;
        }
        self.include.is_empty()
            || self
                .include
                .iter()
                .any(|pattern| pattern.matches(manifest_path) || pattern.matches(marker_path))
    }

    fn includes_top_level_dir(&self, name: &OsStr) -> bool {
        self.include_roots
            .as_ref()
            .is_none_or(|roots| name.to_str().is_none_or(|name| roots.contains(name)))
    }

    pub(crate) fn includes_native_project_dir(&self, path: &str, depth: usize) -> bool {
        if depth == 1 && !self.includes_top_level_dir(OsStr::new(path)) {
            return false;
        }
        let descendant = format!("{path}/__struo_native_project_descendant__");
        !self.excludes(&descendant)
    }
}

pub(crate) fn load_workspace_scan(root: &Path) -> Result<WorkspaceScan> {
    load_workspace_scan_recorded(root, &mut crate::LoadingInputs::default())
}

pub(crate) fn load_workspace_scan_recorded(
    root: &Path,
    loading: &mut crate::LoadingInputs,
) -> Result<WorkspaceScan> {
    let Some(src) = crate::starlark_manifest::read_manifest(root, "", loading)? else {
        return Ok(WorkspaceScan::default());
    };
    let raw = load_workspace_toml_str(TOML_BUILD_FILE_NAME, &src)?;
    Ok(WorkspaceScan {
        include_roots: literal_include_roots(&raw.include),
        include: compile_patterns(TOML_BUILD_FILE_NAME, "workspace.include", &raw.include)?,
        exclude: compile_patterns(TOML_BUILD_FILE_NAME, "workspace.exclude", &raw.exclude)?,
        configuration: crate::manifest::configuration_from_root_source(&src)?,
    })
}

fn literal_include_roots(patterns: &[String]) -> Option<BTreeSet<String>> {
    if patterns.is_empty() {
        return None;
    }
    let mut roots = BTreeSet::new();
    for pattern in patterns {
        let Some((root, _)) = pattern.split_once('/') else {
            if has_glob_syntax(pattern) {
                return None;
            }
            continue;
        };
        if root.is_empty()
            || root == "."
            || root == ".."
            || root.contains('\\')
            || has_glob_syntax(root)
        {
            return None;
        }
        roots.insert(root.to_string());
    }
    Some(roots)
}

fn has_glob_syntax(value: &str) -> bool {
    value.bytes().any(|byte| matches!(byte, b'*' | b'?' | b'['))
}

fn compile_patterns(path: &str, field: &str, values: &[String]) -> Result<Vec<Pattern>> {
    values
        .iter()
        .map(|value| {
            Pattern::new(value).map_err(|source| Error::Eval {
                path: path.to_string(),
                message: format!("invalid `{field}` glob `{value}`: {source}"),
            })
        })
        .collect()
}

/// Load the workspace-level cache provider config from the root
/// `struo.toml`.
pub fn load_cache_provider_override(root: &Path) -> Result<Option<CacheProviderConfig>> {
    Ok(load_infrastructure_config(root)?.cache.clone())
}

/// Load the workspace-level infrastructure config from the root
/// `struo.toml`, borrowing the command's immutable snapshot when scoped.
pub fn load_infrastructure_config(root: &Path) -> Result<Arc<InfrastructureConfig>> {
    match crate::infrastructure_snapshot::current(root) {
        Some(config) => Ok(config),
        None => read_infrastructure_config(root).map(Arc::new),
    }
}

pub(crate) fn read_infrastructure_config(root: &Path) -> Result<InfrastructureConfig> {
    match crate::starlark_manifest::read_manifest_unrecorded(root, "")? {
        Some(src) => load_infrastructure_toml_str(TOML_BUILD_FILE_NAME, &src),
        None => Ok(InfrastructureConfig::default()),
    }
}

/// The root manifest's `[secret_providers.<name>]` entries. A missing
/// manifest declares none.
pub fn load_secret_providers(root: &Path) -> Result<crate::SecretProviders> {
    match crate::starlark_manifest::read_manifest_unrecorded(root, "")? {
        Some(src) => crate::load_secret_providers_toml_str(TOML_BUILD_FILE_NAME, &src),
        None => Ok(crate::SecretProviders::default()),
    }
}

/// The variable `[secret_fingerprints] key_env` in the root manifest names,
/// if it names one.
pub fn load_secret_fingerprint_key_env(root: &Path) -> Result<Option<String>> {
    match crate::starlark_manifest::read_manifest_unrecorded(root, "")? {
        Some(src) => crate::load_secret_fingerprint_key_env_toml_str(TOML_BUILD_FILE_NAME, &src),
        None => Ok(None),
    }
}

/// `[local_cache] max_size` from the root `struo.toml` in bytes, or `None`
/// when the file or setting is absent.
pub fn load_local_cache_max_size(root: &Path) -> Result<Option<u64>> {
    match crate::starlark_manifest::read_manifest_unrecorded(root, "")? {
        Some(src) => load_local_cache_max_size_toml_str(TOML_BUILD_FILE_NAME, &src),
        None => Ok(None),
    }
}

/// Load the workspace-level cache provider config from the root
/// `struo.toml`. Missing files or missing config default to the local
/// on-disk provider.
pub fn load_cache_provider(root: &Path) -> Result<CacheProviderConfig> {
    Ok(load_cache_provider_override(root)?.unwrap_or(CacheProviderConfig::Local))
}

/// Every `struo.toml` the workspace loads, as its package and path, sorted.
pub(crate) fn manifest_entries(
    root: &Path,
    scan: &WorkspaceScan,
) -> Result<Vec<(String, PathBuf)>> {
    let walker = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let visible = entry
                .file_name()
                .to_str()
                .is_none_or(|name| !name.starts_with('.'));
            visible
                && (!entry.file_type().is_dir()
                    || scan.includes_native_project_dir(
                        &entry
                            .path()
                            .strip_prefix(root)
                            .unwrap_or(entry.path())
                            .to_string_lossy(),
                        entry.depth(),
                    ))
        });
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    for entry in walker {
        let entry = entry.map_err(|source| Error::Walk {
            root: root.display().to_string(),
            source,
        })?;
        if entry.file_type().is_file() && is_manifest_file(entry.file_name().to_str()) {
            let rel_path = entry
                .path()
                .strip_prefix(root)
                .unwrap_or(entry.path())
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            if !scan.includes(&rel_path) {
                continue;
            }
            let parent = entry.path().parent().unwrap_or(root);
            let pkg = parent
                .strip_prefix(root)
                .unwrap_or(parent)
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            entries.push((pkg, entry.into_path()));
        }
    }
    // `include` pruned the directory from the walk, so look for its manifest
    // directly instead of listing everything below it.
    if !scan.includes_top_level_dir(OsStr::new(WORKFLOWS_PACKAGE)) {
        let directory = root.join(WORKFLOWS_PACKAGE);
        if std::fs::symlink_metadata(&directory).is_ok_and(|metadata| metadata.is_dir()) {
            for name in [TOML_BUILD_FILE_NAME, STARLARK_BUILD_FILE_NAME] {
                let path = directory.join(name);
                if scan.includes(&format!("{WORKFLOWS_PACKAGE}/{name}"))
                    && std::fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
                {
                    entries.push((WORKFLOWS_PACKAGE.to_owned(), path));
                }
            }
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    Ok(entries)
}

fn is_workflows_manifest(path: &str) -> bool {
    path.split_once('/')
        .is_some_and(|(package, name)| package == WORKFLOWS_PACKAGE && is_manifest_file(Some(name)))
}

fn is_manifest_file(name: Option<&str>) -> bool {
    matches!(name, Some(TOML_BUILD_FILE_NAME | STARLARK_BUILD_FILE_NAME))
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
    fn root_workspace_scan_filters_manifest_paths() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.toml"),
            r#"
[workspace]
include = ["crates/*/struo.toml"]
exclude = ["crates/skip/struo.toml"]
"#,
        );
        write(
            &tmp.path().join("crates/keep/struo.toml"),
            r#"
[[target]]
name = "keep"
kind = "custom_library"
"#,
        );
        write(
            &tmp.path().join("crates/skip/struo.toml"),
            r#"
[[target]]
name = "skip"
kind = "custom_library"
"#,
        );
        write(
            &tmp.path().join("fixtures/example/struo.toml"),
            r#"
[[target]]
name = "fixture"
kind = "custom_library"
"#,
        );

        let targets = load_workspace(tmp.path()).unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id(), "crates/keep/keep");
    }

    #[test]
    fn include_never_hides_the_workflows_manifest() {
        let library = |name: &str| format!("filegroup(name = \"{name}\", srcs = [])\n");
        for (settings, expected) in [
            (
                "include = [\"app/struo.toml\"]",
                &["app/app", "workflows/release"][..],
            ),
            (
                "include = [\"a*/struo.toml\"]",
                &["app/app", "workflows/release"],
            ),
            (
                "include = [\"app/struo.toml\"]\nexclude = [\"workflows\"]",
                &["app/app"],
            ),
            (
                "include = [\"a*/struo.toml\"]\nexclude = [\"workflows/struo.star\"]",
                &["app/app"],
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            write(
                &root.join("struo.toml"),
                &format!("[workspace]\n{settings}\n"),
            );
            write(
                &root.join("app/struo.toml"),
                "[[target]]\nname = \"app\"\nkind = \"custom_library\"\n",
            );
            write(&root.join("workflows/struo.star"), &library("release"));
            write(
                &root.join("workflows/nested/struo.star"),
                &library("nested"),
            );
            write(&root.join("workflows/mix.exs"), "native");
            write(&root.join("tools/workflows/struo.star"), &library("tools"));

            let targets = load_workspace(root).unwrap();

            assert_eq!(
                targets.iter().map(Target::id).collect::<Vec<_>>(),
                expected,
                "{settings}"
            );
        }
    }

    #[test]
    fn literal_include_roots_prune_unrelated_top_level_directories() {
        assert_eq!(
            literal_include_roots(&[
                "crates/*/struo.toml".to_string(),
                "tools/generator/struo.toml".to_string(),
            ]),
            Some(BTreeSet::from(["crates".to_string(), "tools".to_string(),]))
        );
        assert_eq!(
            literal_include_roots(&["struo.toml".to_string()]),
            Some(BTreeSet::new())
        );
    }

    #[test]
    fn wildcard_include_roots_preserve_full_traversal() {
        assert_eq!(literal_include_roots(&[]), None);
        assert_eq!(literal_include_roots(&["*/struo.toml".to_string()]), None);
        assert_eq!(
            literal_include_roots(&["crates*/struo.toml".to_string()]),
            None
        );
    }

    #[test]
    fn literal_directory_exclusions_prune_manifests_and_native_projects() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.toml"),
            "[workspace]\nexclude = [\"Demos\"]\n",
        );
        write(&tmp.path().join("Demos/struo.toml"), "invalid TOML");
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
            &tmp.path().join("struo.toml"),
            "[[target]]\nname = \"mix\"\nkind = \"custom_library\"\n",
        );
        write(
            &tmp.path().join("mix.exs"),
            "defmodule Demo.MixProject do\n  use Mix.Project\nend\n",
        );

        let targets = load_workspace(tmp.path()).unwrap();

        assert_eq!(targets.len(), 1, "{targets:?}");
        assert_eq!(targets[0].id(), "mix");
        assert_eq!(targets[0].kind, "custom_library");
    }

    #[test]
    fn configuration_only_manifest_still_allows_native_project_discovery() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("struo.toml"),
            "[infrastructure.cache]\nprovider = \"local\"\n",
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
            &tmp.path().join("struo.toml"),
            r#"[workspace]
exclude = ["mix.exs"]

[[target]]
name = "lint"
kind = "custom_library"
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
            &tmp.path().join("struo.toml"),
            "[[target]]\nname = \"explicit\"\nkind = \"custom_library\"\n",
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
            &tmp.path().join("struo.toml"),
            r#"[workspace]
include = ["struo.toml", "apps/*/struo.toml"]

[[target]]
name = "docs"
kind = "custom_library"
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
            &tmp.path().join("struo.toml"),
            r#"[[target]]
name = "sources"
kind = "custom_library"
srcs = ["apps/**/mix.exs"]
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
            write(
            &tmp.path().join("struo.toml"),
            "[modules]\npaths = [\"defs.star\"]\n[[target]]\nname = \"unrelated\"\nkind = \"custom_library\"\n",
        );
            for package in ["", "child", "sibling"] {
                write(&tmp.path().join(package).join("native.project"), "marker");
                write(&tmp.path().join(package).join("other.project"), "marker");
            }
            write(&tmp.path().join("generated.project"), "marker");
            if let Some(package) = owner_package {
                use std::io::Write;
                let path = tmp.path().join(package).join("struo.toml");
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .unwrap();
                writeln!(
                    file,
                    "\n[[target]]\nname = \"locked\"\nkind = \"owner\"\nsrcs = [\"native.lock\"]"
                )
                .unwrap();
            }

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
                "[[target]]\nname = 'b'\nkind = 'custom_library'",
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
                &root.join("struo.toml"),
                &format!("[modules]\npaths = ['defs.star']\n{authored}\n"),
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
            &root.join("struo.toml"),
            "[modules]\npaths = ['defs.star']\n",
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
            &tmp.path().join("struo.toml"),
            r#"[[target]]
name = "workspace"
kind = "mix_workspace"
srcs = ["apps/**/mix.exs"]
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
