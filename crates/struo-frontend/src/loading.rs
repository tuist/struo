use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{Error, Result};

mod encoding;
mod memory;
mod reading;
mod resolver;
pub(crate) use encoding::bounded_strings;
use encoding::{bounded_json, bounded_native_schemas};
pub use reading::WorkspaceReading;

const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_RECORD_BYTES: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 16_384;
const MAX_MEMBERSHIPS: usize = 128;
// Includes retained trees, bounded decoding, copy-on-write and serialization scratch.
const ADMISSION_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct LoadingInputs(Arc<LoadingData>);

#[derive(Debug, Default, Serialize)]
struct LoadingData {
    files: BTreeMap<String, Option<String>>,
    paths: BTreeMap<String, bool>,
    membership: Vec<LoadingMembership>,
    #[serde(skip)]
    admission: Option<std::sync::Mutex<memory::Memory>>,
    #[serde(skip)]
    bytes: usize,
}

impl PartialEq for LoadingInputs {
    fn eq(&self, other: &Self) -> bool {
        self.0.files == other.0.files
            && self.0.paths == other.0.paths
            && self.0.membership == other.0.membership
    }
}

impl Eq for LoadingInputs {}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LoadingMembership {
    Modules {
        root: String,
        paths: Vec<String>,
    },
    Manifests {
        root: String,
        include: Vec<String>,
        exclude: Vec<String>,
        paths: Vec<String>,
    },
    ResolverFiles {
        root: String,
        package: String,
        include: Vec<String>,
        exclude: Vec<String>,
        paths: Vec<String>,
    },
    NativeProjects {
        root: String,
        include: Vec<String>,
        exclude: Vec<String>,
        schemas: String,
        matches: String,
    },
}

impl LoadingMembership {
    fn check_bounds(&self) -> Result<()> {
        let lists: &[&[String]] = match self {
            Self::Modules { paths, .. } => &[paths],
            Self::Manifests {
                include,
                exclude,
                paths,
                ..
            }
            | Self::ResolverFiles {
                include,
                exclude,
                paths,
                ..
            } => &[include, exclude, paths],
            Self::NativeProjects {
                include, exclude, ..
            } => &[include, exclude],
        };
        if lists.iter().any(|list| list.len() > MAX_ENTRIES) {
            return Err(changed("loading membership exceeds its entry budget"));
        }
        serde_json::to_writer(SizeLimit(0), self).map_err(|error| serialization_error(&error))
    }

    /// Ask the filesystem whether this membership is what it was recorded as.
    fn validate_current(&self) -> Result<()> {
        match self {
            LoadingMembership::Modules { root, paths } => {
                let actual = crate::modules::module_file_paths(Path::new(root))?;
                if &actual != paths {
                    return Err(changed(root));
                }
            }
            LoadingMembership::Manifests {
                root,
                include,
                exclude,
                paths,
            } => {
                let scan = crate::workspace::WorkspaceScan::from_patterns(include, exclude)?;
                let actual = crate::workspace::manifest_entries(Path::new(root), &scan)?;
                let actual = actual
                    .iter()
                    .map(|(_, path)| absolute(path))
                    .collect::<Result<Vec<_>>>()?;
                if &actual != paths {
                    return Err(changed(root));
                }
            }
            LoadingMembership::NativeProjects {
                root,
                include,
                exclude,
                schemas,
                matches,
            } => {
                let scan = crate::workspace::WorkspaceScan::from_patterns(include, exclude)?;
                let schemas = bounded_native_schemas(schemas)?;
                let (actual, _) = crate::native_project::discover_recorded_membership(
                    Path::new(root),
                    &schemas,
                    &scan,
                )?;
                if bounded_json(&actual)? != *matches {
                    return Err(changed(root));
                }
            }
            LoadingMembership::ResolverFiles {
                root,
                package,
                include,
                exclude,
                paths,
            } => resolver::validate_resolver_files(
                Path::new(root),
                package,
                include,
                exclude,
                paths,
            )?,
        }
        Ok(())
    }
}

impl LoadingInputs {
    pub fn validate_resource_pool(&self, resources: &Arc<struo_core::ResourcePool>) -> Result<()> {
        if self.0.admission.as_ref().is_some_and(|memory| {
            !memory
                .lock()
                .expect("loading memory lock")
                .belongs_to(resources)
        }) {
            return Err(changed(
                "loading admission pool changed while provenance is retained",
            ));
        }
        Ok(())
    }

    fn admitted(&mut self) -> Result<&mut LoadingData> {
        if Arc::get_mut(&mut self.0).is_none() {
            let admission = memory::Memory::reserve()?;
            self.0 = Arc::new(LoadingData {
                files: self.0.files.clone(),
                paths: self.0.paths.clone(),
                membership: self.0.membership.clone(),
                admission: Some(std::sync::Mutex::new(admission)),
                bytes: self.0.bytes,
            });
        }
        let data = Arc::get_mut(&mut self.0).expect("loading record is exclusively owned");
        if let Some(memory) = &mut data.admission {
            memory.get_mut().expect("loading memory lock").expand()?;
        } else {
            data.admission = Some(std::sync::Mutex::new(memory::Memory::reserve()?));
        }
        Ok(data)
    }

    pub fn read_configuration(&mut self, path: &Path) -> Result<Option<String>> {
        let _scratch = reserve()?;
        if self.0.admission.is_none() {
            self.admitted()?;
        }
        let source = read_bounded(path)?;
        let digest = source.as_ref().map(|source| sha256(source.as_bytes()));
        self.record_file_with_scratch(path, digest)?;
        Ok(source)
    }

    pub(crate) fn record_file(&mut self, path: &Path, digest: Option<String>) -> Result<()> {
        let _scratch = reserve()?;
        self.record_file_with_scratch(path, digest)
    }

    fn record_file_with_scratch(&mut self, path: &Path, digest: Option<String>) -> Result<()> {
        let path = absolute(path)?;
        if let Some(previous) = self.0.files.get(&path) {
            if previous != &digest {
                return Err(changed(&path));
            }
        } else {
            self.check_addition((&path, &digest), 1)?;
            self.admitted()?.files.insert(path, digest);
        }
        Ok(())
    }

    pub(crate) fn path_exists(&mut self, path: &Path) -> Result<bool> {
        let _scratch = reserve()?;
        let exists = path.try_exists().map_err(|source| Error::Read {
            path: path.display().to_string(),
            source,
        })?;
        let key = absolute(path)?;
        if self
            .0
            .paths
            .get(&key)
            .is_some_and(|previous| *previous != exists)
        {
            return Err(changed(&key));
        }
        if !self.0.paths.contains_key(&key) {
            self.check_addition((&key, exists), 1)?;
            self.admitted()?.paths.insert(key, exists);
        }
        if !exists && path.file_name() == Some(std::ffi::OsStr::new(crate::TOML_BUILD_FILE_NAME)) {
            self.record_file_with_scratch(path, None)?;
        }
        self.check_entry_limit()?;
        Ok(exists)
    }

    pub fn merge(&mut self, other: &Self) -> Result<()> {
        if Arc::ptr_eq(&self.0, &other.0) {
            return Ok(());
        }
        let _scratch = reserve()?;
        for (path, digest) in &other.0.files {
            self.record_file_with_scratch(Path::new(path), digest.clone())?;
        }
        for (path, exists) in &other.0.paths {
            if self
                .0
                .paths
                .get(path)
                .is_some_and(|previous| previous != exists)
            {
                return Err(changed(path));
            }
            if !self.0.paths.contains_key(path) {
                self.check_addition((path, exists), 1)?;
                self.admitted()?.paths.insert(path.clone(), *exists);
            }
        }
        for membership in &other.0.membership {
            self.record_membership(membership.clone())?;
        }
        self.check_entry_limit()
    }

    /// The workspace-relative paths of every file graph loading read or
    /// found missing under `root`: manifests, modules and resolver sources.
    pub fn workspace_files(&self, root: &Path) -> Result<Vec<String>> {
        let root = PathBuf::from(absolute(root)?);
        Ok(self
            .0
            .files
            .keys()
            .filter_map(|path| {
                let relative = Path::new(path).strip_prefix(&root).ok()?;
                Some(relative.to_string_lossy().replace('\\', "/"))
            })
            .collect())
    }

    pub fn configuration_preimages(&self, root: &Path) -> Result<BTreeMap<String, Option<String>>> {
        let root = PathBuf::from(absolute(root)?);
        Ok(self
            .0
            .files
            .iter()
            .filter_map(|(path, digest)| {
                let path = Path::new(path);
                if path.file_name() != Some(std::ffi::OsStr::new(crate::TOML_BUILD_FILE_NAME))
                    && path.file_name()
                        != Some(std::ffi::OsStr::new(crate::STARLARK_BUILD_FILE_NAME))
                {
                    return None;
                }
                let relative = path.strip_prefix(&root).ok()?;
                Some((
                    relative.to_string_lossy().replace('\\', "/"),
                    digest.clone(),
                ))
            })
            .collect())
    }

    pub(crate) fn record_manifests(
        &mut self,
        root: &Path,
        scan: &crate::workspace::WorkspaceScan,
        entries: &[(String, PathBuf)],
    ) -> Result<()> {
        let _scratch = reserve()?;
        if entries.len() > MAX_ENTRIES {
            return Err(changed("manifest membership exceeds its entry budget"));
        }
        let (include, exclude) = scan.patterns();
        let mut paths = Vec::new();
        let mut bytes = SizeLimit(0);
        for (_, path) in entries {
            let path = absolute(path)?;
            serde_json::to_writer(&mut bytes, &path)
                .map_err(|error| serialization_error(&error))?;
            paths.push(path);
        }
        self.record_observed_membership(LoadingMembership::Manifests {
            root: absolute(root)?,
            include,
            exclude,
            paths,
        })
    }

    pub(crate) fn record_modules<'a>(
        &mut self,
        root: &Path,
        paths: impl Iterator<Item = &'a String>,
    ) -> Result<()> {
        let _scratch = reserve()?;
        let mut retained = Vec::new();
        let mut bytes = SizeLimit(0);
        for path in paths {
            if retained.len() >= MAX_ENTRIES {
                return Err(changed("module membership exceeds its entry budget"));
            }
            serde_json::to_writer(&mut bytes, path).map_err(|error| serialization_error(&error))?;
            retained.push(path.clone());
        }
        self.record_observed_membership(LoadingMembership::Modules {
            root: absolute(root)?,
            paths: retained,
        })
    }

    pub(crate) fn record_native_projects(
        &mut self,
        root: &Path,
        scan: &crate::workspace::WorkspaceScan,
        schemas: &[crate::native_project::NativeProjectSchema],
        matches: &[crate::native_project::NativeProjectMatch],
    ) -> Result<()> {
        let _scratch = reserve()?;
        if schemas.len() > MAX_ENTRIES || matches.len() > MAX_ENTRIES {
            return Err(changed("native membership exceeds its entry budget"));
        }
        let (include, exclude) = scan.patterns();
        let schemas = bounded_json(schemas)?;
        let matches = bounded_json(matches)?;
        self.record_observed_membership(LoadingMembership::NativeProjects {
            root: absolute(root)?,
            include,
            exclude,
            schemas,
            matches,
        })
    }

    fn record_observed_membership(&mut self, membership: LoadingMembership) -> Result<()> {
        membership.check_bounds()?;
        reading::note_confirmed("membership", &membership);
        self.record_membership(membership)
    }

    fn record_membership(&mut self, membership: LoadingMembership) -> Result<()> {
        membership.check_bounds()?;
        if !self.0.membership.contains(&membership) {
            if self.0.membership.len() >= MAX_MEMBERSHIPS {
                return Err(changed(
                    "loading input record exceeds its membership budget",
                ));
            }
            self.check_addition(&membership, 0)?;
            self.admitted()?.membership.push(membership);
        }
        self.check_entry_limit()
    }

    fn check_entry_limit(&self) -> Result<()> {
        if self.0.files.len() + self.0.paths.len() > MAX_ENTRIES
            || self.0.membership.len() > MAX_MEMBERSHIPS
        {
            return Err(changed("loading input record exceeds its entry budget"));
        }
        Ok(())
    }

    fn check_addition(&mut self, value: impl Serialize, entries: usize) -> Result<()> {
        if self.0.files.len() + self.0.paths.len() + entries > MAX_ENTRIES {
            return Err(changed("loading input record exceeds its entry budget"));
        }
        let mut limit = SizeLimit(self.0.bytes + 64);
        serde_json::to_writer(&mut limit, &value).map_err(|error| serialization_error(&error))?;
        self.admitted()?.bytes = limit.0;
        Ok(())
    }

    pub fn validate_current(&self) -> Result<()> {
        self.check_entry_limit()?;
        serde_json::to_writer(SizeLimit(0), self).map_err(|error| serialization_error(&error))?;
        let scratch = reserve()?;
        for (path, expected) in &self.0.files {
            reading::confirm("file", &(path, expected), || {
                let actual = read_bounded_bytes(Path::new(path))?.map(|source| sha256(&source));
                if &actual == expected {
                    Ok(())
                } else {
                    Err(changed(path))
                }
            })?;
        }
        for (path, expected) in &self.0.paths {
            reading::confirm("path", &(path, expected), || {
                let actual = Path::new(path).try_exists().map_err(|source| Error::Read {
                    path: path.clone(),
                    source,
                })?;
                if &actual == expected {
                    Ok(())
                } else {
                    Err(changed(path))
                }
            })?;
        }
        for membership in &self.0.membership {
            reading::confirm("membership", membership, || membership.validate_current())?;
        }
        drop(scratch);
        self.compact();
        Ok(())
    }

    /// [`Self::validate_current`] when the caller knows only `changed` paths
    /// inside `workspace` moved since this record was last verified.
    pub fn validate_current_with_changes(
        &self,
        workspace: &Path,
        changed_paths: &BTreeSet<String>,
    ) -> Result<()> {
        self.check_entry_limit()?;
        serde_json::to_writer(SizeLimit(0), self).map_err(|error| serialization_error(&error))?;
        let scratch = reserve()?;
        let mut roots = vec![workspace.to_string_lossy().into_owned()];
        if let Ok(resolved) = absolute(workspace) {
            if !roots.contains(&resolved) {
                roots.push(resolved);
            }
        }
        let all_existing_regular_files = changed_paths.iter().all(|relative| {
            std::fs::symlink_metadata(workspace.join(relative))
                .is_ok_and(|metadata| metadata.is_file())
        });
        for (path, expected) in &self.0.files {
            if let Some(relative) = workspace_relative(path, &roots) {
                if !path_touched(&relative, changed_paths) {
                    continue;
                }
            }
            reading::confirm("file", &(path, expected), || {
                let actual = read_bounded_bytes(Path::new(path))?.map(|source| sha256(&source));
                if &actual == expected {
                    Ok(())
                } else {
                    Err(changed(path))
                }
            })?;
        }
        for (path, expected) in &self.0.paths {
            if let Some(relative) = workspace_relative(path, &roots) {
                if !path_touched(&relative, changed_paths) {
                    continue;
                }
            }
            reading::confirm("path", &(path, expected), || {
                let actual = Path::new(path).try_exists().map_err(|source| Error::Read {
                    path: path.clone(),
                    source,
                })?;
                if &actual == expected {
                    Ok(())
                } else {
                    Err(changed(path))
                }
            })?;
        }
        for membership in &self.0.membership {
            if all_existing_regular_files && membership_untouched(membership, &roots, changed_paths)
            {
                continue;
            }
            reading::confirm("membership", membership, || membership.validate_current())?;
        }
        drop(scratch);
        self.compact();
        Ok(())
    }
}

fn workspace_relative(path: &str, roots: &[String]) -> Option<String> {
    roots.iter().find_map(|root| {
        path.strip_prefix(root.as_str())
            .and_then(|rest| rest.strip_prefix(['/', '\\']))
            .map(|relative| relative.replace('\\', "/"))
    })
}

fn path_touched(relative: &str, changed_paths: &BTreeSet<String>) -> bool {
    if changed_paths.is_empty() {
        return false;
    }
    if changed_paths.contains(relative) {
        return true;
    }
    changed_paths.iter().any(|entry| {
        relative
            .strip_prefix(entry.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
            || entry
                .strip_prefix(relative)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn membership_untouched(
    membership: &LoadingMembership,
    roots: &[String],
    changed_paths: &BTreeSet<String>,
) -> bool {
    let any_recorded_touched = |paths: &[String]| {
        paths.iter().any(|path| {
            let relative =
                workspace_relative(path, roots).unwrap_or_else(|| path.replace('\\', "/"));
            path_touched(&relative, changed_paths)
        })
    };
    match membership {
        LoadingMembership::Modules { root, paths } => {
            roots.iter().any(|candidate| candidate == root)
                && !any_recorded_touched(paths)
                && !changed_paths.iter().any(|path| {
                    Path::new(path)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("star"))
                })
        }
        LoadingMembership::Manifests { root, paths, .. } => {
            roots.iter().any(|candidate| candidate == root)
                && !any_recorded_touched(paths)
                && !changed_paths.iter().any(|path| {
                    Path::new(path)
                        .file_name()
                        .is_some_and(|name| name == "struo.toml")
                })
        }
        LoadingMembership::ResolverFiles {
            root,
            package,
            include,
            paths,
            ..
        } => {
            roots.iter().any(|candidate| candidate == root)
                && !any_recorded_touched(paths)
                && !crate::analysis::expansion_could_differ(changed_paths, "glob", package, include)
        }
        LoadingMembership::NativeProjects { .. } => false,
    }
}

struct SizeLimit(usize);

fn reserve() -> Result<struo_core::ResourcePermit> {
    crate::analysis::analysis_resource_pool().try_reserve_memory(ADMISSION_BYTES)
        .ok_or_else(|| Error::Eval { path: "workspace loading".into(), message: format!("loading input snapshot requires a {ADMISSION_BYTES}-byte memory reservation; increase --memory-limit or reduce the workspace") })
}

impl std::io::Write for SizeLimit {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_add(bytes.len())
            .ok_or_else(|| std::io::Error::other("loading record size overflow"))?;
        if self.0 > MAX_RECORD_BYTES {
            return Err(std::io::Error::other(
                "loading record exceeds its byte budget",
            ));
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn read_bounded(path: &Path) -> Result<Option<String>> {
    read_bounded_bytes(path)?
        .map(|bytes| {
            String::from_utf8(bytes).map_err(|source| Error::Read {
                path: path.display().to_string(),
                source: std::io::Error::new(std::io::ErrorKind::InvalidData, source),
            })
        })
        .transpose()
}

fn read_bounded_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(Error::Read {
                path: path.display().to_string(),
                source,
            })
        }
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|source| Error::Read {
            path: path.display().to_string(),
            source,
        })?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(changed(&format!(
            "{} exceeds the configuration byte budget",
            path.display()
        )));
    }
    Ok(Some(bytes))
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn absolute(path: &Path) -> Result<String> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| Error::Read {
                path: path.display().to_string(),
                source,
            })?
            .join(path)
    };
    Ok(path.to_string_lossy().into_owned())
}

fn serialization_error(error: &serde_json::Error) -> Error {
    Error::Eval {
        path: "workspace loading".into(),
        message: error.to_string(),
    }
}

fn changed(path: &str) -> Error {
    Error::Analysis { source: Box::new(crate::analysis::AnalysisFailure {
        diagnostic: crate::Diagnostic::new("loading_snapshot_changed", format!("configuration or discovery inputs changed while loading `{path}`; retry the command")),
    }) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absence_round_trips_and_repeated_reads_cannot_change_preimages() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("struo.toml");
        let mut loading = LoadingInputs::default();
        assert!(loading.read_configuration(&path).unwrap().is_none());
        let restored: LoadingInputs =
            serde_json::from_str(&serde_json::to_string(&loading).unwrap()).unwrap();
        assert_eq!(restored, loading);
        assert_eq!(
            restored.configuration_preimages(temp.path()).unwrap()["struo.toml"],
            None
        );
        std::fs::write(&path, "[workspace]\n").unwrap();
        assert!(loading.read_configuration(&path).is_err());
        assert!(restored.validate_current().is_err());
        let mut current = LoadingInputs::default();
        current.read_configuration(&path).unwrap();
        assert!(current.merge(&restored).is_err());
    }

    #[test]
    fn new_package_configuration_invalidates_recorded_membership() {
        let temp = tempfile::tempdir().unwrap();
        let mut loading = LoadingInputs::default();
        let scan =
            crate::workspace::load_workspace_scan_recorded(temp.path(), &mut loading).unwrap();
        let entries = crate::workspace::manifest_entries(temp.path(), &scan).unwrap();
        loading
            .record_manifests(temp.path(), &scan, &entries)
            .unwrap();
        loading.validate_current().unwrap();
        std::fs::create_dir(temp.path().join("package")).unwrap();
        std::fs::write(temp.path().join("package/struo.toml"), "").unwrap();
        assert!(loading.validate_current().is_err());
    }

    #[test]
    fn shared_configuration_reads_require_scratch_admission() {
        let pool = Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, 2 * ADMISSION_BYTES + 1024),
        ));
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("struo.toml");
        std::fs::write(&path, "[workspace]\n").unwrap();
        crate::analysis::with_analysis_resources_blocking(pool.clone(), || {
            let mut loading = LoadingInputs::default();
            loading.read_configuration(&path).unwrap();
            let occupied = pool.try_reserve_memory(ADMISSION_BYTES).unwrap();
            std::thread::scope(|scope| {
                for _ in 0..8 {
                    let pool = pool.clone();
                    let mut reader = loading.clone();
                    let path = &path;
                    scope.spawn(move || {
                        crate::analysis::with_analysis_resources_blocking(pool, || {
                            let error = reader.read_configuration(path).unwrap_err();
                            assert!(error.to_string().contains("memory reservation"), "{error}");
                        });
                    });
                }
            });
            drop(occupied);
            assert_eq!(
                loading.read_configuration(&path).unwrap().unwrap(),
                "[workspace]\n"
            );
        });
    }

    #[test]
    fn validated_loading_keeps_provenance_without_retaining_parsing_scratch() {
        let required = 2_u64 << 30;
        let pool = Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, required + (192 << 20)),
        ));
        crate::analysis::with_analysis_resources_blocking(pool.clone(), || {
            let temp = tempfile::tempdir().unwrap();
            let mut snapshots = Vec::new();
            for name in ["configuration", "native", "graph", "discovery"] {
                let mut loading = LoadingInputs::default();
                loading.read_configuration(&temp.path().join(name)).unwrap();
                loading.validate_current().unwrap();
                snapshots.push(loading);
            }
            let clone = snapshots[0].clone();
            let action = pool
                .try_reserve_memory(required)
                .expect("validated loading must not keep four parsing allowances");
            assert!(snapshots[0]
                .read_configuration(&temp.path().join("new"))
                .is_err());
            assert!(snapshots[1]
                .read_configuration(&temp.path().join("new"))
                .is_err());
            drop(action);
            snapshots[0]
                .read_configuration(&temp.path().join("new"))
                .unwrap();
            std::fs::write(temp.path().join("configuration"), "changed").unwrap();
            assert!(clone.validate_current().is_err());
            assert!(snapshots[0].validate_current().is_err());
            assert!(snapshots[1]
                .validate_resource_pool(&Arc::new(struo_core::ResourcePool::new(pool.limits()),))
                .is_err());
            drop(snapshots);
            let almost_all = pool.limits().memory_bytes - 1024;
            assert!(pool.try_reserve_memory(almost_all).is_none());
            drop(clone);
            assert!(pool.try_reserve_memory(almost_all).is_some());
        });
    }

    #[test]
    fn validation_releases_scratch_before_replacing_retained_admission() {
        let pool = Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, 2 * ADMISSION_BYTES + 256),
        ));
        crate::analysis::with_analysis_resources_blocking(pool.clone(), || {
            let temp = tempfile::tempdir().unwrap();
            let mut loading = LoadingInputs::default();
            loading
                .read_configuration(&temp.path().join("struo.toml"))
                .unwrap();
            loading.validate_current().unwrap();
            assert!(pool
                .try_reserve_memory(ADMISSION_BYTES + ADMISSION_BYTES / 2)
                .is_some());
        });
    }

    #[test]
    fn merging_compacted_records_admits_scratch_even_for_duplicate_membership() {
        let pool = Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, 4 * ADMISSION_BYTES),
        ));
        crate::analysis::with_analysis_resources_blocking(pool.clone(), || {
            let temp = tempfile::tempdir().unwrap();
            let mut loading = LoadingInputs::default();
            loading
                .record_modules(temp.path(), std::iter::empty())
                .unwrap();
            loading.validate_current().unwrap();
            let restored: LoadingInputs =
                serde_json::from_str(&serde_json::to_string(&loading).unwrap()).unwrap();
            restored.validate_current().unwrap();
            let pressure = pool.try_reserve_memory(3 * ADMISSION_BYTES).unwrap();
            assert!(loading.merge(&restored).is_err());
            assert_eq!(loading, restored);
            drop(pressure);
            loading.merge(&restored).unwrap();
            loading.validate_current().unwrap();
            assert_eq!(loading, restored);
        });
    }

    #[test]
    fn retained_snapshots_are_admitted_and_clones_share_reservations() {
        let pool = Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, 2 * ADMISSION_BYTES + 1024),
        ));
        crate::analysis::with_analysis_resources_blocking(pool.clone(), || {
            let temp = tempfile::tempdir().unwrap();
            let mut loading = LoadingInputs::default();
            loading.validate_resource_pool(&pool).unwrap();
            loading
                .read_configuration(&temp.path().join("struo.toml"))
                .unwrap();
            let occupied = pool.try_reserve_memory(ADMISSION_BYTES).unwrap();
            let cloned = loading.clone();
            assert!(Arc::ptr_eq(&loading.0, &cloned.0));
            cloned.validate_resource_pool(&pool).unwrap();
            assert!(cloned
                .validate_resource_pool(&Arc::new(struo_core::ResourcePool::new(
                    pool.limits().clone(),
                )))
                .is_err());
            assert!(LoadingInputs::default()
                .read_configuration(&temp.path().join("other"))
                .is_err());
            drop(loading);
            assert!(LoadingInputs::default()
                .read_configuration(&temp.path().join("other"))
                .is_err());
            drop(cloned);
            drop(occupied);
            LoadingInputs::default()
                .read_configuration(&temp.path().join("other"))
                .unwrap();
        });
    }

    #[test]
    fn validate_current_with_changes_skips_untouched_and_catches_touched_manifest() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(root.join("struo.toml"), "[workspace]\n").unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();

        let mut loading = LoadingInputs::default();
        loading
            .read_configuration(&root.join("struo.toml"))
            .unwrap();
        let scan = crate::workspace::load_workspace_scan_recorded(root, &mut loading).unwrap();
        let entries = crate::workspace::manifest_entries(root, &scan).unwrap();
        loading.record_manifests(root, &scan, &entries).unwrap();

        // Editing an unrelated source file must not invalidate recorded manifests.
        let mut changed = BTreeSet::from(["src/main.rs".to_string()]);
        loading
            .validate_current_with_changes(root, &changed)
            .unwrap();

        // Modifying a recorded configuration file and reporting it in `changed`
        // must fail incremental validation.
        std::fs::write(root.join("struo.toml"), "[workspace]\nexclude = [\"x\"]\n").unwrap();
        changed.insert("struo.toml".to_string());
        assert!(loading
            .validate_current_with_changes(root, &changed)
            .is_err());
    }
}
