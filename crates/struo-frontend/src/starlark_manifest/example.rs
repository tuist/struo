//! Adds a starter's targets to a workspace's `struo.star`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::edit::{directory_call, evaluate, flatten, loaded_kinds};
use super::render::{identifier, string};
use super::{exported_kinds, loaded_files, package_path, parse, EditableManifest};
use crate::graph::Diagnostic;
use crate::STARLARK_BUILD_FILE_NAME;

/// The workspace's `struo.star` with everything the starter in `example`
/// declares added below `destination`. The starter's other files must already
/// be in the workspace, because the result is evaluated.
pub fn add_example_targets(
    workspace: &Path,
    example: &Path,
    destination: &str,
) -> std::result::Result<String, Vec<Diagnostic>> {
    let failed = |message: String| vec![Diagnostic::new("example_manifest_invalid", message)];
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .map_err(|error| failed(format!("reading `{}`: {error}", path.display())))
    };
    let source = read(&example.join(STARLARK_BUILD_FILE_NAME))?;
    let mut manifest =
        EditableManifest::open(workspace, "").map_err(|error| failed(error.to_string()))?;
    if destination.is_empty() && manifest.source.trim().is_empty() {
        return Ok(source);
    }
    let declared = evaluate(example, &source).map_err(failed)?;

    let modules = loaded_files(example, None)
        .map_err(|error| failed(error.to_string()))?
        .0;
    let known = parse(STARLARK_BUILD_FILE_NAME, manifest.source.clone())
        .map(|ast| loaded_kinds(workspace, STARLARK_BUILD_FILE_NAME, &ast))
        .map_err(|error| failed(error.to_string()))?;
    for module in modules {
        let ast = parse(&module, read(&example.join(&module))?)
            .map_err(|error| failed(error.to_string()))?;
        let symbols = exported_kinds(&ast)
            .into_iter()
            .filter(|(_, kind)| !known.values().any(|loaded| loaded == kind))
            .map(|(symbol, _)| string(&symbol))
            .collect::<Vec<_>>();
        if !symbols.is_empty() {
            let file = string(&package_path(destination, &module));
            manifest.source = format!("load({file}, {})\n{}", symbols.join(", "), manifest.source);
        }
    }

    let calls = loaded_directories(&source).map_err(failed)?;
    let ids = declared
        .iter()
        .flat_map(|(package, document)| {
            targets(document)
                .filter_map(|target| target.get("name")?.as_str())
                .map(|name| crate::target_id(package, name))
        })
        .collect::<BTreeSet<_>>();
    for (package, mut document) in declared {
        let loaded = calls.get(&package);
        if package.is_empty() {
            merge_settings(&mut manifest, &document, destination)?;
        }
        document.retain(|key, _| key == "target" || key == "package");
        relocate(&mut document, &package, destination, &ids).map_err(failed)?;
        let package = match (destination, package.as_str()) {
            ("", package) => package.to_owned(),
            (destination, "") => destination.to_owned(),
            (destination, package) => format!("{destination}/{package}"),
        };
        manifest = manifest.in_package(&package);
        if let Some((file, symbol)) = loaded {
            manifest.source = declare_loaded(
                &manifest,
                &package,
                &package_path(destination, file),
                symbol,
            )?;
            continue;
        }
        let mut current: toml::Table = toml::from_str(
            &manifest
                .as_toml()
                .map_err(|error| failed(error.to_string()))?,
        )
        .map_err(|error| failed(error.to_string()))?;
        for target in targets(&document) {
            let name = target.get("name");
            let existing = targets(&current)
                .find(|existing| existing.get("name") == name)
                .cloned();
            match existing {
                Some(existing) if existing == *target => {}
                Some(_) => {
                    let name = name.and_then(toml::Value::as_str).unwrap_or_default();
                    return Err(vec![Diagnostic::new(
                        "example_target_conflict",
                        format!(
                            "{STARLARK_BUILD_FILE_NAME} already declares a different `{}`",
                            crate::target_id(&package, name)
                        ),
                    )]);
                }
                None => current
                    .entry("target")
                    .or_insert_with(|| toml::Value::Array(Vec::new()))
                    .as_array_mut()
                    .expect("targets are an array")
                    .push(toml::Value::Table(target.clone())),
            }
        }
        let updated = toml::to_string(&current).map_err(|error| failed(error.to_string()))?;
        manifest.source = manifest.update(&updated)?;
    }
    Ok(manifest.source)
}

/// The directories a starter declares through a function of a loaded file, as
/// `directory -> (file, symbol)`. Code such as a loop's function cannot be
/// written again from what it declares, so the workspace calls it too.
fn loaded_directories(source: &str) -> Result<BTreeMap<String, (String, String)>, String> {
    let ast = parse(STARLARK_BUILD_FILE_NAME, source.to_owned()).map_err(|e| e.to_string())?;
    let mut symbols = BTreeMap::new();
    for load in ast.loads() {
        let file = super::resolve_load(STARLARK_BUILD_FILE_NAME, load.module_id)
            .map_err(|error| error.to_string())?;
        for (local, symbol) in load.symbols {
            symbols.insert(local.to_owned(), (file.clone(), symbol.to_owned()));
        }
    }
    Ok(flatten(ast.statement())
        .iter()
        .filter_map(directory_call)
        .filter_map(|(package, function)| Some((package, symbols.get(&function)?.clone())))
        .collect())
}

fn declare_loaded(
    manifest: &EditableManifest,
    package: &str,
    file: &str,
    symbol: &str,
) -> std::result::Result<String, Vec<Diagnostic>> {
    let failed = |message: String| vec![Diagnostic::new("example_manifest_invalid", message)];
    let existing = loaded_directories(&manifest.source).map_err(failed)?;
    if existing.get(package) == Some(&(file.to_owned(), symbol.to_owned())) {
        return Ok(manifest.source.clone());
    }
    if !manifest
        .as_toml()
        .map_err(|error| failed(error.to_string()))?
        .is_empty()
    {
        return Err(vec![Diagnostic::new(
            "example_target_conflict",
            format!("{STARLARK_BUILD_FILE_NAME} already declares targets in `{package}`"),
        )]);
    }
    let name = identifier(&manifest.source, symbol);
    let symbol = if name == symbol {
        string(symbol)
    } else {
        format!("{name} = {}", string(symbol))
    };
    let source = format!(
        "load({}, {symbol})\n{}\n\ndirectory({}, {name})\n",
        string(file),
        manifest.source.trim_end(),
        string(package)
    );
    evaluate(&manifest.root, &source).map_err(failed)?;
    Ok(source)
}

fn targets(document: &toml::Table) -> impl Iterator<Item = &toml::Table> {
    document
        .get("target")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
}

/// Adds the starter's workspace settings that the workspace does not set.
fn merge_settings(
    manifest: &mut EditableManifest,
    example: &toml::Table,
    destination: &str,
) -> std::result::Result<(), Vec<Diagnostic>> {
    let failed = |message: String| vec![Diagnostic::new("example_manifest_invalid", message)];
    let mut current: toml::Table = toml::from_str(
        &manifest
            .as_toml()
            .map_err(|error| failed(error.to_string()))?,
    )
    .map_err(|error| failed(error.to_string()))?;
    for (key, value) in example {
        // Loading a module file registers its kinds.
        if matches!(key.as_str(), "target" | "package" | "modules") {
            continue;
        }
        let mut value = value.clone();
        if let Some(projects) = value
            .get_mut("projects")
            .filter(|_| key == "workspace")
            .and_then(toml::Value::as_array_mut)
        {
            for project in projects {
                if let Some(path) = project.as_str().filter(|_| !destination.is_empty()) {
                    *project = if path == "." {
                        destination.into()
                    } else {
                        format!("{destination}/{path}").into()
                    };
                }
            }
        }
        match current.get(key) {
            Some(existing) if *existing == value => {}
            Some(_) => {
                return Err(vec![Diagnostic::new(
                    "example_setting_conflict",
                    format!("{STARLARK_BUILD_FILE_NAME} already sets `{key}` to something else than this starter needs: {value}"),
                )])
            }
            None => {
                current.insert(key.clone(), value);
            }
        }
    }
    let updated = toml::to_string(&current).map_err(|error| failed(error.to_string()))?;
    manifest.source = manifest.update(&updated)?;
    Ok(())
}

/// Points dependencies between the starter's own targets at `destination`.
fn relocate(
    document: &mut toml::Table,
    package: &str,
    destination: &str,
    ids: &BTreeSet<String>,
) -> std::result::Result<(), String> {
    if destination.is_empty() {
        return Ok(());
    }
    let relocate = |value: &mut toml::Value| {
        for dependency in value.as_array_mut().into_iter().flatten() {
            let Some(raw) = dependency.as_str() else {
                continue;
            };
            let id = crate::normalize_manifest_target(package, raw)
                .map_err(|error| format!("starter dependency `{raw}`: {error}"))?;
            if ids.contains(&id) {
                *dependency = format!("{destination}/{id}").into();
            }
        }
        Ok::<_, String>(())
    };
    let targets = document
        .get_mut("target")
        .and_then(toml::Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table_mut);
    for target in targets {
        if let Some(deps) = target.get_mut("deps") {
            relocate(deps)?;
        }
        for (_, deps) in target
            .get_mut("dependencies")
            .and_then(toml::Value::as_table_mut)
            .into_iter()
            .flat_map(toml::Table::iter_mut)
        {
            relocate(deps)?;
        }
    }
    Ok(())
}

/// The directories the starter in `example` declares targets in.
pub fn example_packages(example: &Path) -> crate::Result<BTreeSet<String>> {
    Ok(super::read_manifests_unrecorded(example)?
        .unwrap_or_else(BTreeMap::new)
        .into_iter()
        .filter(|(_, document)| !document.is_empty())
        .map(|(package, _)| package)
        .collect())
}
