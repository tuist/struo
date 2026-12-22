//! `struo run <loop>` drives a loop end to end: an edit commits on the run's
//! branch, a `test` step checks it, and a failed `require` sends the run back
//! to the edit with its reasons until the check passes.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

const KINDS: &str = r#"
def _impl(ctx):
    run_action(
        argv = ["/bin/sh", "-c", "test $(wc -l < app.txt) -ge 2 && touch ok"],
        inputs = ["app.txt"],
        outputs = ["ok"],
        identifier = "check",
    )
    return {}

line_check = target_kind(verbs = [verb("test", ["default"])], impl = _impl)
"#;

const LOOP: &str = r#"
loop(
    name = "grow",
    inputs = {"issue": "issue.json"},
    key = "issue.number",
    base_branch = "main",
    max_retries = 2,
    steps = [
        edit("write", command = ["/bin/sh", "-c", "echo line >> app.txt"]),
        test(["check"]),
        require(passed("test"), else_back_to = "write"),
    ],
)
"#;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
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
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap()
}

#[test]
fn a_failed_check_sends_the_run_back_until_the_edit_passes() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join(".gitignore"), ".struo/\n").unwrap();
    fs::write(dir.join("kinds.star"), KINDS).unwrap();
    fs::write(
        dir.join("struo.toml"),
        "[modules]\npaths = [\"kinds.star\"]\n\n[[target]]\nname = \"check\"\nkind = \"line_check\"\n",
    )
    .unwrap();
    fs::write(dir.join("app.txt"), "").unwrap();
    fs::create_dir_all(dir.join("loops")).unwrap();
    fs::write(dir.join("loops/struo.star"), LOOP).unwrap();
    fs::write(dir.join("loops/issue.json"), r#"{"type": "object"}"#).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
    let start = git(dir, &["rev-parse", "HEAD"]);

    let output = struo(
        dir,
        home.path(),
        &["run", "loops/grow", "--input", r#"issue={"number": 7}"#],
    );
    let report: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("no report: {}", String::from_utf8_lossy(&output.stderr)));
    // Only a sandbox this host cannot enforce skips the test; any other
    // refusal, such as the step proxy failing to listen, is a failure.
    if report["reason"].as_str().is_some_and(|reason| {
        reason.contains("agent sandbox") || reason.contains("sandbox setup failed")
    }) {
        assert!(
            std::env::var_os("STRUO_REQUIRE_AGENT_SANDBOX").is_none(),
            "STRUO_REQUIRE_AGENT_SANDBOX is set, but the sandbox is unavailable: {}",
            report["reason"]
        );
        eprintln!(
            "skipping: the agent sandbox is unavailable here: {}",
            report["reason"]
        );
        return;
    }
    assert_eq!(report["status"], "passed", "{report:#}");
    assert!(output.status.success());
    assert_eq!(
        report["retries"], 1,
        "the first edit's single line fails the check once: {report:#}"
    );

    // The run's branch holds both edits on top of the start; the person's
    // checkout and `main` are untouched.
    let branch = "struo/loops/grow/7";
    assert_eq!(
        git(dir, &["show", &format!("{branch}:app.txt")]),
        "line\nline"
    );
    assert_eq!(
        git(dir, &["rev-list", "--count", &format!("{start}..{branch}")]),
        "2"
    );
    assert_eq!(git(dir, &["rev-parse", "main"]), start);
    assert_eq!(fs::read_to_string(dir.join("app.txt")).unwrap(), "");
    let trailer = git(
        dir,
        &[
            "log",
            "-1",
            "--format=%(trailers:key=Struo-Loop-Run,valueonly)",
            branch,
        ],
    );
    assert_eq!(trailer, report["run"].as_str().unwrap());

    // A finished run is reported again, not repeated.
    let again = struo(
        dir,
        home.path(),
        &["run", "loops/grow", "--input", r#"issue={"number": 7}"#],
    );
    let again: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(again["run"], report["run"]);
    assert_eq!(
        git(dir, &["rev-list", "--count", &format!("{start}..{branch}")]),
        "2"
    );

    let runs: Value = serde_json::from_slice(
        &struo(
            dir,
            home.path(),
            &["query", "loop-runs", "--loop", "loops/grow"],
        )
        .stdout,
    )
    .unwrap();
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1);
    assert_eq!(runs["runs"][0]["key"], "7");
}

const ASK: &str = r#"
loop(
    name = "grow",
    inputs = {"issue": "issue.json"},
    key = "issue.number",
    base_branch = "main",
    max_retries = 2,
    steps = [
        edit("write", command = ["/bin/sh", "-c", "echo line >> app.txt"]),
        test(["check"]),
        ask_person("plan", question = "Ship this?", sees = ["test"]),
        require(passed("test"), else_back_to = "write"),
    ],
)
"#;

#[test]
fn an_answer_is_asked_again_once_what_its_step_sees_changes() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join(".gitignore"), ".struo/\n").unwrap();
    fs::write(dir.join("kinds.star"), KINDS).unwrap();
    fs::write(
        dir.join("struo.toml"),
        "[modules]\npaths = [\"kinds.star\"]\n\n[[target]]\nname = \"check\"\nkind = \"line_check\"\n",
    )
    .unwrap();
    fs::write(dir.join("app.txt"), "").unwrap();
    fs::create_dir_all(dir.join("loops")).unwrap();
    fs::write(dir.join("loops/struo.star"), ASK).unwrap();
    fs::write(dir.join("loops/issue.json"), r#"{"type": "object"}"#).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
    let input = r#"issue={"number": 7}"#;
    let run = || -> Value {
        let output = struo(dir, home.path(), &["run", "loops/grow", "--input", input]);
        serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("no report: {}", String::from_utf8_lossy(&output.stderr)))
    };
    let answer = |text: &str| {
        let output = struo(
            dir,
            home.path(),
            &[
                "loop",
                "answer",
                "loops/grow",
                "plan",
                text,
                "--input",
                input,
            ],
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };

    let report = run();
    if report["reason"].as_str().is_some_and(|reason| {
        reason.contains("agent sandbox") || reason.contains("sandbox setup failed")
    }) {
        assert!(
            std::env::var_os("STRUO_REQUIRE_AGENT_SANDBOX").is_none(),
            "STRUO_REQUIRE_AGENT_SANDBOX is set, but the sandbox is unavailable: {}",
            report["reason"]
        );
        eprintln!(
            "skipping: the agent sandbox is unavailable here: {}",
            report["reason"]
        );
        return;
    }
    assert_eq!(report["status"], "waiting", "{report:#}");

    // The person rejects what a failed test shows. The run goes back to
    // `write`, the test passes, and the person sees a different result, so
    // the earlier "no" no longer answers the question.
    answer(r#""no""#);
    let report = run();
    assert_eq!(report["status"], "waiting", "{report:#}");
    assert_eq!(report["retries"], 1, "{report:#}");
    assert!(
        report["reason"].as_str().unwrap().contains("`plan`"),
        "{report:#}"
    );

    answer(r#""yes""#);
    let report = run();
    assert_eq!(report["status"], "passed", "{report:#}");
    assert_eq!(report["retries"], 1, "{report:#}");
}

const SHIP: &str = r#"
loop(
    name = "ship",
    inputs = {"issue": "issue.json"},
    key = "issue.number",
    base_branch = "main",
    steps = [
        test(["check"]),
        require(passed("test")),
        action(
            "announce",
            effect = effect(
                observe = command(["/bin/sh", "-c", "if [ -f LOG ]; then echo '{\"done\": true}'; else echo '{\"done\": false}'; fi"]),
                apply = command(
                    ["/bin/sh", "-c", "printf '%s\\n' \"$TOKEN\" >> LOG"],
                    secrets = {"TOKEN": secret("announce-token", source = secret_from_env("LOOP_TEST_TOKEN"))},
                ),
            ),
            without_approval = True,
        ),
    ],
)
"#;

fn ship_workspace(lines: &str, log: &Path) -> tempfile::TempDir {
    let workspace = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join(".gitignore"), ".struo/\n").unwrap();
    fs::write(dir.join("kinds.star"), KINDS).unwrap();
    fs::write(
        dir.join("struo.toml"),
        "[modules]\npaths = [\"kinds.star\"]\n\n[[target]]\nname = \"check\"\nkind = \"line_check\"\n",
    )
    .unwrap();
    fs::write(dir.join("app.txt"), lines).unwrap();
    fs::create_dir_all(dir.join("loops")).unwrap();
    fs::write(
        dir.join("loops/struo.star"),
        SHIP.replace("LOG", log.to_str().unwrap()),
    )
    .unwrap();
    fs::write(dir.join("loops/issue.json"), r#"{"type": "object"}"#).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
    workspace
}

fn ship(dir: &Path, home: &Path) -> (Output, Value) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .current_dir(dir)
        .args([
            "--format",
            "json",
            "run",
            "loops/ship",
            "--input",
            r#"issue={"number": 9}"#,
        ])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("LOOP_TEST_TOKEN", "s3cr3t-token-value");
    let output = command.output().unwrap();
    let report = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("no report: {}", String::from_utf8_lossy(&output.stderr)));
    (output, report)
}

#[test]
fn an_action_runs_once_after_its_checks_pass_and_its_secret_reads_are_recorded() {
    let home = tempfile::tempdir().unwrap();
    let log = home.path().join("announced.log");
    let workspace = ship_workspace("one\ntwo\n", &log);
    let dir = workspace.path();

    let (output, report) = ship(dir, home.path());
    assert!(output.status.success(), "{report:#}");
    assert_eq!(report["status"], "passed", "{report:#}");
    let steps: Vec<_> = report["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| {
            (
                step["step"].as_str().unwrap(),
                step["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        [
            ("test", "passed"),
            ("require", "passed"),
            ("announce", "done")
        ]
    );
    assert_eq!(fs::read_to_string(&log).unwrap(), "s3cr3t-token-value\n");

    // Running it again reports the finished run; the action does not repeat.
    let (_, again) = ship(dir, home.path());
    assert_eq!(again["run"], report["run"]);
    assert_eq!(fs::read_to_string(&log).unwrap(), "s3cr3t-token-value\n");

    let run = report["run"].as_str().unwrap();
    let audit: Value = serde_json::from_slice(
        &struo(
            dir,
            home.path(),
            &["query", "loop-audit", run, "--step", "announce"],
        )
        .stdout,
    )
    .unwrap();
    let records = audit["records"].as_array().unwrap();
    assert!(!records.is_empty(), "{audit:#}");
    assert!(audit.to_string().contains("announce-token"), "{audit:#}");
    // No secret value reaches the audit or anything the run stores.
    assert!(!audit.to_string().contains("s3cr3t"));
    for entry in walk(&dir.join(".struo")) {
        let bytes = fs::read(&entry).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains("s3cr3t"),
            "{} holds the secret",
            entry.display()
        );
    }
}

#[test]
fn a_failed_check_without_a_send_back_fails_the_run_before_any_action() {
    let home = tempfile::tempdir().unwrap();
    let log = home.path().join("announced.log");
    let workspace = ship_workspace("one\n", &log);
    let (output, report) = ship(workspace.path(), home.path());
    assert!(!output.status.success());
    assert_eq!(report["status"], "failed", "{report:#}");
    assert!(!log.exists(), "the action ran after a failed check");
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            files.extend(walk(&path));
        } else if kind.is_file() {
            files.push(path);
        }
    }
    files
}

#[test]
fn input_on_a_target_that_is_not_a_loop_names_the_mistake() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join("kinds.star"), KINDS).unwrap();
    fs::write(
        dir.join("struo.toml"),
        "[modules]\npaths = [\"kinds.star\"]\n\n[[target]]\nname = \"check\"\nkind = \"line_check\"\n",
    )
    .unwrap();
    fs::write(dir.join("app.txt"), "").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
    let output = struo(dir, home.path(), &["run", "check", "--input", "issue=1"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("`--input` applies only to `loop` targets"),
        "{stderr}"
    );
}
