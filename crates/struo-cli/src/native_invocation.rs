use std::path::{Path, PathBuf};

use anyhow::Result;
use struo_frontend::NativeInvocation;

use crate::cli::Cmd;

pub(crate) fn query_graph(directory: &Path) -> Result<(PathBuf, Vec<struo_frontend::GraphTarget>)> {
    let (workspace, graph, _) = query_graph_recorded(directory)?;
    Ok((workspace, graph))
}

/// The graph that holds `target`, which may be the path of a script that no
/// manifest names.
pub(crate) fn query_target_graph(
    directory: &Path,
    target: &str,
) -> Result<(PathBuf, Vec<struo_frontend::GraphTarget>)> {
    let mut resolved = crate::commands::graph::resolve_invocation_configuration(directory, &[])?;
    if select_script(directory, &mut resolved, target)? {
        let graph = resolved.load_graph(directory)?;
        return Ok((directory.to_path_buf(), graph));
    }
    let (workspace, graph) = query_graph(directory)?;
    if graph.iter().any(|entry| entry.deferred.is_some()) {
        if let Ok(id) = struo_frontend::normalize_cli_target(&workspace, target) {
            let scoped_resolved =
                if let Some(invocation) = struo_frontend::native_invocation(directory)? {
                    let mut cfg = crate::commands::graph::resolve_invocation_configuration(
                        &invocation.workspace,
                        &[],
                    )?;
                    cfg.loading.merge(&invocation.loading)?;
                    cfg.native_targets = Some(invocation.targets);
                    cfg.native_deferred_targets = invocation.deferred_targets;
                    cfg
                } else {
                    resolved
                };
            if let Ok((scoped, _, _)) = scoped_resolved
                .load_graph_with_observations_for_targets(&workspace, std::slice::from_ref(&id))
            {
                if scoped.iter().all(|entry| entry.deferred.is_none())
                    && scoped.iter().any(|entry| entry.label.id == id)
                {
                    return Ok((workspace, scoped));
                }
            }
        }
    }
    Ok((workspace, graph))
}

/// Make `resolved` load the script at the path `target` when that is what the
/// name stands for. A target of the workspace with the same name wins. Returns
/// whether it is a script.
pub(crate) fn select_script(
    workspace: &Path,
    resolved: &mut crate::commands::graph::ResolvedConfiguration,
    target: &str,
) -> Result<bool> {
    let Ok(id) = struo_frontend::normalize_cli_target(workspace, target) else {
        return Ok(false);
    };
    let mut loading = resolved.loading.clone();
    // Report parse errors only if the file wins over a workspace target.
    let Some(script) = struo_frontend::script_target(workspace, &id, &mut loading).transpose()
    else {
        return Ok(false);
    };
    // A name without an extension may be a target that the workspace has not
    // loaded yet or could not load, so leave that to the caller. `./` says it
    // is a file.
    let (package, name) = id.rsplit_once('/').unwrap_or(("", &id));
    let could_be_unloaded = !target.starts_with("./") && !name.contains('.');
    let named_by_workspace = match resolved.load_graph(workspace) {
        Ok(graph) => graph.iter().any(|target| {
            target.label.id == id
                || (could_be_unloaded
                    && target.label.package == package
                    && (target.deferred.is_some() || !target.diagnostics.is_empty()))
        }),
        Err(_) => could_be_unloaded && package.is_empty(),
    };
    if named_by_workspace {
        return Ok(false);
    }
    // Only a `# struo tool` line names targets that the manifest declares.
    let mut seeds = vec![script?];
    let mut index = 0;
    while index < seeds.len() {
        for need in seeds[index].deps.clone() {
            if seeds.iter().all(|seed| seed.id() != need) {
                seeds.extend(struo_frontend::script_target(
                    workspace,
                    &need,
                    &mut loading,
                )?);
            }
        }
        index += 1;
    }
    if seeds.iter().any(|seed| !seed.dependency_edges.is_empty()) {
        let known = seeds
            .iter()
            .map(struo_frontend::Target::id)
            .collect::<std::collections::BTreeSet<_>>();
        let (targets, _) = resolved.workspace_targets_recorded(workspace)?;
        seeds.extend(
            targets
                .into_iter()
                .filter(|target| !known.contains(&target.id())),
        );
    }
    resolved.native_targets = Some(seeds);
    Ok(true)
}

/// The graph with the files its loading read.
pub(crate) fn query_graph_recorded(
    directory: &Path,
) -> Result<(
    PathBuf,
    Vec<struo_frontend::GraphTarget>,
    struo_frontend::LoadingInputs,
)> {
    if let Some(invocation) = struo_frontend::native_invocation(directory)? {
        let mut resolved =
            crate::commands::graph::resolve_invocation_configuration(&invocation.workspace, &[])?;
        resolved.loading.merge(&invocation.loading)?;
        resolved.native_targets = Some(invocation.targets);
        resolved.native_deferred_targets = invocation.deferred_targets;
        let (graph, loading) = resolved.load_graph_recorded(&invocation.workspace)?;
        Ok((invocation.workspace, graph, loading))
    } else {
        let resolved = crate::commands::graph::resolve_invocation_configuration(directory, &[])?;
        let (graph, loading) = resolved.load_graph_recorded(directory)?;
        Ok((directory.to_path_buf(), graph, loading))
    }
}

pub(crate) fn prepare(directory: &Path, command: &mut Cmd) -> Result<Option<NativeInvocation>> {
    let (target, all) = match command {
        Cmd::Build { target, all, .. }
        | Cmd::Test { target, all, .. }
        | Cmd::Lint { target, all, .. } => (target, *all),
        Cmd::Run { target, .. } => (target, false),
        _ => return Ok(None),
    };
    if directory
        .join(struo_frontend::STARLARK_BUILD_FILE_NAME)
        .exists()
    {
        return Ok(None);
    }
    let project_dir = target
        .as_deref()
        .and_then(|value| {
            let parent = Path::new(value).parent()?;
            (!parent.as_os_str().is_empty()
                && !parent.is_absolute()
                && !parent
                    .components()
                    .any(|part| matches!(part, std::path::Component::ParentDir)))
            .then(|| directory.join(parent))
            .filter(|path| path.is_dir())
        })
        .unwrap_or_else(|| directory.to_path_buf());
    let Some(mut invocation) = struo_frontend::native_invocation(&project_dir)? else {
        return Ok(None);
    };
    if let Some(value) = target.as_mut() {
        if !value.contains('/') && !invocation.package.is_empty() {
            *value = format!("{}/{}", invocation.package, value);
        }
        if let Some(seed) = invocation
            .local_targets
            .iter()
            .find(|seed| seed.id() == *value)
        {
            if !invocation
                .targets
                .iter()
                .any(|candidate| candidate.id() == *value)
            {
                invocation.targets = vec![seed.clone()];
            }
        }
    } else if !all && matches!(command, Cmd::Build { .. }) {
        let root = invocation
            .targets
            .iter()
            .find(|seed| seed.package == invocation.package);
        if let (Some(root), Cmd::Build { target, .. }) = (root, command) {
            *target = Some(root.id());
        }
    }
    tracing::debug!(workspace = %invocation.workspace.display(), package = %invocation.package,
        "selected invocation-local native project");
    Ok(Some(invocation))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(args: &[&str]) -> Cmd {
        let args = args.iter().map(std::ffi::OsStr::new).collect::<Vec<_>>();
        crate::cli::Cli::try_parse_from(&args)
            .unwrap()
            .command
            .unwrap()
    }

    #[test]
    fn preserves_foreign_native_targets_and_repository_root_default_commands() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join(".git")).unwrap();
        let project = root.path().join("app");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("mix.exs"), "raise \"not evaluated\"").unwrap();
        std::fs::write(project.join("Dockerfile"), "FROM scratch\n").unwrap();
        let mut default_build = command(&["struo", "build"]);
        assert!(prepare(root.path(), &mut default_build).unwrap().is_none());
        let mut build = command(&["struo", "build", "app/image"]);
        let selected = prepare(root.path(), &mut build).unwrap().unwrap();
        assert_eq!(selected.targets.len(), 1);
        assert_eq!(selected.targets[0].id(), "app/image");
        let mut build = command(&["struo", "build", "image"]);
        let selected = prepare(&project, &mut build).unwrap().unwrap();
        assert_eq!(selected.targets.len(), 1);
        assert_eq!(selected.targets[0].id(), "app/image");
    }

    #[test]
    fn uses_the_containing_boundary_for_run_lint_and_all() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join(".git")).unwrap();
        let project = root.path().join("app");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("mix.exs"), "raise \"not evaluated\"").unwrap();
        for args in [
            vec!["struo", "run", "mix_lint"],
            vec!["struo", "lint"],
            vec!["struo", "build", "--all"],
            vec!["struo", "test", "--all"],
        ] {
            let mut command = command(&args);
            let selected = prepare(&project, &mut command).unwrap().unwrap();
            assert_eq!(
                selected.workspace,
                std::fs::canonicalize(root.path()).unwrap()
            );
            assert_eq!(selected.targets[0].id(), "app/mix");
            if let Cmd::Build { target, .. } = command {
                assert!(target.is_none());
            }
        }
    }
}
