use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use anyhow::Result;
use struo_core::{TestSelectionPolicy, TestSelectionReport, WorkspacePath, TEST_SELECTION_SCHEMA};
use struo_frontend::{AttrValue, GraphTarget};

use super::inputs::{
    is_graph_input, target_input_patterns, workspace_graph_input_patterns, TargetInputs,
};
use super::mentions::mention_owners;
use super::AffectedTestRecord;

#[allow(clippy::too_many_lines)]
pub(super) fn selection_report(
    workspace: &Path,
    graph: &[GraphTarget],
    changed_paths: &[String],
) -> Result<TestSelectionReport> {
    crate::commands::query::ensure_graph_resolved(graph)?;
    let changed_paths = normalize_changed_paths(changed_paths);
    if changed_paths.is_empty() {
        return Ok(TestSelectionReport {
            schema: TEST_SELECTION_SCHEMA.to_string(),
            policy: TestSelectionPolicy {
                mode: "full".to_string(),
                safety: "exact".to_string(),
                evidence: "complete_test_scope".to_string(),
            },
            changed_paths,
            unmatched_paths: Vec::new(),
            tests: all_tests(graph, "no changed paths supplied; include test target"),
        });
    }

    let graph_inputs = workspace_graph_input_patterns(workspace, graph)?;
    let target_patterns = target_input_patterns(workspace, graph);
    let reverse_dependencies = reverse_dependencies(graph);
    let targets = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<BTreeMap<_, _>>();
    let mut reasons = BTreeMap::<String, BTreeSet<String>>::new();
    let mut unmatched_paths = Vec::new();

    let owners_of = |path: &str| {
        target_patterns
            .iter()
            .filter_map(|(target_id, inputs)| inputs.matches(path).then_some(target_id.as_str()))
            .collect::<Vec<_>>()
    };
    // A path a target leaves out of its inputs may still be one its sources
    // name, so those are searched for together, reading each file once.
    let unread = changed_paths
        .iter()
        .filter(|path| !is_graph_input(path, &graph_inputs))
        .filter(|path| {
            target_patterns
                .values()
                .any(|inputs| inputs.excludes_from_srcs(path))
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut mentioned = mention_owners(workspace, &target_patterns, &unread);

    for path in &changed_paths {
        if is_graph_input(path, &graph_inputs) {
            add_full_test_scope(
                graph,
                &format!("changed graph definition `{path}`; include test target"),
                &mut reasons,
            );
            continue;
        }

        add_provider_selections(
            path,
            &target_patterns,
            &targets,
            &reverse_dependencies,
            &mut reasons,
        );
        let mut owned_by_workspace = false;
        for (seed, inputs) in &target_patterns {
            if inputs.workspace_test_matches(path) {
                let owner = targets[seed.as_str()];
                if let Some(roots) = catalog_roots(owner)? {
                    let mut tests = BTreeSet::new();
                    expand_test_catalog(owner, roots, &targets, &mut BTreeSet::new(), &mut tests)?;
                    owned_by_workspace = true;
                    let reason = format!("changed workspace test input `{path}` of `{seed}`");
                    for test in tests {
                        reasons.entry(test).or_default().insert(reason.clone());
                    }
                }
            }
        }
        let Some((owners, set_aside)) = settle_owners(
            path,
            owners_of(path),
            unread
                .contains(path)
                .then(|| mentioned.remove(path).unwrap_or_default()),
            graph,
            &targets,
            &target_patterns,
            owned_by_workspace,
        )?
        else {
            continue;
        };
        let selected = settled_tests(
            path,
            &owners,
            &set_aside,
            graph,
            &targets,
            &reverse_dependencies,
        )?;
        if owners.is_empty() && !selected.is_empty() {
            unmatched_paths.push(path.clone());
        }
        for (test, test_reasons) in selected {
            reasons.entry(test).or_default().extend(test_reasons);
        }
    }

    let tests = graph
        .iter()
        .filter(|target| has_capability(target, "test"))
        .filter_map(|target| {
            reasons
                .remove(&target.label.id)
                .map(|reasons| AffectedTestRecord {
                    id: target.label.id.clone(),
                    kind: target.kind.clone(),
                    reasons: reasons.into_iter().collect(),
                })
        })
        .collect();

    Ok(TestSelectionReport {
        schema: TEST_SELECTION_SCHEMA.to_string(),
        policy: TestSelectionPolicy {
            mode: "affected".to_string(),
            safety: "conservative".to_string(),
            evidence: "declared_graph_and_package_ownership".to_string(),
        },
        changed_paths,
        unmatched_paths,
        tests,
    })
}

pub(super) fn default_selection_report(
    graph: &[GraphTarget],
    resolver_kinds: &BTreeSet<String>,
) -> Result<TestSelectionReport> {
    let targets = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<BTreeMap<_, _>>();
    let mut has_declared_test_roots = false;
    let mut declared_test_roots = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for seed in graph
        .iter()
        .filter(|target| resolver_kinds.contains(&target.kind))
    {
        if let Some(roots) = catalog_roots(seed)? {
            has_declared_test_roots = true;
            expand_test_catalog(
                seed,
                roots,
                &targets,
                &mut visited,
                &mut declared_test_roots,
            )?;
        }
    }
    if has_declared_test_roots {
        let mut required = declared_test_roots
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        for id in &visited {
            let target = targets[id.as_str()];
            crate::commands::query::ensure_graph_resolved(std::slice::from_ref(target))?;
            if resolver_kinds.contains(&target.kind) {
                // Resolver provider edges can name final build roots outside the test catalog.
                required.extend(target.definition_deps.iter().map(String::as_str));
            } else {
                required.insert(target.label.id.as_str());
            }
        }
        super::ensure_target_closures_resolved(graph, required)?;
        return Ok(TestSelectionReport {
            schema: TEST_SELECTION_SCHEMA.to_string(),
            policy: TestSelectionPolicy {
                mode: "default".to_string(),
                safety: "exact".to_string(),
                evidence: "resolver_test_roots".to_string(),
            },
            changed_paths: Vec::new(),
            unmatched_paths: Vec::new(),
            tests: graph
                .iter()
                .filter(|target| declared_test_roots.contains(&target.label.id))
                .filter(|target| has_capability(target, "test"))
                .map(|target| AffectedTestRecord {
                    id: target.label.id.clone(),
                    kind: target.kind.clone(),
                    reasons: vec![
                        "first-party test reported by a discovered workspace root".to_string()
                    ],
                })
                .collect(),
        });
    }
    crate::commands::query::ensure_graph_resolved(graph)?;
    let roots = graph
        .iter()
        .filter(|target| resolver_kinds.contains(&target.kind))
        .flat_map(GraphTarget::dependency_ids)
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let mut tests = graph
        .iter()
        .filter(|target| has_capability(target, "test"))
        .filter(|target| {
            resolver_kinds.contains(&target.kind) || depends_on_any_root(target, &targets, &roots)
        })
        .map(|target| AffectedTestRecord {
            id: target.label.id.clone(),
            kind: target.kind.clone(),
            reasons: vec!["belongs to a discovered workspace root".to_string()],
        })
        .collect::<Vec<_>>();
    if roots.is_empty() {
        tests = all_tests(graph, "no discovered workspace root; include test target");
    }
    Ok(TestSelectionReport {
        schema: TEST_SELECTION_SCHEMA.to_string(),
        policy: TestSelectionPolicy {
            mode: "default".to_string(),
            safety: "exact".to_string(),
            evidence: "discovered_workspace_roots".to_string(),
        },
        changed_paths: Vec::new(),
        unmatched_paths: Vec::new(),
        tests,
    })
}

fn catalog_error(target: &GraphTarget, code: &str, message: String, repair: &str) -> anyhow::Error {
    struo_frontend::analysis::AnalysisFailure {
        diagnostic: struo_frontend::Diagnostic::new(code, message)
            .with_target(&target.label.id)
            .with_attribute("_default_test_roots")
            .with_repair(repair),
    }
    .into()
}

pub(crate) fn catalog_roots(target: &GraphTarget) -> Result<Option<Vec<String>>> {
    let Some(value) = target.attrs.get("_default_test_roots") else {
        return Ok(None);
    };
    let malformed = || {
        catalog_error(
            target,
            "invalid_default_test_catalog",
            format!(
                "target `{}` must declare `_default_test_roots` as a list of nonempty target names",
                target.label.id
            ),
            "Use a list of package-relative test or catalog target names, or [] for an empty catalog.",
        )
    };
    let AttrValue::List(values) = value else {
        return Err(malformed());
    };
    let mut roots = Vec::with_capacity(values.len());
    for value in values {
        let name = value.as_str().ok_or_else(malformed)?;
        let name = name.strip_prefix("./").unwrap_or(name);
        if name.is_empty() {
            return Err(malformed());
        }
        roots.push(if target.label.package.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", target.label.package)
        });
    }
    Ok(Some(roots))
}

fn expand_test_catalog(
    seed: &GraphTarget,
    roots: Vec<String>,
    targets: &BTreeMap<&str, &GraphTarget>,
    visited: &mut BTreeSet<String>,
    tests: &mut BTreeSet<String>,
) -> Result<()> {
    let mut active = BTreeSet::from([seed.label.id.clone()]);
    let mut pending = vec![(seed, roots.into_iter())];
    while let Some((owner, roots)) = pending.last_mut() {
        let Some(id) = roots.next() else {
            active.remove(&owner.label.id);
            visited.insert(owner.label.id.clone());
            pending.pop();
            continue;
        };
        if active.contains(&id) {
            return Err(catalog_error(
                owner,
                "cyclic_default_test_catalog",
                format!(
                    "catalog `{}` references active catalog `{id}`, forming a cycle",
                    owner.label.id
                ),
                "Remove the cyclic reference from `_default_test_roots`.",
            ));
        }
        if visited.contains(&id) {
            continue;
        }
        let target = targets.get(id.as_str()).ok_or_else(|| {
            catalog_error(
                owner,
                "missing_default_test_root",
                format!("catalog `{}` references missing target `{id}`", owner.label.id),
                "Declare the referenced target or correct its package-relative name in `_default_test_roots`.",
            )
        })?;
        if let Some(roots) = catalog_roots(target)? {
            active.insert(id);
            pending.push((target, roots.into_iter()));
        } else if has_capability(target, "test") {
            tests.insert(id.clone());
            visited.insert(id);
        } else {
            return Err(catalog_error(
                owner,
                "non_test_default_test_root",
                format!(
                    "catalog `{}` references target `{id}` without test capability or `_default_test_roots`",
                    owner.label.id
                ),
                "Reference a target with test capability, or declare `_default_test_roots` on the catalog target (use [] when empty).",
            ));
        }
    }
    Ok(())
}

fn depends_on_any_root<'a>(
    target: &'a GraphTarget,
    targets: &BTreeMap<&'a str, &'a GraphTarget>,
    roots: &BTreeSet<&'a str>,
) -> bool {
    let mut pending = VecDeque::from([target.label.id.as_str()]);
    let mut visited = BTreeSet::new();
    while let Some(target_id) = pending.pop_front() {
        if roots.contains(target_id) {
            return true;
        }
        if !visited.insert(target_id) {
            continue;
        }
        if let Some(target) = targets.get(target_id) {
            pending.extend(target.dependency_ids().map(String::as_str));
        }
    }
    false
}

fn nearest_package_owners<'a>(path: &str, graph: &'a [GraphTarget]) -> Vec<&'a str> {
    let toml_suffix = format!("/{}", struo_frontend::TOML_BUILD_FILE_NAME);
    let starlark_suffix = format!("/{}", struo_frontend::STARLARK_BUILD_FILE_NAME);
    let path_package = path
        .strip_suffix(&toml_suffix)
        .or_else(|| path.strip_suffix(&starlark_suffix))
        .unwrap_or_else(|| path.rsplit_once('/').map_or("", |(package, _)| package));
    let longest = graph
        .iter()
        .filter(|target| package_contains_path(&target.label.package, path_package))
        .map(|target| target.label.package.len())
        .max();
    let Some(longest) = longest else {
        return Vec::new();
    };
    graph
        .iter()
        .filter(|target| {
            target.label.package.len() == longest
                && package_contains_path(&target.label.package, path_package)
        })
        .map(|target| target.label.id.as_str())
        .collect()
}

fn package_contains_path(package: &str, path_package: &str) -> bool {
    if package.is_empty() {
        return path_package.is_empty();
    }
    path_package == package
        || path_package
            .strip_prefix(package)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn normalize_changed_paths(paths: &[String]) -> Vec<String> {
    // Normalize to workspace-relative form when possible, but tolerate inputs that
    // cannot be (absolute paths, `..`, Windows separators) rather than failing the
    // whole command. A path we cannot normalize simply won't match a declared
    // owner and falls through to conservative selection.
    let mut normalized = paths
        .iter()
        .map(|path| {
            WorkspacePath::try_from(path.as_str()).map_or_else(
                |_| path.trim_start_matches("./").to_string(),
                |workspace_path| workspace_path.to_string(),
            )
        })
        .collect::<Vec<_>>();
    normalized.sort();
    normalized.dedup();
    normalized
}

fn all_tests(graph: &[GraphTarget], reason: &str) -> Vec<AffectedTestRecord> {
    graph
        .iter()
        .filter(|target| has_capability(target, "test"))
        .map(|target| AffectedTestRecord {
            id: target.label.id.clone(),
            kind: target.kind.clone(),
            reasons: vec![reason.to_string()],
        })
        .collect()
}

fn add_full_test_scope(
    graph: &[GraphTarget],
    reason: &str,
    reasons: &mut BTreeMap<String, BTreeSet<String>>,
) {
    for test in graph.iter().filter(|target| has_capability(target, "test")) {
        reasons
            .entry(test.label.id.clone())
            .or_default()
            .insert(reason.to_string());
    }
}

// A resolver seed's own sources are the native manifest it derives its targets
// from. When none of those targets claims the manifest itself, a change to it
// selects the first-party tests the seed reports, since it can change any of
// them.
fn add_owner_tests(
    path: &str,
    owners: &[&str],
    targets: &BTreeMap<&str, &GraphTarget>,
    reverse_dependencies: &BTreeMap<String, Vec<&str>>,
    reasons: &mut BTreeMap<String, BTreeSet<String>>,
) -> Result<()> {
    let seed_roots = owners
        .iter()
        .map(|owner| {
            targets.get(owner).map_or(Ok(None), |target| {
                Ok(catalog_roots(target)?.map(|roots| (*target, roots)))
            })
        })
        .collect::<Result<Option<Vec<_>>>>()?;
    let mut tests = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for (seed, roots) in seed_roots.into_iter().flatten() {
        expand_test_catalog(seed, roots, targets, &mut visited, &mut tests)?;
    }
    for test in tests {
        reasons.entry(test).or_default().insert(format!(
            "changed workspace manifest `{path}` of `{}`",
            owners.join("`, `")
        ));
    }
    for owner in owners {
        add_affected_tests(path, owner, targets, reverse_dependencies, reasons);
    }
    Ok(())
}

/// Selects the targets whose metadata provider reports `path` among the files
/// their runs read, in addition to the owners `selection_report` finds.
fn add_provider_selections(
    path: &str,
    target_patterns: &BTreeMap<String, TargetInputs>,
    targets: &BTreeMap<&str, &GraphTarget>,
    reverse_dependencies: &BTreeMap<String, Vec<&str>>,
    reasons: &mut BTreeMap<String, BTreeSet<String>>,
) {
    for (target_id, inputs) in target_patterns {
        if inputs.provider_matches(path) {
            add_affected_tests(path, target_id, targets, reverse_dependencies, reasons);
        }
    }
}

/// The targets whose tests a change to `path` selects, before the whole-scope
/// fallback, and the tests it must not select; `None` when it selects nothing.
///
/// When a target took `path` out of its inputs (`unread_mentions` is set),
/// such as a build tool's output directory or a file outside the code its
/// resolver narrowed it to, only the targets whose sources name it read it.
/// A resolver seed that claims every file of its workspace, as Turborepo's
/// root package does, says none of its own tests read `path`, so it neither
/// stands in for other owners nor selects its tests through the
/// nearest-package or whole-scope fallbacks; other tests keep both.
fn settle_owners<'a>(
    path: &str,
    mut owners: Vec<&'a str>,
    unread_mentions: Option<BTreeSet<&'a str>>,
    graph: &'a [GraphTarget],
    targets: &BTreeMap<&str, &GraphTarget>,
    target_patterns: &'a BTreeMap<String, TargetInputs>,
    owned_by_workspace: bool,
) -> Result<Option<(Vec<&'a str>, BTreeSet<String>)>> {
    let unread = unread_mentions.is_some();
    for owner in unread_mentions.unwrap_or_default() {
        if !owners.contains(&owner) {
            owners.push(owner);
        }
    }
    if unread && owners.is_empty() {
        return Ok(None);
    }
    let claims = |owner: &&str| claims_without_reading(path, owner, targets, target_patterns);
    let mut set_aside = BTreeSet::new();
    for owner in owners.iter().filter(|owner| claims(owner)) {
        let seed = targets[*owner];
        if let Some(roots) = catalog_roots(seed)? {
            expand_test_catalog(seed, roots, targets, &mut BTreeSet::new(), &mut set_aside)?;
        }
    }
    let catch_all = owners.iter().any(claims);
    owners.retain(|owner| !claims(owner));
    if !owners.is_empty() {
        return Ok(Some((owners, BTreeSet::new())));
    }
    if owned_by_workspace || (catch_all && unread) {
        return Ok(None);
    }
    Ok(Some((nearest_package_owners(path, graph), set_aside)))
}

/// The tests a change to `path` selects through its settled owners, or through
/// the whole test scope when it has none, without the tests set aside.
fn settled_tests(
    path: &str,
    owners: &[&str],
    set_aside: &BTreeSet<String>,
    graph: &[GraphTarget],
    targets: &BTreeMap<&str, &GraphTarget>,
    reverse_dependencies: &BTreeMap<String, Vec<&str>>,
) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut selected = BTreeMap::new();
    if owners.is_empty() {
        // Deliberately conservative: a path no target claims may still affect
        // any test (for example documentation compiled into doc-tests), so we
        // select the whole test scope rather than risk skipping a regression.
        // The caller records the path in `unmatched_paths` so callers can see why.
        add_full_test_scope(
            graph,
            &format!("changed path `{path}` has no declared owner; include test target"),
            &mut selected,
        );
    } else {
        add_owner_tests(path, owners, targets, reverse_dependencies, &mut selected)?;
    }
    selected.retain(|test, _| !set_aside.contains(test));
    Ok(selected)
}

/// Whether `owner` is a resolver seed that claims `path` only through its
/// `_affected_srcs`, not as one of its own sources such as its manifest.
fn claims_without_reading(
    path: &str,
    owner: &str,
    targets: &BTreeMap<&str, &GraphTarget>,
    target_patterns: &BTreeMap<String, TargetInputs>,
) -> bool {
    targets.get(owner).is_some_and(|target| {
        target.attrs.contains_key("_default_test_roots")
            && target.attrs.contains_key("_affected_srcs")
    }) && target_patterns
        .get(owner)
        .is_some_and(|inputs| !inputs.in_srcs(path))
}

fn add_affected_tests(
    path: &str,
    owner: &str,
    targets: &BTreeMap<&str, &GraphTarget>,
    reverse_dependencies: &BTreeMap<String, Vec<&str>>,
    reasons: &mut BTreeMap<String, BTreeSet<String>>,
) {
    let mut queue = VecDeque::from([owner]);
    let mut visited = BTreeSet::new();
    while let Some(target_id) = queue.pop_front() {
        if !visited.insert(target_id) {
            continue;
        }
        if let Some(target) = targets.get(target_id) {
            if has_capability(target, "test") {
                let reason = if target_id == owner {
                    format!("changed test input `{path}`")
                } else {
                    format!("changed dependency `{owner}` input `{path}`")
                };
                reasons
                    .entry(target.label.id.clone())
                    .or_default()
                    .insert(reason);
            }
        }
        if let Some(dependents) = reverse_dependencies.get(target_id) {
            queue.extend(dependents.iter().copied());
        }
    }
}

fn reverse_dependencies(graph: &[GraphTarget]) -> BTreeMap<String, Vec<&str>> {
    let mut reverse = BTreeMap::<String, Vec<&str>>::new();
    for target in graph {
        // Include named dependency roles, not just the legacy `deps` role, so a
        // changed input reaches tests that depend on it through any role.
        // `_affected_deps` names targets, relative to this target's package,
        // whose changes reach its tests without being build prerequisites,
        // such as a native project graph's dependency on another project.
        let affected_deps = match target.attrs.get("_affected_deps") {
            Some(AttrValue::List(values)) => values
                .iter()
                .filter_map(AttrValue::as_str)
                .map(|name| {
                    let name = name.strip_prefix("./").unwrap_or(name);
                    if target.label.package.is_empty() {
                        name.to_string()
                    } else {
                        format!("{}/{name}", target.label.package)
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        for dependency in target.dependency_ids().cloned().chain(affected_deps) {
            reverse
                .entry(dependency)
                .or_default()
                .push(target.label.id.as_str());
        }
    }
    reverse
}

fn has_capability(target: &GraphTarget, name: &str) -> bool {
    target
        .capabilities
        .iter()
        .any(|capability| capability.name == name)
}

#[cfg(test)]
mod tests;
