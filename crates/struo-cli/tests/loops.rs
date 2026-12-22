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
    let workspace = loop_workspace("", LOOP);
    let home = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    let start = git(dir, &["rev-parse", "HEAD"]);

    let output = struo(
        dir,
        home.path(),
        &["run", "loops/grow", "--input", r#"issue={"number": 7}"#],
    );
    let report: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("no report: {}", String::from_utf8_lossy(&output.stderr)));
    if sandbox_unavailable(&report) {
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

/// A repository whose `check` target passes once `app.txt` has two lines, with
/// `source` as its loops.
fn loop_workspace(lines: &str, source: &str) -> tempfile::TempDir {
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
    fs::write(dir.join("loops/struo.star"), source).unwrap();
    fs::write(dir.join("loops/issue.json"), r#"{"type": "object"}"#).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
    workspace
}

/// Runs `struo run <loop>` for issue 7 and reads its report.
fn run_loop(dir: &Path, home: &Path, id: &str) -> Value {
    let args = ["run", id, "--input", r#"issue={"number": 7}"#];
    let output = struo(dir, home, &args);
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("no report: {}", String::from_utf8_lossy(&output.stderr)))
}

fn sandbox_unavailable(report: &Value) -> bool {
    let unavailable = report["reason"].as_str().is_some_and(|reason| {
        reason.contains("agent sandbox") || reason.contains("sandbox setup failed")
    });
    // Only a sandbox this host cannot enforce skips a test; any other
    // refusal, such as the step proxy failing to listen, is a failure.
    if unavailable {
        assert!(
            std::env::var_os("STRUO_REQUIRE_AGENT_SANDBOX").is_none(),
            "STRUO_REQUIRE_AGENT_SANDBOX is set, but the sandbox is unavailable: {}",
            report["reason"]
        );
        eprintln!("skipping: the agent sandbox is unavailable here");
    }
    unavailable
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
    let workspace = loop_workspace("", ASK);
    let home = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    let run = || run_loop(dir, home.path(), "loops/grow");
    let answer = |text: &str| {
        let input = r#"issue={"number": 7}"#;
        let args = [
            "loop",
            "answer",
            "loops/grow",
            "plan",
            text,
            "--input",
            input,
        ];
        let output = struo(dir, home.path(), &args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };

    let report = run();
    if sandbox_unavailable(&report) {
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

const GROW_FUNCTION: &str = r#"
def grow(inputs):
    feedback = None
    for attempt in range(4):
        edit(
            "write",
            command = ["/bin/sh", "-c", "echo line >> app.txt"],
            feedback = feedback,
        )
        checked = test(["check"])
        if checked.ok:
            # An edit that changes nothing is for the function to judge.
            if edit("format", command = ["true"]).ok:
                fail("an edit that changed nothing is not ok")
            return
        feedback = checked
    fail("no attempt passed")

def touch_rules(inputs):
    edit("cheat", command = ["/bin/sh", "-c", "echo '# x' >> shared.star"])

loop(name = "grow", inputs = {"issue": "issue.json"}, key = "issue.number", base_branch = "main", run = grow)
loop(name = "cheat", inputs = {"issue": "issue.json"}, key = "issue.number", base_branch = "main", run = touch_rules)
"#;

#[test]
fn a_loop_function_edits_until_its_check_passes() {
    let source = format!("load(\"shared.star\", \"unused\")\n{GROW_FUNCTION}");
    let workspace = loop_workspace("", GROW_FUNCTION);
    let home = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    fs::write(dir.join("shared.star"), "unused = 1\n").unwrap();
    fs::write(dir.join("loops/struo.star"), source).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "share"]);

    let report = run_loop(dir, home.path(), "loops/grow");
    if sandbox_unavailable(&report) {
        return;
    }
    assert_eq!(report["status"], "passed", "{report:#}");
    assert_eq!(report["retries"], 1, "{report:#}");
    assert_eq!(
        git(dir, &["show", "struo/loops/grow/7:app.txt"]),
        "line\nline"
    );

    // The files a loop loads are its rules too.
    let report = run_loop(dir, home.path(), "loops/cheat");
    assert_eq!(report["status"], "failed", "{report:#}");
    assert!(
        report["reason"].as_str().unwrap().contains("shared.star"),
        "{report:#}"
    );
}

const CONFIRM: &str = r#"
def announce(text):
    return action(
        "announce",
        effect = effect(
            observe = command(["/bin/sh", "-c", "if [ -f DIR/log ]; then echo '{\"done\": true}'; else echo '{\"done\": false}'; fi"]),
            apply = command(["/bin/sh", "-c", "printf '%s\\n' \"$1\" >> DIR/log", "sh", "{literal:text}"], literals = {"text": text}),
        ),
        without_approval = True,
    )

def confirm(inputs):
    note = "Close {branch} now"
    for attempt in range(3):
        checked = test(["check"])
        answer = ask_person("confirm", question = "Announce it?", sees = [checked])
        if answer.ok:
            announce(note)
            return
        note = answer.note
    fail("nobody agreed")

def ship(inputs):
    if not test(["check"]).ok:
        fail("the check failed")
    decision = wait_for(
        "forge",
        observe = command(["/bin/sh", "-c", "printf '{\"state\": \"%s\", \"revision\": \"%s\"}' \"$(cat DIR/state)\" \"$1\"", "sh", "{revision}"]),
        approval = True,
    )
    if not decision.ok:
        fail("a person said no")
    action(
        "merge",
        effect = effect(
            observe = command(["/bin/sh", "-c", "if [ -f DIR/merged ]; then echo '{\"done\": true}'; else echo '{\"done\": false}'; fi"]),
            apply = command(["touch", "DIR/merged"]),
            merges = True,
        ),
    )

def rush(inputs):
    action(
        "merge",
        effect = effect(observe = command(["false"]), apply = command(["touch", "DIR/rushed"]), merges = True),
    )

loop(name = "confirm", inputs = {"issue": "issue.json"}, key = "issue.number", run = confirm)
loop(name = "ship", inputs = {"issue": "issue.json"}, key = "issue.number", run = ship)
loop(name = "rush", inputs = {"issue": "issue.json"}, key = "issue.number", run = rush)
"#;

#[test]
fn a_loop_function_asks_a_new_question_each_time_it_calls_for_one() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let source = CONFIRM.replace("DIR", outside.path().to_str().unwrap());
    let workspace = loop_workspace("one\ntwo\n", &source);
    let dir = workspace.path();
    let answer = |arguments: &[&str]| {
        let mut args = vec!["loop", "answer", "loops/confirm"];
        args.extend(arguments);
        args.extend(["--input", r#"issue={"number": 7}"#]);
        struo(dir, home.path(), &args)
    };

    let report = run_loop(dir, home.path(), "loops/confirm");
    assert_eq!(report["status"], "waiting", "{report:#}");
    assert_eq!(report["question"]["step"], "confirm", "{report:#}");
    assert_eq!(report["question"]["question"], "Announce it?");
    assert_eq!(report["question"]["sees"]["test"]["ok"], true);

    // Only a clear yes or no counts.
    let vague = answer(&["confirm", "not yet"]);
    assert!(!vague.status.success());
    assert!(String::from_utf8_lossy(&vague.stderr).contains("`yes` or `no`"));
    assert!(answer(&["confirm", "no", "--note", "Keep {branch} open"])
        .status
        .success());

    // The next question does not take the earlier answer, in this process or
    // in another one.
    for _ in 0..2 {
        let report = run_loop(dir, home.path(), "loops/confirm");
        assert_eq!(report["status"], "waiting", "{report:#}");
        assert_eq!(report["question"]["step"], "confirm:2", "{report:#}");
    }
    let stale = answer(&["confirm", "yes"]);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("`confirm:2`"));
    assert!(!outside.path().join("log").exists());

    assert!(answer(&["confirm:2", "yes"]).status.success());
    let report = run_loop(dir, home.path(), "loops/confirm");
    assert_eq!(report["status"], "passed", "{report:#}");
    // The person's words arrive as written, once.
    assert_eq!(
        fs::read_to_string(outside.path().join("log")).unwrap(),
        "Keep {branch} open\n"
    );
}

#[test]
fn a_loop_function_merges_only_after_an_approval_of_the_commit() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let source = CONFIRM.replace("DIR", outside.path().to_str().unwrap());
    let workspace = loop_workspace("one\ntwo\n", &source);
    let dir = workspace.path();
    let state = outside.path().join("state");

    fs::write(&state, "pending").unwrap();
    let report = run_loop(dir, home.path(), "loops/ship");
    assert_eq!(report["status"], "waiting", "{report:#}");
    assert!(!outside.path().join("merged").exists());
    fs::write(&state, "holds").unwrap();
    let report = run_loop(dir, home.path(), "loops/ship");
    assert_eq!(report["status"], "passed", "{report:#}");
    assert!(outside.path().join("merged").exists());

    let report = run_loop(dir, home.path(), "loops/rush");
    assert_eq!(report["status"], "failed", "{report:#}");
    assert!(
        report["reason"].as_str().unwrap().contains("approval"),
        "{report:#}"
    );
    assert!(!outside.path().join("rushed").exists());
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
    loop_workspace(lines, &SHIP.replace("LOG", log.to_str().unwrap()))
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
