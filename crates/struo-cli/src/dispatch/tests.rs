use super::*;

#[cfg(unix)]
#[test]
fn mcp_workspace_override_is_canonicalized() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = temporary.path().join("workspace");
    let alias = temporary.path().join("alias");
    std::fs::create_dir(&workspace).unwrap();
    std::os::unix::fs::symlink(&workspace, &alias).unwrap();

    assert_eq!(
        resolve_mcp_workspace(temporary.path(), Some(alias)).unwrap(),
        std::fs::canonicalize(workspace).unwrap()
    );
}

#[test]
fn default_build_target_falls_back_to_the_lone_native_project_resolver() {
    let temporary = tempfile::tempdir().unwrap();
    let project = temporary.path().join("App.xcodeproj");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("project.pbxproj"), "not a project").unwrap();

    let resolved =
        commands::graph::resolve_invocation_configuration(temporary.path(), &[]).unwrap();
    assert_eq!(
        resolve_capability_targets(temporary.path(), None, false, "build", &resolved).unwrap(),
        vec!["xcode".to_string()]
    );
}

#[test]
fn default_build_selects_all_native_seeds_with_metadata_only_resolvers() {
    let temporary = tempfile::tempdir().unwrap();
    for path in ["Dockerfile", "Dockerfile.tools"] {
        std::fs::write(temporary.path().join(path), "FROM scratch\n").unwrap();
    }
    let resolved =
        commands::graph::resolve_invocation_configuration(temporary.path(), &[]).unwrap();
    let graph = resolved.load_graph(temporary.path()).unwrap();
    let mut expected = graph
        .iter()
        .filter(|target| target.kind == "dockerfile_image")
        .map(|target| target.label.id.clone())
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(expected.len(), 2);
    assert_eq!(
        resolve_capability_targets(temporary.path(), None, false, "build", &resolved).unwrap(),
        expected
    );
}

#[test]
fn metadata_only_resolvers_do_not_hide_selected_dependency_builds() {
    let temporary = tempfile::tempdir().unwrap();
    std::fs::write(temporary.path().join("struo.toml"), "[[target]]\nname = 'app'\nkind = 'dockerfile_image'\ndeps = ['base']\n[[target]]\nname = 'base'\nkind = 'dockerfile_image'\n").unwrap();
    let resolved =
        commands::graph::resolve_invocation_configuration(temporary.path(), &[]).unwrap();
    let selected = vec!["app".to_string(), "base".to_string()];
    assert_eq!(
        without_targets_built_by_selected_resolvers(temporary.path(), selected.clone(), &resolved),
        selected
    );
}

#[test]
fn explicit_target_bypasses_default_selection_for_build_and_lint() {
    let temporary = tempfile::tempdir().unwrap();
    let project = temporary.path().join("App.xcodeproj");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("project.pbxproj"), "not a project").unwrap();

    let resolved =
        commands::graph::resolve_invocation_configuration(temporary.path(), &[]).unwrap();
    for capability in ["build", "lint"] {
        assert_eq!(
            resolve_capability_targets(
                temporary.path(),
                Some("xcode".to_string()),
                false,
                capability,
                &resolved
            )
            .unwrap(),
            vec!["xcode".to_string()]
        );
    }
}

#[test]
fn targetless_lint_errors_when_no_lint_target_is_declared() {
    let temporary = tempfile::tempdir().unwrap();
    let project = temporary.path().join("App.xcodeproj");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("project.pbxproj"), "not a project").unwrap();

    // The bare xcode fixture exposes build at the kind level but not lint,
    // so targetless lint has nothing to fall back to and errors either
    // with the workspace-owned message or by surfacing the graph load
    // failure. What matters is that it fails cleanly instead of panicking.
    let resolved =
        commands::graph::resolve_invocation_configuration(temporary.path(), &[]).unwrap();
    resolve_capability_targets(temporary.path(), None, false, "lint", &resolved)
        .expect_err("bare xcode fixture has no lint-capable target");
}
