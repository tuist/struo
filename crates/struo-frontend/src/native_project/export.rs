//! Redacted copies of native projects, for reproducing graph loading problems
//! without the project's source code.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
#[cfg(unix)]
use starlark::values::list::ListRef;
use walkdir::WalkDir;

use crate::error::{Error, Result};

use super::{native_invocation, native_project_schemas_for_workspace_with_target_kinds};

const MAX_EXPORTED_FILES: usize = 500_000;
/// Copied text larger than this is copied as is, without removing URL
/// credentials, so one file never has to fit in memory twice.
const MAX_SCRUBBED_FILE_BYTES: u64 = 16 * 1024 * 1024;
const ALWAYS_SKIPPED_DIRS: [&str; 2] = [".git", ".struo"];
const MATCH_OPTIONS: glob::MatchOptions = glob::MatchOptions {
    case_sensitive: true,
    require_literal_separator: true,
    require_literal_leading_dot: false,
};

/// The workspace an invocation loads, its native projects, and the workspace
/// markers that bound it, each with whether it is a directory.
struct Discovered {
    workspace: PathBuf,
    projects: Vec<ExportedNativeProject>,
    markers: Vec<(String, bool)>,
}

/// One native project root included in an export.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ExportedNativeProject {
    pub native_project: String,
    pub package: String,
    pub manifests: Vec<String>,
    /// Additional package-relative trees included below otherwise pruned ancestors.
    pub export_roots: Vec<String>,
    #[serde(skip)]
    pub export_workspace: bool,
    #[serde(skip)]
    pub export_manifest_filter: Option<String>,
    /// Manifest globs the filter rewrites; empty means every manifest.
    #[serde(skip)]
    pub export_filtered_manifests: Vec<String>,
    #[serde(skip)]
    pub export_markers: Vec<String>,
    /// Directory names the export walk skips, because they cannot hold a
    /// resolver input.
    #[serde(skip)]
    pub skipped_dirs: Vec<String>,
}

/// What a redacted native project export wrote.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NativeProjectExport {
    /// Workspace the export mirrors.
    #[serde(skip)]
    pub workspace: PathBuf,
    pub projects: Vec<ExportedNativeProject>,
    /// Workspace-relative files copied with their contents.
    pub copied: Vec<String>,
    /// Workspace-relative files written empty in place of their contents.
    pub redacted: Vec<String>,
    /// Workspace-relative symbolic links whose original targets were omitted.
    pub links: Vec<String>,
    /// Workspace markers recreated empty at the export root, so an invocation
    /// in the export finds the same workspace boundary.
    pub workspace_markers: Vec<String>,
    /// Why native projects could not be discovered. The export then holds
    /// only the workspace manifests and modules that explain the failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovery_error: Option<String>,
}

/// Mirror every native project under `directory` into `output`.
///
/// Files matching a project's declared `manifests`, every `struo.toml`,
/// configured project-local modules, and committed toolchain facts with their
/// sidecars are copied, with credentials removed from
/// URLs in them. Every other file is written empty at the same path, so globs,
/// directory listings, and existence checks see the same tree while no
/// implementation source leaves the workspace. Directories a project declares
/// in `input_exclude` are skipped, as resolver input gathering skips them.
///
/// A failure to discover native projects is recorded rather than returned,
/// because it is often the very failure the export is meant to report.
pub fn export_native_projects(directory: &Path, output: &Path) -> Result<NativeProjectExport> {
    let directory = std::fs::canonicalize(directory).map_err(|source| Error::Read {
        path: directory.display().to_string(),
        source,
    })?;
    let (
        Discovered {
            workspace,
            projects,
            markers,
        },
        discovery_error,
    ) = match exported_projects(&directory) {
        Ok(discovered) => (discovered, None),
        Err(error) => (
            Discovered {
                workspace: directory.clone(),
                projects: Vec::new(),
                markers: Vec::new(),
            },
            Some(error.to_string()),
        ),
    };
    let skipped_output = std::fs::canonicalize(output).ok();
    let mut files = BTreeMap::<String, bool>::new();
    let mut filters = BTreeMap::new();
    let mut links = BTreeSet::new();
    let mut directories = BTreeSet::new();
    let mut workspace_walks = BTreeSet::new();
    let export_markers = projects
        .iter()
        .flat_map(|project| {
            project
                .export_markers
                .iter()
                .map(|path| slash_path(&Path::new(&project.package).join(path)))
        })
        .collect::<BTreeSet<_>>();
    for project in &projects {
        if project.export_workspace
            && !workspace_walks.insert((
                &project.manifests,
                &project.export_roots,
                &project.skipped_dirs,
                &project.export_manifest_filter,
                &project.export_filtered_manifests,
            ))
        {
            continue;
        }
        walk_project(
            &workspace,
            project,
            skipped_output.as_deref(),
            &mut files,
            &mut links,
            &mut filters,
            &mut directories,
        )?;
    }
    for path in &export_markers {
        if let Some(copy) = files.get_mut(path) {
            *copy = true;
        }
    }
    include_workspace_metadata(&workspace, skipped_output.as_deref(), &mut files);
    for path in directories {
        let destination = output.join(path);
        std::fs::create_dir_all(&destination).map_err(|error| write_error(&destination, error))?;
    }
    let filtered =
        export_filtered_manifests(&workspace, output, &filters, &export_markers, &links)?;
    for path in filters.keys().filter(|path| !filtered.contains(*path)) {
        if links.remove(path) {
            files.insert(path.clone(), true);
        }
    }
    let (copied, redacted) = export_files(&workspace, output, files, &filters, &filtered)?;
    for (marker, is_dir) in &markers {
        let destination = output.join(marker);
        let created = if *is_dir {
            std::fs::create_dir_all(&destination)
        } else {
            std::fs::write(&destination, b"")
        };
        created.map_err(|source| write_error(&destination, source))?;
    }
    Ok(NativeProjectExport {
        workspace,
        projects,
        copied,
        redacted,
        links: links.into_iter().collect(),
        workspace_markers: markers.into_iter().map(|(marker, _)| marker).collect(),
        discovery_error,
    })
}

fn include_workspace_metadata(
    workspace: &Path,
    skipped_output: Option<&Path>,
    files: &mut BTreeMap<String, bool>,
) {
    for path in workspace_manifests(workspace) {
        if skipped_output.is_none_or(|output| !workspace.join(&path).starts_with(output)) {
            files.insert(path, true);
        }
    }
    if let Ok(modules) = crate::modules::load_module_files(workspace) {
        for module in modules {
            files.insert(module.display_path, true);
        }
    }
    for path in crate::toolchain_record::facts_files(workspace) {
        if skipped_output.is_none_or(|output| !workspace.join(&path).starts_with(output)) {
            files.insert(slash_path(&path), true);
        }
    }
}

fn export_files(
    workspace: &Path,
    output: &Path,
    files: BTreeMap<String, bool>,
    filters: &BTreeMap<String, String>,
    filtered: &BTreeSet<String>,
) -> Result<(Vec<String>, Vec<String>)> {
    let mut copied = Vec::new();
    let mut redacted = Vec::new();
    for (path, copy) in files {
        let destination = output.join(&path);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|source| write_error(parent, source))?;
        }
        if copy && !filtered.contains(&path) {
            if !filters.contains_key(&path) {
                copy_scrubbed(&workspace.join(&path), &destination)?;
            }
            copied.push(path);
        } else {
            std::fs::write(&destination, b"")
                .map_err(|source| write_error(&destination, source))?;
            redacted.push(path);
        }
    }
    Ok((copied, redacted))
}

/// Record every file of one project: `true` to copy it, `false` to write it
/// empty. Symbolic links are recorded separately and left out.
fn manifest_patterns(
    project: &ExportedNativeProject,
    globs: &[String],
) -> Result<Vec<glob::Pattern>> {
    globs
        .iter()
        .map(|pattern| {
            glob::Pattern::new(pattern).map_err(|source| Error::Eval {
                path: project.native_project.clone(),
                message: format!("invalid native project manifest glob `{pattern}`: {source}"),
            })
        })
        .collect()
}

fn walk_project(
    workspace: &Path,
    project: &ExportedNativeProject,
    skipped_output: Option<&Path>,
    files: &mut BTreeMap<String, bool>,
    links: &mut BTreeSet<String>,
    filters: &mut BTreeMap<String, String>,
    directories: &mut BTreeSet<String>,
) -> Result<()> {
    let patterns = manifest_patterns(project, &project.manifests)?;
    let filtered_patterns = manifest_patterns(project, &project.export_filtered_manifests)?;
    let package_root = if project.export_workspace {
        workspace.to_path_buf()
    } else {
        workspace.join(&project.package)
    };
    for relative_root in std::iter::once("").chain(project.export_roots.iter().map(String::as_str))
    {
        let walk_root = package_root.join(relative_root);
        if !walk_root.is_dir()
            || skipped_output.is_some_and(|output| walk_root.starts_with(output))
            || Path::new(relative_root).components().any(|part| {
                ALWAYS_SKIPPED_DIRS
                    .iter()
                    .any(|name| part.as_os_str() == *name)
            })
        {
            continue;
        }
        if walk_root
            .ancestors()
            .take_while(|path| path.starts_with(&package_root))
            .any(|path| {
                std::fs::symlink_metadata(path)
                    .is_ok_and(|metadata| metadata.file_type().is_symlink())
            })
        {
            links.insert(slash_path(
                walk_root.strip_prefix(workspace).unwrap_or(&walk_root),
            ));
            continue;
        }
        for entry in project_entries(&walk_root, project, skipped_output) {
            let entry = entry.map_err(|source| Error::Eval {
                path: package_root.display().to_string(),
                message: format!("walking native project: {source}"),
            })?;
            let workspace_relative =
                slash_path(entry.path().strip_prefix(workspace).unwrap_or(entry.path()));
            if entry.file_type().is_dir() {
                if project.export_workspace && entry.depth() > 0 {
                    directories.insert(workspace_relative);
                    if directories.len() > MAX_EXPORTED_FILES {
                        return Err(Error::Eval {
                            path: project.native_project.clone(),
                            message: format!(
                                "native project export exceeds {MAX_EXPORTED_FILES} directories"
                            ),
                        });
                    }
                }
                continue;
            }
            let relative = slash_path(
                entry
                    .path()
                    .strip_prefix(&package_root)
                    .unwrap_or(entry.path()),
            );
            if !entry.file_type().is_file() && !entry.file_type().is_symlink() {
                continue;
            }
            let copy = patterns
                .iter()
                .any(|pattern| pattern.matches_with(&relative, MATCH_OPTIONS));
            let filtered = filtered_patterns.is_empty()
                || filtered_patterns
                    .iter()
                    .any(|pattern| pattern.matches_with(&relative, MATCH_OPTIONS));
            if let Some(filter) = project
                .export_manifest_filter
                .as_ref()
                .filter(|_| copy && filtered)
            {
                filters.insert(workspace_relative.clone(), filter.clone());
            }
            if entry.file_type().is_symlink() {
                links.insert(workspace_relative);
                continue;
            }
            *files.entry(workspace_relative).or_insert(false) |= copy;
            if files.len() > MAX_EXPORTED_FILES {
                return Err(Error::Eval {
                path: project.native_project.clone(),
                message: format!(
                    "native project export exceeds {MAX_EXPORTED_FILES} files; declare the directories that cannot hold a resolver input with `input_exclude`"
                ),
            });
            }
        }
    }
    Ok(())
}

fn project_entries<'a>(
    walk_root: &Path,
    project: &'a ExportedNativeProject,
    skipped_output: Option<&'a Path>,
) -> impl Iterator<Item = std::result::Result<walkdir::DirEntry, walkdir::Error>> + 'a {
    WalkDir::new(walk_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(move |entry| {
            if entry.depth() == 0 || !entry.file_type().is_dir() {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            !ALWAYS_SKIPPED_DIRS.contains(&name.as_ref())
                && !project
                    .skipped_dirs
                    .iter()
                    .any(|excluded| excluded == name.as_ref())
                && skipped_output != Some(entry.path())
        })
}

fn filter_error(message: String) -> Error {
    Error::Eval {
        path: crate::modules::COMBINED_MODULE_PATH.into(),
        message,
    }
}

fn load_manifest_filters(workspace: &Path) -> Result<starlark::environment::FrozenModule> {
    let source = crate::modules::combined_module_source_for_workspace_recorded(
        workspace,
        &mut crate::LoadingInputs::default(),
    )?;
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse(
            crate::modules::COMBINED_MODULE_PATH,
            source.to_string(),
            &Dialect::Standard,
        )
        .map_err(|err| filter_error(err.to_string()))?;
        let mut eval = Evaluator::new(&module);
        eval.eval_module(ast, &crate::analysis::globals_for_prelude())
            .map_err(|err| filter_error(err.to_string()))?;
        drop(eval);
        module
            .freeze()
            .map_err(|err| filter_error(format!("{err:?}")))
    })
}

fn read_filtered_manifest(path: &Path) -> Result<Option<String>> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| read_error(path, error))?;
    Ok(
        if metadata.is_file() && metadata.len() <= MAX_SCRUBBED_FILE_BYTES {
            std::fs::read_to_string(path).ok()
        } else {
            None
        },
    )
}

fn filtered_manifest_source(workspace: &Path, relative: &str, linked: bool) -> Option<PathBuf> {
    let path = workspace.join(relative);
    if !linked {
        return Some(path);
    }
    path.canonicalize().ok().filter(|path| path.is_file())
}

fn export_filtered_manifests(
    workspace: &Path,
    output: &Path,
    filters: &BTreeMap<String, String>,
    markers: &BTreeSet<String>,
    links: &BTreeSet<String>,
) -> Result<BTreeSet<String>> {
    if filters.is_empty() {
        return Ok(BTreeSet::new());
    }
    let frozen = load_manifest_filters(workspace)?;
    let mut redacted = BTreeSet::new();
    let mut manifests = BTreeMap::<String, String>::new();
    let mut manifest_bytes = 0u64;
    manifests.extend(
        filters
            .iter()
            .filter(|(path, _)| !links.contains(*path) || workspace.join(path).is_file())
            .map(|(path, _)| ((*path).clone(), String::new())),
    );
    for resolve in [false, true] {
        for (relative, filter) in filters {
            if resolve {
                if !redacted.remove(relative) {
                    continue;
                }
            } else if links.contains(relative) {
                redacted.insert(relative.clone());
                continue;
            }
            let callback = frozen
                .get(filter)
                .map_err(|err| filter_error(err.to_string()))?;
            Module::with_temp_heap(|module| {
                let callback = module.heap().access_owned_frozen_value(&callback);
                let Some(from) =
                    filtered_manifest_source(workspace, relative, links.contains(relative))
                else {
                    redacted.insert(relative.clone());
                    return Ok(());
                };
                let to = output.join(relative);
                let contents = if from.starts_with(workspace) {
                    read_filtered_manifest(&from)?
                } else {
                    None
                };
                let mut eval = Evaluator::new(&module);
                let value = eval
                    .eval_function(
                        callback,
                        &[
                            module.heap().alloc(relative.as_str()),
                            contents.map_or_else(starlark::values::Value::new_none, |text| {
                                module.heap().alloc(text)
                            }),
                            module
                                .heap()
                                .alloc(markers.iter().map(String::as_str).collect::<Vec<_>>()),
                            if resolve {
                                module.heap().alloc(starlark::values::dict::AllocDict(
                                    manifests
                                        .iter()
                                        .map(|(path, text)| (path.as_str(), text.as_str())),
                                ))
                            } else {
                                starlark::values::Value::new_none()
                            },
                        ],
                        &[],
                    )
                    .map_err(|err| filter_error(err.to_string()))?;
                if value.is_none() {
                    redacted.insert(relative.clone());
                    return Ok(());
                }
                let text = value.unpack_str().ok_or_else(|| {
                    filter_error(format!("manifest filter `{filter}` must return text"))
                })?;
                if !resolve {
                    manifest_bytes += text.len() as u64;
                    if manifest_bytes > MAX_SCRUBBED_FILE_BYTES {
                        return Err(filter_error(
                            "filtered manifests exceed the 16 MiB limit".into(),
                        ));
                    }
                    manifests.insert(relative.clone(), text.to_owned());
                }
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| write_error(parent, e))?;
                }
                std::fs::write(&to, without_url_credentials(text)).map_err(|e| write_error(&to, e))
            })?;
        }
    }
    #[cfg(unix)]
    export_filtered_links(
        workspace, output, &frozen, filters, markers, links, &manifests,
    )?;
    Ok(redacted)
}

#[cfg(unix)]
fn export_filtered_links(
    workspace: &Path,
    output: &Path,
    frozen: &starlark::environment::FrozenModule,
    filters: &BTreeMap<String, String>,
    markers: &BTreeSet<String>,
    links: &BTreeSet<String>,
    manifests: &BTreeMap<String, String>,
) -> Result<()> {
    if !links.is_empty() {
        let mut next_placeholder = BTreeMap::<PathBuf, usize>::new();
        for filter in filters.values().collect::<BTreeSet<_>>() {
            let callback = frozen
                .get(filter)
                .map_err(|err| filter_error(err.to_string()))?;
            Module::with_temp_heap(|module| {
                let heap = module.heap();
                let mut eval = Evaluator::new(&module);
                let selected = eval
                    .eval_function(
                        heap.access_owned_frozen_value(&callback),
                        &[
                            heap.alloc(links.iter().map(String::as_str).collect::<Vec<_>>()),
                            starlark::values::Value::new_none(),
                            heap.alloc(markers.iter().map(String::as_str).collect::<Vec<_>>()),
                            heap.alloc(starlark::values::dict::AllocDict(
                                manifests
                                    .iter()
                                    .map(|(path, text)| (path.as_str(), text.as_str())),
                            )),
                        ],
                        &[],
                    )
                    .map_err(|err| filter_error(err.to_string()))?;
                if selected.is_none() {
                    return Ok(());
                }
                let selected = ListRef::from_value(selected).ok_or_else(|| {
                    filter_error(format!(
                        "manifest filter `{filter}` must return a list of link paths"
                    ))
                })?;
                for value in selected.iter() {
                    let relative = value
                        .unpack_str()
                        .filter(|path| links.contains(*path))
                        .ok_or_else(|| {
                            filter_error(format!(
                                "manifest filter `{filter}` selected an unknown link"
                            ))
                        })?;
                    let from = workspace.join(relative);
                    if !std::fs::symlink_metadata(&from).is_ok_and(|meta| meta.is_symlink()) {
                        continue;
                    }
                    let to = output.join(relative);
                    if std::fs::symlink_metadata(&to).is_ok_and(|meta| meta.is_symlink()) {
                        continue;
                    }
                    let parent = to.parent().expect("exported link has a parent");
                    let source_parent = from.parent().expect("source link has a parent");
                    std::fs::create_dir_all(parent).map_err(|e| write_error(parent, e))?;
                    let next = next_placeholder.entry(parent.to_path_buf()).or_default();
                    let target = (*next..=MAX_EXPORTED_FILES)
                        .map(|index| {
                            *next = index + 1;
                            format!(".struo-redacted-link-{index}")
                        })
                        .find(|name| {
                            std::fs::symlink_metadata(parent.join(name))
                                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                                && std::fs::symlink_metadata(source_parent.join(name))
                                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                        })
                        .ok_or_else(|| {
                            filter_error(format!(
                                "could not reserve a placeholder for link `{relative}`"
                            ))
                        })?;
                    if to.is_file() {
                        let placeholder = parent.join(&target);
                        std::fs::rename(&to, &placeholder)
                            .map_err(|e| write_error(&placeholder, e))?;
                    }
                    std::os::unix::fs::symlink(target, &to).map_err(|e| write_error(&to, e))?;
                }
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// Every manifest in the workspace, every `.star` file a `struo.star` loads
/// and every pin under `struo.lock`, workspace-relative. The root manifest
/// is included even when the workspace scan cannot load, because a broken
/// root manifest is worth reporting.
fn workspace_manifests(workspace: &Path) -> Vec<String> {
    let entries = crate::workspace::load_workspace_scan(workspace)
        .and_then(|scan| crate::workspace::manifest_entries(workspace, &scan))
        .unwrap_or_default();
    let mut paths = entries
        .iter()
        .map(|(_, path)| slash_path(path.strip_prefix(workspace).unwrap_or(path)))
        .collect::<Vec<_>>();
    if let Ok((_, loaded)) = crate::starlark_manifest::loaded_files(workspace, &entries, None) {
        paths.extend(loaded);
    }
    for root_manifest in [crate::TOML_BUILD_FILE_NAME, crate::STARLARK_BUILD_FILE_NAME] {
        if workspace.join(root_manifest).is_file() {
            paths.push(root_manifest.to_string());
        }
    }
    paths.extend(
        walkdir::WalkDir::new(workspace.join("struo.lock"))
            .into_iter()
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .filter_map(|entry| Some(slash_path(entry.path().strip_prefix(workspace).ok()?))),
    );
    paths
}

/// Discover what an invocation in `directory` loads.
fn exported_projects(directory: &Path) -> Result<Discovered> {
    let kinds = crate::target_kind_schemas_for_workspace(directory)?;
    let schemas = native_project_schemas_for_workspace_with_target_kinds(directory, &kinds)?;
    if let Some(invocation) = native_invocation(directory)? {
        let mut markers = BTreeMap::new();
        let projects = invocation
            .targets
            .iter()
            .map(|target| {
                let matching = schemas
                    .iter()
                    .filter(|schema| {
                        schema.target_kind == target.kind
                            && schema.seed_target_name(&target.srcs) == target.name
                    })
                    .collect::<Vec<_>>();
                for marker in matching.iter().flat_map(|schema| &schema.workspace_markers) {
                    let path = invocation.workspace.join(marker);
                    if path.exists() {
                        markers.insert(marker.clone(), path.is_dir());
                    }
                }
                ExportedNativeProject {
                    native_project: matching
                        .iter()
                        .map(|schema| schema.name.as_str())
                        .collect::<Vec<_>>()
                        .join(","),
                    package: target.package.clone(),
                    manifests: union(matching.iter().map(|schema| &schema.manifests)),
                    export_roots: union(matching.iter().map(|schema| &schema.export_roots)),
                    export_workspace: matching.iter().any(|schema| schema.export_workspace),
                    export_manifest_filter: matching
                        .iter()
                        .find_map(|schema| schema.export_manifest_filter.clone()),
                    export_filtered_manifests: matching
                        .iter()
                        .find(|schema| schema.export_manifest_filter.is_some())
                        .map_or_default(|schema| schema.export_filtered_manifests.clone()),
                    export_markers: if matching.iter().any(|schema| schema.export_workspace) {
                        target.srcs.clone()
                    } else {
                        Vec::new()
                    },
                    skipped_dirs: target.resolver_input_exclude.clone(),
                }
            })
            .collect();
        return Ok(Discovered {
            workspace: invocation.workspace,
            projects,
            markers: markers.into_iter().collect(),
        });
    }
    let boundary = crate::workspace::load_workspace_scan(directory)?;
    let (matches, _) =
        super::discovery::detect_native_projects_with_schemas(directory, &schemas, &boundary)?;
    let projects = matches
        .into_iter()
        .filter_map(|matched| {
            let schema = schemas
                .iter()
                .find(|schema| schema.name == matched.native_project)?;
            Some(ExportedNativeProject {
                native_project: schema.name.clone(),
                package: matched.package,
                manifests: schema.manifests.clone(),
                export_roots: schema.export_roots.clone(),
                export_workspace: schema.export_workspace,
                export_manifest_filter: schema.export_manifest_filter.clone(),
                export_filtered_manifests: schema.export_filtered_manifests.clone(),
                export_markers: if schema.export_workspace {
                    matched.markers
                } else {
                    Vec::new()
                },
                skipped_dirs: schema.input_exclude.clone(),
            })
        })
        .collect();
    Ok(Discovered {
        workspace: directory.to_path_buf(),
        projects,
        markers: Vec::new(),
    })
}

/// Copy one file, removing credentials from any URL in it when it is text.
fn copy_scrubbed(source: &Path, destination: &Path) -> Result<()> {
    let small = std::fs::metadata(source)
        .map_err(|error| read_error(source, error))?
        .len()
        <= MAX_SCRUBBED_FILE_BYTES;
    let text = if small {
        std::fs::read(source)
            .map_err(|error| read_error(source, error))
            .map(|bytes| String::from_utf8(bytes).ok())?
    } else {
        None
    };
    match text {
        Some(text) => std::fs::write(destination, without_url_credentials(&text)),
        None => std::fs::copy(source, destination).map(|_| ()),
    }
    .map_err(|error| write_error(destination, error))
}

/// `text` with the user information of every `scheme://user:secret@host` URL
/// replaced, so a registry or mirror URL keeps its host but not its secret.
#[must_use]
pub fn without_url_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find("://") {
        let (before, after) = rest.split_at(index + 3);
        out.push_str(before);
        let authority_end = after
            .find(|c: char| {
                matches!(c, '/' | '?' | '#') || c.is_whitespace() || "\"'`<>".contains(c)
            })
            .unwrap_or(after.len());
        match after[..authority_end].rfind('@') {
            Some(at) => {
                out.push_str("<redacted>");
                rest = &after[at..];
            }
            None => rest = after,
        }
    }
    out.push_str(rest);
    out
}

fn union<'a>(lists: impl Iterator<Item = &'a Vec<String>>) -> Vec<String> {
    lists
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn slash_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

fn read_error(path: &Path, source: std::io::Error) -> Error {
    Error::Read {
        path: path.display().to_string(),
        source,
    }
}

fn write_error(path: &Path, source: std::io::Error) -> Error {
    read_error(path, source)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, contents: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn export(root: &Path) -> (NativeProjectExport, tempfile::TempDir) {
        let output = tempfile::tempdir().unwrap();
        (export_native_projects(root, output.path()).unwrap(), output)
    }

    #[test]
    fn manifests_keep_their_contents_and_sources_become_empty_placeholders() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        write(
            root,
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\", \"vendor/*\"]\n",
        );
        write(root, "crates/app/Cargo.toml", "[package]\nname = \"app\"\n");
        write(root, "crates/app/src/main.rs", "fn secret() {}\n");
        write(
            root,
            "vendor/shim/Cargo.toml",
            "[package]\nname = \"shim\"\n",
        );
        let checksum = r#"{"files":{},"package":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
        write(root, "vendor/shim/.cargo-checksum.json", checksum);
        write(root, "target/debug/app", "binary");
        write(root, ".git/HEAD", "ref: refs/heads/main\n");

        let (export, output) = export(root);

        assert!(export.copied.contains(&"crates/app/Cargo.toml".to_string()));
        // `vendor` is excluded from discovery but holds a resolver input.
        assert!(export
            .copied
            .contains(&"vendor/shim/Cargo.toml".to_string()));
        assert_eq!(
            std::fs::read_to_string(output.path().join("vendor/shim/.cargo-checksum.json"))
                .unwrap(),
            checksum
        );
        assert_eq!(export.redacted, ["crates/app/src/main.rs"]);
        assert_eq!(
            std::fs::read(output.path().join("crates/app/src/main.rs")).unwrap(),
            b""
        );
        assert!(!output.path().join("target").exists());
        assert!(!output.path().join(".git").exists());
    }

    #[test]
    fn a_root_manifest_is_exported_with_a_nested_native_project() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        write(root, "struo.toml", "[modules]\npaths = [\"defs.star\"]\n");
        write(root, "defs.star", "x = 1\n");
        write(root, "tools/Cargo.toml", "[package]\nname = \"tools\"\n");
        write(root, "struo.lock/crates/tools/serde.toml", "[\"1.0.0\"]\n");

        let (export, output) = export(root);

        assert!(export.copied.contains(&"struo.toml".to_string()));
        assert!(export.copied.contains(&"defs.star".to_string()));
        assert!(output.path().join("struo.toml").is_file());
        assert!(export
            .copied
            .contains(&"struo.lock/crates/tools/serde.toml".to_string()));
    }

    #[test]
    fn committed_toolchain_facts_and_their_sidecars_are_copied() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        write(
            root,
            "struo.toml",
            "[toolchains.compiler-12]\nfamily = \"fixture\"\nfacts = \"toolchains/compiler-12.facts.json\"\n",
        );
        let record = r#"{"format":1,"sidecars":[{"name":"sdks","path":"compiler-12.sdks.json","sha256":"x"},{"name":"escape","path":"../struo.toml","sha256":"x"}]}"#;
        write(root, "toolchains/compiler-12.facts.json", record);
        write(root, "toolchains/compiler-12.sdks.json", "{\"sdk\":1}");
        write(root, "toolchains/unlisted.json", "{}");
        write(root, "tools/Cargo.toml", "[package]\nname = \"tools\"\n");

        let (export, output) = export(root);

        for copied in [
            "toolchains/compiler-12.facts.json",
            "toolchains/compiler-12.sdks.json",
        ] {
            assert!(export.copied.contains(&copied.to_string()), "{copied}");
        }
        assert_eq!(
            std::fs::read_to_string(output.path().join("toolchains/compiler-12.facts.json"))
                .unwrap(),
            record
        );
        assert!(!export
            .copied
            .contains(&"toolchains/unlisted.json".to_string()));
    }

    #[test]
    fn explicit_export_roots_keep_graph_inputs_without_exporting_sibling_caches() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        write(root, "struo.toml", "[modules]\npaths = ['native.star']\n");
        write(
            root,
            "native.star",
            r#"
native_part = target_kind()
native = native_project(
    target_kind = "native_part", markers = ["project.native"],
    input_exclude = ["cache"], manifests = ["**/*.native"],
    export_roots = ["cache/graph", "cache/sources", "cache/linked/graph", ".git/graph", "cache\\.git", "cache\\.struo"],
)
"#,
        );
        write(root, "project.native", "root");
        write(root, "cache/graph/dependency.native", "dependency");
        write(root, "cache/sources/source.txt", "private implementation");
        write(root, "cache/graph/cache/output.native", "nested cache");
        write(root, "cache/unrelated/cache.native", "unrelated cache");
        write(root, ".git/graph/secret.native", "private git metadata");
        write(root, "cache/.git/secret.native", "private git metadata");
        write(root, "cache/.struo/secret.native", "private runtime state");
        #[cfg(unix)]
        let _outside = {
            let outside = tempfile::tempdir().unwrap();
            write(
                outside.path(),
                "graph/secret.native",
                "outside the workspace",
            );
            std::os::unix::fs::symlink(outside.path(), root.join("cache/linked")).unwrap();
            outside
        };

        let (export, output) = export(root);

        assert!(export.discovery_error.is_none());
        assert_eq!(
            std::fs::read_to_string(output.path().join("cache/graph/dependency.native")).unwrap(),
            "dependency"
        );
        assert_eq!(
            std::fs::read(output.path().join("cache/sources/source.txt")).unwrap(),
            b""
        );
        assert!(!output.path().join("cache/unrelated").exists());
        assert!(!output.path().join("cache/graph/cache").exists());
        assert!(!output.path().join("cache/linked").exists());
        assert!(!output.path().join(".git").exists());
        assert!(!output.path().join("cache/.git").exists());
        assert!(!output.path().join("cache/.struo").exists());
    }

    #[test]
    fn a_broken_module_is_recorded_and_the_manifest_still_exported() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        write(
            root,
            "struo.toml",
            "[modules]\npaths = [\"missing.star\"]\n",
        );

        let (export, _output) = export(root);

        assert!(export.discovery_error.unwrap().contains("missing.star"));
        assert_eq!(export.copied, ["struo.toml"]);
    }

    #[test]
    fn url_credentials_are_removed_and_hosts_kept() {
        assert_eq!(
            without_url_credentials(
                "index = \"https://user:pa@ss@registry.example/x\"\nsite = https://example.com/a@b"
            ),
            "index = \"https://<redacted>@registry.example/x\"\nsite = https://example.com/a@b"
        );
    }
}
