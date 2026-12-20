//! Review findings record what they covered, and `query evidence --at` and
//! `--stale` report whether that coverage still holds.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn commit(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

fn struo(dir: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(dir)
        .args(["--format", "json"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "struo {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn library(dir: &Path, name: &str, deps: &str) {
    fs::create_dir_all(dir.join(name).join("src")).unwrap();
    fs::write(
        dir.join(name).join("struo.star"),
        format!(
            "rust_library(name = \"{name}\", srcs = [\"src/**/*.rs\"], crate_name = \"{name}\", crate_root = \"src/lib.rs\", edition = \"2021\", deps = [{deps}])\n"
        ),
    )
    .unwrap();
    fs::write(dir.join(name).join("src/lib.rs"), "pub fn f() {}\n").unwrap();
}

fn stale_groups(dir: &Path) -> Vec<Value> {
    struo(dir, &["query", "evidence", "--stale"])["groups"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn a_target_review_goes_stale_only_when_code_it_reaches_changes() {
    let workspace = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join("struo.toml"), "").unwrap();
    fs::write(dir.join(".gitignore"), ".struo/\n").unwrap();
    fs::write(dir.join("Cargo.lock"), "v1\n").unwrap();
    library(dir, "ledger", "");
    library(dir, "payments", "\"ledger/ledger\"");
    library(dir, "search", "");
    commit(dir, "init");

    let review = files.path().join("review.json");
    fs::write(
        &review,
        r#"[{"severity":"warning","message":"pay() ignores ledger failures"}]"#,
    )
    .unwrap();
    let review = review.to_str().unwrap();
    let recorded = struo(
        dir,
        &[
            "evidence",
            "record",
            "--findings",
            review,
            "--subject",
            "payments/payments",
            "--concluded-by",
            "model:review-bot@1",
        ],
    );
    // `search` is unrelated; `ledger` is a dependency and stays covered.
    assert_eq!(
        recorded["about"]["excluded"],
        serde_json::json!([{"path": "search/src", "target": "search/search"}])
    );
    assert_eq!(recorded["status"], "open");

    fs::write(dir.join("search/src/lib.rs"), "pub fn g() {}\n").unwrap();
    commit(dir, "unrelated");
    assert!(stale_groups(dir).is_empty());

    fs::write(dir.join("ledger/src/lib.rs"), "pub fn g() {}\n").unwrap();
    commit(dir, "dependency");
    let groups = stale_groups(dir);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["state"], "stale");
    assert_eq!(
        groups[0]["changed"]["paths"],
        serde_json::json!(["ledger/src/lib.rs"])
    );

    // A newer clear review by the same reviewer, at a newer version, replaces
    // the stale one in its group.
    let clear = files.path().join("clear.json");
    fs::write(&clear, "[]").unwrap();
    struo(
        dir,
        &[
            "evidence",
            "record",
            "--findings",
            clear.to_str().unwrap(),
            "--subject",
            "payments/payments",
            "--concluded-by",
            "model:review-bot@2",
        ],
    );
    assert!(stale_groups(dir).is_empty());
    let at = struo(dir, &["query", "evidence", "--at", "HEAD"]);
    assert_eq!(at["groups_total"], 1);
    assert_eq!(at["groups"][0]["state"], "fresh");
    assert_eq!(at["groups"][0]["representative"]["status"], "clear");

    // Action evidence is unchanged by default.
    assert_eq!(struo(dir, &["query", "evidence"]), serde_json::json!([]));
}
