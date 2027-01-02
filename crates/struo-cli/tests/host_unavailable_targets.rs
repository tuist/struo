#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

const MODULE: &str = r#"
def _noop(ctx):
    run_action(argv = ["/bin/sh", "-c", "printf built > built"], outputs = ["built"])
    return {}

def _resolves(ctx):
    return {"targets": [{"name": "lib", "kind": "plain"}]}

def _needs_missing_tool(ctx):
    host_which("struo-deliberately-missing-host-tool")
    return []

def _fails_for_another_reason(ctx):
    fail("this resolver is broken")

plain = target_kind(providers = ["plain"], verbs = [verb("build", ["default"])], impl = _noop)
project = target_kind(deps = [dep("deps", ["plain"])], resolver = _resolves)
host_bound = target_kind(verbs = [verb("build", ["default"])], resolver = _needs_missing_tool, impl = _noop)
broken = target_kind(verbs = [verb("build", ["default"])], resolver = _fails_for_another_reason, impl = _noop)
unimplemented = target_kind(verbs = [verb("build", ["default"])], resolver = _needs_missing_tool)
"#;

fn workspace(extra: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("modules")).unwrap();
    std::fs::write(root.path().join("modules/graph.star"), MODULE).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        format!(
            r"load('modules/graph.star', 'host_bound', 'project')

modules(paths = ['modules/*.star'])

project(name = 'available')

host_bound(name = 'platform')
{extra}"
        ),
    )
    .unwrap();
    root
}

fn struo(root: &Path, home: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(root)
        .args(arguments)
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env_remove("TUIST_TOKEN")
        .output()
        .unwrap()
}

fn describe(output: &Output) -> String {
    format!(
        "status {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn a_target_this_host_cannot_load_does_not_block_the_rest_of_the_workspace() {
    let root = workspace("");
    let home = tempfile::tempdir().unwrap();

    let listed = struo(
        root.path(),
        home.path(),
        &["query", "targets", "--format", "json"],
    );
    assert!(listed.status.success(), "{}", describe(&listed));
    let records: Vec<serde_json::Value> = serde_json::from_slice(&listed.stdout).unwrap();
    let codes = |id: &str| {
        records
            .iter()
            .find(|record| record["id"] == id)
            .unwrap_or_else(|| panic!("`{id}` listed: {records:?}"))
            .get("diagnostics")
            .and_then(serde_json::Value::as_array)
            .map_or_default(|diagnostics| {
                diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic["code"].as_str().unwrap().to_string())
                    .collect::<Vec<_>>()
            })
    };
    assert!(codes("lib").is_empty());
    assert_eq!(codes("platform"), ["required_tool_not_found"]);

    let available = struo(root.path(), home.path(), &["query", "target", "lib"]);
    assert!(available.status.success(), "{}", describe(&available));
    let named = struo(root.path(), home.path(), &["query", "target", "platform"]);
    assert!(!named.status.success(), "{}", describe(&named));
    assert!(
        String::from_utf8_lossy(&named.stderr).contains("struo-deliberately-missing-host-tool"),
        "{}",
        describe(&named)
    );

    let validation = struo(
        root.path(),
        home.path(),
        &["query", "validate-workspace", "--format", "json"],
    );
    assert_eq!(
        validation.status.code(),
        Some(1),
        "{}",
        describe(&validation)
    );
    let validation: serde_json::Value = serde_json::from_slice(&validation.stdout).unwrap();
    assert_eq!(validation["valid"], false);
    assert_eq!(
        validation["diagnostics"][0]["code"],
        "required_tool_not_found"
    );
    assert_eq!(validation["diagnostics"][0]["target"], "platform");

    for arguments in [&["build"][..], &["build", "--all"]] {
        let built = struo(root.path(), home.path(), arguments);
        assert!(
            built.status.success(),
            "{arguments:?}: {}",
            describe(&built)
        );
        let stderr = String::from_utf8_lossy(&built.stderr);
        assert!(
            stderr.contains("warning: skipping `platform`"),
            "{arguments:?}: {}",
            describe(&built)
        );
        assert!(
            describe(&built).contains("build lib (plain)"),
            "{arguments:?}: {}",
            describe(&built)
        );
    }

    let explicit = struo(root.path(), home.path(), &["build", "platform"]);
    assert!(!explicit.status.success(), "{}", describe(&explicit));
}

#[test]
fn other_loading_failures_still_block_target_discovery() {
    let root = workspace("load('modules/graph.star', 'broken')\nbroken(name = 'broken')\n");
    let home = tempfile::tempdir().unwrap();

    let listed = struo(root.path(), home.path(), &["query", "targets"]);
    assert!(!listed.status.success(), "{}", describe(&listed));
    assert!(
        String::from_utf8_lossy(&listed.stderr).contains("this resolver is broken"),
        "{}",
        describe(&listed)
    );
}

#[test]
fn a_target_without_an_implementation_cannot_build_past_its_diagnostics() {
    let root =
        workspace("load('modules/graph.star', 'unimplemented')\nunimplemented(name = 'marker')\n");
    let home = tempfile::tempdir().unwrap();

    let built = struo(root.path(), home.path(), &["build", "marker"]);
    assert!(!built.status.success(), "{}", describe(&built));
    assert!(
        String::from_utf8_lossy(&built.stderr).contains("struo-deliberately-missing-host-tool"),
        "{}",
        describe(&built)
    );
    assert!(!root.path().join(".struo/out/marker").exists());
}

#[test]
fn a_workflow_file_that_ci_would_reject_does_not_block_the_rest_of_the_workspace() {
    let root = workspace("");
    let home = tempfile::tempdir().unwrap();
    let workflows = root.path().join(".github/workflows");
    std::fs::create_dir_all(&workflows).unwrap();
    std::fs::write(
        workflows.join("ci.yml"),
        "on: push\njobs: { test: { needs: missing, runs-on: ubuntu-latest } }\n",
    )
    .unwrap();

    let listed = struo(root.path(), home.path(), &["query", "targets"]);
    assert!(listed.status.success(), "{}", describe(&listed));
    let listing = String::from_utf8_lossy(&listed.stdout);
    assert!(listing.contains("  lib (plain)"), "{listing}");
    assert!(
        listing.contains("not loaded: github_workflow_invalid"),
        "{listing}"
    );

    let validated = struo(root.path(), home.path(), &["query", "validate-workspace"]);
    assert!(
        String::from_utf8_lossy(&validated.stdout).contains("needs `missing`"),
        "{}",
        describe(&validated)
    );
}
