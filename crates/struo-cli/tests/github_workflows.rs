//! `struo run` on GitHub Actions workflows, up to the point where a job needs a
//! virtual machine.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

fn run(root: &Path, target: &str, event: Option<&str>) -> (bool, String) {
    let home = root.join("home");
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .arg("-C")
        .arg(root)
        .args(["run", target])
        .env("HOME", &home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env_remove("TUIST_TOKEN");
    if let Some(event) = event {
        std::fs::write(root.join("event.json"), event).unwrap();
        command.arg("--event").arg(root.join("event.json"));
    }
    let output = command.output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    (output.status.success(), text.into_owned())
}

#[test]
fn a_workflow_passes_only_when_its_jobs_did() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let workflows = root.join(".github/workflows");
    std::fs::create_dir_all(&workflows).unwrap();
    for (name, contents) in [
        ("broken.yml", "on: push\njobs: {\n"),
        ("mac.yml", "on: push\njobs: { app: { runs-on: macos-15, steps: [{ run: x }] } }\n"),
        ("manual.yml", "on: workflow_dispatch\njobs: { app: { runs-on: ubuntu-latest, steps: [{ run: x }] } }\n"),
        ("off.yml", "on: push\njobs: { app: { if: false, runs-on: ubuntu-latest, steps: [{ run: x }] } }\n"),
    ] {
        std::fs::write(workflows.join(name), contents).unwrap();
    }
    let push = r#"{"event": "vcs.ref_changed", "ref": "refs/heads/main",
        "revision": "0123456789012345678901234567890123456789",
        "repository": {"owner": "octo", "name": "app"}}"#;

    for (target, event, expected) in [
        (
            "mac.yml",
            None,
            "mac.yml.app runs for an event, and none was given",
        ),
        ("mac.yml", Some("{}"), "`event` must be one of"),
        (
            "mac.yml",
            Some(push),
            "Struo cannot run this job: it needs the machine `macos-15`",
        ),
        ("mac.yml.app", Some(push), "Struo cannot run this job"),
        (
            "manual.yml",
            Some(push),
            "does not run for this event: it starts on workflow_dispatch",
        ),
        ("broken.yml", Some(push), "is not valid YAML"),
        ("github_actions", Some(push), "mac.yml.app: unsupported"),
    ] {
        let (passed, output) = run(root, target, event);
        assert!(!passed && output.contains(expected), "{target}: {output}");
    }

    // Skipped jobs do not fail a workflow.
    let (passed, output) = run(root, "off.yml", Some(push));
    assert!(passed, "{output}");
}
