use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use crate::{Action, CacheState, RunOpts, Runner, WorkspacePath};
use struo_cas::Cas;

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn repository(root: &Path) -> String {
    git(root, &["init", "--quiet"]);
    git(root, &["config", "user.name", "Fixture"]);
    git(root, &["config", "user.email", "fixture@example.test"]);
    std::fs::write(root.join("data"), b"raw\0content\r\n").unwrap();
    std::fs::write(root.join(".gitattributes"), "data export-ignore\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "--quiet", "-m", "fixture"]);
    git(root, &["rev-parse", "HEAD"])
}

fn action(root: &Path, revision: &str) -> Action {
    Action::GitAcquire {
        url: reqwest::Url::from_file_path(root).unwrap().to_string(),
        revision: revision.to_string(),
        destination: WorkspacePath::try_from("out/source").unwrap(),
        submodules: "reject".to_string(),
        omit_absolute_links: false,
        cache_only: false,
        input_digest: None,
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn git_reference_observation_retains_authority_across_ref_changes_and_eviction() {
    let origin = tempfile::tempdir().unwrap();
    let revision = repository(origin.path());
    git(origin.path(), &["tag", "-a", "v1.0.0", "-m", "annotated"]);
    let workspace = tempfile::tempdir().unwrap();
    let replacement = tempfile::tempdir().unwrap();
    repository(replacement.path());
    git(replacement.path(), &["tag", "wrong-origin"]);
    git(workspace.path(), &["init", "--quiet"]);
    git(
        workspace.path(),
        &[
            "config",
            &format!(
                "url.{}.insteadOf",
                reqwest::Url::from_file_path(replacement.path()).unwrap()
            ),
            reqwest::Url::from_file_path(origin.path())
                .unwrap()
                .as_ref(),
        ],
    );
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let mut action = Action::FetchResponse {
        url: format!(
            "git+{}",
            reqwest::Url::from_file_path(origin.path()).unwrap()
        ),
        git_revision: None,
        git_object_prefix: false,
        destination: "refs".try_into().unwrap(),
        trust_identity: "local-test-source".into(),
        refresh_identity: "first".into(),
        max_bytes: 8192,
        request_headers: BTreeMap::default(),
        response_headers: Vec::new(),
        allow_not_found: false,
        capture_errors: false,
        follow_redirects: false,
        cache_only: false,
        integrity: None,
        record_sha256: false,
        authorization_env: None,
        input_digest: None,
        resources: crate::ResourceRequest::network(0),
    };
    assert_eq!(runner.run(&action).await.unwrap().cache, CacheState::Miss);
    let body = std::fs::read_to_string(workspace.path().join("refs/body")).unwrap();
    assert!(body.contains(&format!("{revision}\tHEAD\n")), "{body}");
    assert!(
        body.contains(&format!("{revision}\trefs/tags/v1.0.0^{{}}\n")),
        "{body}"
    );
    assert!(body.starts_with("ref: refs/heads/"), "{body}");
    let mut invalid = action.clone();
    if let Action::FetchResponse {
        authorization_env, ..
    } = &mut invalid
    {
        *authorization_env = Some("FORBIDDEN".into());
    }
    std::fs::remove_dir_all(workspace.path().join("refs")).unwrap();
    let error = runner
        .run(&invalid)
        .await
        .expect_err("invalid Git policy must fail even with retained authority");
    assert!(error.to_string().contains("authorization_env"), "{error}");
    assert!(!workspace.path().join("refs").exists());
    git(origin.path(), &["tag", "v2.0.0"]);
    if let Action::FetchResponse { cache_only, .. } = &mut action {
        *cache_only = true;
    }
    assert_eq!(runner.run(&action).await.unwrap().cache, CacheState::Hit);
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("refs/body")).unwrap(),
        body
    );
    std::fs::remove_dir_all(storage.path().join("cas")).unwrap();
    if let Action::FetchResponse { cache_only, .. } = &mut action {
        *cache_only = false;
    }
    let error = runner.run(&action).await.unwrap_err();
    assert!(error.to_string().contains("refresh_identity"), "{error}");
    if let Action::FetchResponse {
        refresh_identity, ..
    } = &mut action
    {
        *refresh_identity = "second".into();
    }
    assert_eq!(runner.run(&action).await.unwrap().cache, CacheState::Miss);
    let refreshed = std::fs::read_to_string(workspace.path().join("refs/body")).unwrap();
    assert!(
        refreshed.contains(&format!("{revision}\trefs/tags/v2.0.0\n")),
        "{refreshed}"
    );
    origin.close().unwrap();
    std::fs::remove_dir_all(workspace.path().join("refs")).unwrap();
    if let Action::FetchResponse { cache_only, .. } = &mut action {
        *cache_only = true;
    }
    assert_eq!(runner.run(&action).await.unwrap().cache, CacheState::Hit);
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("refs/body")).unwrap(),
        refreshed
    );
}

#[tokio::test]
async fn git_acquire_raw_tree_restores_without_the_origin() {
    let origin = tempfile::tempdir().unwrap();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let page = origin.path().join("What is Dip?.xcplaygroundpage");
        std::fs::create_dir(&page).unwrap();
        std::fs::write(page.join("Contents.swift"), "literal").unwrap();
        std::fs::write(origin.path().join("What is DipX.xcplaygroundpage"), "other").unwrap();
    }
    let revision = repository(origin.path());
    std::fs::write(origin.path().join("data"), "later revision").unwrap();
    git(origin.path(), &["add", "data"]);
    git(origin.path(), &["commit", "--quiet", "-m", "move ref"]);
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let action = action(origin.path(), &revision);
    let first = runner.run(&action).await.unwrap();
    assert_eq!(first.cache, CacheState::Miss);
    assert_eq!(
        std::fs::read(workspace.path().join("out/source/data")).unwrap(),
        b"raw\0content\r\n"
    );
    assert!(!workspace.path().join("out/source/.git").exists());
    std::fs::remove_dir_all(workspace.path().join("out/source")).unwrap();
    origin.close().unwrap();
    assert_eq!(runner.run(&action).await.unwrap().cache, CacheState::Hit);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    assert_eq!(
        std::fs::read(
            workspace
                .path()
                .join("out/source/What is Dip?.xcplaygroundpage/Contents.swift")
        )
        .unwrap(),
        b"literal"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("out/source/data")).unwrap(),
        b"raw\0content\r\n"
    );
}

#[tokio::test]
async fn cache_only_source_acquisition_replays_but_never_reads_an_uncached_origin() {
    let origin = tempfile::tempdir().unwrap();
    let revision = repository(origin.path());
    let ordinary = action(origin.path(), &revision);
    let mut encoded = serde_json::to_value(&ordinary).unwrap();
    encoded
        .as_object_mut()
        .unwrap()
        .insert("cache_only".into(), true.into());
    let restricted: Action = serde_json::from_value(encoded).unwrap();
    assert_eq!(ordinary.digest(), restricted.digest());
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let error = runner
        .run(&restricted)
        .await
        .expect_err("cache-only miss must not acquire the existing origin");
    assert!(error.to_string().contains("cache_only"), "{error}");
    assert!(!workspace.path().join("out/source").exists());
    runner.run(&ordinary).await.unwrap();
    std::fs::remove_dir_all(origin.path()).unwrap();
    std::fs::remove_dir_all(workspace.path().join("out/source")).unwrap();
    assert_eq!(
        runner.run(&restricted).await.unwrap().cache,
        CacheState::Hit
    );
    assert_eq!(
        std::fs::read(workspace.path().join("out/source/data")).unwrap(),
        b"raw\0content\r\n"
    );
    std::fs::remove_dir_all(storage.path().join("cas")).unwrap();
    assert!(runner
        .run(&restricted)
        .await
        .unwrap_err()
        .to_string()
        .contains("cache_only"));
}

#[tokio::test]
async fn git_acquire_rejects_gitlinks_without_destroying_existing_output() {
    let origin = tempfile::tempdir().unwrap();
    let revision = repository(origin.path());
    git(
        origin.path(),
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{revision},nested"),
        ],
    );
    git(origin.path(), &["commit", "--quiet", "-m", "gitlink"]);
    let revision = git(origin.path(), &["rev-parse", "HEAD"]);
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join("out/source")).unwrap();
    std::fs::write(workspace.path().join("out/source/previous"), "retained").unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let error = runner
        .run(&action(origin.path(), &revision))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("submodule"), "{error}");
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("out/source/previous")).unwrap(),
        "retained"
    );
}

#[test]
fn git_acquire_is_repository_keyed_and_requires_a_commit_pin() {
    let origin = tempfile::tempdir().unwrap();
    let revision = repository(origin.path());
    let base = action(origin.path(), &revision);
    let mut other = base.clone();
    if let Action::GitAcquire { url, .. } = &mut other {
        *url = "https://example.test/other.git".to_string();
    }
    assert_ne!(base.digest(), other.digest());
    for url in [
        "ssh://example.test/source",
        "https://user:secret@example.test/source",
        "ext::command",
        "https://example.test/source?secret=token",
    ] {
        assert!(super::validate_request(url, &revision, "reject").is_err());
    }
    assert!(super::validate_request("https://example.test/source", "HEAD", "reject").is_err());
    assert!(super::validate_request("https://example.test/source", &revision, "recursive").is_ok());
}

#[path = "export_tests.rs"]
mod exports;

#[cfg(unix)]
#[path = "restoration_tests.rs"]
mod restoration;

#[cfg(unix)]
#[path = "local_source_tests.rs"]
mod local_sources;

#[cfg(unix)]
#[path = "fallback_tests.rs"]
mod fallbacks;

#[cfg(unix)]
#[path = "url_tests.rs"]
mod urls;

#[path = "submodule_tests.rs"]
mod submodules;

#[path = "revision_tests.rs"]
mod revisions;
