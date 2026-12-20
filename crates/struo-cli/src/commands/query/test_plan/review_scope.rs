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

use super::inputs::{is_graph_input, target_input_patterns, workspace_graph_input_patterns};
use super::selection::affected_dependency_ids;

/// The directories a review of `subject` does not cover. `tracked_files`
/// lists the workspace-relative files at the reviewed commit, and
/// `is_directory` says whether a workspace path is a directory there.
pub(crate) fn review_exclusions(
    workspace: &Path,
    graph: &[GraphTarget],
    subject: &str,
    tracked_files: &[String],
    is_directory: impl Fn(&str) -> Result<bool>,
) -> Result<Vec<Exclusion>> {
    if !graph.iter().any(|target| target.label.id == subject) {
        bail!(
            "no target matches `{subject}`; nearby targets: {}. Pass `--subject <target>` with one of them, or omit `--subject` to record a review of the whole workspace",
            nearby_targets(graph, subject)
        );
    }
    let inputs = target_input_patterns(workspace, graph);
    let closure = dependency_closure(graph, subject);
    if closure.iter().any(|id| {
        inputs
            .get(*id)
            .is_some_and(super::inputs::TargetInputs::has_mentions)
    }) {
        // Mentions are searched for across the workspace, so any directory
        // could hold one.
        return Ok(Vec::new());
    }
    let mut closure_roots = BTreeSet::new();
    for id in &closure {
        let Some(inputs) = inputs.get(*id) else {
            continue;
        };
        closure_roots.extend(inputs.pattern_roots());
    }
    let graph_inputs = workspace_graph_input_patterns(workspace, graph)?;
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
            .any(|file| is_graph_input(file, &graph_inputs));
        if holds_graph_input || !is_directory(&path)? {
            continue;
        }
        exclusions.push(Exclusion { path, target });
    }
    struo_core::evidence_findings::normalize_exclusions(exclusions)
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

/// Whether one directory is the other or lies above or below it.
fn overlaps(left: &str, right: &str) -> bool {
    left.is_empty() || right.is_empty() || is_under(left, right) || is_under(right, left)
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
    use super::overlaps;

    #[test]
    fn overlap_covers_ancestors_descendants_and_the_root() {
        assert!(overlaps("src", "src/vendor/foo"));
        assert!(overlaps("src/vendor/foo", "src"));
        assert!(overlaps("", "anything"));
        assert!(!overlaps("src", "srcs"));
    }
}
