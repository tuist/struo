#![cfg(unix)]

use std::process::Command;

const MODULE: &str = r#"
def _seed(ctx):
    return {"attrs": {"_default_test_roots": ["ready"]}, "deferred": [defer_graph(key = "ready", after = [], implementation = "discover", promises = {"ready": "catalog"})]}

def discover(ctx):
    return {"targets": [
        {"name": "ready", "kind": "catalog", "attrs": {"_default_test_roots": ["first", "second"]}},
        {"name": "first", "kind": "suite"},
        {"name": "second", "kind": "suite"},
    ]}

def _test(ctx):
    run_action(argv = ["/bin/sh", "-c", "printf ran >> executed"], cacheable = False)
    return {}

suite = target_kind(verbs = [verb("test", ["default"])], impl = _test)
catalog = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)])
project = target_kind(attrs = [attr("_default_test_roots", "list<string>", configurable = False)], resolver = _seed)
"#;

#[test]
fn tiny_workspace_loads_and_replays_with_a_small_memory_budget() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("modules")).unwrap();
    std::fs::write(
        root.path().join("modules/graph.star"),
        "noop = target_kind(verbs = [verb('build', ['default'])], impl = lambda ctx: {})\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"load("modules/graph.star", "noop")

modules(
    paths = ["modules/*.star"],
)

noop(
    name = "small",
)
"#,
    )
    .unwrap();
    for arguments in [
        vec!["build", "small"],
        vec!["query", "targets"],
        vec!["build", "small"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args(["--memory-limit", "512MiB"])
            .args(arguments)
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn schedule_admission_rejects_before_batches_and_a_fitting_single_worker_runs() {
    // Enough for discovery and for one worker to load the workspace, but too
    // little for two workers to load it side by side.
    let memory_limit = "700MiB";
    for workers in ["2", "1"] {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("modules")).unwrap();
        std::fs::write(root.path().join("modules/graph.star"), MODULE).unwrap();
        std::fs::write(root.path().join("struo.star"),
            "load('modules/graph.star', 'project')\nmodules(paths = ['modules/*.star'])\nproject(name = 'app')\n").unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args([
                "--format",
                "json",
                "--memory-limit",
                memory_limit,
                "--cpu-limit",
                "2",
                "test",
                "--jobs",
                workers,
            ])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if workers == "2" {
            assert!(!output.status.success(), "{stdout}\n{stderr}");
            assert!(
                stderr.contains("cannot fit beside retained loading/discovery state"),
                "{stdout}\n{stderr}"
            );
            assert!(!stdout.contains("\"schedule\""), "{stdout}");
            assert!(!root.path().join("executed").exists());
        } else {
            assert!(output.status.success(), "{stdout}\n{stderr}");
            let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
            assert_eq!(report["schedule"]["workers"], 1);
            assert_eq!(
                std::fs::read_to_string(root.path().join("executed")).unwrap(),
                "ranran"
            );
        }
    }
}
