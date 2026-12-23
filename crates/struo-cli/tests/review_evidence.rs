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

/// Declares `library` for `package` in the root file, replacing what it
/// declared before.
fn declare(dir: &Path, package: &str, library: &str) {
    let path = dir.join("struo.star");
    let declaration = format!("directory(\"{package}\", ");
    let source = fs::read_to_string(&path).unwrap();
    let added = format!("{declaration}lambda: rust_library({library}))\n");
    let mut lines = source
        .lines()
        .filter(|line| !line.starts_with(&declaration))
        .collect::<Vec<_>>();
    lines.push(&added);
    fs::write(path, lines.join("\n")).unwrap();
}

fn library(dir: &Path, name: &str, deps: &str) {
    fs::create_dir_all(dir.join(name).join("src")).unwrap();
    declare(
        dir,
        name,
        &format!(
            "name = \"{name}\", srcs = [\"src/**/*.rs\"], crate_name = \"{name}\", crate_root = \"src/lib.rs\", edition = \"2021\", deps = [{deps}]"
        ),
    );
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
    fs::write(dir.join("struo.star"), "").unwrap();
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

fn library_at(dir: &Path, package: &str, name: &str, srcs: &str, root: &str) {
    fs::create_dir_all(dir.join(package)).unwrap();
    declare(
        dir,
        package,
        &format!(
            "name = '{name}', srcs = ['{srcs}'], crate_name = '{name}', crate_root = '{root}', edition = '2021'"
        ),
    );
}

fn record_review(dir: &Path, findings: &Path, subject: &str) -> Value {
    struo(
        dir,
        &[
            "evidence",
            "record",
            "--findings",
            findings.to_str().unwrap(),
            "--subject",
            subject,
            "--concluded-by",
            "model:review-bot@1",
        ],
    )
}

#[test]
fn a_review_covers_the_loaded_file_that_declares_its_subject() {
    let workspace = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join("struo.star"), "").unwrap();
    fs::write(dir.join(".gitignore"), ".struo/\n").unwrap();
    for source in ["src/pay/lib.rs", "src/other/lib.rs"] {
        fs::create_dir_all(dir.join(source).parent().unwrap()).unwrap();
        fs::write(dir.join(source), "pub fn f() {}\n").unwrap();
    }
    // `notes` owns everything under `pkgs`, which also holds the file that
    // declares the reviewed target.
    library_at(dir, "pkgs", "notes", "**/*.md", "README.md");
    fs::write(dir.join("pkgs/README.md"), "notes\n").unwrap();
    fs::create_dir_all(dir.join("pkgs/pay")).unwrap();
    let declare_pay = |source: &str| {
        fs::write(
            dir.join("pkgs/pay/targets.star"),
            format!("def pay():\n    rust_library(name = 'pay', srcs = ['../../src/{source}/*.rs'], crate_name = 'pay', crate_root = '../../src/{source}/lib.rs', edition = '2021')\n"),
        )
        .unwrap();
    };
    declare_pay("pay");
    let root = fs::read_to_string(dir.join("struo.star")).unwrap();
    fs::write(
        dir.join("struo.star"),
        format!("load('pkgs/pay/targets.star', 'pay')\n{root}directory('pkgs/pay', pay)\n"),
    )
    .unwrap();
    commit(dir, "init");

    let review = files.path().join("review.json");
    fs::write(&review, "[]").unwrap();
    let recorded = record_review(dir, &review, "pkgs/pay/pay");
    assert!(
        !recorded["about"]["excluded"]
            .as_array()
            .unwrap()
            .iter()
            .any(|exclusion| exclusion["path"] == "pkgs"),
        "the subject's declaration lies under `pkgs`: {}",
        recorded["about"]
    );

    declare_pay("other");
    commit(dir, "retarget pay");
    let groups = stale_groups(dir);
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0]["state"], "stale");
}

#[test]
fn an_imported_record_cannot_claim_a_tree_it_did_not_review() {
    let workspace = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join(".gitignore"), ".struo/\n").unwrap();
    fs::write(dir.join("a.txt"), "reviewed\n").unwrap();
    commit(dir, "reviewed");
    let review = files.path().join("review.json");
    fs::write(&review, "[]").unwrap();
    struo(
        dir,
        &[
            "evidence",
            "record",
            "--findings",
            review.to_str().unwrap(),
            "--concluded-by",
            "model:review-bot@1",
        ],
    );
    fs::write(dir.join("a.txt"), "never reviewed\n").unwrap();
    commit(dir, "unreviewed");

    let export = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(dir)
        .args(["evidence", "export", "--since", "0"])
        .output()
        .unwrap();
    assert!(export.status.success());
    let mut record: Value = serde_json::from_slice(&export.stdout).unwrap();
    let head_tree = Command::new("git")
        .current_dir(dir)
        .args(["rev-parse", "HEAD^{tree}"])
        .output()
        .unwrap();
    // A revision this checkout lacks, with the root claimed to be HEAD's tree.
    // Neither field is part of the content digest.
    record["id"] = Value::from("01a30000-0000-7000-8000-000000000001");
    record["revision"] = Value::from("1".repeat(40));
    record["about"]["root"]["id"] =
        Value::from(String::from_utf8(head_tree.stdout).unwrap().trim());

    let other = tempfile::tempdir().unwrap();
    let forged = files.path().join("forged.jsonl");
    fs::write(&forged, format!("{record}\n")).unwrap();
    git(other.path(), &["clone", "-q", dir.to_str().unwrap(), "."]);
    struo(
        other.path(),
        &[
            "evidence",
            "import",
            forged.to_str().unwrap(),
            "--from",
            "ci",
        ],
    );
    let at = struo(other.path(), &["query", "evidence", "--at", "HEAD"]);
    assert_eq!(at["groups"][0]["state"], "stale", "{at}");
}

#[cfg(unix)]
#[test]
fn a_directory_a_reviewed_target_links_into_stays_covered() {
    let workspace = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join("struo.star"), "").unwrap();
    fs::write(dir.join(".gitignore"), ".struo/\n").unwrap();
    library(dir, "payments", "");
    library(dir, "search", "");
    std::os::unix::fs::symlink("../../search/src", dir.join("payments/src/shared")).unwrap();
    commit(dir, "init");

    let review = files.path().join("review.json");
    fs::write(&review, "[]").unwrap();
    let recorded = record_review(dir, &review, "payments/payments");
    assert_eq!(recorded["about"]["excluded"], serde_json::json!([]));

    fs::write(dir.join("search/src/lib.rs"), "pub fn g() {}\n").unwrap();
    commit(dir, "change linked code");
    let groups = stale_groups(dir);
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0]["state"], "stale");
}
