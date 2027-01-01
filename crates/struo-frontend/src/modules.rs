//! Loading and composing Starlark graph modules.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

use crate::error::{Error, Result};
use crate::manifest::load_module_paths_toml_str;
use crate::STARLARK_BUILD_FILE_NAME;
use starlark::environment::{GlobalsBuilder, Module};
use starlark::eval::Evaluator;
use starlark::syntax::{self, AstModule, Dialect};
use starlark::values::dict::DictRef;
use starlark::values::list::ListRef;
use starlark::values::Value;

pub(crate) const BUILT_IN_MODULE_PATH: &str = "struo//prelude/all.star";
pub(crate) const COMBINED_MODULE_PATH: &str = "struo//modules/all.star";

const PRELUDE_INDEX_PATH: &str = "index.star";
const COMMON_PRELUDE_PATH: &str = "common.star";
static PRELUDE_SOURCES_DATA: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/prelude_sources.bin.zst"));
#[allow(clippy::unreadable_literal)]
const PRELUDE_SOURCE_ENTRIES: &[(&str, usize, usize)] =
    include!(concat!(env!("OUT_DIR"), "/prelude_source_entries.rs"));
static PRELUDE_SOURCE_CACHE: LazyLock<Box<[OnceLock<Box<str>>]>> = LazyLock::new(|| {
    (0..PRELUDE_SOURCE_ENTRIES.len())
        .map(|_| OnceLock::new())
        .collect()
});
static BUILT_IN_MODULE_SOURCE: LazyLock<String> = LazyLock::new(load_built_in_module_source);
static MATCHED_PRELUDE: LazyLock<Option<EmbeddedPrelude>> = LazyLock::new(|| {
    let embedded = EMBEDDED_PRELUDE?;
    let (digest, paths, _, _, _, _) = embedded;
    if blake3::hash(prelude_file(PRELUDE_INDEX_PATH)?.as_bytes()).as_bytes() != &digest {
        return None;
    }
    paths
        .iter()
        .all(|path| {
            PRELUDE_SOURCE_ENTRIES
                .binary_search_by_key(path, |(key, _, _)| *key)
                .is_ok()
        })
        .then_some(embedded)
});
static PRELUDE_INDEX: LazyLock<PreludeIndex> = LazyLock::new(|| {
    let Some((_, sources, dependencies, kinds, _, _)) = *MATCHED_PRELUDE else {
        return load_prelude_index();
    };
    for source in sources {
        validate_built_in_prelude_source_path(source);
    }
    let owned = |entries: IndexEntries| {
        entries
            .iter()
            .map(|(key, items)| {
                (
                    key.to_string(),
                    items.iter().map(ToString::to_string).collect(),
                )
            })
            .collect()
    };
    validate_prelude_index(
        sources.iter().map(ToString::to_string).collect(),
        owned(dependencies),
        &owned(kinds),
    )
});
type IndexEntries = &'static [(&'static str, &'static [&'static str])];
type EmbeddedPrelude = (
    [u8; 32],
    &'static [&'static str],
    IndexEntries,
    IndexEntries,
    [u8; 32],
    usize,
);
#[allow(unexpected_cfgs, clippy::unreadable_literal)]
const EMBEDDED_PRELUDE: Option<EmbeddedPrelude> = {
    #[cfg(struo_embedded_prelude_exports)]
    {
        include!(concat!(env!("OUT_DIR"), "/prelude_index.rs"))
    }
    #[cfg(not(struo_embedded_prelude_exports))]
    {
        None
    }
};
/// Per prelude file: its content digest and exported/defined names.
/// Declaration-only source lives in `PRELUDE_SOURCES` under `"declarations/<name>"`.
type EmbeddedSource = (
    &'static str,
    [u8; 32],
    &'static [&'static str],
    &'static [&'static str],
);
#[allow(unexpected_cfgs)]
const EMBEDDED_EXPORTS: &[EmbeddedSource] = {
    #[cfg(struo_embedded_prelude_exports)]
    {
        include!(concat!(env!("OUT_DIR"), "/prelude_exports.rs"))
    }
    #[cfg(not(struo_embedded_prelude_exports))]
    {
        &[]
    }
};
static SOURCE_BY_EXPORT: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let mut sources = BTreeMap::new();
    for path in &PRELUDE_INDEX.sources {
        let source = prelude_source(path);
        if let Some(names) = embedded_export_names(path, source) {
            for &name in names {
                sources.insert(name.to_owned(), path.clone());
            }
        } else {
            for name in builtin_exports::definitions(path, source) {
                sources.insert(name, path.clone());
            }
        }
    }
    sources
});

mod builtin_exports;
mod export_definitions;

fn embedded_export_names(path: &str, source: &str) -> Option<&'static [&'static str]> {
    embedded_definitions(path, source).map(|(exports, _)| exports)
}

/// The top-level functions of a built-in prelude file as read when Struo was
/// built, or `None` when `source` is not that file.
pub(crate) fn embedded_function_names(path: &str, source: &str) -> Option<&'static [&'static str]> {
    embedded_definitions(path, source).map(|(_, functions)| functions)
}

type EmbeddedNames = &'static [&'static str];

fn embedded_definitions(path: &str, source: &str) -> Option<(EmbeddedNames, EmbeddedNames)> {
    let (_, _, exports, functions) = embedded_source(path, source)?;
    Some((*exports, *functions))
}

fn embedded_source(path: &str, source: &str) -> Option<&'static EmbeddedSource> {
    let index = EMBEDDED_EXPORTS
        .binary_search_by(|(candidate, ..)| (*candidate).cmp(path))
        .ok()?;
    let entry = &EMBEDDED_EXPORTS[index];
    (blake3::hash(source.as_bytes()).as_bytes() == &entry.1).then_some(entry)
}

pub(crate) fn embedded_declarations(
    path: &str,
    source: &str,
) -> Option<(&'static str, EmbeddedNames)> {
    let (_, _, _, functions) = embedded_source(path, source)?;
    let declarations = prelude_file(&format!("declarations/{path}"))?;
    Some((declarations, *functions))
}

struct PreludeIndex {
    sources: Vec<String>,
    dependencies: BTreeMap<String, Vec<String>>,
    #[cfg(test)]
    target_kinds: BTreeMap<String, Vec<String>>,
    source_by_target_kind: BTreeMap<String, String>,
}

pub(crate) fn built_in_module_source() -> &'static str {
    LazyLock::force(&PRELUDE_INDEX);
    BUILT_IN_MODULE_SOURCE.as_str()
}

pub(crate) fn built_in_module_source_len() -> usize {
    if let Some((_, _, _, _, _, len)) = *MATCHED_PRELUDE {
        return len;
    }
    built_in_module_source().len()
}

pub(crate) fn built_in_module_source_digest() -> [u8; 32] {
    if let Some((_, _, _, _, digest, _)) = *MATCHED_PRELUDE {
        return digest;
    }
    *blake3::hash(built_in_module_source().as_bytes()).as_bytes()
}

pub(crate) fn is_built_in_module_source(source: &str) -> bool {
    source.len() == built_in_module_source_len() && source == built_in_module_source()
}

pub(crate) fn starts_with_built_in_module_source(source: &str) -> bool {
    source.len() >= built_in_module_source_len() && source.starts_with(built_in_module_source())
}

/// A prelude source as the files it was composed from, in evaluation order.
/// Built-in files are borrowed from the binary; only text the caller supplied
/// is copied.
pub(crate) fn prelude_source_chunks(source: &str) -> Vec<(&'static str, Cow<'static, str>)> {
    if source.contains(WORKSPACE_FILES) {
        return vec![(COMBINED_MODULE_PATH, Cow::Owned(source.to_owned()))];
    }
    let Some(suffix) = (source.len() >= built_in_module_source_len())
        .then(|| source.strip_prefix(built_in_module_source()))
        .flatten()
    else {
        return vec![(BUILT_IN_MODULE_PATH, Cow::Owned(source.to_owned()))];
    };
    let index: &'static PreludeIndex = &PRELUDE_INDEX;
    let mut chunks = index
        .sources
        .iter()
        .map(|path| (path.as_str(), Cow::Borrowed(prelude_source(path))))
        .collect::<Vec<_>>();
    if !suffix.is_empty() {
        chunks.push((COMBINED_MODULE_PATH, Cow::Owned(suffix.to_owned())));
    }
    chunks
}

pub(crate) fn common_module_source() -> &'static str {
    prelude_source(COMMON_PRELUDE_PATH)
}

pub(crate) fn combined_module_source_for_workspace_recorded(
    root: &Path,
    loading: &mut crate::LoadingInputs,
) -> Result<Cow<'static, str>> {
    let module_files = load_module_files_recorded(root, loading)?;
    Ok(combine_module_sources(
        built_in_module_source(),
        &module_files,
    ))
}

pub(crate) fn resolver_module_source(
    root: &Path,
    required: &BTreeSet<String>,
    loading: &mut crate::LoadingInputs,
) -> Result<Cow<'static, str>> {
    let module_files = load_module_files_recorded(root, loading)?;
    if module_files.is_empty()
        && required
            .iter()
            .all(|kind| PRELUDE_INDEX.source_by_target_kind.contains_key(kind))
    {
        Ok(Cow::Owned(built_in_analysis_module_source(required)))
    } else {
        Ok(combine_module_sources(
            built_in_module_source(),
            &module_files,
        ))
    }
}

pub(crate) fn combined_analysis_module_source_for_workspace_recorded(
    root: &Path,
    required_target_kinds: &BTreeSet<String>,
    loading: &mut crate::LoadingInputs,
) -> Result<(String, Option<BTreeSet<&'static str>>)> {
    let module_files = load_module_files_recorded(root, loading)?;
    let mut required = required_target_kinds.clone();
    for module_file in &module_files {
        required.extend(builtin_exports::references(
            &module_file.display_path,
            &module_file.source,
        )?);
        required.extend(
            builtin_exports::strings(&module_file.display_path, &module_file.source)?
                .into_iter()
                .filter(|name| PRELUDE_INDEX.source_by_target_kind.contains_key(name)),
        );
    }
    let (mut source, selected) = built_in_analysis_module_source_with_files(&required);
    append_module_sources(&mut source, &module_files);
    Ok((source, module_files.is_empty().then_some(selected)))
}

/// Every kind a manifest can declare without a module.
pub(crate) fn built_in_target_kind_names() -> impl Iterator<Item = &'static str> {
    PRELUDE_INDEX
        .source_by_target_kind
        .keys()
        .map(String::as_str)
}

pub(crate) fn target_kind_in_built_in_files(kind: &str, files: &BTreeSet<&'static str>) -> bool {
    PRELUDE_INDEX
        .source_by_target_kind
        .get(kind)
        .is_some_and(|path| files.contains(path.as_str()))
}

pub(crate) fn module_schema_context(
    path: &str,
    source: &str,
) -> Result<(String, BTreeSet<String>)> {
    let references = builtin_exports::references(path, source)?;
    Ok((
        built_in_analysis_module_source(&references),
        builtin_exports::definitions(path, source),
    ))
}

pub(crate) fn combine_module_sources<'a>(
    built_in: &'a str,
    module_files: &[ModuleFile],
) -> Cow<'a, str> {
    if module_files.is_empty() {
        return Cow::Borrowed(built_in);
    }
    let mut source = built_in.to_owned();
    append_module_sources(&mut source, module_files);
    Cow::Owned(source)
}

// The source also identifies cached analysis. Frame workspace files so a
// comment in one file cannot be mistaken for the start of another.
const WORKSPACE_FILES: &str = "\0struo workspace modules v1\0";
const WORKSPACE_PATH: &str = "workspace//";

pub(crate) fn local_callback(path: &str, name: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        !name.is_empty() && !name.contains(':'),
        "expected a local callback name, got `{name}`"
    );
    Ok(if path.starts_with(WORKSPACE_PATH) {
        format!("{path}:{name}")
    } else {
        name.to_owned()
    })
}

fn append_module_sources(source: &mut String, module_files: &[ModuleFile]) {
    if !module_files.is_empty() {
        source.push_str(WORKSPACE_FILES);
        source.push_str(
            &serde_json::to_string(module_files).expect("module paths and sources are strings"),
        );
    }
}

pub(crate) fn evaluate_source(module: &Module<'_>, path: &str, source: &str) -> anyhow::Result<()> {
    let globals = crate::analysis::globals_for_prelude();
    let evaluate = |scope: &Module<'_>, path: &str, text: &str| -> anyhow::Result<()> {
        let ast = AstModule::parse(path, text.to_owned(), &Dialect::Standard)
            .map_err(|error| anyhow::anyhow!("prelude parse failed: {error:?}"))?;
        Evaluator::new(scope)
            .eval_module(ast, &globals)
            .map_err(|error| anyhow::anyhow!("prelude eval failed: {error:?}"))?;
        Ok(())
    };
    let Some((prefix, files)) = source
        .split_once(WORKSPACE_FILES)
        .filter(|_| path == COMBINED_MODULE_PATH)
    else {
        return evaluate(module, path, source);
    };
    let files: Vec<ModuleFile> = serde_json::from_str(files)?;
    let builtins = Module::with_temp_heap(|scope| {
        evaluate(&scope, path, prefix)?;
        scope.freeze().map_err(|error| anyhow::anyhow!("{error:?}"))
    })?;
    for name in builtins.names() {
        let value = builtins.get(name.as_str())?;
        module.set(
            name.as_str(),
            module.heap().access_owned_frozen_value(&value),
        );
    }
    for file in files {
        let path = format!("{WORKSPACE_PATH}{}", file.display_path);
        let scope = Module::with_temp_heap(|scope| {
            scope.import_public_symbols(&builtins);
            for name in builtin_exports::references(&file.display_path, &file.source)? {
                if name.starts_with('_') {
                    if let Ok((value, _)) = builtins.get_any_visibility(&name) {
                        scope.set(&name, scope.heap().access_owned_frozen_value(&value));
                    }
                }
            }
            evaluate(&scope, &path, &file.source)?;
            scope.freeze().map_err(|error| anyhow::anyhow!("{error:?}"))
        })?;
        for name in scope.names() {
            let name = name.as_str();
            let owned = scope.get(name)?;
            let value = module.heap().access_owned_frozen_value(&owned);
            if is_target_kind_value(value) || is_native_project_value(value) {
                anyhow::ensure!(
                    module.get(name).is_none(),
                    "duplicate module export `{name}`"
                );
                module.set(name, value);
                if is_target_kind_value(value) {
                    let kind = target_kind(value, name).map_err(anyhow::Error::msg)?;
                    module.set(&format!("rule:{kind}"), module.heap().alloc(path.as_str()));
                }
                if is_native_project_value(value) {
                    module.set(
                        &format!("origin:{name}"),
                        module.heap().alloc(path.as_str()),
                    );
                }
            } else {
                module.set(&format!("{path}:{name}"), value);
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TargetKindExport<'v> {
    pub name: &'v str,
    pub value: Value<'v>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct NativeProjectExport<'v> {
    pub name: &'v str,
    pub value: Value<'v>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ModuleFile {
    pub(crate) display_path: String,
    pub(crate) source: String,
}

pub(crate) fn load_module_files(root: &Path) -> Result<Vec<ModuleFile>> {
    load_module_files_recorded(root, &mut crate::LoadingInputs::default())
}

pub(crate) fn load_module_files_recorded(
    root: &Path,
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<ModuleFile>> {
    let patterns = load_module_path_patterns_recorded(root, loading)?;
    let files = discover_module_files(root, patterns)?;
    loading.record_modules(root, files.keys())?;
    let module_files = files
        .into_iter()
        .map(|(display_path, path)| {
            let source = loading
                .read_configuration(&path)?
                .ok_or_else(|| Error::Read {
                    path: display_path.clone(),
                    source: std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "module vanished during loading",
                    ),
                })?;
            loading.record_file(
                &root.join(&display_path),
                Some(crate::loading::sha256(source.as_bytes())),
            )?;
            Ok(ModuleFile {
                display_path,
                source,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    for module_file in &module_files {
        validate_module_file_source(module_file)?;
    }
    Ok(module_files)
}

pub(crate) fn module_file_paths(root: &Path) -> Result<Vec<String>> {
    let mut patterns = crate::starlark_manifest::read_root_unrecorded(root)?
        .map(|source| load_module_paths_toml_str(STARLARK_BUILD_FILE_NAME, &source))
        .transpose()?
        .unwrap_or_default();
    patterns.extend(crate::starlark_manifest::loaded_rule_modules(root, None)?);
    Ok(discover_module_files(root, patterns)?.into_keys().collect())
}

fn discover_module_files(root: &Path, patterns: Vec<String>) -> Result<BTreeMap<String, PathBuf>> {
    let canonical_root = std::fs::canonicalize(root).map_err(|source| Error::Read {
        path: root.display().to_string(),
        source,
    })?;
    let mut files = BTreeMap::new();
    for pattern in patterns {
        validate_module_path_pattern(&pattern)?;
        let glob_pattern = root.join(&pattern);
        let glob_pattern = glob_pattern.to_string_lossy().into_owned();
        let mut matched = false;
        for entry in glob::glob(&glob_pattern).map_err(|source| Error::Eval {
            path: STARLARK_BUILD_FILE_NAME.to_string(),
            message: format!("invalid module path pattern `{pattern}`: {source}"),
        })? {
            let path = entry.map_err(|source| Error::Eval {
                path: STARLARK_BUILD_FILE_NAME.to_string(),
                message: format!("failed to resolve module path pattern `{pattern}`: {source}"),
            })?;
            let Some((display, canonical_path)) =
                resolve_module_file(root, &canonical_root, &path)?
            else {
                continue;
            };
            matched = true;
            files.entry(display).or_insert(canonical_path);
        }
        if !matched {
            return Err(Error::Eval {
                path: STARLARK_BUILD_FILE_NAME.to_string(),
                message: format!("module path pattern `{pattern}` did not match any files"),
            });
        }
    }

    Ok(files)
}

fn resolve_module_file(
    root: &Path,
    canonical_root: &Path,
    path: &Path,
) -> Result<Option<(String, PathBuf)>> {
    if !path.is_file() {
        return Ok(None);
    }
    let display_path = display_module_path(root, path);
    let canonical_path = std::fs::canonicalize(path).map_err(|source| Error::Read {
        path: display_path.clone(),
        source,
    })?;
    if !canonical_path.is_file() {
        return Ok(None);
    }
    if !canonical_path.starts_with(canonical_root) {
        return Err(Error::Eval {
            path: STARLARK_BUILD_FILE_NAME.to_string(),
            message: format!("module file `{display_path}` resolves outside the project root"),
        });
    }
    Ok(Some((display_path, canonical_path)))
}

fn validate_module_file_source(module_file: &ModuleFile) -> Result<()> {
    AstModule::parse(
        &module_file.display_path,
        module_file.source.clone(),
        &Dialect::Standard,
    )
    .map(|_| ())
    .map_err(|source| Error::Parse {
        path: module_file.display_path.clone(),
        message: format!("{source:?}"),
    })
}

fn load_module_path_patterns_recorded(
    root: &Path,
    loading: &mut crate::LoadingInputs,
) -> Result<Vec<String>> {
    let Some(src) = crate::starlark_manifest::read_root(root, loading)? else {
        return Ok(Vec::new());
    };
    let mut patterns = load_module_paths_toml_str(STARLARK_BUILD_FILE_NAME, &src)?;
    patterns.extend(crate::starlark_manifest::loaded_rule_modules(
        root,
        Some(loading),
    )?);
    Ok(patterns)
}

fn validate_module_path_pattern(pattern: &str) -> Result<()> {
    if pattern.trim().is_empty() {
        return Err(Error::Eval {
            path: STARLARK_BUILD_FILE_NAME.to_string(),
            message: "`modules.paths` entries must be non-empty".to_string(),
        });
    }
    let path = Path::new(pattern);
    if path.is_absolute() {
        return Err(Error::Eval {
            path: STARLARK_BUILD_FILE_NAME.to_string(),
            message: format!("module path `{pattern}` must be relative to the project root"),
        });
    }
    for component in path.components() {
        match component {
            Component::CurDir => {
                return Err(Error::Eval {
                    path: STARLARK_BUILD_FILE_NAME.to_string(),
                    message: format!("module path `{pattern}` must not contain `.` components"),
                });
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(Error::Eval {
                    path: STARLARK_BUILD_FILE_NAME.to_string(),
                    message: format!("module path `{pattern}` must stay inside the project root"),
                });
            }
            Component::Normal(name) if name == ".struo" => {
                return Err(Error::Eval {
                    path: STARLARK_BUILD_FILE_NAME.to_string(),
                    message: "module paths under `.struo` are reserved for Struo state".to_string(),
                });
            }
            Component::Normal(_) => {}
        }
    }
    Ok(())
}

fn display_module_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

pub(crate) fn exported_target_kind_values<'v>(module: &Module<'v>) -> Vec<TargetKindExport<'v>> {
    let mut target_kinds = module
        .names()
        .filter_map(|name| {
            let name = name.as_str();
            if name.starts_with('_') {
                return None;
            }
            let value = module.get(name)?;
            is_target_kind_value(value).then_some(TargetKindExport { name, value })
        })
        .collect::<Vec<_>>();
    target_kinds.sort_unstable_by(|a, b| a.name.cmp(b.name));
    target_kinds
}

pub(crate) fn exported_native_project_values<'v>(
    module: &Module<'v>,
) -> Vec<NativeProjectExport<'v>> {
    let mut native_projects = module
        .names()
        .filter_map(|name| {
            let name = name.as_str();
            if name.starts_with('_') {
                return None;
            }
            let value = module.get(name)?;
            is_native_project_value(value).then_some(NativeProjectExport { name, value })
        })
        .collect::<Vec<_>>();
    native_projects.sort_unstable_by(|a, b| a.name.cmp(b.name));
    native_projects
}

pub(crate) fn target_kind(
    value: Value<'_>,
    export_name: &str,
) -> std::result::Result<String, String> {
    let dict = DictRef::from_value(value)
        .ok_or_else(|| format!("target kind export `{export_name}` should be a dict"))?;
    let Some(kind) = dict.get_str("kind") else {
        return Ok(export_name.to_string());
    };
    if kind.is_none() {
        return Ok(export_name.to_string());
    }
    kind.unpack_str().map(ToOwned::to_owned).ok_or_else(|| {
        format!("target kind export `{export_name}` kind should be a string or None")
    })
}

fn is_target_kind_value(value: Value<'_>) -> bool {
    let Some(dict) = DictRef::from_value(value) else {
        return false;
    };
    dict.get_str("_struo_target_kind")
        .and_then(Value::unpack_bool)
        .unwrap_or(false)
}

pub(crate) fn is_toolchain_family_value(value: Value<'_>) -> bool {
    DictRef::from_value(value).is_some_and(|dict| {
        dict.get_str("_struo_toolchain_family")
            .and_then(Value::unpack_bool)
            .unwrap_or(false)
    })
}

fn is_native_project_value(value: Value<'_>) -> bool {
    let Some(dict) = DictRef::from_value(value) else {
        return false;
    };
    dict.get_str("_struo_native_project")
        .and_then(Value::unpack_bool)
        .unwrap_or(false)
}

fn load_built_in_module_source() -> String {
    let capacity = MATCHED_PRELUDE.map_or(0, |(_, _, _, _, _, len)| len);
    let mut source = String::with_capacity(capacity);
    for path in &PRELUDE_INDEX.sources {
        append_prelude_source_without_caching(path, &mut source);
        source.push('\n');
    }
    source
}

fn append_prelude_source_without_caching(path: &str, out: &mut String) {
    let index = PRELUDE_SOURCE_ENTRIES
        .binary_search_by_key(&path, |(key, _, _)| *key)
        .unwrap_or_else(|_| panic!("built-in prelude source `{path}` is missing"));
    if let Some(cached) = PRELUDE_SOURCE_CACHE[index].get() {
        out.push_str(cached);
        return;
    }
    let (_, start, len) = PRELUDE_SOURCE_ENTRIES[index];
    let decoded =
        crate::prelude_archive::decode_single_string(&PRELUDE_SOURCES_DATA[start..start + len]);
    out.push_str(&decoded);
}

#[cfg(test)]
fn compose_built_in_module_source(sources: &[String]) -> String {
    let mut source = String::with_capacity(sources.iter().fold(0, |length, path| {
        length.saturating_add(prelude_source(path).len() + 1)
    }));
    for path in sources {
        source.push_str(prelude_source(path));
        source.push('\n');
    }
    source
}

fn built_in_analysis_module_source(required_target_kinds: &BTreeSet<String>) -> String {
    built_in_analysis_module_source_with_files(required_target_kinds).0
}

fn built_in_analysis_module_source_with_files(
    required_target_kinds: &BTreeSet<String>,
) -> (String, BTreeSet<&'static str>) {
    let mut selected = BTreeSet::from([COMMON_PRELUDE_PATH]);
    for kind in required_target_kinds {
        if let Some(path) = PRELUDE_INDEX
            .source_by_target_kind
            .get(kind)
            .or_else(|| SOURCE_BY_EXPORT.get(kind))
        {
            selected.insert(path.as_str());
        }
    }
    let mut pending = selected.iter().copied().collect::<Vec<_>>();
    while let Some(path) = pending.pop() {
        for dependency in PRELUDE_INDEX.dependencies.get(path).into_iter().flatten() {
            if selected.insert(dependency.as_str()) {
                pending.push(dependency);
            }
        }
    }
    let mut source = String::with_capacity(
        PRELUDE_INDEX
            .sources
            .iter()
            .filter(|path| selected.contains(path.as_str()))
            .fold(0, |length, path| {
                length.saturating_add(prelude_source(path).len() + 1)
            }),
    );
    for path in &PRELUDE_INDEX.sources {
        if selected.contains(path.as_str()) {
            source.push_str(prelude_source(path));
            source.push('\n');
        }
    }
    (source, selected)
}

#[cfg(test)]
fn target_kind_exports(source: &str) -> impl Iterator<Item = &str> {
    source.lines().filter_map(|line| {
        let (name, expression) = line.split_once('=')?;
        let name = name.trim();
        (valid_identifier(name) && expression.trim_start().starts_with("target_kind("))
            .then_some(name)
    })
}

fn valid_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && chars.all(|char| char == '_' || char.is_ascii_alphanumeric())
}

fn prelude_file(path: &str) -> Option<&'static str> {
    let index = PRELUDE_SOURCE_ENTRIES
        .binary_search_by_key(&path, |(key, _, _)| *key)
        .ok()?;
    let (_, start, len) = PRELUDE_SOURCE_ENTRIES[index];
    let cached = PRELUDE_SOURCE_CACHE[index].get_or_init(|| {
        crate::prelude_archive::decode_single_string(&PRELUDE_SOURCES_DATA[start..start + len])
    });
    Some(cached.as_ref())
}

pub(crate) fn prelude_source(path: &str) -> &'static str {
    prelude_file(path).unwrap_or_else(|| panic!("built-in prelude source `{path}` is missing"))
}

/// The sources of the prelude files the index's `MANIFEST_HELPER_SOURCES`
/// lists, in order.
pub(crate) static MANIFEST_HELPER_SOURCES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let index = prelude_file(PRELUDE_INDEX_PATH)
        .unwrap_or_else(|| panic!("built-in prelude index `{PRELUDE_INDEX_PATH}` is missing"));
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse(PRELUDE_INDEX_PATH, index.to_string(), &Dialect::Standard)
            .unwrap_or_else(|error| panic!("built-in prelude index parse failed: {error:?}"));
        let globals = GlobalsBuilder::standard().build();
        let mut eval = starlark::eval::Evaluator::new(&module);
        eval.eval_module(ast, &globals)
            .unwrap_or_else(|error| panic!("built-in prelude index eval failed: {error:?}"));
        let list = module
            .get("MANIFEST_HELPER_SOURCES")
            .and_then(|value| {
                ListRef::from_value(value).map(|list| list.iter().collect::<Vec<_>>())
            })
            .unwrap_or_else(|| {
                panic!("built-in prelude index needs a MANIFEST_HELPER_SOURCES list")
            });
        list.into_iter()
            .map(|value| {
                let path = Value::unpack_str(value)
                    .unwrap_or_else(|| panic!("MANIFEST_HELPER_SOURCES entries must be strings"));
                prelude_file(path)
                    .unwrap_or_else(|| panic!("manifest helper source `{path}` is missing"))
            })
            .collect()
    })
});

fn load_prelude_index() -> PreludeIndex {
    let source = prelude_file(PRELUDE_INDEX_PATH)
        .unwrap_or_else(|| panic!("built-in prelude index `{PRELUDE_INDEX_PATH}` is missing"));
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse(PRELUDE_INDEX_PATH, source.to_string(), &Dialect::Standard)
            .unwrap_or_else(|error| panic!("built-in prelude index parse failed: {error:?}"));
        let globals = GlobalsBuilder::standard().build();
        let mut eval = starlark::eval::Evaluator::new(&module);
        eval.eval_module(ast, &globals)
            .unwrap_or_else(|error| panic!("built-in prelude index eval failed: {error:?}"));
        let sources_value = module
            .get("PRELUDE_SOURCES")
            .unwrap_or_else(|| panic!("built-in prelude index is missing PRELUDE_SOURCES"));
        let list = ListRef::from_value(sources_value)
            .unwrap_or_else(|| panic!("built-in prelude PRELUDE_SOURCES is not a list"));
        let sources = list
            .iter()
            .map(|value| {
                let path = Value::unpack_str(value).unwrap_or_else(|| {
                    panic!("built-in prelude PRELUDE_SOURCES entries must be strings")
                });
                validate_built_in_prelude_source_path(path);
                path.to_string()
            })
            .collect::<Vec<_>>();
        let dependencies = prelude_index_string_lists(&module, "PRELUDE_DEPENDENCIES");
        let target_kinds = prelude_index_string_lists(&module, "PRELUDE_TARGET_KINDS");
        validate_prelude_index(sources, dependencies, &target_kinds)
    })
}

fn validate_prelude_index(
    sources: Vec<String>,
    dependencies: BTreeMap<String, Vec<String>>,
    target_kinds: &BTreeMap<String, Vec<String>>,
) -> PreludeIndex {
    for (path, dependencies_for_path) in &dependencies {
        assert!(
            sources.contains(path),
            "built-in prelude dependency owner `{path}` is not in PRELUDE_SOURCES"
        );
        for dependency in dependencies_for_path {
            assert!(
                sources.contains(dependency),
                "built-in prelude dependency `{dependency}` is not in PRELUDE_SOURCES"
            );
        }
    }
    let mut source_by_target_kind = BTreeMap::new();
    for (path, kinds) in target_kinds {
        assert!(
            sources.contains(path),
            "built-in prelude target kind owner `{path}` is not in PRELUDE_SOURCES"
        );
        for kind in kinds {
            assert!(
                valid_identifier(kind),
                "built-in prelude target kind `{kind}` is not an identifier"
            );
            let prior = source_by_target_kind.insert(kind.clone(), path.clone());
            assert!(
                prior.is_none(),
                "built-in target kind `{kind}` is indexed by both `{}` and `{path}`",
                prior.unwrap_or_default()
            );
        }
    }
    PreludeIndex {
        sources,
        dependencies,
        #[cfg(test)]
        target_kinds: target_kinds.clone(),
        source_by_target_kind,
    }
}

fn prelude_index_string_lists(module: &Module<'_>, name: &str) -> BTreeMap<String, Vec<String>> {
    let value = module
        .get(name)
        .unwrap_or_else(|| panic!("built-in prelude index is missing {name}"));
    let dict = DictRef::from_value(value)
        .unwrap_or_else(|| panic!("built-in prelude {name} is not a dict"));
    dict.iter()
        .map(|(key, values)| {
            let key = Value::unpack_str(key)
                .unwrap_or_else(|| panic!("built-in prelude {name} keys must be strings"));
            let values = ListRef::from_value(values)
                .unwrap_or_else(|| panic!("built-in prelude {name} values must be lists"));
            let values = values
                .iter()
                .map(|value| {
                    Value::unpack_str(value)
                        .unwrap_or_else(|| {
                            panic!("built-in prelude {name} entries must be strings")
                        })
                        .to_string()
                })
                .collect();
            (key.to_string(), values)
        })
        .collect()
}

fn validate_built_in_prelude_source_path(path: &str) {
    let path_value = Path::new(path);
    assert!(
        !path.trim().is_empty() && !path_value.is_absolute(),
        "built-in prelude source path `{path}` must be relative"
    );
    for component in path_value.components() {
        match component {
            Component::Normal(_) => {}
            _ => panic!("built-in prelude source path `{path}` must stay inside the prelude"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(struo_embedded_prelude_exports)]
    #[test]
    fn embedded_prelude_matches_evaluated_index_and_source() {
        let evaluated = load_prelude_index();
        assert_eq!(PRELUDE_INDEX.sources, evaluated.sources);
        assert_eq!(PRELUDE_INDEX.dependencies, evaluated.dependencies);
        assert_eq!(
            PRELUDE_INDEX.source_by_target_kind,
            evaluated.source_by_target_kind
        );
        assert_eq!(
            built_in_module_source(),
            compose_built_in_module_source(&evaluated.sources)
        );
        assert!(MATCHED_PRELUDE.is_some());
    }

    #[test]
    fn embedded_prelude_identity_matches_decoded_sources() {
        let source = built_in_module_source();
        let (_, _, _, _, digest, len) = MATCHED_PRELUDE.expect("embedded index");
        assert_eq!(len, source.len());
        assert_eq!(digest, *blake3::hash(source.as_bytes()).as_bytes());
    }

    #[test]
    fn custom_module_files_are_appended_to_built_in_modules() {
        let custom = ModuleFile {
            display_path: "modules/demo.star".to_string(),
            source: r#"
demo_kind = target_kind(docs = "Demo")
"#
            .to_string(),
        };

        let source = combine_module_sources(
            "built_in_kind = target_kind(docs = \"Built in\")\n",
            &[custom],
        );

        assert!(source.contains("built_in_kind = target_kind"));
        assert!(source.contains("modules/demo.star"));
        assert!(source.contains("demo_kind = target_kind"));
        assert!(!source.contains("_STRUO_BUILT_IN_TARGET_KINDS"));
    }

    #[test]
    fn combined_source_borrows_built_in_source_without_modules() {
        let source = combine_module_sources("built-in", &[]);

        assert!(matches!(source, Cow::Borrowed("built-in")));
    }

    #[test]
    fn resolver_source_includes_all_required_built_in_families_but_not_unrelated_ones() {
        let temp = tempfile::tempdir().unwrap();
        let required = BTreeSet::from(["cmake_native_workspace".into(), "xcode_workspace".into()]);
        let mut loading = crate::LoadingInputs::default();
        let source = resolver_module_source(temp.path(), &required, &mut loading).unwrap();

        assert!(source.contains("cmake_native_workspace = target_kind("));
        assert!(source.contains("xcode_workspace = target_kind("));
        assert!(!source.contains("rust_library = target_kind("));
    }

    #[test]
    fn resolver_source_falls_back_to_full_prelude_for_unmapped_kinds() {
        let temp = tempfile::tempdir().unwrap();
        let required = BTreeSet::from(["unmapped_test_kind".into()]);
        let source =
            resolver_module_source(temp.path(), &required, &mut crate::LoadingInputs::default())
                .unwrap();
        assert_eq!(source, built_in_module_source());
    }

    #[test]
    fn resolver_source_keeps_full_prelude_with_workspace_modules_and_tracks_changes() {
        let temp = tempfile::tempdir().unwrap();
        let required = BTreeSet::from(["cmake_native_workspace".into()]);
        let mut absent = crate::LoadingInputs::default();
        let source = resolver_module_source(temp.path(), &required, &mut absent).unwrap();
        assert!(!source.contains("rust_library = target_kind("));
        absent.validate_current().unwrap();

        std::fs::write(
            temp.path().join(STARLARK_BUILD_FILE_NAME),
            "modules(paths = ['*.star'])\n",
        )
        .unwrap();
        let path = temp.path().join("defs.star");
        std::fs::write(&path, "workspace_alias = rust_library\n").unwrap();
        assert!(absent.validate_current().is_err());
        let mut present = crate::LoadingInputs::default();
        let source = resolver_module_source(temp.path(), &required, &mut present).unwrap();
        assert!(source.starts_with(built_in_module_source()));
        assert!(source.contains("workspace_alias = rust_library"));
        present.validate_current().unwrap();

        std::fs::write(&path, "workspace_alias = cmake_project\n").unwrap();
        assert!(present.validate_current().is_err());
        let mut edited = crate::LoadingInputs::default();
        let source = resolver_module_source(temp.path(), &required, &mut edited).unwrap();
        assert!(source.contains("workspace_alias = cmake_project"));
        edited.validate_current().unwrap();

        let added = temp.path().join("extra.star");
        std::fs::write(&added, "another_alias = rust_library\n").unwrap();
        assert!(edited.validate_current().is_err());
        let mut expanded = crate::LoadingInputs::default();
        let source = resolver_module_source(temp.path(), &required, &mut expanded).unwrap();
        assert!(source.contains("another_alias = rust_library"));
        expanded.validate_current().unwrap();
        std::fs::remove_file(added).unwrap();
        assert!(expanded.validate_current().is_err());
    }

    #[test]
    fn analysis_module_selects_only_required_target_kind_sources() {
        let source =
            built_in_analysis_module_source(&BTreeSet::from(["apple_library".to_string()]));

        assert!(source.contains("apple_library = target_kind("));
        assert!(!source.contains("android_library = target_kind("));
        assert!(!source.contains("react_native_bundle = target_kind("));
    }

    #[test]
    fn zig_compile_only_source_excludes_package_resolution() {
        let source = built_in_analysis_module_source(&BTreeSet::from(["zig_binary".into()]));
        assert!(source.contains("zig_binary = target_kind("));
        assert!(!source.contains("zig_dependencies = target_kind("));
        assert!(!source.contains("def _zig_zon_tokens("));
        assert!(crate::analysis::AnalysisEngine::from_source(source)
            .unwrap()
            .target_kind_has_impl("zig_binary"));

        let source = built_in_analysis_module_source(&BTreeSet::from(["zig_dependencies".into()]));
        assert!(crate::analysis::AnalysisEngine::from_source(source)
            .unwrap()
            .target_kind_has_impl("zig_dependencies"));
    }

    #[test]
    fn analysis_module_includes_declared_source_dependencies() {
        let source =
            built_in_analysis_module_source(&BTreeSet::from(["react_native_metro".to_string()]));

        assert!(source.contains("react_native_metro = target_kind("));
        assert!(source.contains("def _android_device_ready_script():"));
        assert!(!source.contains("apple_library = target_kind("));
    }

    #[test]
    #[allow(unexpected_cfgs)]
    fn prelude_fallback_index_matches_parsed_exports_in_source_order() {
        let mut expected = BTreeMap::new();
        for path in &PRELUDE_INDEX.sources {
            let source = prelude_source(path);
            let names = builtin_exports::definitions(path, source);
            if cfg!(struo_embedded_prelude_exports) {
                let embedded = embedded_export_names(path, source).expect(path);
                assert!(embedded
                    .iter()
                    .copied()
                    .eq(names.iter().map(String::as_str)));
                assert!(embedded_export_names(path, "changed = 1").is_none());
                let functions = embedded_function_names(path, source).expect(path);
                let parsed = export_definitions::definitions(path, source).unwrap();
                assert!(functions
                    .iter()
                    .copied()
                    .eq(parsed.functions.iter().map(String::as_str)));
                assert!(embedded_function_names(path, "def changed(): pass").is_none());
            }
            for name in names {
                expected.insert(name, path.clone());
            }
        }
        assert!(!expected.is_empty());
        assert_eq!(*SOURCE_BY_EXPORT, expected);
    }

    #[test]
    fn custom_only_analysis_module_uses_common_prelude() {
        let source = built_in_analysis_module_source(&BTreeSet::from(["custom_kind".to_string()]));

        assert!(source.contains("def target_kind("));
        assert!(!source.contains("apple_library = target_kind("));
        assert!(!source.contains("rust_library = target_kind("));
    }

    #[test]
    fn custom_only_analysis_loads_referenced_builtin_exports() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join(STARLARK_BUILD_FILE_NAME),
            "modules(paths = [\"defs.star\"])\n",
        )
        .unwrap();
        std::fs::write(temp.path().join("defs.star"), "def _custom(ctx):\n    return isolated_test_coverage_plan(ctx)\ncustom_kind = target_kind(impl = _custom)\n").unwrap();
        let engine = crate::analysis::AnalysisEngine::for_target_kinds(
            temp.path(),
            crate::analysis::AnalysisOptions::default(),
            &BTreeSet::from(["custom_kind".into()]),
        )
        .unwrap();
        assert!(engine
            .module_source()
            .contains("def isolated_test_coverage_plan("));
        assert!(!engine
            .module_source()
            .contains("archive_download = target_kind("));
        assert!(engine.target_kind_has_impl("custom_kind"));
        let schemas = crate::target_kind_schemas_for_workspace(temp.path()).unwrap();
        assert_eq!(
            schemas
                .iter()
                .filter(|schema| schema.kind == "custom_kind")
                .count(),
            1
        );
        let source = std::fs::read_to_string(temp.path().join("defs.star")).unwrap();
        let validated = crate::validate_module_source(temp.path(), "defs.star", &source).unwrap();
        assert_eq!(
            validated
                .iter()
                .map(|schema| schema.kind.as_str())
                .collect::<Vec<_>>(),
            ["custom_kind"]
        );
    }

    #[test]
    fn workspace_resolvers_create_and_promise_builtin_kinds() {
        for created in [
            "\"targets\": [{\"name\": \"made\", \"kind\": \"genrule\", \"attrs\": {\"outs\": [\"o.txt\"], \"cmd\": \"echo hi > $@\"}}]",
            "\"deferred\": [defer_graph(key = \"later\", after = [], implementation = \"discover\", promises = {\"made\": \"genrule\"})]",
        ] {
            let temp = tempfile::tempdir().unwrap();
            std::fs::write(
                temp.path().join(STARLARK_BUILD_FILE_NAME),
                "load(\"defs.star\", \"project\")\nproject(name = \"app\")\n",
            )
            .unwrap();
            std::fs::write(
                temp.path().join("defs.star"),
                format!("def _seed(ctx):\n    return {{{created}}}\nproject = target_kind(resolver = _seed)\n"),
            )
            .unwrap();
            let engine = crate::analysis::AnalysisEngine::for_target_kinds(
                temp.path(),
                crate::analysis::AnalysisOptions::default(),
                &BTreeSet::from(["project".into()]),
            )
            .unwrap();
            let graph = engine.load_graph_workspace(temp.path()).unwrap();
            let made = graph
                .iter()
                .find(|target| target.label.id == "made")
                .unwrap();
            assert!(made.diagnostics.is_empty(), "{:?}", made.diagnostics);
            assert!(engine.target_kind_has_impl("genrule"));
            assert!(!engine
                .module_source()
                .contains("rust_library = target_kind("));
        }
    }

    #[test]
    fn edited_module_callbacks_reload_their_builtin_dependencies() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(
            root.join(STARLARK_BUILD_FILE_NAME),
            "load(\"defs.star\", \"custom_kind\")\ncustom_kind(name = \"demo\")\n",
        )
        .unwrap();
        let module = root.join("defs.star");
        let load = || {
            crate::analysis::AnalysisEngine::for_target_kinds(
                root,
                crate::analysis::AnalysisOptions::default(),
                &BTreeSet::from(["custom_kind".into()]),
            )
            .unwrap()
        };
        std::fs::write(
            &module,
            "def _custom(ctx):\n    return {\"value\": \"before\"}\ncustom_kind = target_kind(impl = _custom)\n",
        )
        .unwrap();
        let target = crate::load_graph_workspace(root).unwrap().remove(0);
        let before = load();
        assert_eq!(
            before.analyze_target(&target, root, &[]).unwrap().provider["value"],
            "before"
        );

        std::fs::write(
            &module,
            "def _custom(ctx):\n    return {\"value\": shell_quote_for_action(\"after edit\")}\ncustom_kind = target_kind(impl = _custom)\n",
        )
        .unwrap();
        let stale = before.load_graph_workspace(root).unwrap_err();
        assert!(
            stale.to_string().contains("inputs changed while loading"),
            "{stale}"
        );
        let after = load();
        assert_eq!(
            after.analyze_target(&target, root, &[]).unwrap().provider["value"],
            "'after edit'"
        );
    }

    #[test]
    fn prelude_target_kind_index_matches_source_exports() {
        for path in &PRELUDE_INDEX.sources {
            let actual = target_kind_exports(prelude_source(path))
                .map(ToOwned::to_owned)
                .collect::<BTreeSet<_>>();
            let expected = PRELUDE_INDEX
                .target_kinds
                .get(path)
                .into_iter()
                .flatten()
                .cloned()
                .collect::<BTreeSet<_>>();

            assert_eq!(actual, expected, "target kinds indexed for `{path}`");
        }
    }

    #[test]
    fn prelude_target_kind_index_matches_compiled_kinds() {
        let actual = Module::with_temp_heap(|module| {
            let ast = AstModule::parse(
                BUILT_IN_MODULE_PATH,
                built_in_module_source().to_string(),
                &Dialect::Standard,
            )
            .unwrap();
            let globals = crate::analysis::globals_for_prelude();
            let mut eval = starlark::eval::Evaluator::new(&module);
            eval.eval_module(ast, &globals).unwrap();
            exported_target_kind_values(&module)
                .into_iter()
                .map(|export| target_kind(export.value, export.name).unwrap())
                .collect::<BTreeSet<_>>()
        });
        let expected = PRELUDE_INDEX
            .target_kinds
            .values()
            .flatten()
            .cloned()
            .collect::<BTreeSet<_>>();

        assert_eq!(actual, expected);
    }

    #[test]
    fn rejects_dot_struo_module_paths() {
        let err = validate_module_path_pattern(".struo/modules/*.star").unwrap_err();
        assert!(err.to_string().contains("reserved"));
    }

    #[test]
    fn rejects_nested_dot_struo_module_paths() {
        let err = validate_module_path_pattern("build/.struo/*.star").unwrap_err();
        assert!(err.to_string().contains("reserved"));
    }

    #[test]
    fn rejects_current_dir_module_paths() {
        let err = validate_module_path_pattern("./modules/*.star").unwrap_err();
        assert!(err.to_string().contains("must not contain `.`"));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_module_file_symlinks_outside_workspace() {
        use std::os::unix::fs::symlink;

        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("escape.star"), "demo_kind = None\n").unwrap();
        std::fs::write(
            workspace.path().join(STARLARK_BUILD_FILE_NAME),
            "modules(paths = [\"modules/*.star\"])\n",
        )
        .unwrap();
        std::fs::create_dir(workspace.path().join("modules")).unwrap();
        symlink(
            outside.path().join("escape.star"),
            workspace.path().join("modules/escape.star"),
        )
        .unwrap();

        let err = load_module_files(workspace.path()).unwrap_err();

        assert!(err.to_string().contains("outside the project root"));
    }

    #[test]
    fn module_file_parse_errors_use_module_file_path() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join(STARLARK_BUILD_FILE_NAME),
            "modules(paths = [\"modules/*.star\"])\n",
        )
        .unwrap();
        std::fs::create_dir(tmp.path().join("modules")).unwrap();
        std::fs::write(
            tmp.path().join("modules/bad.star"),
            "demo_kind = target_kind(\n",
        )
        .unwrap();

        let err = combined_module_source_for_workspace_recorded(
            tmp.path(),
            &mut crate::LoadingInputs::default(),
        )
        .unwrap_err();

        assert!(err.to_string().contains("modules/bad.star"));
    }

    #[test]
    fn loads_module_files_from_root_modules_table() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join(STARLARK_BUILD_FILE_NAME),
            "modules(paths = [\"modules/*.star\"])\n",
        )
        .unwrap();
        std::fs::create_dir(tmp.path().join("modules")).unwrap();
        std::fs::write(tmp.path().join("modules/demo.star"), "demo_kind = None\n").unwrap();

        let files = load_module_files(tmp.path()).unwrap();

        assert_eq!(files.len(), 1);
        assert_eq!(files[0].display_path, "modules/demo.star");
    }
}
