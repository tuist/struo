//! Errors for a name that matches nothing, with the names that come closest.

use std::path::Path;

use struo_frontend::{edit_distance, GraphTarget, TargetKindSchema};

const MAX_SUGGESTIONS: usize = 5;

/// The error for a target id that `ids` does not contain.
pub(crate) fn unknown_target<'a>(
    wanted: &str,
    ids: impl IntoIterator<Item = &'a str>,
) -> anyhow::Error {
    let ids = ids.into_iter().collect::<Vec<_>>();
    if ids.is_empty() {
        return anyhow::anyhow!(
            "no target matches `{wanted}`, because this workspace has no targets. {NO_TARGETS_HELP}"
        );
    }
    anyhow::anyhow!(
        "no target matches `{wanted}`; {} Run `struo query targets` to list every target",
        hint(wanted, &ids, "its targets include")
    )
}

/// Finds `id` in a loaded graph, or explains what is there instead.
pub(crate) fn find_graph_target<'a>(
    graph: &'a [GraphTarget],
    id: &str,
) -> anyhow::Result<&'a GraphTarget> {
    graph
        .iter()
        .find(|target| target.label.id == id)
        .ok_or_else(|| unknown_target(id, graph.iter().map(|target| target.label.id.as_str())))
}

/// Finds the schema of `kind` in the workspace, or explains what is there
/// instead.
pub(crate) fn find_target_kind(workspace: &Path, kind: &str) -> anyhow::Result<TargetKindSchema> {
    let mut schemas = struo_frontend::target_kind_schemas_for_workspace(workspace)?;
    if let Some(index) = schemas.iter().position(|schema| schema.kind == kind) {
        return Ok(schemas.swap_remove(index));
    }
    let kinds = schemas
        .iter()
        .map(|schema| schema.kind.as_str())
        .collect::<Vec<_>>();
    Err(anyhow::anyhow!(
        "no target kind schema matches `{kind}`; {} Run `struo query target-kinds` to list every kind",
        hint(kind, &kinds, "kinds include")
    ))
}

/// What to do in a directory where Struo found nothing to work on.
pub(crate) const NO_TARGETS_HELP: &str =
    "`struo.star` declares none, and Struo recognizes no project in this directory. \
     Run it from your project's root or pass `-C <dir>`. \
     To build projects in subdirectories, name them in a `struo.star` at the root, \
     such as `workspace(projects = [\"ios\", \"services/*\"])`. \
     To cache a script without targets, see https://struo.run/docs/guide/scripted";

fn hint(wanted: &str, names: &[&str], otherwise: &str) -> String {
    let close = closest(wanted, names);
    if close.is_empty() {
        let mut names = names.to_vec();
        names.sort_unstable();
        names.truncate(MAX_SUGGESTIONS);
        return format!("{otherwise} {}.", quoted(&names));
    }
    format!("did you mean {}?", quoted(&close))
}

pub(crate) fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The names someone who typed `wanted` most likely meant, best first. Names
/// that share nothing with it are left out.
fn closest<'a>(wanted: &str, names: &[&'a str]) -> Vec<&'a str> {
    let last = |name: &str| name.rsplit('/').next().unwrap_or(name).to_lowercase();
    let wanted = last(wanted);
    if wanted.is_empty() {
        return Vec::new();
    }
    let allowed = (wanted.chars().count() / 3).max(1);
    let mut scored = names
        .iter()
        .filter_map(|name| {
            let candidate = last(name);
            let distance = candidate
                .split(['_', '-'])
                .chain([candidate.as_str()])
                .map(|part| edit_distance(part, &wanted))
                .min()
                .unwrap_or(usize::MAX);
            let rank = if candidate == wanted {
                0
            } else if distance <= allowed {
                1
            } else if candidate.ends_with(&wanted) {
                2
            } else if candidate.contains(&wanted) {
                3
            } else {
                return None;
            };
            Some((rank, distance, *name))
        })
        .collect::<Vec<_>>();
    scored.sort_unstable();
    scored
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, _, name)| name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_native_name_leads_to_the_targets_derived_from_it() {
        let ids = [
            "cargo",
            "cargo_wordcount",
            "cargo_wordcount_bin_wordcount",
            "cargo_wordcount_unit_tests",
        ];
        assert_eq!(
            unknown_target("wordcount", ids).to_string(),
            "no target matches `wordcount`; did you mean `cargo_wordcount`, \
             `cargo_wordcount_bin_wordcount`, `cargo_wordcount_unit_tests`? \
             Run `struo query targets` to list every target"
        );
    }

    #[test]
    fn a_typo_and_a_wrong_package_both_find_the_target() {
        let names = ["apps/ios/AppCore", "apps/ios/App", "tools/lint"];
        assert_eq!(closest("apps/ios/AppCroe", &names), ["apps/ios/AppCore"]);
        assert_eq!(closest("AppCore", &names)[0], "apps/ios/AppCore");
        assert!(closest("server", &names).is_empty());
        assert_eq!(
            closest("wordcot", &["cargo", "cargo_wordcount"]),
            ["cargo_wordcount"]
        );
    }

    #[test]
    fn an_unrelated_name_lists_what_exists_and_an_empty_workspace_says_so() {
        assert!(unknown_target("server", ["b", "a"])
            .to_string()
            .contains("its targets include `a`, `b`"));
        assert!(unknown_target("server", [])
            .to_string()
            .contains("this workspace has no targets"));
    }
}
