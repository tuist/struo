//! `struo query workflows` lists triggers and loops from the root manifest
//! and the files it loads, and nothing else in the repository.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{json, Value};

const ROOT: &str = r#"
trigger(
    id = "verify-main",
    on = {"event": "vcs.ref_changed", "refs": ["refs/heads/main"]},
    invoke = [{"target": "app/tests", "verb": "test", "configuration": {"os": "linux", "arch": "x86_64", "tokens": []}}],
)

trigger(
    id = "verify-changes",
    on = {"event": "vcs.change_proposed", "refs": ["refs/heads/main"]},
    invoke = [{"affected": True, "verb": "test", "configuration": {"os": "linux", "arch": "x86_64", "tokens": []}}],
)

workspace(projects = ["app"])

load("workflows/loops.star", "loops")
directory("workflows", loops)
"#;

const LOOPS: &str = r#"
load("./lib/release.star", "release")

def loops():
    glob(["schemas/*.json"], allow_empty = False)
    loop(
        name = "release",
        inputs = {"version": "schemas/version.json"},
        key = "version",
        run = release,
    )
"#;

fn write(root: &Path, path: &str, contents: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn struo(dir: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(dir)
        .args(["--format", "json"])
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap()
}

fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn ids(value: &Value) -> Vec<&str> {
    value["workflows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|workflow| workflow["id"].as_str().unwrap())
        .collect()
}

/// A repository whose `app/` project is broken, so a command that loads
/// more than the workflow definitions fails.
fn repository(root: &Path) -> String {
    write(root, ".gitignore", ".struo/\n");
    write(root, "struo.star", ROOT);
    write(root, "app/Cargo.toml", "not a manifest");
    write(root, "workflows/loops.star", LOOPS);
    write(
        root,
        "workflows/lib/release.star",
        "def release(inputs):\n    return\n",
    );
    write(
        root,
        "workflows/schemas/version.json",
        r#"{"type": "string"}"#,
    );
    git(root, &["init", "-qb", "main"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "initial"]);
    git(root, &["rev-parse", "HEAD"])
}

#[test]
fn definitions_come_from_the_fixed_places_at_the_chosen_commit() {
    let (temp, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = temp.path().join("repository");
    let approved = repository(&root);

    let output = struo(&root, home.path(), &["query", "workflows"]);
    let listed = json_of(&output);
    assert!(output.status.success(), "{listed:#}");
    assert_eq!(
        ids(&listed),
        ["verify-main", "verify-changes", "workflows/release"]
    );
    assert_eq!(
        listed["workflows"][2],
        json!({
            "id": "workflows/release",
            "source": "loop",
            "path": "struo.star",
            "on": [],
            "inputs": {"version": {"type": "string"}},
            "run": ["struo", "run", "workflows/release"],
        })
    );

    // A change that removes a trigger and the loop does not change what the
    // approved commit offers, even in a repository without a checkout.
    write(&root, "struo.star", "");
    fs::remove_dir_all(root.join("workflows")).unwrap();
    git(&root, &["commit", "-qam", "remove the rules"]);
    let proposed = git(&root, &["rev-parse", "HEAD"]);
    let bare = temp.path().join("bare");
    git(
        temp.path(),
        &["clone", "-q", "--bare", "repository", "bare"],
    );
    let event = temp.path().join("event.json");
    fs::write(
        &event,
        json!({"event": "vcs.change_proposed", "ref": "refs/heads/main", "revision": proposed})
            .to_string(),
    )
    .unwrap();
    let event = event.to_str().unwrap();
    let plan = |at: &str| {
        let output = struo(
            &bare,
            home.path(),
            &["query", "workflows", "--at", at, "--event", event],
        );
        let value = json_of(&output);
        assert!(output.status.success(), "{value:#}");
        assert_eq!(value["definition_revision"], at);
        value
    };
    assert!(ids(&plan(&proposed)).is_empty());
    let planned = plan(&approved);
    let started = planned["workflows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|workflow| (workflow["id"].as_str().unwrap(), &workflow["started"]))
        .collect::<Vec<_>>();
    assert_eq!(
        started,
        [
            ("verify-main", &json!(false)),
            ("verify-changes", &json!(true)),
            ("workflows/release", &json!(false)),
        ]
    );
    assert_eq!(
        planned["workflows"][0]["reason"],
        "starts on vcs.ref_changed, not vcs.change_proposed"
    );

    let output = struo(
        &bare,
        home.path(),
        &["query", "workflows", "--event", event],
    );
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("needs `--at <commit>`"),
        "{output:?}"
    );
}

#[test]
fn an_invalid_loop_is_reported_and_a_parse_error_names_its_file() {
    let (temp, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = temp.path();
    repository(root);
    write(
        root,
        "workflows/loops.star",
        &format!(
            "{LOOPS}    loop(name = \"escape\", inputs = {{\"secret\": \"../../secret.json\"}}, run = release)\n"
        ),
    );
    let output = struo(root, home.path(), &["query", "workflows"]);
    let value = json_of(&output);
    assert!(!output.status.success());
    assert_eq!(
        ids(&value),
        ["verify-main", "verify-changes", "workflows/release"]
    );
    assert_eq!(value["diagnostics"][0]["path"], "struo.star");
    assert_eq!(value["diagnostics"][0]["target"], "workflows/escape");

    write(root, "workflows/loops.star", "loop(");
    let output = struo(root, home.path(), &["query", "workflows"]);
    let value = json_of(&output);
    assert!(!output.status.success());
    assert_eq!(ids(&value), Vec::<&str>::new());
    assert_eq!(value["diagnostics"].as_array().unwrap().len(), 1);
    let message = value["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("parse error in workflows/loops.star"),
        "{message}"
    );
}

#[test]
fn a_named_loop_runs_without_loading_other_packages() {
    let (temp, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = temp.path();
    repository(root);
    let output = struo(
        root,
        home.path(),
        &["run", "workflows/release", "--input", "version=1.2.0-rc"],
    );
    assert_eq!(json_of(&output)["status"], "passed", "{output:?}");
}
