//! Which directories a review of one target does not cover.
//!
//! A review covers the whole workspace except the input roots of targets the
//! reviewed one cannot reach. The rule reads the same input patterns and
//! dependency edges as affected-test selection, ignoring resolver narrowing
//! and exclude patterns, so it can only cover more than a target uses.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{bail, Result};
use struo_core::evidence_findings::Exclusion;
use struo_frontend::GraphTarget;

use super::inputs::{
    is_graph_input, target_input_patterns, workspace_graph_input_patterns, TargetInputs,
};
use super::selection::affected_dependency_ids;

/// The directories a review of `subject` does not cover. `tracked_files`
/// lists the workspace-relative files at the reviewed commit,
/// `loaded_files` the workspace-relative files graph loading read or looked
/// for, `link_targets` pairs each tracked symbolic link with the
/// workspace path it resolves to, or `None` when it leaves the workspace or
/// resolves nowhere, and `is_directory` says whether a
/// workspace path is a directory there.
pub(crate) fn review_exclusions(
    workspace: &Path,
    graph: &[GraphTarget],
    subject: &str,
    tracked_files: &[String],
    loaded_files: &[String],
    link_targets: &[(String, Option<String>)],
    is_directory: impl Fn(&str) -> Result<bool>,
) -> Result<ReviewScope> {
    if !graph.iter().any(|target| target.label.id == subject) {
        bail!(
            "no target matches `{subject}`; nearby targets: {}. Pass `--subject <target>` with one of them, or omit `--subject` to record a review of the whole workspace",
            nearby_targets(graph, subject)
        );
    }
    let inputs = target_input_patterns(workspace, graph);
    let closure = dependency_closure(graph, subject);
    // Mentions are searched for across the workspace, so any directory
    // could hold one; and a closure whose inputs are known only in part
    // could read from any directory.
    let whole = |reason: &str, id: &str| ReviewScope {
        excluded: Vec::new(),
        whole_tree_reason: Some(format!(
            "`{id}` {reason}, so the review covers the whole workspace"
        )),
    };
    let mut closure_roots = BTreeSet::new();
    for id in &closure {
        let Some(inputs) = inputs.get(*id) else {
            continue;
        };
        closure_roots.extend(inputs.pattern_roots());
    }
    ensure_inside_workspace(subject, &closure, &inputs, &closure_roots, link_targets)?;
    for id in &closure {
        match inputs.get(*id) {
            Some(inputs) if inputs.has_mentions() => {
                return Ok(whole(
                    "searches the workspace for mentions of its inputs",
                    id,
                ));
            }
            Some(inputs) if inputs.is_partial() => {
                return Ok(whole("has inputs its provider could not report", id));
            }
            _ => {}
        }
    }
    let graph_inputs = workspace_graph_input_patterns(workspace, graph)?;
    // Package manifests decide what every target reads, so a directory
    // holding one always counts, even when loading read it through a path
    // outside the workspace.
    let manifests = graph
        .iter()
        .flat_map(|target| {
            [
                struo_frontend::TOML_BUILD_FILE_NAME,
                struo_frontend::STARLARK_BUILD_FILE_NAME,
            ]
            .map(|name| join(&target.label.package, name))
        })
        .chain(loaded_files.iter().cloned())
        .collect::<BTreeSet<_>>();
    let mut candidates = BTreeMap::<String, String>::new();
    for target in graph {
        if closure.contains(target.label.id.as_str()) {
            continue;
        }
        let Some(inputs) = inputs.get(&target.label.id) else {
            continue;
        };
        for root in inputs.pattern_roots() {
            if root.is_empty()
                || closure_roots
                    .iter()
                    .any(|closure_root| overlaps(closure_root, &root))
            {
                continue;
            }
            candidates
                .entry(root)
                .or_insert_with(|| target.label.id.clone());
        }
    }
    let mut exclusions = Vec::new();
    for (path, target) in candidates {
        let holds_graph_input = tracked_files
            .iter()
            .filter(|file| is_under(file, &path))
            .any(|file| is_graph_input(file, &graph_inputs))
            || manifests.iter().any(|file| is_under(file, &path));
        // Git stores only a link's text, so content reached through a link
        // from outside the directory changes nothing the review covers.
        let linked_from_outside = link_targets.iter().any(|(link, target)| {
            !is_under(link, &path)
                && target
                    .as_deref()
                    .is_some_and(|target| overlaps(target, &path))
        });
        if holds_graph_input || linked_from_outside || !is_directory(&path)? {
            continue;
        }
        exclusions.push(Exclusion { path, target });
    }
    Ok(ReviewScope {
        excluded: struo_core::evidence_findings::normalize_exclusions(exclusions)?,
        whole_tree_reason: None,
    })
}

/// What a review of one target leaves out.
pub(crate) struct ReviewScope {
    pub(crate) excluded: Vec<Exclusion>,
    /// Why nothing is excluded, when the graph could not bound the subject.
    pub(crate) whole_tree_reason: Option<String>,
}

/// Refuses a review that cannot cover what the subject reads: a review
/// covers only files inside the workspace, whatever else the closure
/// declares, so this runs before any other rule.
fn ensure_inside_workspace(
    subject: &str,
    closure: &BTreeSet<&str>,
    inputs: &BTreeMap<String, TargetInputs>,
    closure_roots: &BTreeSet<String>,
    link_targets: &[(String, Option<String>)],
) -> Result<()> {
    for id in closure {
        if let Some(pattern) = inputs.get(*id).and_then(TargetInputs::dropped_pattern) {
            bail!(
                "`{id}` declares the input `{pattern}`, which has no form relative to the workspace, so a review of `{subject}` cannot cover it. Run the command from a workspace that contains that input, or pass `--whole-tree` to record a review that covers only this workspace"
            );
        }
    }
    if let Some((link, _)) = link_targets.iter().find(|(link, target)| {
        target.is_none() && closure_roots.iter().any(|root| overlaps(root, link))
    }) {
        bail!(
            "`{link}` is a symbolic link that leaves the workspace or points nowhere, inside the inputs of `{subject}` or its dependencies, so a review cannot cover what it reaches. Run the command from a workspace that contains its target, or pass `--whole-tree` to record a review that covers only this workspace"
        );
    }
    Ok(())
}

fn dependency_closure<'a>(graph: &'a [GraphTarget], subject: &'a str) -> BTreeSet<&'a str> {
    let targets = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<BTreeMap<_, _>>();
    let mut closure = BTreeSet::new();
    let mut pending = vec![subject.to_string()];
    while let Some(id) = pending.pop() {
        let Some((id, target)) = targets.get_key_value(id.as_str()) else {
            continue;
        };
        if closure.insert(*id) {
            pending.extend(affected_dependency_ids(target));
        }
    }
    closure
}

/// Whether one directory is the other or lies above or below it. Case is
/// ignored, since on a case-insensitive file system `Shared` and `shared`
/// name one directory and treating them as one only covers more.
fn overlaps(left: &str, right: &str) -> bool {
    let (left, right) = (left.to_lowercase(), right.to_lowercase());
    left.is_empty() || right.is_empty() || is_under(&left, &right) || is_under(&right, &left)
}

fn join(package: &str, name: &str) -> String {
    if package.is_empty() {
        name.to_string()
    } else {
        format!("{package}/{name}")
    }
}

fn is_under(path: &str, directory: &str) -> bool {
    path == directory
        || path
            .strip_prefix(directory)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn nearby_targets(graph: &[GraphTarget], subject: &str) -> String {
    let wanted = subject.rsplit('/').next().unwrap_or(subject);
    let mut scored = graph
        .iter()
        .map(|target| target.label.id.as_str())
        .map(|id| {
            let score = usize::from(id.contains(wanted)) * 2
                + usize::from(
                    id.split('/')
                        .any(|part| subject.split('/').any(|other| other == part)),
                );
            (std::cmp::Reverse(score), id)
        })
        .collect::<Vec<_>>();
    scored.sort();
    let names = scored
        .into_iter()
        .take(5)
        .map(|(_, id)| format!("`{id}`"))
        .collect::<Vec<_>>();
    if names.is_empty() {
        "none, the graph has no targets".to_string()
    } else {
        names.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use struo_frontend::{AttrValue, GraphTarget, TargetLabel};

    use super::{overlaps, review_exclusions};

    #[test]
    fn overlap_covers_ancestors_descendants_and_the_root() {
        assert!(overlaps("src", "src/vendor/foo"));
        assert!(overlaps("src/vendor/foo", "src"));
        assert!(overlaps("", "anything"));
        assert!(!overlaps("src", "srcs"));
        assert!(overlaps("Shared", "shared/util"));
    }

    fn target(id: &str, srcs: &[&str]) -> GraphTarget {
        let (package, name) = id.rsplit_once('/').unwrap_or(("", id));
        GraphTarget {
            deferred: None,
            definition_deps: Arc::default(),
            generated_by: None,
            label: TargetLabel {
                package: package.to_string(),
                name: name.to_string(),
                id: id.to_string(),
            },
            kind: "library".to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: srcs.iter().map(ToString::to_string).collect(),
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            attrs: BTreeMap::new(),
            verbs: Vec::new(),
            providers: Vec::new(),
            tools: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn excluded(graph: &[GraphTarget], subject: &str) -> Vec<String> {
        let workspace = tempfile::tempdir().unwrap();
        review_exclusions(workspace.path(), graph, subject, &[], &[], &[], |_| {
            Ok(true)
        })
        .unwrap()
        .excluded
        .into_iter()
        .map(|exclusion| exclusion.path)
        .collect()
    }

    #[test]
    fn a_closure_glob_rooted_above_an_unrelated_target_keeps_it_covered() {
        let graph = [
            target("lib", &["src/**/*.rs"]),
            target("search", &["src/search/**/*.rs"]),
            target("docs", &["docs/**/*.md"]),
        ];
        assert_eq!(excluded(&graph, "lib"), ["docs"]);
    }

    #[test]
    fn a_tool_dependency_stays_covered() {
        let mut app = target("app", &["app/**/*.rs"]);
        app.dependency_edges
            .insert("tools".to_string(), vec!["codegen".to_string()]);
        let graph = [
            app,
            target("codegen", &["codegen/**/*.rs"]),
            target("other", &["other/**/*.rs"]),
        ];
        assert_eq!(excluded(&graph, "app"), ["other"]);
    }

    #[test]
    fn a_resolver_declared_edge_stays_covered() {
        let mut app = target("ws/app", &["apps/app/**/*"]);
        app.attrs.insert(
            "_affected_deps".to_string(),
            AttrValue::List(vec![AttrValue::String("./core".to_string())]),
        );
        let graph = [
            app,
            target("ws/core", &["libs/core/**/*"]),
            target("ws/other", &["libs/other/**/*"]),
        ];
        assert_eq!(excluded(&graph, "ws/app"), ["ws/libs/other"]);
    }

    #[test]
    fn a_dependency_reading_outside_the_workspace_refuses_the_review() {
        let mut app = target("app", &["app/**/*.rs"]);
        app.deps.push("shared".to_string());
        // A mention search would otherwise widen the review to the whole
        // workspace before the outside input is seen.
        app.attrs.insert(
            "_affected_mentions".to_string(),
            AttrValue::List(vec![AttrValue::String("**/*.md".to_string())]),
        );
        let graph = [
            app,
            target("shared", &["../vendor/**/*.rs"]),
            target("other", &["other/**/*.rs"]),
        ];
        let workspace = tempfile::tempdir().unwrap();
        let error = review_exclusions(workspace.path(), &graph, "app", &[], &[], &[], |_| Ok(true))
            .err()
            .expect("a review that cannot cover an input must be refused")
            .to_string();
        assert!(error.contains("`../vendor/**/*.rs`"), "{error}");
        assert!(error.contains("--whole-tree"), "{error}");
    }

    #[test]
    fn a_directory_a_covered_link_points_into_stays_covered() {
        let graph = [
            target("app", &["app/**/*.rs"]),
            target("other", &["other/src/**/*.rs"]),
            target("docs", &["docs/**/*.md"]),
        ];
        let links = [("app/shared".to_string(), Some("other/src/util".to_string()))];
        let workspace = tempfile::tempdir().unwrap();
        let scope = review_exclusions(workspace.path(), &graph, "app", &[], &[], &links, |_| {
            Ok(true)
        })
        .unwrap();
        let excluded = scope
            .excluded
            .into_iter()
            .map(|exclusion| exclusion.path)
            .collect::<Vec<_>>();
        assert_eq!(excluded, ["docs"]);

        let outside = [("app/vendor".to_string(), None)];
        let error = review_exclusions(workspace.path(), &graph, "app", &[], &[], &outside, |_| {
            Ok(true)
        })
        .err()
        .expect("a link out of the subject's inputs must refuse the review")
        .to_string();
        assert!(error.contains("`app/vendor`"), "{error}");
    }

    #[test]
    fn an_exclude_pattern_outside_the_workspace_keeps_the_review() {
        let mut app = target("app", &["app/**/*.rs"]);
        app.attrs.insert(
            "srcs_exclude".to_string(),
            AttrValue::List(vec![AttrValue::String("../../build/**".to_string())]),
        );
        let graph = [app, target("other", &["other/**/*.rs"])];
        assert_eq!(excluded(&graph, "app"), ["other"]);
    }
}
