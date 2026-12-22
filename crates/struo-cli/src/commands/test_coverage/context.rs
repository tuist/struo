use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use struo_core::{InputDigestBuilder, WorkspacePath};
use struo_frontend::{analysis::AnalysisEngine, GraphTarget};

use crate::commands::test_schedule::hosted::metadata;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Configuration {
    digest: String,
    pub platform: String,
    tool: String,
    version: String,
    /// The target's inputs coverage doesn't see (manifests, runtime data,
    /// sources outside `coverage_sources` other than test files): a change to
    /// one runs the target whole.
    pub tracked: Vec<String>,
    /// The separator the runner declares between a unit's suite and name
    /// on Tuist (`struo_core::test_identity`).
    pub suite_separator: Option<String>,
    /// Its instrumented sources and test files, which coverage evidence
    /// covers, so no other source of tracked files names them.
    pub measured: BTreeSet<String>,
}

#[cfg(test)]
impl Configuration {
    pub fn for_tests(platform: &str) -> Self {
        Self {
            digest: String::new(),
            platform: platform.into(),
            tool: String::new(),
            version: String::new(),
            tracked: Vec::new(),
            suite_separator: None,
            measured: BTreeSet::new(),
        }
    }
}

/// A target's baseline scope, as a scheme is for the other clients: stable
/// across source edits and added or removed tests, since Tuist matches each
/// test's evidence to the files' blobs and never skips a test the baseline
/// lacks. Only the collector and how the target runs change it.
pub(super) fn scope(
    target: &str,
    configuration: &Configuration,
    units: &BTreeSet<String>,
) -> Result<String> {
    ensure!(!units.is_empty(), "coverage inventory is empty");
    let mut digest = InputDigestBuilder::new(b"struo.coverage-scope.v2");
    digest.push_bytes(target.as_bytes());
    digest.push_bytes(configuration.digest.as_bytes());
    Ok(format!("struo.coverage.v2.{}", digest.finish()))
}

pub(super) fn configuration(
    workspace: &Path,
    graph: &[GraphTarget],
) -> Result<BTreeMap<String, Configuration>> {
    let engine = AnalysisEngine::for_workspace(workspace)?;
    let mut configurations = BTreeMap::new();
    for target in graph
        .iter()
        .filter(|target| target.verbs.iter().any(|verb| verb.name == "test"))
    {
        let provider = engine
            .analyze_target_verb(target, workspace, &[], "metadata")?
            .provider;
        let Some(contract) = provider.get("coverage_selection") else {
            continue;
        };
        let configuration = &contract["configuration"];
        let mut digest = InputDigestBuilder::new(b"struo.coverage-configuration.v2");
        digest.push_bytes(engine.implementation_fingerprint().as_bytes());
        digest.push_bytes(&serde_json::to_vec(&json!({
            "tool": contract["tool"], "tool_version": contract["tool_version"],
            "platform": contract["platform"],
            "target": configuration["target"], "runtime": runtime(&configuration["runtime"]),
        }))?);
        let instrumented = configuration["instrumentation"]
            .as_array()
            .context("coverage_selection instrumentation must be an array")?
            .iter()
            .filter_map(Value::as_str)
            .collect::<BTreeSet<_>>();
        // Test files a test's evidence names when it runs them, so a change
        // to one selects those tests rather than the whole target.
        let tests = contract["test_sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<BTreeSet<_>>();
        let mut tracked = Vec::new();
        for input in contract["inputs"]
            .as_array()
            .context("coverage_selection inputs must be an array")?
        {
            let input = WorkspacePath::try_from(
                input
                    .as_str()
                    .context("coverage selection input must be a path")?,
            )?;
            if !instrumented.contains(input.as_str()) && !tests.contains(input.as_str()) {
                tracked.push(input.as_str().to_string());
            }
        }
        // Workspace files the target kind declares can affect any test,
        // such as a lockfile or toolchain pin, tracked whether or not they
        // exist yet.
        for input in contract["tracked_inputs"].as_array().into_iter().flatten() {
            let input = WorkspacePath::try_from(
                input
                    .as_str()
                    .context("tracked coverage input must be a path")?,
            )?;
            tracked.push(input.as_str().to_string());
        }
        configurations.insert(
            target.label.id.clone(),
            Configuration {
                digest: digest.finish().to_string(),
                platform: required(contract, "platform")?,
                tool: required(contract, "tool")?,
                version: required(contract, "tool_version")?,
                tracked,
                suite_separator: contract["suite_separator"].as_str().map(str::to_owned),
                measured: instrumented
                    .union(&tests)
                    .map(|path| (*path).to_owned())
                    .collect(),
            },
        );
    }
    Ok(configurations)
}

/// How the target runs, without the files it lists: adding a source or a
/// test changes them but not the scope, and selection sees those edits in
/// the diff.
fn runtime(runtime: &Value) -> Value {
    let mut runtime = runtime.clone();
    if let Some(runtime) = runtime.as_object_mut() {
        runtime.remove("sources");
        if let Some(attributes) = runtime.get_mut("attributes").and_then(Value::as_object_mut) {
            attributes.remove("srcs");
            attributes.remove("coverage_sources");
        }
    }
    runtime
}

fn required(value: &Value, field: &str) -> Result<String> {
    let text = value[field]
        .as_str()
        .filter(|text| !text.is_empty())
        .with_context(|| format!("coverage selection missing {field}"))?;
    Ok(text.to_string())
}

pub(super) fn observation_scope(
    results: &Value,
    target: &str,
    configuration: &Configuration,
) -> Result<String> {
    struo_core::validate_test_results(results, target)?;
    ensure!(
        results["status"] == "passed"
            && results["coverage"]["partial"] == false
            && results["coverage_evidence"]["status"] == "collected",
        "coverage observation is incomplete or unsuccessful"
    );
    let coverage = &results["coverage"];
    ensure!(
        coverage["tool"] == configuration.tool
            && coverage["tool_version"] == configuration.version
            && coverage["platform"] == configuration.platform,
        "coverage collector is incompatible"
    );
    let units = results["cases"]
        .as_array()
        .context("missing cases")?
        .iter()
        .map(|case| {
            ensure!(
                matches!(case["status"].as_str(), Some("passed" | "skipped")),
                "test did not pass"
            );
            required(case, "id")
        })
        .collect::<Result<BTreeSet<_>>>()?;
    ensure!(!units.is_empty(), "coverage inventory is empty");
    let paths = results["coverage_evidence"]["paths"]
        .as_array()
        .context("missing evidence paths")?;
    for path in paths {
        WorkspacePath::try_from(path.as_str().context("invalid evidence path")?)?;
    }
    let scopes = results["coverage_evidence"]["scopes"]
        .as_array()
        .context("missing evidence scopes")?;
    let suite_separator = results["runner"]["metadata"]["suite_separator"].as_str();
    let identities = units
        .iter()
        .map(|unit| {
            (
                struo_core::test_identity(suite_separator, target, unit),
                unit.clone(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut attributed = BTreeSet::new();
    for scope in scopes {
        ensure!(
            scope["kind"] == "test" && scope["module"] == target,
            "coverage must be isolated per-test evidence"
        );
        let identity = (
            scope["suite"].as_str().unwrap_or_default().to_owned(),
            required(scope, "name")?,
        );
        ensure!(
            identities
                .get(&identity)
                .is_some_and(|unit| attributed.insert(unit.clone())),
            "coverage identity does not match inventory"
        );
        for file in scope["files"].as_array().context("missing scope files")? {
            ensure!(
                file.as_u64()
                    .is_some_and(|index| index < paths.len() as u64),
                "coverage path index out of range"
            );
        }
    }
    // Tuist runs a test without evidence, so one that was skipped or could
    // not be measured is named here rather than withholding the others.
    ensure!(!attributed.is_empty(), "no test has attributed coverage");
    if attributed.len() < units.len() {
        eprintln!(
            "Struo: {target}: {} of {} tests have no coverage evidence (ignored, or not isolated to one process) and always run",
            units.len() - attributed.len(),
            units.len()
        );
    }
    let files = coverage["files"]
        .as_array()
        .context("missing instrumented file universe")?
        .iter()
        .map(|file| {
            let path = required(file, "path")?;
            WorkspacePath::try_from(path.as_str())?;
            Ok(path)
        })
        .collect::<Result<BTreeSet<_>>>()?;
    ensure!(
        !files.is_empty()
            && paths
                .iter()
                .all(|path| path.as_str().is_some_and(|path| files.contains(path))),
        "coverage universe is incomplete"
    );
    scope(target, configuration, &units)
}

pub(super) async fn clean_commit(workspace: &Path) -> Option<String> {
    let dirty = metadata::git_output(
        workspace,
        &["status", "--porcelain", "--untracked-files=normal"],
    )
    .await?;
    if !dirty.is_empty() {
        return None;
    }
    metadata::git(workspace, &["rev-parse", "HEAD"]).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::runtime;

    #[test]
    fn scope_runtime_ignores_listed_files_but_not_how_the_target_runs() {
        let before = json!({"attributes": {"srcs": ["a.rs"], "coverage_sources": ["src/a.rs"], "features": ["x"]},
            "sources": ["a.rs"], "tools": ["1.0"], "environment": {"A": "1"}});
        let added = json!({"attributes": {"srcs": ["a.rs", "b.rs"], "coverage_sources": ["src/a.rs", "src/b.rs"], "features": ["x"]},
            "sources": ["a.rs", "b.rs"], "tools": ["1.0"], "environment": {"A": "1"}});
        let rerun = json!({"attributes": {"srcs": ["a.rs"], "coverage_sources": ["src/a.rs"], "features": ["x"]},
            "sources": ["a.rs"], "tools": ["1.0"], "environment": {"A": "2"}});
        assert_eq!(runtime(&before), runtime(&added));
        assert_ne!(runtime(&before), runtime(&rerun));
    }
}
