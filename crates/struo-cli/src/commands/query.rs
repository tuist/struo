//! `struo query` - inspect the typed build graph.

pub(crate) mod docs;
mod expression;
mod external_source;
mod graph_repro;
mod script;
pub(crate) mod test_case;
pub(crate) mod test_plan;

pub(crate) use graph_repro::{graph_repro, graph_repro_value};
pub(crate) use script::script_validation_value;
pub(crate) use test_case::test_case_value;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use struo_core::{
    EvidenceRecord, EvidenceStore, TestBatchAttempt, TestManifest, TestTimingStore, TestUnit,
};
use tokio::io::AsyncWriteExt;

use crate::cli::{Format, Output};
use crate::render;

#[derive(Debug, PartialEq, Eq, Serialize)]
struct TargetRecord {
    id: String,
    package: String,
    name: String,
    kind: String,
    deps: Vec<String>,
    dependency_edges: std::collections::BTreeMap<String, Vec<String>>,
    visibility: Vec<String>,
    verbs: Vec<String>,
    tools: Vec<struo_frontend::ToolRequirement>,
    /// What a script reads and writes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    inputs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    outputs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    diagnostics: Vec<struo_frontend::Diagnostic>,
    /// Present when the target is incompatible with the configuration.
    #[serde(skip_serializing_if = "Option::is_none")]
    incompatible: Option<struo_frontend::Incompatibility>,
}

#[derive(Debug, Serialize)]
struct TestTargetRecord {
    id: String,
    kind: String,
    deps: Vec<String>,
    runner: Option<String>,
    labels: Vec<String>,
    results_path: Option<String>,
}

#[derive(Debug, Serialize)]
struct WorkspaceValidation {
    valid: bool,
    target_count: usize,
    diagnostics: Vec<struo_frontend::Diagnostic>,
}

#[derive(Debug, Serialize)]
struct WorkspaceSummary {
    root: String,
    configuration: struo_frontend::BuildConfiguration,
    root_manifest: RootManifestSummary,
    target_count: Option<usize>,
    packages: Vec<String>,
    empty: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    load_error: Option<String>,
    suggested_calls: Vec<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct RootManifestSummary {
    path: String,
    exists: bool,
}

#[derive(Debug, Serialize)]
struct ModuleValidation {
    valid: bool,
    path: String,
    target_kinds: Vec<struo_frontend::TargetKindSchema>,
    diagnostics: Vec<ModuleDiagnostic>,
}

#[derive(Debug, Serialize)]
struct ModuleDiagnostic {
    code: &'static str,
    message: String,
    repairs: Vec<&'static str>,
}

pub async fn targets(
    workspace: &Path,
    output: Output,
    target: Option<&str>,
    kind: Option<&str>,
) -> Result<()> {
    let graph = targets_graph(workspace, target)?;
    let empty = graph.is_empty();
    let records = target_records(graph, kind);
    let human = || {
        let mut human = render_targets_human(&records);
        if empty {
            human.push_str(super::suggest::NO_TARGETS_HELP);
            human.push('\n');
        }
        human
    };
    write_body(output, human, &records).await
}

/// Every target, or `target` and what it depends on.
pub(crate) fn targets_graph(
    workspace: &Path,
    target: Option<&str>,
) -> Result<Vec<struo_frontend::GraphTarget>> {
    let Some(target) = target else {
        let (_, graph) =
            crate::native_invocation::query_graph(workspace).context("loading graph")?;
        ensure_graph_discoverable(&graph)?;
        return Ok(graph);
    };
    let (_, graph) =
        crate::native_invocation::query_target_graph(workspace, target).context("loading graph")?;
    ensure_graph_discoverable(&graph)?;
    let id = struo_frontend::normalize_cli_target(workspace, target)?;
    let mut wanted = vec![crate::commands::suggest::find_graph_target(&graph, &id)?
        .label
        .id
        .clone()];
    let by_id = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<std::collections::HashMap<_, _>>();
    let mut reached = std::collections::HashSet::new();
    while let Some(id) = wanted.pop() {
        if let Some(target) = by_id.get(id.as_str()) {
            if reached.insert(id) {
                wanted.extend(target.deps.iter().cloned());
                wanted.extend(target.dependency_edges.values().flatten().cloned());
            }
        }
    }
    Ok(graph
        .into_iter()
        .filter(|target| reached.contains(&target.label.id))
        .collect())
}

/// The files a script reads and writes, from its `# struo` lines.
pub(crate) fn script_files(target: &struo_frontend::GraphTarget) -> [Vec<String>; 2] {
    let list = |name: &str| match target.attrs.get(name) {
        Some(struo_frontend::AttrValue::List(values))
            if target.kind == struo_frontend::SCRIPT_FILE_KIND =>
        {
            values
                .iter()
                .filter_map(struo_frontend::AttrValue::as_str)
                .map(str::to_string)
                .collect()
        }
        _ => Vec::new(),
    };
    let mut inputs = list("inputs");
    inputs.extend(list("input_patterns"));
    [inputs, list("outputs")]
}

/// A target that could not load only because this host lacks a tool its
/// target kind requires, such as a native project whose resolver needs a
/// platform SDK. Like a target incompatible with the host platform, it stays
/// in the graph with its diagnostics: discovery and wildcard selection skip
/// it, and naming it fails with its diagnostic.
pub(crate) fn unavailable_on_host(target: &struo_frontend::GraphTarget) -> bool {
    !target.diagnostics.is_empty()
        && target
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code == "required_tool_not_found")
}

/// `selected` without its targets that are incompatible with the
/// configuration, for selections Struo made itself: targetless and `--all`
/// fan-outs, test selection, and a name that stands for several targets.
/// Each skipped target is named with its unmet tokens.
pub(crate) fn without_incompatible(
    graph: &[struo_frontend::GraphTarget],
    selected: Vec<String>,
) -> Vec<String> {
    let incompatible = struo_frontend::incompatible_targets(graph);
    selected
        .into_iter()
        .filter(|id| {
            let Some(incompatibility) = incompatible.get(id) else {
                return true;
            };
            eprintln!(
                "struo: skipping `{id}`, which is incompatible with this configuration: {}",
                incompatibility.reason()
            );
            false
        })
        .collect()
}

/// Read-only discovery over the loaded graph. Targets unavailable on this
/// host do not block it; every other loading diagnostic does.
pub(crate) fn ensure_graph_discoverable(graph: &[struo_frontend::GraphTarget]) -> Result<()> {
    ensure_graph_loaded(graph, unavailable_on_host)
}

pub(crate) fn ensure_graph_resolved(graph: &[struo_frontend::GraphTarget]) -> Result<()> {
    ensure_graph_loaded(graph, |_| false)
}

fn ensure_graph_loaded(
    graph: &[struo_frontend::GraphTarget],
    skip: impl Fn(&struo_frontend::GraphTarget) -> bool,
) -> Result<()> {
    if let Some(diagnostic) = graph
        .iter()
        .filter(|target| {
            target.attrs.get("_optional_resolution") != Some(&struo_frontend::AttrValue::Bool(true))
                && !skip(target)
        })
        .flat_map(|target| &target.diagnostics)
        .next()
    {
        return Err(struo_frontend::analysis::AnalysisFailure {
            diagnostic: diagnostic.clone(),
        }
        .into());
    }
    if let Some(target) = graph.iter().find(|target| target.deferred.is_some()) {
        return Err(struo_frontend::analysis::AnalysisFailure {
            diagnostic: struo_frontend::Diagnostic::new(
                "deferred_graph_incomplete",
                "some targets of this project are not known until it is built once",
            )
            .with_target(&target.label.id)
            .with_attribute("deferred")
            .with_repair("Run `struo build`, or `struo test` when you need its tests, then retry. Queries only read; they never build."),
        }
        .into());
    }
    Ok(())
}

pub async fn workspace(workspace: &Path, output: Output) -> Result<()> {
    let summary = workspace_summary(workspace);
    write_body(output, || render_workspace_summary(&summary), &summary).await
}

pub(crate) fn workspace_value(workspace: &Path) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(workspace_summary(workspace))?)
}

fn workspace_summary(workspace: &Path) -> WorkspaceSummary {
    let loaded = crate::native_invocation::query_graph(workspace);
    let workspace = loaded
        .as_ref()
        .map_or(workspace, |(root, _)| root.as_path());
    let root_manifest_path = struo_frontend::root_manifest_path(workspace);
    let configuration = struo_frontend::load_workspace_configuration(workspace).unwrap_or_default();
    match &loaded {
        Ok((_, graph)) => {
            let packages = graph
                .iter()
                .map(|target| target.label.package.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let target_count = graph.len();
            WorkspaceSummary {
                root: workspace.to_string_lossy().into_owned(),
                configuration,
                root_manifest: RootManifestSummary {
                    path: root_manifest_path.to_string_lossy().into_owned(),
                    exists: root_manifest_path.is_file(),
                },
                target_count: Some(target_count),
                packages,
                empty: target_count == 0,
                load_error: None,
                suggested_calls: if target_count == 0 {
                    vec![serde_json::json!({
                        "tool": "struo_list_target_kinds",
                        "arguments": {},
                        "reason": "Discover a target kind and starter for this empty workspace."
                    })]
                } else {
                    vec![
                        serde_json::json!({
                            "tool": "struo_query_targets",
                            "arguments": {},
                            "reason": "Inspect canonical target identifiers."
                        }),
                        serde_json::json!({
                            "tool": "struo_validate_workspace",
                            "arguments": {},
                            "reason": "Validate the complete loaded graph."
                        }),
                    ]
                },
            }
        }
        Err(error) => WorkspaceSummary {
            root: workspace.to_string_lossy().into_owned(),
            configuration,
            root_manifest: RootManifestSummary {
                path: root_manifest_path.to_string_lossy().into_owned(),
                exists: root_manifest_path.is_file(),
            },
            target_count: None,
            packages: Vec::new(),
            empty: false,
            load_error: Some(error.to_string()),
            suggested_calls: vec![
                serde_json::json!({
                    "tool": "struo_validate_workspace",
                    "arguments": {},
                    "reason": "Inspect the workspace loading or validation failure."
                }),
                serde_json::json!({
                    "tool": "struo_export_graph_repro",
                    "arguments": {},
                    "reason": "When a native project fails to load, suggest that the user export a redacted reproduction without source code."
                }),
            ],
        },
    }
}

fn render_workspace_summary(summary: &WorkspaceSummary) -> String {
    let target_count = summary
        .target_count
        .map_or_else(|| "unavailable".to_string(), |count| count.to_string());
    let mut text = format!(
        "workspace: {}\nconfiguration: {}-{} [{}]\nroot manifest: {} ({})\ntargets: {}\n",
        summary.root,
        summary.configuration.os,
        summary.configuration.arch,
        summary.configuration.tokens.join(", "),
        summary.root_manifest.path,
        if summary.root_manifest.exists {
            "present"
        } else {
            "absent"
        },
        target_count
    );
    if let Some(error) = &summary.load_error {
        let _ = writeln!(text, "load error: {error}");
    }
    text
}

pub async fn expression(workspace: &Path, output: Output, query: &str) -> Result<()> {
    let (_, graph) = crate::native_invocation::query_graph(workspace).context("loading graph")?;
    ensure_graph_discoverable(&graph)?;
    let result = expression::evaluate(query, &graph)?;
    write_body(output, || expression::render_human(&result), &result).await
}

pub async fn script(workspace: &Path, output: Output, path: &str) -> Result<ExitCode> {
    script::inspect(workspace, output, path).await
}

/// An invalid result exits 1. A validation that could not run is an error,
/// which exits 2.
pub(crate) fn validation_exit_code(valid: bool) -> ExitCode {
    if valid {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

pub async fn validate_workspace(workspace: &Path, output: Output) -> Result<ExitCode> {
    let validation = workspace_validation(workspace)?;
    write_body(
        output,
        || render_workspace_validation(&validation),
        &validation,
    )
    .await?;
    Ok(validation_exit_code(validation.valid))
}

pub async fn validate_actions(
    workspace: &Path,
    output: Output,
    target: &str,
    verb: &str,
    action: Option<usize>,
) -> Result<ExitCode> {
    let xdg = struo_core::Xdg::from_env();
    let cache = crate::cache_provider::resolve(workspace, &xdg)?;
    let validation =
        crate::commands::graph::validate_action_contracts(workspace, &cache, target, verb, action)
            .await?;
    write_body(
        output,
        || render_action_validation_human(&validation),
        &validation,
    )
    .await?;
    Ok(validation_exit_code(validation.valid))
}

fn render_action_validation_human(
    validation: &crate::commands::graph::ActionContractValidation,
) -> String {
    let mut text = format!(
        "{} {}: {} ({} actions)\n",
        validation.target,
        validation.verb,
        if validation.valid { "valid" } else { "invalid" },
        validation.actions_run
    );
    for diagnostic in &validation.diagnostics {
        let _ = writeln!(text, "  {}: {}", diagnostic.code, diagnostic.message);
        for repair in &diagnostic.repairs {
            let _ = writeln!(text, "    repair: {repair}");
        }
    }
    for limitation in &validation.limitations {
        let _ = writeln!(text, "  limitation: {limitation}");
    }
    text
}

pub async fn module_contract(output: Output) -> Result<()> {
    let contract = struo_frontend::module_authoring_contract();
    write_body(
        output,
        || "project module authoring contract\n".to_string(),
        &contract,
    )
    .await
}

pub(crate) fn module_contract_value() -> Result<serde_json::Value> {
    Ok(serde_json::to_value(
        struo_frontend::module_authoring_contract(),
    )?)
}

pub async fn external_source(output: Output, url: &str, max_bytes: usize) -> Result<()> {
    let url = url.to_string();
    let source = tokio::task::spawn_blocking(move || external_source::fetch(&url, max_bytes))
        .await
        .context("joining external source fetch")??;
    write_body(
        output,
        || {
            format!(
                "external source: {} bytes{}\n{}",
                source.byte_count,
                if source.truncated { " (truncated)" } else { "" },
                source.content
            )
        },
        &source,
    )
    .await
}

pub(crate) fn external_source_value(url: &str, max_bytes: usize) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(external_source::fetch(
        url, max_bytes,
    )?)?)
}

pub async fn validate_module(workspace: &Path, output: Output, path: &str) -> Result<ExitCode> {
    let validation = module_validation(workspace, path)?;
    write_body(
        output,
        || render_module_validation(&validation),
        &validation,
    )
    .await?;
    Ok(validation_exit_code(validation.valid))
}

pub(crate) fn module_validation_value(workspace: &Path, path: &str) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(module_validation(workspace, path)?)?)
}

fn module_validation(workspace: &Path, path: &str) -> Result<ModuleValidation> {
    let relative = struo_core::WorkspacePath::try_from(path)
        .map_err(|error| anyhow!("invalid module path: {error}"))?;
    if relative.as_str().is_empty() {
        anyhow::bail!("module path must name a Starlark file");
    }
    let source_path = relative.resolve(workspace);
    let source = match std::fs::read_to_string(&source_path) {
        Ok(source) => source,
        Err(error) => {
            return Ok(ModuleValidation {
                valid: false,
                path: relative.to_string(),
                target_kinds: Vec::new(),
                diagnostics: vec![ModuleDiagnostic {
                    code: "module_read_failed",
                    message: format!("reading module `{}`: {error}", source_path.display()),
                    repairs: vec![
                        "Create the module at the requested workspace-relative path.",
                        "Ensure the module is readable UTF-8 text, then validate again.",
                    ],
                }],
            });
        }
    };
    match struo_frontend::validate_module_source(workspace, relative.as_str(), &source) {
        Ok(target_kinds) => Ok(ModuleValidation {
            valid: true,
            path: relative.to_string(),
            target_kinds,
            diagnostics: Vec::new(),
        }),
        Err(error) => Ok(ModuleValidation {
            valid: false,
            path: relative.to_string(),
            target_kinds: Vec::new(),
            diagnostics: vec![ModuleDiagnostic {
                code: "invalid_module",
                message: error.to_string(),
                repairs: vec![
                    "Compare the module with struo query module-contract.",
                    "Fix the reported Starlark or target kind contract error and validate again.",
                ],
            }],
        }),
    }
}

fn render_module_validation(validation: &ModuleValidation) -> String {
    if validation.valid {
        return format!(
            "module valid: {} ({} target kinds)\n",
            validation.path,
            validation.target_kinds.len()
        );
    }
    format!(
        "module invalid: {}\n{}\n",
        validation.path, validation.diagnostics[0].message
    )
}

pub(crate) fn workspace_validation_value(workspace: &Path) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(workspace_validation(workspace)?)?)
}

fn workspace_validation(workspace: &Path) -> Result<WorkspaceValidation> {
    let (workspace, graph) = crate::native_invocation::query_graph(workspace)?;
    let workspace = workspace.as_path();
    let target_count = graph.len();
    let diagnostics = struo_frontend::validate_workspace_graph(workspace, &graph)?;
    Ok(WorkspaceValidation {
        valid: diagnostics.is_empty(),
        target_count,
        diagnostics,
    })
}

fn render_workspace_validation(validation: &WorkspaceValidation) -> String {
    if validation.valid {
        return format!("workspace valid: {} targets\n", validation.target_count);
    }
    let mut out = format!(
        "workspace invalid: {} diagnostics across {} targets\n",
        validation.diagnostics.len(),
        validation.target_count
    );
    for diagnostic in &validation.diagnostics {
        let _ = writeln!(out, "{}: {}", diagnostic.code, diagnostic.message);
        for repair in &diagnostic.repairs {
            let _ = writeln!(out, "  repair: {repair}");
        }
    }
    out
}

fn target_records(
    graph: Vec<struo_frontend::GraphTarget>,
    kind: Option<&str>,
) -> Vec<TargetRecord> {
    let mut incompatible = struo_frontend::incompatible_targets(&graph);
    graph
        .into_iter()
        .filter(|target| kind.is_none_or(|kind| target.kind == kind))
        .map(|target| (script_files(&target), target))
        .map(|([inputs, outputs], target)| TargetRecord {
            incompatible: incompatible.remove(&target.label.id),
            inputs,
            outputs,
            id: target.label.id,
            package: target.label.package,
            name: target.label.name,
            kind: target.kind,
            deps: target.deps,
            dependency_edges: target.dependency_edges,
            visibility: target.visibility,
            verbs: target.verbs.into_iter().map(|verb| verb.name).collect(),
            tools: target.tools,
            diagnostics: target.diagnostics,
        })
        .collect::<Vec<_>>()
}

pub async fn verbs(workspace: &Path, output: Output, target_id: &str) -> Result<()> {
    let (_, graph) = crate::native_invocation::query_target_graph(workspace, target_id)
        .context("loading graph")?;
    ensure_graph_discoverable(&graph)?;
    let target = crate::commands::suggest::find_graph_target(&graph, target_id)?;
    ensure_graph_resolved(std::slice::from_ref(target))?;
    write_body(output, || render_verbs_human(target), target).await
}

pub async fn schema(workspace: &Path, output: Output, kind: &str) -> Result<()> {
    let schema = crate::commands::suggest::find_target_kind(workspace, kind)?;
    write_body(output, || render_schema_human(&schema), &schema).await
}

pub async fn example(workspace: &Path, output: Output, kind: &str, slug: &str) -> Result<()> {
    let example = example_bundle(workspace, kind, slug)?;
    write_body(output, || render_example_human(&example), &example).await
}

/// A starter's files.
pub(crate) fn example_bundle(
    workspace: &Path,
    kind: &str,
    slug: &str,
) -> Result<struo_frontend::TargetKindExampleBundle> {
    let schema = crate::commands::suggest::find_target_kind(workspace, kind)?;
    Ok(struo_frontend::load_target_kind_example(&schema, slug)?)
}

#[derive(Debug, Serialize)]
struct TargetKindSummary {
    kind: String,
    docs: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    source_references: Vec<struo_frontend::SourceReference>,
    examples: Vec<TargetKindExampleSummary>,
}

#[derive(Debug, Serialize)]
struct TargetKindExampleSummary {
    slug: String,
    name: String,
    use_when: String,
}

impl From<struo_frontend::TargetKindSchema> for TargetKindSummary {
    fn from(schema: struo_frontend::TargetKindSchema) -> Self {
        Self {
            kind: schema.kind,
            docs: schema.docs,
            source_references: schema.source_references,
            examples: schema
                .examples
                .into_iter()
                .map(|example| TargetKindExampleSummary {
                    slug: example.slug,
                    name: example.name,
                    use_when: example.use_when,
                })
                .collect(),
        }
    }
}

pub async fn target_kinds(workspace: &Path, output: Output, query: Option<&str>) -> Result<()> {
    let schemas = matching_target_kind_schemas(workspace, query)?;
    let summaries: Vec<TargetKindSummary> =
        schemas.into_iter().map(TargetKindSummary::from).collect();
    write_body(output, || render_target_kinds_human(&summaries), &summaries).await
}

pub(crate) fn matching_target_kind_schemas(
    workspace: &Path,
    query: Option<&str>,
) -> Result<Vec<struo_frontend::TargetKindSchema>> {
    let mut schemas = struo_frontend::target_kind_schemas_for_workspace(workspace)?;
    let terms = query
        .into_iter()
        .flat_map(|query| query.split(|character: char| !character.is_alphanumeric()))
        .map(str::to_lowercase)
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>();
    if terms.is_empty() {
        return Ok(schemas);
    }

    let families = terms
        .iter()
        .filter(|term| {
            schemas
                .iter()
                .any(|schema| target_kind_family(schema) == term.as_str())
        })
        .collect::<Vec<_>>();
    if families.len() == 1 {
        let family = families[0];
        schemas.retain(|schema| matches_target_kind_family(schema, family));
        return Ok(schemas);
    }
    if !families.is_empty() {
        let specific_terms = terms
            .iter()
            .filter(|term| {
                !generic_target_kind_query_term(term)
                    && !families
                        .iter()
                        .any(|family| family.as_str() == term.as_str())
            })
            .cloned()
            .collect::<Vec<_>>();
        schemas.retain(|schema| {
            families
                .iter()
                .any(|family| matches_target_kind_family(schema, family))
                || target_kind_matches_terms(schema, &specific_terms)
        });
        return Ok(schemas);
    }

    if let Some(segment) = terms.iter().find(|term| {
        schemas
            .iter()
            .any(|schema| target_kind_segments(schema).any(|candidate| candidate == term.as_str()))
    }) {
        schemas.retain(|schema| {
            target_kind_segments(schema).any(|candidate| candidate == segment.as_str())
        });
        return Ok(schemas);
    }

    schemas.retain(|schema| target_kind_matches_terms(schema, &terms));
    Ok(schemas)
}

fn generic_target_kind_query_term(term: &str) -> bool {
    matches!(
        term,
        "app"
            | "application"
            | "binary"
            | "build"
            | "existing"
            | "executable"
            | "kind"
            | "kinds"
            | "libraries"
            | "library"
            | "mixed"
            | "native"
            | "repository"
            | "runner"
            | "runners"
            | "target"
            | "targets"
            | "test"
            | "tests"
            | "typed"
    )
}

fn target_kind_family(schema: &struo_frontend::TargetKindSchema) -> &str {
    schema.kind.split('_').next().unwrap_or(&schema.kind)
}

fn matches_target_kind_family(schema: &struo_frontend::TargetKindSchema, family: &str) -> bool {
    target_kind_family(schema) == family
        || (schema.verbs.iter().any(|verb| verb.name == "test")
            && schema.tools.iter().any(|tool| tool.name == family))
}

fn target_kind_segments(schema: &struo_frontend::TargetKindSchema) -> impl Iterator<Item = &str> {
    schema.kind.split('_')
}

fn target_kind_matches_terms(schema: &struo_frontend::TargetKindSchema, terms: &[String]) -> bool {
    let mut searchable = format!("{} {}", schema.kind, schema.docs);
    for example in &schema.examples {
        searchable.push(' ');
        searchable.push_str(&example.slug);
        searchable.push(' ');
        searchable.push_str(&example.name);
        searchable.push(' ');
        searchable.push_str(&example.use_when);
    }
    for reference in &schema.source_references {
        searchable.push(' ');
        searchable.push_str(&reference.system);
        searchable.push(' ');
        searchable.push_str(&reference.symbol);
        searchable.push(' ');
        searchable.push_str(&reference.use_when);
    }
    let searchable_terms = searchable
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
    // Match a term against whole tokens, but allow it to be a substring of a token
    // so a partial query still resolves (for example `spec` finding the `rspec`
    // runner) while staying scoped to individual words rather than the whole blob.
    terms.iter().any(|term| {
        searchable_terms
            .iter()
            .any(|candidate| candidate.contains(term.as_str()))
    })
}

pub async fn target(workspace: &Path, output: Output, target_id: &str) -> Result<()> {
    let (_, graph) = crate::native_invocation::query_target_graph(workspace, target_id)
        .context("loading graph")?;
    ensure_graph_discoverable(&graph)?;
    let target = crate::commands::suggest::find_graph_target(&graph, target_id)?;
    ensure_graph_resolved(std::slice::from_ref(target))?;
    write_body(output, || render_target_human(target), target).await
}

pub async fn graph_fingerprint(
    workspace: &Path,
    output: Output,
    options: crate::commands::fingerprint::GraphFingerprintOptions,
) -> Result<()> {
    let fingerprint = graph_fingerprint_value(workspace, options)?;
    let record: crate::commands::fingerprint::GraphFingerprint =
        serde_json::from_value(fingerprint)?;
    write_body(output, || render_graph_fingerprint_human(&record), &record).await
}

pub(crate) fn graph_fingerprint_value(
    workspace: &Path,
    options: crate::commands::fingerprint::GraphFingerprintOptions,
) -> Result<serde_json::Value> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    ensure_graph_resolved(&graph)?;
    let fingerprint = crate::commands::fingerprint::graph_fingerprint(workspace, &graph, options)?;
    Ok(serde_json::to_value(fingerprint)?)
}

fn render_graph_fingerprint_human(
    fingerprint: &crate::commands::fingerprint::GraphFingerprint,
) -> String {
    use std::fmt::Write as _;
    let mut counts = std::collections::BTreeMap::new();
    for component in &fingerprint.components {
        *counts.entry(component.category.as_str()).or_insert(0usize) += 1;
    }
    let mut out = String::new();
    let _ = writeln!(out, "{}", fingerprint.digest);
    let _ = writeln!(out, "schema: {}", fingerprint.schema);
    let _ = writeln!(out, "targets: {}", fingerprint.target_count);
    let _ = writeln!(out, "sources: {}", fingerprint.source_count);
    if !counts.is_empty() {
        out.push_str("components:");
        for (category, count) in &counts {
            let _ = write!(out, " {category}={count}");
        }
        out.push('\n');
    }
    out
}

pub async fn tests(workspace: &Path, output: Output) -> Result<()> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    ensure_graph_resolved(&graph)?;
    let records = test_records(workspace, &graph);
    write_body(output, || render_tests_human(&records), &records).await
}

pub(crate) fn tests_value(workspace: &Path) -> Result<serde_json::Value> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    ensure_graph_resolved(&graph)?;
    Ok(serde_json::to_value(test_records(workspace, &graph))?)
}

pub async fn affected_tests(
    workspace: &Path,
    output: Output,
    changed_paths: &[String],
) -> Result<()> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    let records = test_plan::affected_tests(workspace, &graph, changed_paths)?;
    write_body(output, || render_affected_tests_human(&records), &records).await
}

pub(crate) fn affected_tests_value(
    workspace: &Path,
    changed_paths: &[String],
) -> Result<serde_json::Value> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    Ok(serde_json::to_value(test_plan::affected_tests(
        workspace,
        &graph,
        changed_paths,
    )?)?)
}

pub async fn test_plan_request(
    workspace: &Path,
    output: Output,
    changed_paths: &[String],
    target: Option<&str>,
    coverage_selection: bool,
    limits: struo_core::ResourceLimits,
) -> Result<()> {
    let (plan, _) = test_plan_record_with_coverage(
        workspace,
        changed_paths,
        target,
        coverage_selection,
        limits,
    )
    .await?;
    write_body(output, || render_test_plan_human(&plan.plan), &plan).await
}

pub(crate) async fn test_plan_record_with_coverage(
    workspace: &Path,
    changed_paths: &[String],
    target: Option<&str>,
    coverage_selection: bool,
    limits: struo_core::ResourceLimits,
) -> Result<(
    test_plan::portable::PortableTestPlan,
    super::test_coverage::ImpactRuns,
)> {
    if !coverage_selection {
        return Ok((
            test_plan_record(workspace, changed_paths, target)?,
            super::test_coverage::ImpactRuns::new(),
        ));
    }
    anyhow::ensure!(
        target.is_none(),
        "coverage selection cannot narrow an explicit target"
    );
    let (workspace, graph, loading) =
        crate::native_invocation::query_graph_recorded(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    let plan = test_plan::plan(workspace, &graph, changed_paths)?;
    let graph_files = loading.workspace_files(workspace)?;
    let (plan, impact_runs) =
        super::test_coverage::narrow(workspace, &graph, &graph_files, plan, limits, false).await?;
    Ok((
        test_plan::portable::PortableTestPlan::export(workspace, &graph, plan)?,
        impact_runs,
    ))
}

pub(crate) fn test_plan_record(
    workspace: &Path,
    changed_paths: &[String],
    target: Option<&str>,
) -> Result<test_plan::portable::PortableTestPlan> {
    anyhow::ensure!(
        target.is_none() || changed_paths.is_empty(),
        "`target` and `changed_paths` are mutually exclusive"
    );
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    let plan = match target {
        Some(target) => test_plan::explicit_plan(workspace, &graph, &[target.to_string()])?,
        None => test_plan::plan(workspace, &graph, changed_paths)?,
    };
    test_plan::portable::PortableTestPlan::export(workspace, &graph, plan)
}

pub(crate) fn explicit_test_batch_plan(
    workspace: &Path,
    target: &str,
    batch: &str,
) -> Result<test_plan::TestPlan> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    test_plan::explicit_batch_plan(workspace, &graph, target, batch)
}

pub(crate) fn test_plan_for_paths(
    workspace: &Path,
    changed_paths: &[String],
) -> Result<test_plan::TestPlan> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    test_plan_for_paths_with_graph(workspace, &graph, changed_paths)
}

pub(crate) fn test_plan_for_paths_with_graph(
    workspace: &Path,
    graph: &[struo_frontend::GraphTarget],
    changed_paths: &[String],
) -> Result<test_plan::TestPlan> {
    test_plan::plan_for_execution(workspace, graph, changed_paths)
}

pub(crate) fn default_test_plan_with_graph(
    workspace: &Path,
    graph: &[struo_frontend::GraphTarget],
    resolver_kinds: &std::collections::BTreeSet<String>,
) -> Result<test_plan::TestPlan> {
    test_plan::default_plan(workspace, graph, resolver_kinds)
}

pub(crate) fn explicit_test_plan(
    workspace: &Path,
    targets: &[String],
) -> Result<test_plan::TestPlan> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    explicit_test_plan_with_graph(workspace, &graph, targets)
}

pub(crate) fn explicit_test_plan_with_graph(
    workspace: &Path,
    graph: &[struo_frontend::GraphTarget],
    targets: &[String],
) -> Result<test_plan::TestPlan> {
    test_plan::explicit_plan(workspace, graph, targets)
}

pub(crate) fn explicit_test_unit_plan(
    workspace: &Path,
    target: &str,
    test_unit: &str,
) -> Result<test_plan::TestPlan> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    explicit_test_unit_plan_with_graph(workspace, &graph, target, test_unit)
}

pub(crate) fn explicit_test_unit_plan_with_graph(
    workspace: &Path,
    graph: &[struo_frontend::GraphTarget],
    target: &str,
    test_unit: &str,
) -> Result<test_plan::TestPlan> {
    let manifest = test_manifest_record_with_graph(workspace, target, graph)?;
    validate_test_unit(&manifest, target, test_unit)?;
    if !test_manifest_is_current_with_graph(workspace, target, &manifest, graph) {
        anyhow::bail!(
            "the test manifest for `{target}` is stale; run the whole target to refresh discovery"
        );
    }
    test_plan::ensure_compatible(workspace, graph, [target])?;
    test_plan::explicit_unit_plan(graph, target, test_unit)
}

pub(crate) fn validate_test_unit(
    manifest: &TestManifest,
    target: &str,
    test_unit: &str,
) -> Result<()> {
    if manifest.case_filtering != "runner_args" {
        anyhow::bail!("target `{target}` does not support explicit test-unit filtering");
    }
    if !manifest.units.iter().any(|unit| unit.id == test_unit) {
        anyhow::bail!(
            "test unit `{test_unit}` is not present in the current manifest for `{target}`; run the whole target to refresh discovery"
        );
    }
    Ok(())
}

pub async fn test_results(
    workspace: &Path,
    output: Output,
    target_id: &str,
    summary_only: bool,
    case: Option<&str>,
    attempt: Option<&str>,
) -> Result<()> {
    let attempt = attempt
        .map(|value| {
            let position = value
                .parse::<i128>()
                .ok()
                .and_then(|value| u64::try_from(value).ok());
            test_case::attempt_position(target_id, position)
        })
        .transpose()?;
    test_case::validate_selection(target_id, summary_only, case, attempt)?;
    if let Some(case) = case {
        let value = test_case_value(workspace, target_id, case, attempt)?;
        return write_body(output, || format!("{value:#}\n"), &value).await;
    }
    let mut value = test_results_value(workspace, target_id)?;
    if summary_only {
        value = test_results_summary_value(&value)?;
    }
    write_body(output, || render_test_results_human(&value), &value).await
}

pub async fn test_manifest(workspace: &Path, output: Output, target_id: &str) -> Result<()> {
    let manifest = test_manifest_record(workspace, target_id)?;
    write_body(output, || render_test_manifest_human(&manifest), &manifest).await
}

pub(crate) fn test_manifest_value(workspace: &Path, target_id: &str) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(test_manifest_record(
        workspace, target_id,
    )?)?)
}

pub(crate) fn test_manifest_record(workspace: &Path, target_id: &str) -> Result<TestManifest> {
    if workspace
        .join(test_manifest_path(target_id)?)
        .with_file_name("failed.json")
        .is_file()
    {
        let (workspace, graph) = crate::native_invocation::query_graph(workspace)?;
        return test_manifest_record_with_graph(&workspace, target_id, &graph);
    }
    if let Some(manifest) = stored_test_manifest_record(workspace, target_id)? {
        return Ok(manifest);
    }
    // Reading a manifest must not mutate the workspace. Persistence happens only
    // through refresh_test_manifest, which runs after an actual whole-target test.
    derive_test_manifest(workspace, target_id)
}

pub(crate) fn test_manifest_record_with_graph(
    workspace: &Path,
    target_id: &str,
    graph: &[struo_frontend::GraphTarget],
) -> Result<TestManifest> {
    let failed = read_test_manifest(
        &workspace
            .join(test_manifest_path(target_id)?)
            .with_file_name("failed.json"),
    )?;
    let successful = stored_test_manifest_record(workspace, target_id)?;
    // The full list also backs scheduled shards. A partial run at the same
    // revision must not hide units that those shards still need to execute.
    if let (Some(full), Some(partial)) = (&successful, &failed) {
        if full.discovery_fingerprint != partial.discovery_fingerprint
            && test_manifest_is_current_with_graph(workspace, target_id, partial, graph)
        {
            return Ok(partial.clone());
        }
    }
    if let Some(manifest) = successful.or(failed) {
        return Ok(manifest);
    }
    derive_test_manifest_from_graph(workspace, target_id, graph)
}

pub(crate) fn stored_test_manifest_record(
    workspace: &Path,
    target_id: &str,
) -> Result<Option<TestManifest>> {
    read_test_manifest(&workspace.join(test_manifest_path(target_id)?))
}

fn read_test_manifest(stored_path: &Path) -> Result<Option<TestManifest>> {
    if stored_path.is_file() {
        let raw = std::fs::read_to_string(stored_path)
            .with_context(|| format!("reading `{}`", stored_path.display()))?;
        return serde_json::from_str(&raw)
            .with_context(|| format!("parsing `{}`", stored_path.display()))
            .map(Some);
    }
    Ok(None)
}

pub(crate) fn refresh_test_manifest_for_target(
    workspace: &Path,
    target: &struo_frontend::GraphTarget,
    discovery_before: Option<&str>,
    results: Option<&serde_json::Value>,
) -> Result<TestManifest> {
    let started = std::time::Instant::now();
    let manifest = derive_test_manifest_for_target(workspace, target, results)?;
    tracing::trace!(target_id = %target.label.id, elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX), "test manifest derivation");
    let started = std::time::Instant::now();
    let graph = crate::native_invocation::query_graph(workspace).and_then(|(workspace, graph)| {
        ensure_graph_resolved(&graph)?;
        Ok((workspace, graph))
    });
    tracing::trace!(target_id = %target.label.id, elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX), "portable discovery graph reload");
    let started = std::time::Instant::now();
    let fingerprint = graph.and_then(|(workspace, graph)| {
        test_plan::portable::discovery_fingerprint(&workspace, &graph, &target.label.id)
    });
    let computed = fingerprint.is_ok();
    if let Err(error) = &fingerprint {
        tracing::debug!(target = %target.label.id, %error, "discovery binding unavailable");
    }
    let fingerprint = fingerprint
        .ok()
        .filter(|actual| discovery_before == Some(actual.as_str()));
    tracing::trace!(target_id = %target.label.id, phase = "after_test", elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX), computed, matched = fingerprint.is_some(), "portable discovery binding");
    let manifest = manifest.with_discovery_fingerprint(fingerprint)?;
    let failed = results.is_some_and(|r| !super::graph::test_results_passed(r, true));
    write_test_manifest(workspace, &manifest, failed)?;
    Ok(manifest)
}

fn write_test_manifest(workspace: &Path, manifest: &TestManifest, failed: bool) -> Result<()> {
    let path = workspace.join(test_manifest_path(&manifest.target)?);
    let failed_path = path.with_file_name("failed.json");
    let path = if failed { &failed_path } else { &path };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating `{}`", parent.display()))?;
    }
    let raw = serde_json::to_vec_pretty(&manifest).context("serializing test manifest")?;
    std::fs::write(path, raw).with_context(|| format!("writing `{}`", path.display()))?;
    if !failed && failed_path.is_file() {
        std::fs::remove_file(failed_path)?;
    }
    Ok(())
}

fn derive_test_manifest(workspace: &Path, target_id: &str) -> Result<TestManifest> {
    let (workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let workspace = workspace.as_path();
    ensure_graph_resolved(&graph)?;
    derive_test_manifest_from_graph(workspace, target_id, &graph)
}

fn derive_test_manifest_from_graph(
    workspace: &Path,
    target_id: &str,
    graph: &[struo_frontend::GraphTarget],
) -> Result<TestManifest> {
    let target = crate::commands::suggest::find_graph_target(graph, target_id)?;
    let results = workspace
        .join(test_results_path(target_id)?)
        .is_file()
        .then(|| test_results_value(workspace, target_id))
        .transpose()?;
    derive_test_manifest_for_target(workspace, target, results.as_ref())
}

fn derive_test_manifest_for_target(
    workspace: &Path,
    target: &struo_frontend::GraphTarget,
    results: Option<&serde_json::Value>,
) -> Result<TestManifest> {
    let target_id = &target.label.id;
    if !has_verb(target, "test") {
        anyhow::bail!("target `{target_id}` does not expose the test verb");
    }
    let provider = metadata_provider(workspace, target);
    let test_info = provider
        .as_ref()
        .and_then(|provider| provider.get("test_info"))
        .cloned();
    let runner = test_info
        .as_ref()
        .and_then(|info| info.pointer("/runner/type"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let mut listing_supported = test_info
        .as_ref()
        .and_then(|info| info.pointer("/listing/supported"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let mut case_filtering = test_info
        .as_ref()
        .and_then(|info| info.pointer("/filtering/case_filtering"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unsupported")
        .to_string();
    let mut sharding = struo_core::TestSharding {
        supported: test_info
            .as_ref()
            .and_then(|info| info.pointer("/sharding/supported"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        granularity: test_info
            .as_ref()
            .and_then(|info| info.pointer("/sharding/granularity"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("target")
            .to_string(),
    };
    let (source, units) = if let Some(results) = results {
        // Early termination can leave a partial list fit for reruns only.
        if !super::graph::test_results_passed(results, true) {
            sharding = struo_core::TestSharding::default();
        }
        if results
            .get("selection_supported")
            .and_then(serde_json::Value::as_bool)
            == Some(false)
        {
            listing_supported = false;
            case_filtering = "unsupported".to_string();
            sharding = struo_core::TestSharding::default();
        }
        (
            "normalized_results",
            test_units_from_results(target_id, results)?,
        )
    } else {
        ("whole_target_fallback", Vec::new())
    };
    TestManifest::new(
        target_id,
        runner,
        source,
        listing_supported,
        case_filtering,
        sharding,
        units,
    )
}

pub(crate) fn test_manifest_is_current_with_graph(
    workspace: &Path,
    target_id: &str,
    manifest: &TestManifest,
    graph: &[struo_frontend::GraphTarget],
) -> bool {
    let Some(expected) = manifest.discovery_fingerprint.as_deref() else {
        return false;
    };
    let Ok(actual) = test_plan::portable::discovery_fingerprint(workspace, graph, target_id) else {
        return false;
    };
    let current = actual == expected;
    tracing::debug!(
        target = target_id,
        expected_fingerprint = expected,
        actual_fingerprint = actual,
        current,
        "checked test manifest freshness"
    );
    current
}

fn test_manifest_path(target_id: &str) -> Result<PathBuf> {
    Ok(PathBuf::from(".struo")
        .join("test-manifests")
        .join(target_id_path(target_id)?)
        .join("manifest.json"))
}

fn test_units_from_results(target_id: &str, results: &serde_json::Value) -> Result<Vec<TestUnit>> {
    results
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .map(|case| {
            let id = case
                .get("id")
                .and_then(serde_json::Value::as_str)
                .context("normalized test case is missing its id")?;
            let name = case
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(id);
            let suite = case
                .get("suite")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(target_id);
            Ok(TestUnit {
                id: id.to_string(),
                name: name.to_string(),
                suite: suite.to_string(),
                file: case
                    .get("file")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
            })
        })
        .collect()
}

pub struct EvidenceQuery {
    pub subject: Option<String>,
    pub limit: Option<usize>,
    pub record_type: Option<String>,
    pub status: Option<String>,
    pub concluded_by: Option<String>,
    pub at: Option<String>,
    pub stale: bool,
    pub all: bool,
    pub default_findings_limit: usize,
    pub remember_checks: bool,
}

pub async fn evidence(workspace: &Path, output: Output, query: EvidenceQuery) -> Result<()> {
    match evidence_answer(workspace, query).await? {
        EvidenceAnswer::Actions(records) => {
            write_body(output, || render_evidence_human(&records), &records).await
        }
        EvidenceAnswer::Findings(answer) => {
            write_body(
                output,
                || crate::commands::evidence::freshness::render_human(&answer),
                &answer.to_value()?,
            )
            .await
        }
    }
}

pub(crate) enum EvidenceAnswer {
    Actions(Vec<EvidenceRecord>),
    Findings(crate::commands::evidence::freshness::FindingsAnswer),
}

/// Answers an evidence query: action results by default, as before, and
/// findings when the type, `--at`, or `--stale` asks for them.
pub(crate) async fn evidence_answer(
    workspace: &Path,
    query: EvidenceQuery,
) -> Result<EvidenceAnswer> {
    let findings = match query.record_type.as_deref() {
        None => query.at.is_some() || query.stale || query.all,
        Some("findings") => true,
        Some("action_result") => {
            anyhow::ensure!(
                query.at.is_none() && !query.stale && !query.all && query.concluded_by.is_none(),
                "`--at`, `--stale`, `--all`, and `--concluded-by` apply to findings; pass `--type findings` or drop them"
            );
            false
        }
        Some(other) => {
            anyhow::bail!("unknown evidence type `{other}`; use `action_result` or `findings`")
        }
    };
    let allowed: &[&str] = if findings {
        &["open", "clear"]
    } else {
        &["passed", "failed"]
    };
    if let Some(status) = &query.status {
        anyhow::ensure!(
            allowed.contains(&status.as_str()),
            "status `{status}` does not apply to {}; use one of: {}",
            if findings {
                "findings"
            } else {
                "action results"
            },
            allowed.join(", ")
        );
    }
    if !findings {
        let store = EvidenceStore::open_workspace(workspace);
        let records = store
            .load_matching(
                query.subject.as_deref(),
                query.status.as_deref(),
                query.limit,
            )
            .await?;
        return Ok(EvidenceAnswer::Actions(records));
    }
    let limit = query.limit.unwrap_or(query.default_findings_limit);
    anyhow::ensure!(limit > 0, "evidence limit must be greater than zero");
    let answer = crate::commands::evidence::freshness::query(
        workspace,
        crate::commands::evidence::freshness::FindingsQuery {
            subject: query.subject,
            status: query.status,
            concluded_by: query.concluded_by,
            at: query.at,
            stale: query.stale,
            all: query.all,
            limit,
            remember_checks: query.remember_checks,
        },
    )
    .await?;
    Ok(EvidenceAnswer::Findings(answer))
}

pub async fn test_attempts(
    workspace: &Path,
    output: Output,
    target: Option<&str>,
    limit: Option<usize>,
) -> Result<()> {
    let records = test_attempt_records(workspace, target, limit).await?;
    write_body(output, || render_test_attempts_human(&records), &records).await
}

pub(crate) async fn test_attempt_records(
    workspace: &Path,
    target: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<TestBatchAttempt>> {
    let store = TestTimingStore::open_workspace(workspace);
    let mut records = store.load().await?;
    if let Some(target) = target {
        records.retain(|record| record.target == target);
    }
    if let Some(limit) = limit {
        if limit == 0 {
            anyhow::bail!("test attempt limit must be greater than zero");
        }
        let remove = records.len().saturating_sub(limit);
        records.drain(..remove);
    }
    Ok(records)
}

pub(crate) async fn evidence_records(
    workspace: &Path,
    subject: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<EvidenceRecord>> {
    let store = EvidenceStore::open_workspace(workspace);
    store.load_matching(subject, None, limit).await
}

pub(crate) fn test_results_value(workspace: &Path, target_id: &str) -> Result<serde_json::Value> {
    test_results_value_at(workspace, target_id, None, &[])
}

/// A target's results, unless they are left over from before `since`.
pub(crate) fn test_results_written_since(
    workspace: &Path,
    target_id: &str,
    since: std::time::SystemTime,
) -> Option<serde_json::Value> {
    let path = workspace.join(test_results_path(target_id).ok()?);
    let written = std::fs::metadata(path).ok()?.modified().ok()?;
    (written >= since && written <= std::time::SystemTime::now())
        .then(|| test_results_value(workspace, target_id).ok())
        .flatten()
}

pub(crate) fn test_results_summary_value(value: &serde_json::Value) -> Result<serde_json::Value> {
    let object = value
        .as_object()
        .context("normalized test results must be an object")?;
    // Tolerate results objects that are non-null but partial (for example an
    // errored or minimally-populated run). Missing fields become `null` rather
    // than failing the whole report, which would otherwise make `summary_only`
    // error on runs that the full (non-summary) view returns fine.
    let field = |name: &str| object.get(name).cloned().unwrap_or(serde_json::Value::Null);
    Ok(serde_json::json!({
        "schema": "struo.test_results_summary.v1",
        "source_schema": field("schema"),
        "target": field("target"),
        "runner": field("runner"),
        "status": field("status"),
        "summary": field("summary"),
        "artifacts": field("artifacts"),
    }))
}

pub(crate) fn test_results_value_at(
    workspace: &Path,
    target_id: &str,
    result_path: Option<&str>,
    expected_units: &[String],
) -> Result<serde_json::Value> {
    let path = match result_path {
        Some(path) => struo_core::WorkspacePath::try_from(path)
            .context("test result path must be workspace-relative")?
            .resolve(workspace),
        None => workspace.join(test_results_path(target_id)?),
    };
    let raw = std::fs::read_to_string(&path).with_context(|| {
        if path.exists() {
            format!("reading test result file `{}`", path.display())
        } else {
            format!("test result file not found at `{}`", path.display())
        }
    })?;
    let value = serde_json::from_str(&raw)
        .with_context(|| format!("invalid test result JSON at `{}`", path.display()))?;
    struo_core::validate_test_results_for_units(&value, target_id, expected_units)
        .with_context(|| format!("invalid test result record at `{}`", path.display()))?;
    Ok(value)
}

pub async fn validate_target(
    workspace: &Path,
    output: Output,
    file: Option<PathBuf>,
) -> Result<ExitCode> {
    let raw = read_json_input(file)?;
    let input: ValidateTargetInput = serde_json::from_str(&raw)
        .context("validate-target input is not valid JSON matching `{ \"target\": { ... } }`")?;
    let schemas = struo_frontend::target_kind_schemas_for_workspace(workspace)?;
    let diagnostics = struo_frontend::validate_target(&input.target, &schemas);
    let valid = diagnostics.is_empty();
    let result = if valid {
        ValidateResult::Valid { valid: true }
    } else {
        ValidateResult::Invalid {
            valid: false,
            diagnostics,
        }
    };
    write_body(output, || render_validate_human(&result), &result).await?;
    Ok(validation_exit_code(valid))
}

#[derive(Debug, serde::Deserialize)]
struct ValidateTargetInput {
    target: struo_frontend::TargetSpec,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum ValidateResult {
    Valid {
        valid: bool,
    },
    Invalid {
        valid: bool,
        diagnostics: Vec<struo_frontend::Diagnostic>,
    },
}

pub(crate) fn read_json_input(file: Option<PathBuf>) -> Result<String> {
    if let Some(path) = file {
        std::fs::read_to_string(&path).with_context(|| format!("reading `{}`", path.display()))
    } else {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .context("reading JSON from stdin")?;
        Ok(buf)
    }
}

fn render_verbs_human(target: &struo_frontend::GraphTarget) -> String {
    let mut out = format!("{} ({})\n", target.label.id, target.kind);
    if target.verbs.is_empty() {
        out.push_str("verbs: none\n");
        return out;
    }
    out.push_str("verbs:\n");
    for verb in &target.verbs {
        writeln!(out, "  {}", verb.name).expect("writing to string cannot fail");
        writeln!(out, "    outputs: {}", verb.output_groups.join(", "))
            .expect("writing to string cannot fail");
        if !verb.requires_outputs.is_empty() {
            writeln!(out, "    requires: {}", verb.requires_outputs.join(", "))
                .expect("writing to string cannot fail");
        }
    }
    out
}

fn render_schema_human(schema: &struo_frontend::TargetKindSchema) -> String {
    let mut out = format!("{}: {}\n", schema.kind, schema.docs);
    if !schema.attrs.is_empty() {
        out.push_str("attrs:\n");
        for attr in &schema.attrs {
            let required = if attr.required {
                "required"
            } else {
                "optional"
            };
            let configurable = if attr.configurable {
                ", configurable"
            } else {
                ""
            };
            let availability = if attr.implemented {
                ""
            } else {
                ", unavailable"
            };
            writeln!(
                out,
                "  {}: {} ({required}{configurable}{availability})",
                attr.name, attr.ty
            )
            .expect("writing to string cannot fail");
            if !attr.allowed_values.is_empty() {
                writeln!(out, "    allowed: {}", attr.allowed_values.join(", "))
                    .expect("writing to string cannot fail");
            }
        }
    }
    if !schema.verbs.is_empty() {
        out.push_str("verbs:\n");
        for verb in &schema.verbs {
            let requires = if verb.requires_outputs.is_empty() {
                String::new()
            } else {
                format!(" (requires: {})", verb.requires_outputs.join(", "))
            };
            writeln!(
                out,
                "  {}: {}{}",
                verb.name,
                verb.output_groups.join(", "),
                requires
            )
            .expect("writing to string cannot fail");
        }
    }
    if !schema.tools.is_empty() {
        out.push_str("tools:\n");
        for tool in &schema.tools {
            writeln!(out, "  {}: {}", tool.name, tool.executables.join(", "))
                .expect("writing to string cannot fail");
        }
    }
    if !schema.source_references.is_empty() {
        out.push_str("source references:\n");
        for reference in &schema.source_references {
            writeln!(
                out,
                "  {} {}: {}",
                reference.system, reference.symbol, reference.url
            )
            .expect("writing to string cannot fail");
        }
    }
    out
}

fn render_target_kinds_human(target_kinds: &[TargetKindSummary]) -> String {
    if target_kinds.is_empty() {
        return "target kinds: none\n".to_string();
    }
    let mut out = String::from("target kinds:\n");
    for kind in target_kinds {
        writeln!(out, "  {}: {}", kind.kind, kind.docs).expect("writing to string cannot fail");
        for example in &kind.examples {
            writeln!(out, "    {} - {}", example.slug, example.use_when)
                .expect("writing to string cannot fail");
        }
    }
    out
}

fn render_example_human(example: &struo_frontend::TargetKindExampleBundle) -> String {
    let mut out = format!(
        "example {}: {}\nuse when: {}\nfiles:\n",
        example.slug, example.name, example.use_when
    );
    for file in &example.files {
        writeln!(out, "  {}", file.path).expect("writing to string cannot fail");
    }
    for file in &example.files {
        if file.contents_base64.is_some() {
            continue;
        }
        write!(out, "\n--- {}\n{}", file.path, file.contents)
            .expect("writing to string cannot fail");
        if !file.contents.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn render_evidence_human(records: &[EvidenceRecord]) -> String {
    if records.is_empty() {
        return "evidence: none\n".to_string();
    }
    let mut out = String::from("evidence:\n");
    for record in records {
        let _ = writeln!(
            out,
            "  {} {} {} cache={} exit={} action={}",
            record.subject.display(),
            record.kind,
            evidence_status(record),
            evidence_cache(record),
            record.exit_code,
            record.action_digest
        );
    }
    out
}

fn render_test_attempts_human(records: &[TestBatchAttempt]) -> String {
    if records.is_empty() {
        return "test attempts: none\n".to_string();
    }
    let mut out = String::from("test attempts:\n");
    for record in records {
        let _ = writeln!(
            out,
            "  {} {:?} {} ms worker={} cache={}",
            record.target,
            record.status,
            record.duration_ms,
            record.worker,
            record.cache.as_deref().unwrap_or("unknown")
        );
    }
    out
}

fn evidence_status(record: &EvidenceRecord) -> &'static str {
    match record.status {
        struo_core::EvidenceStatus::Passed => "passed",
        struo_core::EvidenceStatus::Failed => "failed",
    }
}

fn evidence_cache(record: &EvidenceRecord) -> &'static str {
    record.cache.as_str()
}

fn test_records(workspace: &Path, graph: &[struo_frontend::GraphTarget]) -> Vec<TestTargetRecord> {
    graph
        .iter()
        .filter(|target| has_verb(target, "test"))
        .map(|target| {
            let test_info = metadata_test_info(workspace, target);
            TestTargetRecord {
                id: target.label.id.clone(),
                kind: target.kind.clone(),
                deps: target.deps.clone(),
                runner: test_info
                    .as_ref()
                    .and_then(|info| info.pointer("/runner/type"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
                labels: test_info
                    .as_ref()
                    .and_then(|info| info.get("labels"))
                    .and_then(serde_json::Value::as_array)
                    .map_or_default(|labels| {
                        labels
                            .iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    }),
                results_path: test_info
                    .as_ref()
                    .and_then(|info| info.pointer("/outputs/results"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
                    .or_else(|| test_results_path_string(&target.label.id).ok()),
            }
        })
        .collect()
}

fn metadata_test_info(
    workspace: &Path,
    target: &struo_frontend::GraphTarget,
) -> Option<serde_json::Value> {
    if !target
        .providers
        .iter()
        .any(|provider| provider == "struo_test_info")
    {
        return None;
    }
    metadata_provider(workspace, target)?
        .get("test_info")
        .cloned()
}

fn metadata_provider(
    workspace: &Path,
    target: &struo_frontend::GraphTarget,
) -> Option<serde_json::Value> {
    let analyzer = struo_frontend::analysis::AnalysisEngine::for_metadata_target_kinds_recorded(
        workspace,
        &std::collections::BTreeSet::from([target.kind.clone()]),
        struo_frontend::LoadingInputs::default(),
    )
    .ok()?;
    let analysis = analyzer
        .analyze_target_verb(target, workspace, &[], "metadata")
        .ok()?;
    Some(analysis.provider)
}

pub(super) fn test_results_path(target_id: &str) -> Result<PathBuf> {
    Ok(PathBuf::from(".struo")
        .join("out")
        .join(target_id_path(target_id)?)
        .join("test")
        .join("test_results.json"))
}

fn test_results_path_string(target_id: &str) -> Result<String> {
    Ok(test_results_path(target_id)?
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/"))
}

pub(crate) fn target_id_path(target_id: &str) -> Result<PathBuf> {
    let mut path = PathBuf::new();
    for segment in target_id.split('/') {
        if !is_safe_target_id_segment(segment) {
            return Err(anyhow!("invalid target id `{target_id}`"));
        }
        path.push(segment);
    }
    if path.as_os_str().is_empty() {
        return Err(anyhow!("invalid target id `{target_id}`"));
    }
    Ok(path)
}

fn is_safe_target_id_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

fn has_verb(target: &struo_frontend::GraphTarget, name: &str) -> bool {
    target.verbs.iter().any(|verb| verb.name == name)
}

fn render_tests_human(records: &[TestTargetRecord]) -> String {
    if records.is_empty() {
        return "tests: none\n".to_string();
    }
    let mut out = String::from("tests:\n");
    for record in records {
        let runner = record.runner.as_deref().unwrap_or("unknown");
        writeln!(out, "  {} ({}) runner={runner}", record.id, record.kind)
            .expect("writing to string cannot fail");
        if let Some(results_path) = &record.results_path {
            writeln!(out, "    results: {results_path}").expect("writing to string cannot fail");
        }
        if !record.labels.is_empty() {
            writeln!(out, "    labels: {}", record.labels.join(", "))
                .expect("writing to string cannot fail");
        }
    }
    out
}

fn render_affected_tests_human(records: &[test_plan::AffectedTestRecord]) -> String {
    if records.is_empty() {
        return "affected tests: none\n".to_string();
    }
    let mut out = String::from("affected tests:\n");
    for record in records {
        writeln!(out, "  {} ({})", record.id, record.kind).expect("writing to string cannot fail");
        for reason in &record.reasons {
            writeln!(out, "    - {reason}").expect("writing to string cannot fail");
        }
    }
    out
}

fn render_test_plan_human(plan: &test_plan::TestPlan) -> String {
    let mut out = format!("test plan: {}\n", plan.id);
    if plan.batches.is_empty() {
        out.push_str("  batches: none\n");
    } else {
        for batch in &plan.batches {
            writeln!(out, "  {}", batch.target).expect("writing to string cannot fail");
        }
    }
    if !plan.selection.unmatched_paths.is_empty() {
        out.push_str("unmatched changed paths:\n");
        for path in &plan.selection.unmatched_paths {
            writeln!(out, "  {path}").expect("writing to string cannot fail");
        }
    }
    out
}

fn render_test_results_human(value: &serde_json::Value) -> String {
    let target = value
        .get("target")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("<unknown>");
    let status = value
        .get("status")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown");
    let mut out = format!("test results: {target} {status}\n");
    if let Some(summary) = value.get("summary") {
        writeln!(out, "summary: {summary}").expect("writing to string cannot fail");
    }
    if let Some(cases) = value.get("cases").and_then(serde_json::Value::as_array) {
        for case in cases {
            let id = case
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("<unknown>");
            let status = case
                .get("status")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("unknown");
            writeln!(out, "  {status} {id}").expect("writing to string cannot fail");
        }
    }
    out
}

fn render_test_manifest_human(manifest: &TestManifest) -> String {
    let mut out = format!(
        "test manifest: {} source={} filtering={}\n",
        manifest.target, manifest.source, manifest.case_filtering
    );
    if manifest.units.is_empty() {
        out.push_str("  units: none; run the whole target to refresh discovery\n");
        return out;
    }
    for unit in &manifest.units {
        writeln!(out, "  {} {}", unit.id, unit.name).expect("writing to string cannot fail");
    }
    out
}

fn render_target_human(target: &struo_frontend::GraphTarget) -> String {
    let mut out = format!("{} ({})\n", target.label.id, target.kind);
    if !target.srcs.is_empty() {
        writeln!(out, "srcs: {}", target.srcs.join(", ")).expect("writing to string cannot fail");
    }
    if !target.deps.is_empty() {
        writeln!(out, "deps: {}", target.deps.join(", ")).expect("writing to string cannot fail");
    }
    for (role, dependencies) in &target.dependency_edges {
        writeln!(out, "dependencies.{role}: {}", dependencies.join(", "))
            .expect("writing to string cannot fail");
    }
    if !target.attrs.is_empty() {
        out.push_str("attrs:\n");
        for (key, value) in &target.attrs {
            writeln!(out, "  {key} = {value:?}").expect("writing to string cannot fail");
        }
    }
    if !target.verbs.is_empty() {
        out.push_str("verbs: ");
        let names: Vec<&str> = target.verbs.iter().map(|c| c.name.as_str()).collect();
        out.push_str(&names.join(", "));
        out.push('\n');
    }
    if !target.tools.is_empty() {
        out.push_str("tools:\n");
        for tool in &target.tools {
            writeln!(out, "  {}: {}", tool.name, tool.executables.join(", "))
                .expect("writing to string cannot fail");
        }
    }
    out
}

fn render_validate_human(result: &ValidateResult) -> String {
    match result {
        ValidateResult::Valid { .. } => "valid\n".to_string(),
        ValidateResult::Invalid { diagnostics, .. } => {
            let mut out = String::from("invalid:\n");
            for diagnostic in diagnostics {
                let scope = match (&diagnostic.target, &diagnostic.attribute) {
                    (Some(t), Some(a)) => format!(" [{t}/{a}]"),
                    (Some(t), None) => format!(" [{t}]"),
                    (None, Some(a)) => format!(" [{a}]"),
                    (None, None) => String::new(),
                };
                writeln!(
                    out,
                    "  {} ({}){}: {}",
                    diagnostic.code,
                    scope.trim(),
                    scope,
                    diagnostic.message
                )
                .expect("writing to string cannot fail");
                for repair in &diagnostic.repairs {
                    writeln!(out, "    - {repair}").expect("writing to string cannot fail");
                }
            }
            out
        }
    }
}

fn render_targets_human(records: &[TargetRecord]) -> String {
    if records.is_empty() {
        return "targets: none\n".to_string();
    }
    let mut out = String::from("targets:\n");
    for target in records {
        let verbs = if target.verbs.is_empty() {
            "none".to_string()
        } else {
            target.verbs.join(", ")
        };
        writeln!(out, "  {} ({}) [{}]", target.id, target.kind, verbs)
            .expect("writing to string cannot fail");
        for (label, values) in [
            ("inputs", &target.inputs),
            ("outputs", &target.outputs),
            ("needs", &target.deps),
        ] {
            if target.kind == struo_frontend::SCRIPT_FILE_KIND && !values.is_empty() {
                writeln!(out, "    {label}: {}", values.join(", "))
                    .expect("writing to string cannot fail");
            }
        }
        for tool in &target.tools {
            writeln!(
                out,
                "    tool {}: {}",
                tool.name,
                tool.executables.join(", ")
            )
            .expect("writing to string cannot fail");
        }
        if let Some(incompatibility) = &target.incompatible {
            writeln!(out, "    incompatible: {}", incompatibility.reason())
                .expect("writing to string cannot fail");
        }
        for diagnostic in &target.diagnostics {
            writeln!(
                out,
                "    not loaded: {} (see `struo query validate-workspace`)",
                diagnostic.code
            )
            .expect("writing to string cannot fail");
        }
    }
    out
}

pub(crate) async fn write_body<T: Serialize>(
    output: Output,
    human: impl FnOnce() -> String,
    value: &T,
) -> Result<()> {
    let body = match output.format {
        Format::Human => human(),
        Format::Json | Format::Toon => render::structured(output.format, value)?,
    };
    let mut out = tokio::io::stdout();
    out.write_all(body.as_bytes()).await?;
    out.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests;
