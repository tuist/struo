use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use super::TargetIndex;
use crate::{Diagnostic, GraphTarget};

/// Report every source pattern of `graph` that matches no file, except the
/// ones `awaited` accepts.
///
/// Targets of one package often name the same pattern, so each distinct
/// pattern is asked of the filesystem once, and the distinct ones are asked
/// side by side within the command's CPU limit.
pub(super) fn validate_sources(
    workspace: &Path,
    targets: &dyn TargetIndex,
    graph: &[&GraphTarget],
    awaited: &dyn Fn(&str) -> bool,
    changed_paths: Option<&BTreeSet<String>>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut questions = Vec::new();
    let mut asked = HashMap::new();
    let mut uses = Vec::new();
    for target in graph {
        for source in &target.srcs {
            if awaited(source) {
                continue;
            }
            let package = if source.starts_with(".struo/") {
                ""
            } else {
                target.label.package.as_str()
            };
            if let Some(changed) = changed_paths {
                if !pattern_affected_by(package, source, changed) {
                    continue;
                }
            }
            let question = *asked.entry((package, source.as_str())).or_insert_with(|| {
                questions.push((package, source.as_str()));
                questions.len() - 1
            });
            uses.push((*target, source.as_str(), question));
        }
    }
    if questions.is_empty() {
        return;
    }
    let answers = answer(workspace, &questions);
    for (target, source, question) in uses {
        let named = crate::target_references::entry_target_id(&target.label.package, source)
            .filter(|id| *id != target.label.id && targets.contains_target(id));
        match &answers[question] {
            Ok(true) => {
                if let Some(id) = named {
                    diagnostics.push(ambiguous_source_diagnostic(target, source, &id));
                }
            }
            Ok(false) => diagnostics.push(nearby_target_repair(
                source_diagnostic(target, source, "source pattern matches no files"),
                target,
                source,
                targets,
            )),
            Err(error) => diagnostics.push(source_diagnostic(target, source, error)),
        }
    }
}

fn ambiguous_source_diagnostic(target: &GraphTarget, source: &str, id: &str) -> Diagnostic {
    let file = if target.label.package.is_empty() {
        source.trim_start_matches("./").to_string()
    } else {
        format!(
            "{}/{}",
            target.label.package,
            source.trim_start_matches("./")
        )
    };
    let (first, rest) = source.trim_start_matches("./").split_at(
        source
            .trim_start_matches("./")
            .chars()
            .next()
            .map_or(0, char::len_utf8),
    );
    Diagnostic::new(
        "ambiguous_source",
        format!(
            "source `{source}` for target `{}` names both the file `{file}` and the target `{id}`",
            target.label.id
        ),
    )
    .with_target(&target.label.id)
    .with_attribute("srcs")
    .with_repair(format!(
        "To use the file, write `[{first}]{rest}`, a pattern only that file matches, or rename target `{id}`"
    ))
    .with_repair(format!(
        "To use the target's files, rename or move the file `{file}`"
    ))
}

/// Add the targets a missing literal source may have meant to name.
fn nearby_target_repair(
    diagnostic: Diagnostic,
    target: &GraphTarget,
    source: &str,
    targets: &dyn TargetIndex,
) -> Diagnostic {
    if crate::target_references::has_glob_syntax(source) {
        return diagnostic;
    }
    let name = source.rsplit('/').next().unwrap_or(source);
    let package_prefix = if target.label.package.is_empty() {
        String::new()
    } else {
        format!("{}/", target.label.package)
    };
    let relative = source.starts_with("./") || source.starts_with("../");
    let mut nearby = targets
        .target_ids()
        .into_iter()
        .filter(|id| *id != target.label.id)
        .filter_map(|id| {
            if id.rsplit('/').next() == Some(name) {
                return Some(id.to_string());
            }
            let rest = id.strip_prefix(&package_prefix)?;
            (relative && !rest.contains('/')).then(|| format!("./{rest}"))
        })
        .collect::<Vec<_>>();
    if nearby.is_empty() {
        return diagnostic;
    }
    nearby.sort_by_key(|candidate| {
        let candidate_name = candidate.rsplit('/').next().unwrap_or(candidate);
        (edit_distance(candidate_name, name), candidate.clone())
    });
    let shown = nearby
        .iter()
        .take(5)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let more = nearby.len().saturating_sub(5);
    let suffix = if more > 0 {
        format!(", and {more} more")
    } else {
        String::new()
    };
    diagnostic.with_repair(format!(
        "If `{source}` names a target, nearby targets are: {shown}{suffix}"
    ))
}

fn pattern_affected_by(package: &str, source: &str, changed: &BTreeSet<String>) -> bool {
    if source.contains("..") {
        return true;
    }
    if changed.is_empty() {
        return false;
    }
    let trimmed = source.trim_start_matches("./");
    let full: Cow<'_, str> = if package.is_empty() {
        Cow::Borrowed(trimmed)
    } else {
        Cow::Owned(format!("{package}/{trimmed}"))
    };
    let prefix_end = full.find(['*', '?', '[', '{']).unwrap_or(full.len());
    let static_prefix = &full[..prefix_end];
    if static_prefix.is_empty() {
        return true;
    }
    changed.iter().any(|path| {
        let path = path.trim_start_matches("./");
        path == full.as_ref() || path.starts_with(static_prefix) || static_prefix.starts_with(path)
    })
}

/// Whether each `(package, source)` pattern matches a file, in order.
fn answer(workspace: &Path, questions: &[(&str, &str)]) -> Vec<Result<bool, String>> {
    // An expansion records what it reads in the analysis its thread is
    // running, so a caller inside one keeps every expansion on its thread.
    let workers = if crate::analysis::analysis_active() {
        1
    } else {
        crate::analysis::analysis_resource_pool()
            .limits()
            .cpu_slots
            .min(questions.len() / QUESTIONS_PER_WORKER)
    };
    if workers <= 1 {
        return questions
            .iter()
            .map(|(package, source)| matches_a_file(workspace, package, source))
            .collect();
    }
    let answers = questions
        .iter()
        .map(|_| OnceLock::new())
        .collect::<Vec<_>>();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some((package, source)) = questions.get(index) else {
                    break;
                };
                let _ = answers[index].set(matches_a_file(workspace, package, source));
            });
        }
    });
    answers
        .into_iter()
        .map(|answer| answer.into_inner().expect("every question was answered"))
        .collect()
}

/// Fewer questions than this per thread cost less to ask than a thread does
/// to start.
const QUESTIONS_PER_WORKER: usize = 16;

fn matches_a_file(workspace: &Path, package: &str, source: &str) -> Result<bool, String> {
    if glob::Pattern::escape(source) == source {
        return Ok(workspace.join(package).join(source).is_file());
    }
    crate::analysis::expand_globs_with_excludes(
        workspace,
        package,
        std::slice::from_ref(&source.to_string()),
        &[],
    )
    .map(|paths| paths.iter().any(|path| workspace.join(path).is_file()))
    .map_err(|error| format!("{error:#}"))
}

fn source_diagnostic(target: &GraphTarget, source: &str, message: &str) -> Diagnostic {
    Diagnostic::new(
        "missing_source",
        format!(
            "source `{source}` for target `{}`: {message}",
            target.label.id
        ),
    )
    .with_target(&target.label.id)
    .with_attribute("srcs")
    .with_repair(format!(
        "Create a matching source file or remove `{source}` from `srcs`"
    ))
}

/// The name in `names` that someone who typed `wanted` most likely meant, when
/// one is close enough to suggest.
pub fn nearest_name<'a>(wanted: &str, names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let allowed = (wanted.chars().count() / 3).max(1);
    names
        .into_iter()
        .map(|name| (edit_distance(name, wanted), name))
        .filter(|(distance, _)| *distance <= allowed)
        .min()
        .map(|(_, name)| name)
}

/// How many single-character edits turn `left` into `right`.
pub fn edit_distance(left: &str, right: &str) -> usize {
    let right = right.chars().collect::<Vec<_>>();
    let mut previous = (0..=right.len()).collect::<Vec<_>>();
    for (i, l) in left.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, r) in right.iter().enumerate() {
            let substitution = previous[j] + usize::from(l != *r);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[right.len()]
}
