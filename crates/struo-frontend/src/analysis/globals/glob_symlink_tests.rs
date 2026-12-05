use super::*;
use std::os::unix::fs::symlink;
use tempfile::TempDir;

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn strict(root: &Path, patterns: &[&str], excludes: &[&str]) -> Result<Vec<String>> {
    expand_globs_rejecting_symlinks(root, "", &strings(patterns), &strings(excludes))
}

#[test]
fn suppressing_link_descendants_preserves_sorted_prefix_siblings() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join(".struo/real")).unwrap();
    std::fs::write(root.join(".struo/real/file.txt"), "linked").unwrap();
    std::fs::write(root.join(".struo/link-extra.txt"), "sibling").unwrap();
    symlink("real", root.join(".struo/link")).unwrap();
    let patterns = strings(&[".struo/link", ".struo/link-extra.txt", ".struo/link/*.txt"]);
    let expand = || expand_globs_with_excludes(root, "", &patterns, &[]).unwrap();
    assert_eq!(expand(), [".struo/link", ".struo/link-extra.txt"]);
    std::fs::remove_file(root.join(".struo/link")).unwrap();
    std::fs::rename(root.join(".struo/real"), root.join(".struo/link")).unwrap();
    assert_eq!(expand(), [".struo/link-extra.txt", ".struo/link/file.txt"]);
}

#[test]
fn nested_package_globs_distinguish_ancestor_matches_and_excluded_link_trees() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("apps/widget/src")).unwrap();
    std::fs::create_dir_all(root.join("apps/widget/generated")).unwrap();
    std::fs::write(root.join("apps/shared.txt"), "ancestor").unwrap();
    std::fs::write(root.join("apps/widget/src/file.txt"), "source").unwrap();
    std::fs::write(root.join("apps/widget/generated/file.txt"), "excluded").unwrap();
    symlink("src", root.join("apps/widget/linked")).unwrap();
    let patterns = strings(&["../shared.txt", "**/*.txt", "linked/**"]);
    let excludes = strings(&["generated/**", "linked/**"]);
    let expand = || expand_globs_with_excludes(root, "apps/widget", &patterns, &excludes).unwrap();
    assert_eq!(expand(), ["apps/shared.txt", "apps/widget/src/file.txt"]);
    std::fs::write(root.join("apps/widget/src/new.txt"), "new").unwrap();
    assert_eq!(
        expand(),
        [
            "apps/shared.txt",
            "apps/widget/src/file.txt",
            "apps/widget/src/new.txt"
        ]
    );
}

#[test]
fn literal_package_names_select_fresh_entries_without_descending() {
    #[cfg(not(target_vendor = "apple"))]
    use std::os::unix::ffi::OsStringExt;
    let workspace = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let package = workspace.path().join("child");
    std::fs::create_dir_all(package.join("unrelated")).unwrap();
    std::fs::write(package.join("package.json"), "manifest").unwrap();
    std::fs::write(package.join("yarn.lock"), "excluded").unwrap();
    // Apple filesystems reject non-UTF-8 names before glob selection can run.
    #[cfg(not(target_vendor = "apple"))]
    std::fs::write(
        package
            .join("unrelated")
            .join(std::ffi::OsString::from_vec(vec![255])),
        "irrelevant",
    )
    .unwrap();
    std::fs::write(outside.path().join("lock"), "external").unwrap();
    symlink(outside.path().join("lock"), package.join("pnpm-lock.yaml")).unwrap();
    let patterns = strings(&[
        "yarn.lock",
        "pnpm-lock.yaml",
        "package.json",
        "package-lock.json",
    ]);
    let excludes = strings(&["*.lock"]);
    let expand = || {
        expand_globs_reporting_external_links(workspace.path(), "child", &patterns, &excludes)
            .unwrap()
    };
    let expected = vec!["child/package.json".to_string()];
    let external = vec!["child/pnpm-lock.yaml".to_string()];
    assert_eq!(expand(), (expected.clone(), external.clone()));

    symlink("generated", package.join("package-lock.json")).unwrap();
    let mut dangling = external.clone();
    dangling.insert(0, "child/package-lock.json".to_string());
    assert_eq!(expand(), (expected, dangling));
    std::fs::write(package.join("generated"), "backfilled").unwrap();
    let (matches, links) = expand();
    assert_eq!(matches, ["child/package-lock.json", "child/package.json"]);
    assert_eq!(links, external);
}

#[test]
fn runtime_selection_does_not_walk_unrelated_runtime_state() {
    #[cfg(not(target_vendor = "apple"))]
    use std::os::unix::ffi::OsStringExt;
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join(".struo/selected")).unwrap();
    std::fs::create_dir_all(workspace.path().join(".struo/cache")).unwrap();
    std::fs::write(workspace.path().join("visible.txt"), "visible").unwrap();
    std::fs::write(
        workspace.path().join(".struo/selected/input.txt"),
        "selected",
    )
    .unwrap();
    #[cfg(not(target_vendor = "apple"))]
    std::fs::write(
        workspace
            .path()
            .join(".struo/cache")
            .join(std::ffi::OsString::from_vec(vec![255])),
        "unrelated",
    )
    .unwrap();
    for pattern in [".struo/selected/*.txt", "./.struo/selected/*.txt"] {
        let matches =
            expand_globs_with_excludes(workspace.path(), "", &strings(&["*.txt", pattern]), &[])
                .unwrap();
        assert_eq!(matches, [".struo/selected/input.txt", "visible.txt"]);
    }
    symlink("selected", workspace.path().join(".struo/link")).unwrap();
    let matches = expand_globs_with_excludes(
        workspace.path(),
        "",
        &strings(&[".struo/link", ".struo/link/*.txt"]),
        &[],
    )
    .unwrap();
    assert_eq!(matches, [".struo/link"]);
}

#[test]
fn root_and_child_packages_reject_literal_and_wildcard_dangling_matches() {
    for package in ["", "child"] {
        for dangling in [false, true] {
            let workspace = TempDir::new().unwrap();
            let external = TempDir::new().unwrap();
            let package_dir = workspace.path().join(package);
            std::fs::create_dir_all(&package_dir).unwrap();
            let destination = external.path().join("source.ex");
            if !dangling {
                std::fs::write(&destination, "source").unwrap();
            }
            symlink(&destination, package_dir.join("linked.ex")).unwrap();
            for pattern in ["linked.ex", "*.ex"] {
                let result = expand_globs_rejecting_symlinks(
                    workspace.path(),
                    package,
                    &strings(&[pattern]),
                    &[],
                );
                assert!(result.unwrap_err().to_string().contains("linked.ex"));
            }
        }
    }
}

#[test]
fn rejects_selected_internal_external_and_dangling_links_before_filtering() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("real"), "inside").unwrap();
    std::fs::write(external.path().join("real"), "outside").unwrap();
    symlink("real", workspace.path().join("internal")).unwrap();
    symlink(
        external.path().join("real"),
        workspace.path().join("external"),
    )
    .unwrap();
    symlink("missing", workspace.path().join("dangling")).unwrap();
    for link in ["internal", "external", "dangling"] {
        let error = strict(workspace.path(), &[link], &[]).unwrap_err();
        assert!(error.to_string().contains(link), "{error:#}");
        assert!(error.to_string().contains("symlink"), "{error:#}");
    }
    let ordinary = expand_globs_with_excludes(workspace.path(), "", &strings(&["*"]), &[]).unwrap();
    assert_eq!(ordinary, ["internal", "real"]);
}

#[test]
fn wildcard_nested_and_literal_prefixes_reject_links() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    std::fs::create_dir_all(external.path().join("nested")).unwrap();
    std::fs::write(external.path().join("nested/source.ex"), "source").unwrap();
    symlink(external.path(), workspace.path().join("linked")).unwrap();
    for pattern in [
        "*",
        "**/*",
        "linked/**",
        "linked/nested/*.ex",
        "linked/nested/source.ex",
    ] {
        let error = strict(workspace.path(), &[pattern], &[]).unwrap_err();
        assert!(error.to_string().contains("linked"), "{pattern}: {error:#}");
    }
    assert!(strict(workspace.path(), &["other", "linked/nested/*.ex"], &[]).is_err());
    assert!(strict(
        workspace.path(),
        &["other", "linked/nested/*.ex"],
        &["**/*.ex"]
    )
    .unwrap()
    .is_empty());
}

#[test]
fn dangling_nested_links_do_not_disappear() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir(workspace.path().join("nested")).unwrap();
    symlink("missing", workspace.path().join("nested/link.ex")).unwrap();
    for pattern in ["nested/link.ex", "nested/*.ex", "**/*.ex"] {
        assert!(
            strict(workspace.path(), &[pattern], &[]).is_err(),
            "{pattern}"
        );
    }
}

#[test]
fn dangling_literal_prefixes_are_checked_without_walking_their_targets() {
    let workspace = TempDir::new().unwrap();
    symlink("missing", workspace.path().join("broken")).unwrap();
    for pattern in ["broken/source.ex", "broken/nested/*.ex"] {
        assert!(
            strict(workspace.path(), &[pattern], &[]).is_err(),
            "{pattern}"
        );
        assert!(
            strict(workspace.path(), &["real", pattern], &[]).is_err(),
            "{pattern}"
        );
        assert!(strict(workspace.path(), &[pattern], &["broken/**"])
            .unwrap()
            .is_empty());
        assert!(strict(workspace.path(), &[pattern], &[pattern])
            .unwrap()
            .is_empty());
    }
}

#[test]
fn unmatched_and_excluded_links_do_not_fail_selection() {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir(workspace.path().join("nested")).unwrap();
    std::fs::write(workspace.path().join("root.ex"), "source").unwrap();
    std::fs::write(workspace.path().join("nested/deep.ex"), "source").unwrap();
    symlink("missing", workspace.path().join("nested/link.ex")).unwrap();
    symlink("missing", workspace.path().join("unmatched")).unwrap();
    assert_eq!(
        strict(workspace.path(), &["*.ex"], &[]).unwrap(),
        ["root.ex"]
    );
    assert_eq!(
        strict(workspace.path(), &["./**/*.ex"], &["nested/link.ex"]).unwrap(),
        ["nested/deep.ex", "root.ex"]
    );
    assert_eq!(
        strict(workspace.path(), &["**/*"], &["nested/**", "unmatched"]).unwrap(),
        ["root.ex"]
    );
    assert!(
        strict(workspace.path(), &["nested/link.ex"], &["nested/link.ex"])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn directory_link_exclusions_use_the_existing_descendant_rule() {
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    symlink(external.path(), workspace.path().join("linked")).unwrap();
    assert!(strict(workspace.path(), &["**/*"], &["linked/**"])
        .unwrap()
        .is_empty());
    assert!(
        strict(workspace.path(), &["linked/nested/*.ex"], &["linked/**"])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn strict_success_records_ancestors_even_when_the_glob_is_memoized() {
    use crate::analysis::store::{with_active_store, AnalysisStore, HostCache, Observation};
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir(workspace.path().join("src")).unwrap();
    std::fs::write(workspace.path().join("src/file.ex"), "source").unwrap();
    let cache = HostCache::default();
    for _ in 0..2 {
        let store = AnalysisStore::with_host_cache(
            workspace.path().to_path_buf(),
            String::new(),
            "out".into(),
            cache.clone(),
        );
        let (store, ()) = with_active_store(store, || {
            super::super::observation::observed_paths(
                "glob_reject_symlinks",
                &strings(&["src/*.ex"]),
                &[],
            )
            .unwrap();
        });
        for path in ["src", "src/file.ex"] {
            let absolute = workspace.path().join(path).to_string_lossy().into_owned();
            assert!(store.observations.entries().iter().any(|entry| matches!(
                entry, Observation::SymlinkTarget { path, target, .. } if path == &absolute && target.is_empty()
            )));
        }
    }
}

#[test]
fn selected_link_and_ancestor_paths_are_reported_as_host_observations() {
    use crate::analysis::store::{with_active_store, AnalysisStore, HostCache};
    let workspace = TempDir::new().unwrap();
    let external = TempDir::new().unwrap();
    std::fs::create_dir(external.path().join("nested")).unwrap();
    std::fs::write(external.path().join("nested/source.ex"), "source").unwrap();
    symlink(external.path(), workspace.path().join("linked")).unwrap();
    let cache = HostCache::default();
    let store = AnalysisStore::with_host_cache(
        workspace.path().to_path_buf(),
        String::new(),
        "out".into(),
        cache.clone(),
    );
    let (_, result) = with_active_store(store, || {
        strict(workspace.path(), &["linked/nested/*.ex"], &[])
    });
    assert!(result.is_err());
    assert!(cache
        .observed_paths()
        .contains(workspace.path().join("linked").as_os_str()));
}

#[test]
fn ancestor_replacement_invalidates_replay_even_if_only_the_ancestor_changed() {
    use crate::analysis::globals::observation::{validate_observations, UnchangedWorkspace};
    use crate::analysis::store::{with_active_store, AnalysisStore, CommandPolicy, HostCache};
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir(workspace.path().join("src")).unwrap();
    std::fs::write(workspace.path().join("src/file.ex"), "source").unwrap();
    let (store, ()) = with_active_store(
        AnalysisStore::new(workspace.path().to_path_buf(), String::new(), "out".into()),
        || {
            super::super::observation::observed_paths(
                "glob_reject_symlinks",
                &strings(&["src/*.ex"]),
                &[],
            )
            .unwrap();
        },
    );
    std::fs::rename(workspace.path().join("src"), workspace.path().join("moved")).unwrap();
    symlink("moved", workspace.path().join("src")).unwrap();
    let changed = UnchangedWorkspace::Except(["src".to_string()].into());
    assert!(validate_observations(
        workspace.path(),
        &HostCache::default(),
        &store.observations,
        CommandPolicy::Rerun,
        &changed,
    )
    .is_err());
}

#[test]
fn replay_rejects_a_new_dangling_match_instead_of_comparing_filtered_answers() {
    use crate::analysis::globals::observation::{validate_observations, UnchangedWorkspace};
    use crate::analysis::store::{with_active_store, AnalysisStore, CommandPolicy, HostCache};
    let workspace = TempDir::new().unwrap();
    let (store, ()) = with_active_store(
        AnalysisStore::new(workspace.path().to_path_buf(), String::new(), "out".into()),
        || {
            super::super::observation::observed_paths(
                "glob_reject_symlinks",
                &strings(&["*.ex"]),
                &[],
            )
            .unwrap();
        },
    );
    assert!(validate_observations(
        workspace.path(),
        &HostCache::default(),
        &store.observations,
        CommandPolicy::Rerun,
        &UnchangedWorkspace::Unknown,
    )
    .is_ok());
    symlink("missing", workspace.path().join("new.ex")).unwrap();
    for changed in [
        UnchangedWorkspace::Unknown,
        UnchangedWorkspace::Except(["new.ex".to_string()].into()),
    ] {
        assert!(validate_observations(
            workspace.path(),
            &HostCache::default(),
            &store.observations,
            CommandPolicy::Rerun,
            &changed,
        )
        .is_err());
    }
}

fn eval(source: &str) -> starlark::Result<String> {
    use starlark::environment::Module;
    use starlark::eval::Evaluator;
    use starlark::syntax::{AstModule, Dialect};
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse("test.star", source.to_string(), &Dialect::Standard)?;
        let mut evaluator = Evaluator::new(&module);
        let value = evaluator.eval_module(ast, &super::super::globals_for_prelude())?;
        Ok(value.to_repr())
    })
}

#[test]
fn strict_policy_is_keyword_only_and_rejects_unknown_values_during_schema_parsing() {
    assert_eq!(eval("glob(['*'], symlinks = 'reject')").unwrap(), "[]");
    assert!(eval("glob(['*'], symlinks = 'follow')")
        .unwrap_err()
        .to_string()
        .contains("symlinks"));
    assert!(eval("glob(['*'], [], 'reject')").is_err());
}

#[test]
fn starlark_glob_uses_a_distinct_strict_memo_entry() {
    use crate::analysis::store::{with_active_store, AnalysisStore};
    let workspace = TempDir::new().unwrap();
    symlink("missing", workspace.path().join("link")).unwrap();
    let (_, result) = with_active_store(
        AnalysisStore::new(workspace.path().to_path_buf(), String::new(), "out".into()),
        || eval("glob(['*'])\nglob(['*'], symlinks = 'reject')"),
    );
    assert!(result.unwrap_err().to_string().contains("symlink"));
}
