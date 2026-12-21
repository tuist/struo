use std::fs;
use std::path::Path;
use std::process::Command;

use super::*;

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

fn write(dir: &Path, path: &str, contents: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn commit(dir: &Path, message: &str) -> String {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "--allow-empty", "-m", message]);
    git(dir, &["rev-parse", "HEAD"])
}

/// A repository whose workspace is `ws/`, with `ws/payments` reviewed and
/// `ws/other/src` excluded as an unrelated target's sources.
fn fixture() -> (tempfile::TempDir, Repository, About, String) {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    write(dir.path(), "outside.txt", "not in the workspace");
    write(dir.path(), "ws/payments/src/lib.rs", "pub fn pay() {}");
    write(dir.path(), "ws/other/src/lib.rs", "pub fn other() {}");
    write(dir.path(), "ws/other/README.md", "other");
    write(dir.path(), "ws/Cargo.lock", "v1");
    let base = commit(dir.path(), "base");
    let repository = Repository::open(&dir.path().join("ws")).unwrap();
    assert_eq!(repository.workspace_prefix(), "ws");
    let about = repository
        .about(
            &base,
            vec![Exclusion {
                path: "other/src".to_string(),
                target: "other".to_string(),
            }],
        )
        .unwrap();
    (dir, repository, about, base)
}

fn freshness_at_head(repository: &Repository, about: &About, revision: &str) -> Freshness {
    let mut check = FreshnessCheck::new(repository, "HEAD").unwrap();
    let mut freshness = check.freshness(about, true).unwrap();
    check.list_changes(&mut freshness, about, revision).unwrap();
    freshness
}

#[test]
fn changes_inside_exclusions_or_outside_the_workspace_keep_a_review_fresh() {
    let (dir, repository, about, base) = fixture();
    write(
        dir.path(),
        "ws/other/src/lib.rs",
        "pub fn other() { changed() }",
    );
    write(dir.path(), "outside.txt", "changed outside the workspace");
    commit(dir.path(), "unrelated");
    assert_eq!(
        freshness_at_head(&repository, &about, &base),
        Freshness::Fresh
    );
}

#[test]
fn a_file_added_beside_an_exclusion_makes_a_review_stale_and_is_listed() {
    let (dir, repository, about, base) = fixture();
    // `other/` is only partly covered; a new file there is not excluded.
    write(dir.path(), "ws/other/build.rs", "fn main() {}");
    commit(dir.path(), "add build script");
    assert_eq!(
        freshness_at_head(&repository, &about, &base),
        Freshness::Stale {
            changed: Some(ChangedPaths {
                paths: vec!["other/build.rs".to_string()],
                more: false,
            }),
        }
    );
}

#[test]
fn replacing_an_excluded_directory_with_a_file_makes_a_review_stale() {
    let (dir, repository, about, base) = fixture();
    fs::remove_dir_all(dir.path().join("ws/other/src")).unwrap();
    write(dir.path(), "ws/other/src", "now a file");
    commit(dir.path(), "replace");
    assert!(matches!(
        freshness_at_head(&repository, &about, &base),
        Freshness::Stale { .. }
    ));
}

#[cfg(unix)]
#[test]
fn a_mode_change_makes_a_review_stale() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, repository, about, base) = fixture();
    let lock = dir.path().join("ws/Cargo.lock");
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o755)).unwrap();
    commit(dir.path(), "chmod");
    assert!(matches!(
        freshness_at_head(&repository, &about, &base),
        Freshness::Stale { .. }
    ));
}

#[test]
fn a_review_stays_fresh_when_its_commit_is_rewritten_away() {
    let (dir, repository, about, _base) = fixture();
    // Squash the history into a new root commit with the same content, as a
    // squash merge does, and record the review against a revision this
    // repository has never seen.
    git(dir.path(), &["checkout", "-q", "--orphan", "squashed"]);
    commit(dir.path(), "squashed");
    git(dir.path(), &["branch", "-q", "-D", "main"]);
    git(dir.path(), &["reflog", "expire", "--expire=now", "--all"]);
    git(dir.path(), &["gc", "-q", "--prune=now"]);
    let missing = "0123456789012345678901234567890123456789";
    assert_eq!(
        freshness_at_head(&repository, &about, missing),
        Freshness::Fresh
    );
    write(
        dir.path(),
        "ws/payments/src/lib.rs",
        "pub fn pay() { changed() }",
    );
    commit(dir.path(), "change payments");
    assert_eq!(
        freshness_at_head(&repository, &about, missing),
        Freshness::Stale { changed: None }
    );
}

#[test]
fn covered_determines_the_exclusions() {
    let (_dir, repository, about, base) = fixture();
    let other = repository
        .about(
            &base,
            vec![Exclusion {
                path: "other".to_string(),
                target: "other".to_string(),
            }],
        )
        .unwrap();
    let none = repository.about(&base, Vec::new()).unwrap();
    assert_ne!(about.covered, other.covered);
    assert_ne!(about.covered, none.covered);
}

#[test]
fn exclusions_normalize_and_reject_unsafe_paths() {
    let exclusion = |path: &str| Exclusion {
        path: path.to_string(),
        target: "t".to_string(),
    };
    assert_eq!(
        normalize_exclusions(vec![exclusion("a/b"), exclusion("a"), exclusion("ab")]).unwrap(),
        vec![exclusion("a"), exclusion("ab")]
    );
    for bad in ["", "/a", "a/", "a/../b", "./a"] {
        assert!(normalize_exclusions(vec![exclusion(bad)]).is_err(), "{bad}");
    }
    assert!(!exclusions_are_normalized(&[
        exclusion("a/b"),
        exclusion("a")
    ]));
}
