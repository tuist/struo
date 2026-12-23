use std::fmt::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

mod paths;

use paths::{join_display_path, normalize_relative_path, resolve_example_path, unsafe_path_reason};

#[derive(Debug, Serialize)]
pub(super) struct MaterializeExampleResult {
    materialized: bool,
    kind: String,
    slug: String,
    destination: String,
    created_files: Vec<String>,
    unchanged_files: Vec<String>,
    conflicts: Vec<FileConflict>,
    targets: Vec<MaterializedTarget>,
    workspace_validation: Option<Value>,
    suggested_calls: Vec<SuggestedCall>,
}

#[derive(Debug, Serialize)]
struct FileConflict {
    path: String,
    reason: String,
}

#[derive(Debug, Serialize)]
struct MaterializedTarget {
    id: String,
    kind: String,
    verbs: Vec<String>,
}

#[derive(Debug, Serialize)]
struct SuggestedCall {
    tool: &'static str,
    arguments: Value,
    reason: String,
}

struct PendingFile {
    relative_path: String,
    path: PathBuf,
    contents: Vec<u8>,
}

struct ExamplePreparation {
    destination_label: String,
    entrypoint: Option<String>,
    pending: Vec<PendingFile>,
    conflicts: Vec<FileConflict>,
    unchanged_files: Vec<String>,
    /// The starter as a workspace of its own.
    starter: tempfile::TempDir,
}

pub(crate) fn materialize_example_json(
    workspace: &Path,
    kind: &str,
    slug: &str,
    destination: &str,
) -> Result<Value> {
    Ok(serde_json::to_value(materialize_example_value(
        workspace,
        kind,
        slug,
        destination,
    )?)?)
}

pub(super) fn materialize_example_value(
    workspace: &Path,
    kind: &str,
    slug: &str,
    destination: &str,
) -> Result<MaterializeExampleResult> {
    let ExamplePreparation {
        destination_label,
        entrypoint,
        pending,
        mut conflicts,
        mut unchanged_files,
        starter,
    } = prepare_example(workspace, kind, slug, destination)?;

    let refused = |unchanged_files, conflicts, destination| MaterializeExampleResult {
        materialized: false,
        kind: kind.to_string(),
        slug: slug.to_string(),
        destination,
        created_files: Vec::new(),
        unchanged_files,
        conflicts,
        targets: Vec::new(),
        workspace_validation: None,
        suggested_calls: Vec::new(),
    };
    if !conflicts.is_empty() {
        return Ok(refused(unchanged_files, conflicts, destination_label));
    }

    let mut created_files = Vec::with_capacity(pending.len());
    let mut created_paths = Vec::with_capacity(pending.len());
    for file in pending {
        let parent = file
            .path
            .parent()
            .context("example file path has no parent directory")?;
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating example directory `{}`", parent.display()))?;
        std::fs::write(&file.path, file.contents)
            .with_context(|| format!("writing example file `{}`", file.path.display()))?;
        created_files.push(file.relative_path);
        created_paths.push(file.path);
    }
    let manifest = struo_frontend::root_manifest_path(workspace);
    let name = struo_frontend::STARLARK_BUILD_FILE_NAME.to_string();
    match struo_frontend::add_example_targets(workspace, starter.path(), &destination_label) {
        Ok(source) if std::fs::read_to_string(&manifest).is_ok_and(|current| current == source) => {
            unchanged_files.push(name);
        }
        Ok(source) => {
            std::fs::write(&manifest, source)
                .with_context(|| format!("writing `{}`", manifest.display()))?;
            created_files.push(name);
        }
        Err(diagnostics) => {
            for path in created_paths {
                std::fs::remove_file(&path)
                    .with_context(|| format!("removing `{}`", path.display()))?;
            }
            conflicts.extend(diagnostics.into_iter().map(|diagnostic| FileConflict {
                path: name.clone(),
                reason: diagnostic.message,
            }));
            return Ok(refused(unchanged_files, conflicts, destination_label));
        }
    }

    created_files.sort();
    unchanged_files.sort();
    let manifest_packages = struo_frontend::example_packages(starter.path())?
        .iter()
        .map(|package| normalize_relative_path(&join_display_path(&destination_label, package)))
        .collect::<std::collections::BTreeSet<_>>();
    let graph = struo_frontend::load_graph_workspace(workspace).context(
        "loading the workspace after materializing the example; the files were written successfully",
    )?;
    let mut targets = graph
        .iter()
        .filter(|target| manifest_packages.contains(&target.label.package))
        .map(|target| MaterializedTarget {
            id: target.label.id.clone(),
            kind: target.kind.clone(),
            verbs: target.verbs.iter().map(|verb| verb.name.clone()).collect(),
        })
        .collect::<Vec<_>>();
    targets.sort_by(|left, right| left.id.cmp(&right.id));

    let diagnostics = struo_frontend::validate_workspace_graph(workspace, &graph)?;
    let workspace_validation = json!({
        "valid": diagnostics.is_empty(),
        "target_count": graph.len(),
        "diagnostics": diagnostics,
    });
    let suggested_calls = suggested_calls(entrypoint.as_deref().unwrap_or(kind), &targets);

    Ok(MaterializeExampleResult {
        materialized: true,
        kind: kind.to_string(),
        slug: slug.to_string(),
        destination: destination_label,
        created_files,
        unchanged_files,
        conflicts: Vec::new(),
        targets,
        workspace_validation: Some(workspace_validation),
        suggested_calls,
    })
}

fn prepare_example(
    workspace: &Path,
    kind: &str,
    slug: &str,
    destination: &str,
) -> Result<ExamplePreparation> {
    let schema = crate::commands::suggest::find_target_kind(workspace, kind)?;
    let bundle = struo_frontend::load_target_kind_example(&schema, slug)?;
    let entrypoint = schema
        .examples
        .into_iter()
        .find(|example| example.slug == slug)
        .and_then(|example| example.entrypoint);
    let destination_dir = super::resolve_package_dir(workspace, destination)?;
    let destination_label = normalize_relative_path(destination);
    let files = bundle.files;
    let starter = tempfile::tempdir().context("creating a directory for the starter")?;

    let mut pending = Vec::with_capacity(files.len());
    let mut conflicts = Vec::new();
    let mut unchanged_files = Vec::new();
    for file in files {
        let relative_path = join_display_path(&destination_label, &file.path);
        let path = resolve_example_path(workspace, &destination_dir, &file.path)?;
        let contents = file
            .decoded_contents()
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("decoding example file `{}`", file.path))?;
        let copy = resolve_example_path(starter.path(), starter.path(), &file.path)?;
        if let Some(parent) = copy.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&copy, &contents)?;
        if file.path == struo_frontend::STARLARK_BUILD_FILE_NAME {
            continue;
        }
        if let Some(reason) = unsafe_path_reason(workspace, &path)? {
            conflicts.push(FileConflict {
                path: relative_path,
                reason,
            });
            continue;
        }
        match std::fs::read(&path) {
            Ok(existing) if existing == contents => {
                unchanged_files.push(relative_path);
            }
            Ok(_) => conflicts.push(FileConflict {
                path: relative_path,
                reason: "an existing file has different contents".to_string(),
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                pending.push(PendingFile {
                    relative_path,
                    path,
                    contents,
                });
            }
            Err(error) => conflicts.push(FileConflict {
                path: relative_path,
                reason: format!("could not read the existing path: {error}"),
            }),
        }
    }

    Ok(ExamplePreparation {
        destination_label,
        entrypoint,
        pending,
        conflicts,
        unchanged_files,
        starter,
    })
}

fn suggested_calls(kind: &str, targets: &[MaterializedTarget]) -> Vec<SuggestedCall> {
    let mut suggested_calls = vec![SuggestedCall {
        tool: "struo_validate_workspace",
        arguments: json!({}),
        reason: "Confirm the complete workspace after any customization.".to_string(),
    }];
    for target in targets.iter().filter(|target| target.kind == kind) {
        if target.verbs.iter().any(|name| name == "build") {
            suggested_calls.push(SuggestedCall {
                tool: "struo_build_target",
                arguments: json!({ "target": target.id }),
                reason: format!("Build the materialized `{}` target.", target.kind),
            });
        }
        if target.verbs.iter().any(|name| name == "run") {
            suggested_calls.push(SuggestedCall {
                tool: "struo_run_target",
                arguments: json!({ "target": target.id }),
                reason: format!("Run the materialized `{}` target.", target.kind),
            });
        }
        if target.verbs.iter().any(|name| name == "test") {
            suggested_calls.push(SuggestedCall {
                tool: "struo_run_tests",
                arguments: json!({ "target": target.id }),
                reason: format!("Test the materialized `{}` target.", target.kind),
            });
        }
    }
    suggested_calls
}

pub(super) fn render_materialize_example_human(result: &MaterializeExampleResult) -> String {
    if !result.materialized {
        let mut text = format!(
            "example {} was not materialized ({} conflicts)\n",
            result.slug,
            result.conflicts.len()
        );
        for conflict in &result.conflicts {
            writeln!(&mut text, "  {}: {}", conflict.path, conflict.reason).ok();
        }
        return text;
    }
    format!(
        "materialized example {} at {} ({} created, {} unchanged, {} targets)\n",
        result.slug,
        if result.destination.is_empty() {
            "."
        } else {
            &result.destination
        },
        result.created_files.len(),
        result.unchanged_files.len(),
        result.targets.len()
    )
}

#[cfg(test)]
mod tests;
