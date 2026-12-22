use super::*;

fn add_link(root: &Path, path: &str, url: &str, revision: &str) -> String {
    std::fs::write(
        root.join(".gitmodules"),
        format!("[submodule \"dependency\"]\npath = {path}\nurl = {url}\nbranch = ignored\n"),
    )
    .unwrap();
    git(root, &["add", ".gitmodules"]);
    git(
        root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{revision},{path}"),
        ],
    );
    git(root, &["commit", "--quiet", "-m", "pin submodule"]);
    git(root, &["rev-parse", "HEAD"])
}

#[tokio::test]
async fn recursive_sources_follow_each_parent_remote_and_exact_gitlinks_then_replay_offline() {
    let origins = tempfile::tempdir().unwrap();
    let parent = origins.path().join("parent");
    let child = origins.path().join("nested/child");
    let leaf = origins.path().join("nested/leaf");
    for root in [&parent, &child, &leaf] {
        std::fs::create_dir_all(root).unwrap();
        repository(root);
    }
    std::fs::write(leaf.join("data"), "pinned leaf").unwrap();
    git(&leaf, &["add", "data"]);
    git(&leaf, &["commit", "--quiet", "-m", "leaf content"]);
    let leaf_pin = git(&leaf, &["rev-parse", "HEAD"]);
    let child_pin = add_link(&child, "deep/leaf", "../leaf", &leaf_pin);
    let parent_pin = add_link(&parent, "vendor/child", "../nested/child", &child_pin);
    for root in [&child, &leaf] {
        std::fs::write(root.join("data"), "moving branch must not be used").unwrap();
        git(root, &["add", "data"]);
        git(root, &["commit", "--quiet", "-m", "advance HEAD"]);
    }
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let mut requested = action(&parent, &parent_pin);
    if let Action::GitAcquire { submodules, .. } = &mut requested {
        *submodules = "recursive".into();
    }
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    assert_eq!(
        runner.run(&requested).await.unwrap().cache,
        CacheState::Miss
    );
    assert_eq!(
        std::fs::read_to_string(
            workspace
                .path()
                .join("out/source/vendor/child/deep/leaf/data")
        )
        .unwrap(),
        "pinned leaf"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("out/source/vendor/child/data")).unwrap(),
        b"raw\0content\r\n"
    );
    assert!(!workspace
        .path()
        .join("out/source/vendor/child/.git")
        .exists());
    origins.close().unwrap();
    let restored = tempfile::tempdir().unwrap();
    if let Action::GitAcquire { cache_only, .. } = &mut requested {
        *cache_only = true;
    }
    let runner = Runner::new(
        Cas::open(storage.path()),
        restored.path(),
        RunOpts::default(),
    );
    assert_eq!(runner.run(&requested).await.unwrap().cache, CacheState::Hit);
    assert_eq!(
        std::fs::read_to_string(
            restored
                .path()
                .join("out/source/vendor/child/deep/leaf/data")
        )
        .unwrap(),
        "pinned leaf"
    );
}

#[tokio::test]
async fn recursive_sources_reject_unmapped_and_unsafe_gitlinks_without_replacing_output() {
    for url in [
        None,
        Some("ext::forbidden"),
        Some("https://user:secret@example.test/source"),
    ] {
        let origin = tempfile::tempdir().unwrap();
        let pin = repository(origin.path());
        let revision = add_link(origin.path(), "nested", url.unwrap_or("../unused"), &pin);
        let revision = if url.is_none() {
            git(origin.path(), &["rm", ".gitmodules"]);
            git(
                origin.path(),
                &["commit", "--quiet", "-m", "remove mapping"],
            );
            git(origin.path(), &["rev-parse", "HEAD"])
        } else {
            revision
        };
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(workspace.path().join("out/source")).unwrap();
        std::fs::write(workspace.path().join("out/source/previous"), "retained").unwrap();
        let storage = tempfile::tempdir().unwrap();
        let mut requested = action(origin.path(), &revision);
        if let Action::GitAcquire { submodules, .. } = &mut requested {
            *submodules = "recursive".into();
        }
        let runner = Runner::new(
            Cas::open(storage.path()),
            workspace.path(),
            RunOpts::default(),
        );
        assert!(runner.run(&requested).await.is_err());
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("out/source/previous")).unwrap(),
            "retained"
        );
    }
}

#[tokio::test]
#[cfg(unix)]
async fn recursive_cache_replay_preserves_a_child_origin_inside_the_new_destination() {
    for alias in [0, 1, 2] {
        let parent = tempfile::tempdir().unwrap();
        repository(parent.path());
        let other = tempfile::tempdir().unwrap();
        let origin = other.path().join("out/source/origin");
        std::fs::create_dir_all(&origin).unwrap();
        let child_pin = repository(&origin);
        std::fs::write(origin.join("sentinel"), "do not delete").unwrap();
        let alias_path = other.path().join("alias");
        let declared = if alias == 0 {
            origin.clone()
        } else {
            std::os::unix::fs::symlink(&origin, &alias_path).unwrap();
            alias_path.clone()
        };
        let revision = add_link(
            parent.path(),
            "vendor/child",
            reqwest::Url::from_file_path(&declared).unwrap().as_str(),
            &child_pin,
        );
        let first = tempfile::tempdir().unwrap();
        let storage = tempfile::tempdir().unwrap();
        let mut requested = action(parent.path(), &revision);
        if let Action::GitAcquire { submodules, .. } = &mut requested {
            *submodules = "recursive".into();
        }
        let runner = Runner::new(Cas::open(storage.path()), first.path(), RunOpts::default());
        let result = runner.run(&requested).await.unwrap().result;
        if alias != 0 {
            std::fs::remove_file(&alias_path).unwrap();
            if alias == 2 {
                std::os::unix::fs::symlink(parent.path(), &alias_path).unwrap();
            }
        }
        if let Action::GitAcquire { cache_only, .. } = &mut requested {
            *cache_only = true;
        }
        let runner = Runner::new(Cas::open(storage.path()), other.path(), RunOpts::default());
        assert!(runner.run(&requested).await.is_err());
        assert_eq!(
            std::fs::read_to_string(origin.join("sentinel")).unwrap(),
            "do not delete"
        );
        let cache = struo_cas::CacheProvider::open_local(storage.path());
        assert!(crate::materialize_outputs(&result, other.path(), &cache)
            .await
            .is_err());
        assert_eq!(
            std::fs::read_to_string(origin.join("sentinel")).unwrap(),
            "do not delete"
        );
    }
}

#[tokio::test]
async fn malformed_recursive_snapshot_cannot_select_destructive_legacy_restoration() {
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let destination = workspace.path().join("out/source");
    std::fs::create_dir_all(&destination).unwrap();
    std::fs::write(destination.join("sentinel"), b"preserve").unwrap();
    let cache = struo_cas::CacheProvider::open_local(storage.path());
    let mut blob = super::super::snapshot::header(&["https://example.test/source".into()]).unwrap();
    blob.extend_from_slice(b"struo.directory.v2\0\x01");
    let mut result = crate::execute::empty_file_action_result();
    result
        .outputs
        .insert("out/source".into(), cache.put_blob(&blob).await.unwrap());
    assert!(
        crate::materialize_outputs(&result, workspace.path(), &cache)
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read(destination.join("sentinel")).unwrap(),
        b"preserve"
    );
}

#[test]
fn remote_submodules_cannot_authorize_local_repository_reads() {
    assert!(super::super::submodules::resolve_url(
        "https://example.test/parent",
        "file:///private/source"
    )
    .is_err());
    assert_eq!(
        super::super::submodules::resolve_url("https://example.test/parent", "../child").unwrap(),
        "https://example.test/child"
    );
}

#[tokio::test]
async fn recursive_snapshot_replays_many_origins_with_a_bounded_streaming_grant() {
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let cache = struo_cas::CacheProvider::open_local(storage.path());
    let origins = vec![format!("https://example.test/{}", "x".repeat(1000)); 1100];
    let mut blob = super::super::snapshot::header(&origins).unwrap();
    blob.extend_from_slice(crate::directory_blob::ATOMIC_DIRECTORY_BLOB_MAGIC);
    let mut result = crate::execute::empty_file_action_result();
    result
        .outputs
        .insert("out/source".into(), cache.put_blob(&blob).await.unwrap());
    let pool = std::sync::Arc::new(crate::ResourcePool::new(crate::ResourceLimits::new(
        1,
        16 * 1024 * 1024,
    )));
    let permit = pool
        .acquire(crate::ResourceRequest::new(1, 16 * 1024 * 1024))
        .await;
    crate::with_resource_permit(
        permit,
        crate::materialize_outputs(&result, workspace.path(), &cache),
    )
    .await
    .unwrap();
    assert!(workspace.path().join("out/source").is_dir());
}

#[tokio::test]
async fn recursive_replay_bounds_provenance_before_reading_under_an_inherited_grant() {
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let cache = struo_cas::CacheProvider::open_local(storage.path());
    let origin = format!("https://example.test/{}", "x".repeat(128 * 1024));
    let mut blob = super::super::snapshot::header(&[origin]).unwrap();
    *blob.last_mut().unwrap() = 255;
    blob.extend_from_slice(crate::directory_blob::ATOMIC_DIRECTORY_BLOB_MAGIC);
    blob.push(0);
    let mut result = crate::execute::empty_file_action_result();
    result
        .outputs
        .insert("out/source".into(), cache.put_blob(&blob).await.unwrap());
    let pool = std::sync::Arc::new(crate::ResourcePool::new(crate::ResourceLimits::new(
        1,
        1024 * 1024,
    )));
    let permit = pool
        .acquire(crate::ResourceRequest::new(1, 1024 * 1024))
        .await;
    let error = crate::with_resource_permit(
        permit,
        crate::materialize_outputs(&result, workspace.path(), &cache),
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("provenance exceeds limits"),
        "{error}"
    );
    assert!(!workspace.path().join("out/source").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn absolute_links_of_a_submodule_are_left_out_only_on_request() {
    let origins = tempfile::tempdir().unwrap();
    let parent = origins.path().join("parent");
    let child = origins.path().join("child");
    for root in [&parent, &child] {
        std::fs::create_dir_all(root).unwrap();
        repository(root);
    }
    std::fs::create_dir(child.join("bin")).unwrap();
    std::os::unix::fs::symlink("/bin/busybox", child.join("bin/sh")).unwrap();
    std::os::unix::fs::symlink("data", child.join("alias")).unwrap();
    git(&child, &["add", "."]);
    git(&child, &["commit", "--quiet", "-m", "root filesystem"]);
    let child_pin = git(&child, &["rev-parse", "HEAD"]);
    let parent_pin = add_link(&parent, "rootfs", "../child", &child_pin);
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let mut requested = action(&parent, &parent_pin);
    if let Action::GitAcquire { submodules, .. } = &mut requested {
        *submodules = "recursive".into();
    }
    let rejecting = requested.digest();
    assert!(runner.run(&requested).await.is_err());

    if let Action::GitAcquire {
        omit_absolute_links,
        ..
    } = &mut requested
    {
        *omit_absolute_links = true;
    }
    assert_ne!(requested.digest(), rejecting);
    runner.run(&requested).await.unwrap();
    let rootfs = workspace.path().join("out/source/rootfs");
    assert_eq!(
        std::fs::read_link(rootfs.join("alias")).unwrap(),
        Path::new("data")
    );
    assert!(!rootfs.join("bin").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn restoring_a_recursive_source_replaces_it_only_when_it_changed() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let origins = tempfile::tempdir().unwrap();
    let parent = origins.path().join("parent");
    let child = origins.path().join("child");
    for root in [&parent, &child] {
        std::fs::create_dir_all(root).unwrap();
        repository(root);
    }
    std::os::unix::fs::symlink("missing", child.join("dangling")).unwrap();
    git(&child, &["add", "."]);
    git(&child, &["commit", "--quiet", "-m", "dangling link"]);
    let child_pin = git(&child, &["rev-parse", "HEAD"]);
    let parent_pin = add_link(&parent, "vendor/child", "../child", &child_pin);
    let workspace = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let mut requested = action(&parent, &parent_pin);
    if let Action::GitAcquire { submodules, .. } = &mut requested {
        *submodules = "recursive".into();
    }
    let runner = Runner::new(
        Cas::open(storage.path()),
        workspace.path(),
        RunOpts::default(),
    );
    let result = runner.run(&requested).await.unwrap().result;
    let cache = struo_cas::CacheProvider::open_local(storage.path());
    let source = workspace.path().join("out/source");
    let data = source.join("vendor/child/data");
    let link = source.join("vendor/child/dangling");
    let original = std::fs::read(&data).unwrap();
    let changes: [&dyn Fn(); 5] = [
        &|| std::fs::write(&data, b"changed").unwrap(),
        &|| std::fs::remove_file(&data).unwrap(),
        &|| std::fs::write(source.join("added"), b"added").unwrap(),
        &|| std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o700)).unwrap(),
        &|| {
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink("elsewhere", &link).unwrap();
        },
    ];
    for change in changes {
        // An open handle keeps the inode from being used again.
        let unchanged = std::fs::File::open(&source).unwrap();
        let inode = unchanged.metadata().unwrap().ino();
        crate::materialize_outputs(&result, workspace.path(), &cache)
            .await
            .unwrap();
        assert_eq!(std::fs::metadata(&source).unwrap().ino(), inode);

        change();
        crate::materialize_outputs(&result, workspace.path(), &cache)
            .await
            .unwrap();
        assert_ne!(std::fs::metadata(&source).unwrap().ino(), inode);
        assert_eq!(std::fs::read(&data).unwrap(), original);
        assert_eq!(std::fs::read_link(&link).unwrap(), Path::new("missing"));
        assert!(!source.join("added").exists());
        assert_eq!(
            std::fs::metadata(&source).unwrap().permissions().mode() & 0o7777,
            0o755
        );
    }
}
