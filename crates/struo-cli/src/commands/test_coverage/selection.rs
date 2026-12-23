use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use struo_core::{ResourceLimits, TestBatch, TestPlan};
use struo_frontend::GraphTarget;

use super::{context, history, Repository};
use crate::commands::{
    graph::test_inventories,
    test_schedule::hosted::{client::Host, metadata},
};

/// The impact run each decided target's report names, by target.
pub(crate) type ImpactRuns = BTreeMap<String, ImpactRun>;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ImpactRun {
    pub id: String,
    /// The scope the target was decided in, which its report uses as its
    /// scheme.
    pub scope: String,
    /// Whether the run records what each test executed, as the project's
    /// run policy answered with `coverage_scope: test`. A selection run sets
    /// no coverage scope of its own, so the server's answer decides; any
    /// other or no answer records nothing, as before run policies.
    pub record_evidence: bool,
}

impl ImpactRun {
    fn decided(decision: &Value, scope: &str) -> Option<Self> {
        Some(Self {
            id: decision["id"].as_str()?.to_owned(),
            scope: scope.to_owned(),
            record_evidence: decision["coverage_scope"] == "test",
        })
    }
}

/// The fallback reason with which the project's run policy runs every test,
/// as a run without selection would.
const RUN_POLICY_ALL_TESTS: &str = "run_policy_all_tests";

/// Narrows `plan` by coverage. With `per_test`, a target some of whose tests
/// were skipped runs only the rest; without it (portable plans, whose scopes
/// must cover a target's whole discovery) only whole targets are removed.
pub(crate) async fn narrow(
    workspace: &Path,
    graph: &[GraphTarget],
    graph_files: &[String],
    plan: TestPlan,
    limits: ResourceLimits,
    per_test: bool,
) -> Result<(TestPlan, ImpactRuns)> {
    let mut selection = plan.selection.clone();
    selection.policy.safety = "approximate".into();
    selection.policy.evidence = "declared_graph_and_opt_in_coverage".into();
    let (skips, mut impact_runs) = match exclusions(workspace, graph, graph_files, &plan, limits)
        .await
    {
        Ok(decided) => decided,
        Err(error) => {
            tracing::warn!(%error, "coverage selection unavailable; retaining graph-selected tests");
            eprintln!("Struo: coverage-based test selection not applied: {error:#}");
            for target in &mut selection.tests {
                target.reasons.push(format!("coverage fallback: {error:#}"));
            }
            (BTreeMap::new(), BTreeMap::new())
        }
    };
    // A portable plan runs a target some of whose tests were skipped whole,
    // which its impact run doesn't describe, so the target stays unlinked.
    if !per_test {
        impact_runs.retain(|target, _| !matches!(skips.get(target), Some(Skip::Units { .. })));
    }
    let mut batches = Vec::new();
    for batch in plan.batches {
        match skips.get(&batch.target) {
            Some(Skip::Target) => {}
            // One unit per batch, as the plan gives case-granular targets:
            // runners such as libtest accept one explicit unit at a time.
            Some(Skip::Units { remaining, .. }) if per_test && batch.test_filters.is_empty() => {
                for unit in remaining {
                    batches.push(TestBatch::new(&batch.target, vec![unit.clone()])?);
                }
            }
            _ => batches.push(batch),
        }
    }
    let retained = batches
        .iter()
        .map(|batch| batch.target.as_str())
        .collect::<BTreeSet<_>>();
    selection
        .tests
        .retain(|target| retained.contains(target.id.as_str()));
    for target in &mut selection.tests {
        if let (true, Some(Skip::Units { skipped, .. })) = (per_test, skips.get(&target.id)) {
            target.reasons.push(format!(
                "coverage skipped {} unaffected tests",
                skipped.len()
            ));
        }
    }
    Ok((TestPlan::new(selection, batches)?, impact_runs))
}

/// What a coverage decision left out of one target: all of it, or some of
/// its current units.
enum Skip {
    Target,
    Units {
        skipped: BTreeSet<String>,
        remaining: BTreeSet<String>,
    },
}

impl Skip {
    fn of(units: &BTreeSet<String>, skipped: BTreeSet<String>) -> Option<Self> {
        if skipped.is_empty() {
            return None;
        }
        let remaining = units.difference(&skipped).cloned().collect::<BTreeSet<_>>();
        Some(if remaining.is_empty() {
            Self::Target
        } else {
            Self::Units { skipped, remaining }
        })
    }
}

fn print_summary(total: usize, skipped: usize, fallbacks: &[String], full_runs: &[String]) {
    eprintln!(
        "Struo: coverage-based test selection: {} of {total} tests selected, {skipped} skipped",
        total - skipped
    );
    for target in full_runs {
        eprintln!("Struo: every test of {target} runs, as the project's branch rules decide");
    }
    for fallback in fallbacks {
        eprintln!("Struo: coverage-based test selection not applied to {fallback}");
    }
}

fn fallback_reason(decision: &Value) -> String {
    let reason = decision["reason"].as_str().unwrap_or("unknown");
    decision["matched_path"]
        .as_str()
        .map_or_else(|| reason.to_string(), |path| format!("{reason} ({path})"))
}

/// The selected targets with a per-test coverage contract.
fn measured_targets(
    plan: &TestPlan,
    configurations: &BTreeMap<String, context::Configuration>,
) -> BTreeSet<String> {
    plan.selection
        .tests
        .iter()
        .map(|target| target.id.clone())
        .filter(|id| configurations.contains_key(id))
        .collect()
}

/// The files graph loading read, such as `struo.star`, Starlark modules
/// and resolver manifests: a change to one can change what any test builds
/// or runs without showing in coverage. Sources some target's coverage
/// evidence covers stay out. The root manifest's configured patterns come
/// first, so the cap keeps them.
fn workspace_tracked(
    repository: &Repository,
    configured: &[String],
    graph_files: &[String],
    configurations: &BTreeMap<String, context::Configuration>,
) -> Vec<String> {
    let measured = configurations
        .values()
        .flat_map(|configuration| &configuration.measured)
        .collect::<BTreeSet<_>>();
    configured
        .iter()
        .map(|pattern| repository.pattern(pattern))
        .chain(
            graph_files
                .iter()
                .filter(|path| !measured.contains(path))
                .map(|path| repository.literal(path)),
        )
        .collect()
}

/// The root manifest's `coverage(paths = ...)`, from the repository root and
/// capped.
pub(super) fn coverage_paths(repository: &Repository, configured: &[String]) -> Vec<String> {
    capped(
        "the workspace",
        "coverage(paths = ...)",
        configured.iter().map(|pattern| repository.pattern(pattern)),
    )
}

/// Where the workspace sits in its repository, with the workspace's
/// tracked files and coverage paths named from the repository root.
async fn repository_patterns(
    workspace: &Path,
    graph_files: &[String],
    configurations: &BTreeMap<String, context::Configuration>,
) -> Result<(Repository, Vec<String>, Vec<String>)> {
    let repository = Repository::locate(workspace).await?;
    let settings = struo_frontend::load_coverage_selection(workspace)?;
    let tracked = workspace_tracked(
        &repository,
        &settings.tracked_files,
        graph_files,
        configurations,
    );
    let paths = coverage_paths(&repository, &settings.coverage_paths);
    Ok((repository, tracked, paths))
}

/// HEAD's parents, which let the server place a commit it hasn't synced.
async fn parent_shas(workspace: &Path) -> Vec<String> {
    metadata::git(workspace, &["show", "-s", "--format=%P", "HEAD"])
        .await
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// The runs request for one target, before its baseline is resolved.
#[allow(clippy::too_many_arguments)]
fn runs_request(
    repository: &Repository,
    target: &str,
    commit: &str,
    parents: &[String],
    branch: Option<&str>,
    scope: &str,
    configuration: &context::Configuration,
    workspace_tracked: &[String],
    paths: &[String],
) -> Value {
    let tracked = capped(
        target,
        "[test_selection] tracked_files, graph files and uninstrumented inputs",
        workspace_tracked.iter().cloned().chain(
            configuration
                .tracked
                .iter()
                .map(|path| repository.literal(path)),
        ),
    );
    let mut request = json!({"build_system": "once", "commit_sha": commit, "parent_shas": parents,
        "scope": scope, "platform": configuration.platform, "head_sha": commit,
        "coverage_policy": "instrumented", "modules": [{"name": target, "skipped": false}],
        "tracked_files": tracked});
    if !paths.is_empty() {
        request["paths"] = paths.into();
    }
    // The project's branch rules match it.
    if let Some(branch) = branch {
        request["git_branch"] = branch.into();
    }
    request
}

async fn exclusions(
    workspace: &Path,
    graph: &[GraphTarget],
    graph_files: &[String],
    plan: &TestPlan,
    limits: ResourceLimits,
) -> Result<(BTreeMap<String, Skip>, ImpactRuns)> {
    ensure!(
        plan.selection.unmatched_paths.is_empty(),
        "coverage selection requires owned changed paths"
    );
    let commit = context::clean_commit(workspace)
        .await
        .context("coverage selection requires a clean Git checkout")?;
    let configurations = context::configuration(workspace, graph)?;
    let (repository, tracked, paths) =
        repository_patterns(workspace, graph_files, &configurations).await?;
    let targets = measured_targets(plan, &configurations);
    let inventories = test_inventories(workspace, graph, &targets, limits).await?;
    let host = Host::resolve(workspace)?;
    let files = history::sync(workspace, &host, &commit).await?;
    // A server holding the commit's files resolves the baseline and diffs
    // it itself, as for `tuist_ex` and the Tuist CLI. An explicit
    // `--changed-path` list keeps the client's diff, which it must match,
    // as does a server without the files endpoints.
    let server_diff = files != history::Files::Legacy && plan.selection.changed_paths.is_empty();
    let (parents, branch) = tokio::join!(parent_shas(workspace), metadata::branch(workspace));
    let mut skips = BTreeMap::new();
    let mut impact_runs = ImpactRuns::new();
    let (mut total, mut skipped_total) = (0, 0);
    let (mut fallbacks, mut full_runs) = (Vec::new(), Vec::new());
    let mut ancestors = None;
    for target in &plan.selection.tests {
        // A target without per-test coverage runs whole, as it always does.
        let Some(configuration) = configurations.get(&target.id) else {
            continue;
        };
        let Some(units) = inventories.get(&target.id) else {
            fallbacks.push(format!("{}: test inventory unavailable", target.id));
            continue;
        };
        let scope = match context::scope(&target.id, configuration, units) {
            Ok(scope) => scope,
            Err(error) => {
                fallbacks.push(format!("{}: {error:#}", target.id));
                continue;
            }
        };
        let mut request = runs_request(
            &repository,
            &target.id,
            &commit,
            &parents,
            branch.as_deref(),
            &scope,
            configuration,
            &tracked,
            &paths,
        );
        if server_diff {
            request["resolve_baseline"] = true.into();
            if let Some(reason) = files.fallback_reason() {
                request["fallback_reason"] = reason.into();
            }
        } else {
            let baseline = resolve_baseline(&host, workspace, &mut request, &mut ancestors).await?;
            let Some(baseline) = baseline["baseline_sha"].as_str().map(str::to_owned) else {
                let reason = baseline["reason"].as_str().unwrap_or("not_enabled");
                fallbacks.push(format!("{}: {reason}", target.id));
                if let Some(run) = record_fallback(&host, &mut request, reason, &scope).await? {
                    impact_runs.insert(target.id.clone(), run);
                    total += units.len();
                }
                continue;
            };
            let changed =
                baseline_diff(workspace, &repository, plan, &baseline, &commit, &target.id).await?;
            request["baseline_sha"] = baseline.into();
            request["changed_files_count"] = changed.len().into();
            request["changed_files"] = changed.into();
        }
        let decision = host
            .post("selective-testing/coverage/runs", &request)
            .await?;
        total += units.len();
        if let Some(run) = ImpactRun::decided(&decision, &scope) {
            impact_runs.insert(target.id.clone(), run);
        }
        if decision["outcome"] == "fallback" && decision["reason"] == RUN_POLICY_ALL_TESTS {
            full_runs.push(target.id.clone());
        } else if decision["outcome"] != "selected" {
            fallbacks.push(format!("{}: {}", target.id, fallback_reason(&decision)));
        }
        let skipped = skipped_units(
            &decision,
            &target.id,
            units,
            configuration.suite_separator.as_deref(),
        )?;
        skipped_total += skipped.len();
        if let Some(skip) = Skip::of(units, skipped) {
            skips.insert(target.id.clone(), skip);
        }
    }
    ensure!(
        context::clean_commit(workspace).await.as_deref() == Some(commit.as_str()),
        "checkout changed during coverage selection"
    );
    print_summary(total, skipped_total, &fallbacks, &full_runs);
    Ok((skips, impact_runs))
}

/// The current units a decision skips: every unit for a whole-target
/// entry, otherwise the named units. Entries naming another target, an
/// unknown unit or a suite are refused, which keeps every graph-selected test.
fn skipped_units(
    decision: &Value,
    target: &str,
    units: &BTreeSet<String>,
    suite_separator: Option<&str>,
) -> Result<BTreeSet<String>> {
    if decision["outcome"] != "selected" {
        return Ok(BTreeSet::new());
    }
    let entries = decision["skipped_tests"]
        .as_array()
        .context("coverage decision has no exclusions")?;
    // Each unit by its suite and name on Tuist.
    let identities = units
        .iter()
        .map(|unit| {
            (
                struo_core::test_identity(suite_separator, target, unit),
                unit,
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut skipped = BTreeSet::new();
    let mut whole_target = false;
    for entry in entries {
        ensure!(
            entry["module"] == target,
            "coverage decision contains an unexpected target"
        );
        let suite = entry
            .get("suite")
            .map(|suite| suite.as_str().context("invalid excluded suite"));
        match (suite.transpose()?, entry.get("name")) {
            (None, None) => whole_target = true,
            // A whole suite: every current unit in it.
            (Some(suite), None) if !suite.is_empty() => skipped.extend(
                identities
                    .iter()
                    .filter(|((unit_suite, _), _)| unit_suite == suite)
                    .map(|(_, unit)| (*unit).clone()),
            ),
            (Some(suite), Some(name)) => {
                let name = name.as_str().context("invalid excluded unit")?;
                match identities.get(&(suite.to_owned(), name.to_owned())) {
                    Some(unit) => {
                        skipped.insert((*unit).clone());
                    }
                    // The baseline's tests: one the target no longer has can't run.
                    None if suite.is_empty() || suite_separator.is_some() => {}
                    None => anyhow::bail!("coverage decision contains an unsupported exclusion"),
                }
            }
            _ => anyhow::bail!("coverage decision contains an unsupported exclusion"),
        }
    }
    Ok(if whole_target { units.clone() } else { skipped })
}

/// The files changed since `baseline`, which must be an ancestor of the
/// checkout. An explicit `--changed-path` list must be the whole baseline
/// diff; `--all` takes the diff as it is.
async fn baseline_diff(
    workspace: &Path,
    repository: &Repository,
    plan: &TestPlan,
    baseline: &str,
    commit: &str,
    target: &str,
) -> Result<Vec<Value>> {
    let ancestor = metadata::git(workspace, &["merge-base", baseline, commit])
        .await
        .context("coverage baseline ancestry unavailable")?;
    ensure!(ancestor == baseline, "coverage baseline is not an ancestor");
    let changed = changes(workspace, repository, baseline, commit, target).await?;
    let actual = changed
        .iter()
        .filter_map(|file| file["path"].as_str())
        .filter_map(|path| repository.workspace_path(path))
        .collect::<BTreeSet<_>>();
    let requested = &plan.selection.changed_paths;
    ensure!(
        requested.is_empty() || actual == requested.iter().map(String::as_str).collect(),
        "changed paths do not match the baseline diff"
    );
    Ok(changed)
}

/// The baseline reasons after which a client still records its run as a
/// fallback. The server's contract treats any other as `not_enabled`.
const KNOWN_REASONS: [&str; 3] = ["history_unknown", "no_baseline", "baseline_too_old"];

/// The baseline response for `request`. History the server can't place
/// (`history_unknown`) is asked again once with the checkout's ancestors,
/// after deepening a shallow clone, as the other clients do.
async fn resolve_baseline(
    host: &Host,
    workspace: &Path,
    request: &mut Value,
    ancestors: &mut Option<Vec<String>>,
) -> Result<Value> {
    let baseline = host
        .post("selective-testing/coverage/baseline", request)
        .await?;
    if baseline["reason"] != "history_unknown" {
        return Ok(baseline);
    }
    if ancestors.is_none() {
        *ancestors = Some(ancestor_shas(workspace).await);
    }
    request["ancestor_shas"] = json!(ancestors);
    host.post("selective-testing/coverage/baseline", request)
        .await
}

/// Records a target without a baseline as a fallback impact run, which
/// runs it whole, decided in `scope`. `not_enabled`, or a reason this
/// client doesn't know, records nothing.
async fn record_fallback(
    host: &Host,
    request: &mut Value,
    reason: &str,
    scope: &str,
) -> Result<Option<ImpactRun>> {
    if !KNOWN_REASONS.contains(&reason) {
        return Ok(None);
    }
    request["fallback_reason"] = reason.into();
    let decision = host
        .post("selective-testing/coverage/runs", request)
        .await?;
    Ok(ImpactRun::decided(&decision, scope))
}

/// The checkout's ancestors, nearest first and at most 200, after
/// deepening a shallow clone once by 100 commits (best effort).
async fn ancestor_shas(workspace: &Path) -> Vec<String> {
    if metadata::git(workspace, &["rev-parse", "--is-shallow-repository"])
        .await
        .is_some_and(|shallow| shallow.trim() == "true")
    {
        let _ = metadata::git(
            workspace,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--filter=blob:none",
                "--deepen=100",
                "origin",
            ],
        )
        .await;
    }
    metadata::git(
        workspace,
        &["rev-list", "--topo-order", "--max-count=201", "HEAD"],
    )
    .await
    .unwrap_or_default()
    .split_whitespace()
    .skip(1)
    .map(str::to_owned)
    .collect()
}

/// The most patterns Tuist takes in one runs request's `tracked_files` or
/// `paths`.
pub(super) const PATTERN_LIMIT: usize = 1000;

/// `patterns` without duplicates, the configured ones first, cut at
/// [`PATTERN_LIMIT`] with a warning once they reach it: past the limit,
/// changes to the files the dropped patterns match no longer run every
/// test.
pub(super) fn capped(
    owner: &str,
    field: &str,
    patterns: impl Iterator<Item = String>,
) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut unique = patterns
        .filter(|pattern| seen.insert(pattern.clone()))
        .collect::<Vec<_>>();
    if unique.len() >= PATTERN_LIMIT {
        let dropped = unique.len() - PATTERN_LIMIT;
        unique.truncate(PATTERN_LIMIT);
        tracing::warn!(
            owner,
            field,
            dropped,
            "coverage selection patterns reached the limit"
        );
        eprintln!(
            "Struo: warning: {owner} has {} {field}, the most Tuist takes; {}",
            PATTERN_LIMIT,
            if dropped == 0 {
                "adding more drops the last ones".to_string()
            } else {
                format!("dropped {dropped}, so changes to their files no longer run every test")
            }
        );
    }
    unique
}

/// The workspace's files changed since `baseline`, named from the
/// repository root. Changes outside the workspace are left out: no
/// evidence or tracked file of its tests names them.
async fn changes(
    workspace: &Path,
    repository: &Repository,
    baseline: &str,
    commit: &str,
    target: &str,
) -> Result<Vec<Value>> {
    let diff = metadata::git_output(
        workspace,
        &[
            "diff",
            "--name-status",
            "--no-renames",
            "-z",
            baseline,
            commit,
        ],
    )
    .await
    .context("Git diff unavailable")?;
    let mut fields = diff.split('\0').filter(|field| !field.is_empty());
    let mut changes = Vec::new();
    while let Some(status) = fields.next() {
        let path = fields.next().context("incomplete Git diff")?;
        let Some(workspace_path) = repository.workspace_path(path) else {
            continue;
        };
        struo_core::WorkspacePath::try_from(workspace_path)?;
        // As the other clients do, added and deleted files go to the server,
        // which never skips a target that gained a file whole and selects the
        // tests whose evidence holds a deleted one. Renames arrive as both.
        ensure!(
            matches!(status, "M" | "A" | "D"),
            "unknown change `{status}` to {path} retains graph-selected work"
        );
        let blob = if status == "D" {
            Value::Null
        } else {
            metadata::git(workspace, &["rev-parse", &format!("{commit}:{path}")])
                .await
                .context("changed input blob unavailable")?
                .into()
        };
        changes.push(
            json!({"path": path, "status": status, "blob": blob, "affected_modules": [target]}),
        );
        ensure!(changes.len() <= 5000, "coverage diff exceeds limit");
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separated_decisions_name_units_by_suite_and_test() {
        let units = BTreeSet::from([
            "t::theme::tests::palette".to_string(),
            "t::theme::tests::edges".to_string(),
            "t::client::tests::palette".to_string(),
            "t::top_level".to_string(),
        ]);
        assert_eq!(
            struo_core::test_identity(Some("::"), "t", "t::theme::tests::palette"),
            ("theme::tests".to_string(), "palette".to_string())
        );
        assert_eq!(
            struo_core::test_identity(None, "t", "t::a.py::test_x"),
            (String::new(), "t::a.py::test_x".to_string())
        );
        let decision = |entries| json!({"outcome": "selected", "skipped_tests": entries});
        let skipped = |entries| skipped_units(&decision(entries), "t", &units, Some("::")).unwrap();
        assert_eq!(
            skipped(
                json!([{"module":"t", "suite":"client::tests", "name":"palette"},
                           {"module":"t", "suite":"", "name":"top_level"},
                           {"module":"t", "suite":"gone::tests", "name":"removed"}])
            ),
            BTreeSet::from([
                "t::client::tests::palette".to_string(),
                "t::top_level".to_string()
            ])
        );
        assert_eq!(
            skipped(json!([{"module":"t", "suite":"theme::tests"}])),
            BTreeSet::from([
                "t::theme::tests::edges".to_string(),
                "t::theme::tests::palette".to_string()
            ])
        );
    }

    #[test]
    fn runs_record_evidence_only_when_the_server_scopes_coverage_to_tests() {
        let decided = |answer: Value| ImpactRun::decided(&answer, "s");
        let policy = |scope: Value| json!({"id": "r", "outcome": "fallback", "reason": RUN_POLICY_ALL_TESTS, "coverage_scope": scope});
        assert_eq!(
            decided(policy("test".into())),
            Some(ImpactRun {
                id: "r".into(),
                scope: "s".into(),
                record_evidence: true
            })
        );
        for scope in [json!("run"), json!("branch"), json!("TEST"), Value::Null] {
            assert!(!decided(policy(scope)).unwrap().record_evidence);
        }
        assert!(
            !decided(json!({"id": "r", "outcome": "selected", "skipped_tests": []}))
                .unwrap()
                .record_evidence
        );
        assert_eq!(decided(json!({"coverage_scope": "test"})), None);
        let units = BTreeSet::from(["a".to_string()]);
        assert!(skipped_units(&policy("test".into()), "t", &units, None)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn runs_requests_name_the_branch_the_rules_match() {
        let repository = Repository {
            prefix: String::new(),
        };
        let configuration = context::Configuration::for_tests("linux");
        let request = |branch| {
            runs_request(
                &repository,
                "t",
                "c",
                &[],
                branch,
                "s",
                &configuration,
                &[],
                &[],
            )
        };
        assert_eq!(request(Some("release/1.0"))["git_branch"], "release/1.0");
        assert!(request(None).get("git_branch").is_none());
    }

    #[test]
    fn patterns_are_capped_configured_first() {
        let configured = ["!b".to_string(), "a/**".to_string()];
        let literals = (0..1500).map(|n| format!("t/{n}.rs"));
        let patterns = capped("t", "f", configured.into_iter().chain(literals));
        assert_eq!(patterns.len(), PATTERN_LIMIT);
        assert_eq!(&patterns[..3], ["!b", "a/**", "t/0.rs"]);
        let small = capped("t", "f", ["x".to_string(), "x".to_string()].into_iter());
        assert_eq!(small, ["x"]);
    }

    #[test]
    fn decisions_skip_only_known_units_of_their_target() {
        let units = BTreeSet::from(["opaque-a".into(), "opaque-b".into()]);
        let decision = |entries| json!({"outcome": "selected", "skipped_tests": entries});
        let skipped = |entries| skipped_units(&decision(entries), "t", &units, None);
        assert_eq!(
            skipped(json!([{"module":"t", "suite":"", "name":"opaque-a"}])).unwrap(),
            BTreeSet::from(["opaque-a".to_string()])
        );
        assert_eq!(skipped(json!([{"module":"t"}])).unwrap(), units);
        assert!(skipped(json!([{"module":"t"}, {"module":"other"}])).is_err());
        assert!(
            skipped(json!([{"module":"t", "suite":"", "name":"removed"}]))
                .unwrap()
                .is_empty()
        );
        assert!(skipped(json!([{"module":"t", "suite":"Suite", "name":"opaque-a"}])).is_err());
        assert!(
            skipped_units(&json!({"outcome":"fallback"}), "t", &units, None)
                .unwrap()
                .is_empty()
        );
    }
}
