use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use super::{KnownChanges, SourceDigestCache, MAPPED_WRITE_WINDOW};

#[tokio::test]
async fn reconciling_outputs_preserves_the_source_history_window() {
    let workspace = tempfile::tempdir().unwrap();
    let relative = ".struo/out/library.rlib";
    let path = workspace.path().join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "original").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)),
        )
        .unwrap();
    let provider = struo_cas::CacheProvider::open_local(workspace.path().join("cache"));
    let outputs = struo_core::capture_outputs_admitted(
        &[struo_core::WorkspacePath::try_from(relative).unwrap()],
        workspace.path(),
        &provider,
        struo_core::OutputSymlinkMode::default(),
        None,
    )
    .await
    .unwrap();
    let expected = outputs[relative];
    for position in [
        Some(super::ChangePosition {
            instance_id: "watcher".into(),
            source_generation: 7,
            output_generation: 19,
        }),
        None,
    ] {
        let cache = SourceDigestCache::open(workspace.path());
        cache.record_output(workspace.path(), relative, expected);
        cache.set_position(position.clone());
        drop(cache);

        let recorded = SourceDigestCache::open(workspace.path());
        assert!(recorded.output_matches(workspace.path(), relative, expected));
        drop(recorded);
        assert_eq!(super::stored_position(workspace.path(), 0), position);
    }
    std::fs::write(&path, "modified").unwrap();
    let recorded = SourceDigestCache::open(workspace.path());
    assert!(!recorded.output_matches(workspace.path(), relative, expected));
    std::fs::remove_file(&path).unwrap();
    assert!(!recorded.output_matches(workspace.path(), relative, expected));
}

#[test]
fn cache_position_round_trips_without_republishing_a_stale_position() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("source.rs"), "one").unwrap();
    let position = super::ChangePosition {
        instance_id: "watcher".into(),
        source_generation: 7,
        output_generation: 19,
    };
    let cache = SourceDigestCache::open(workspace.path());
    let digest = cache.digest(workspace.path(), "source.rs").unwrap();
    cache.record_output(workspace.path(), "source.rs", digest);
    cache.set_position(Some(position.clone()));
    drop(cache);

    assert_eq!(
        super::stored_position(workspace.path(), 0),
        Some(position.clone())
    );
    let (reopened, stored) = SourceDigestCache::open_with_position(workspace.path());
    assert_eq!(stored, Some(position));
    assert_eq!(reopened.recorded_output_digest("source.rs"), Some(digest));
    assert_eq!(
        reopened.digest(workspace.path(), "source.rs").unwrap(),
        digest
    );
    std::fs::write(workspace.path().join("other.rs"), "two").unwrap();
    reopened.digest(workspace.path(), "other.rs").unwrap();
    drop(reopened);
    assert_eq!(super::stored_position(workspace.path(), 0), None);
}

#[test]
fn position_reads_validate_entries_and_the_complete_document() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("source.rs"), "one").unwrap();
    let cache = SourceDigestCache::open(workspace.path());
    let digest = cache.digest(workspace.path(), "source.rs").unwrap();
    cache.record_output(workspace.path(), "source.rs", digest);
    let position = super::ChangePosition {
        instance_id: "watcher".into(),
        source_generation: 7,
        output_generation: 19,
    };
    cache.set_position(Some(position.clone()));
    drop(cache);
    let path = workspace.path().join(".struo/source-digests.json");
    let assert_position = |expected: Option<super::ChangePosition>| {
        let length = std::fs::metadata(&path).unwrap().len();
        for budget in [0, 1, length, length + 1] {
            assert_eq!(
                super::stored_position(workspace.path(), budget),
                expected,
                "budget {budget}"
            );
        }
    };
    let valid: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_position(Some(position.clone()));
    for field in ["entries", "output_entries"] {
        for (pointer, value) in [
            ("/digest", serde_json::json!("invalid")),
            ("/digest", serde_json::json!("A".repeat(64))),
            ("/fingerprint/len", serde_json::json!(-1)),
            ("/fingerprint/modified_nanos", serde_json::json!(u64::MAX)),
            ("/fingerprint", serde_json::json!({})),
        ] {
            let mut corrupt = valid.clone();
            *corrupt[field]["source.rs"].pointer_mut(pointer).unwrap() = value;
            std::fs::write(&path, serde_json::to_vec(&corrupt).unwrap()).unwrap();
            assert_position(None);
            assert_eq!(
                SourceDigestCache::open_with_position(workspace.path()).1,
                None
            );
        }
    }
    let json = serde_json::to_string(&valid).unwrap();
    for invalid in [
        json[..json.len() - 1].to_string(),
        format!("{json} trailing"),
        format!("{json}{json}"),
        json.replacen("\"entries\":", "\"entries\":{},\"entries\":", 1),
        json.replace(super::SCHEMA, "unknown"),
    ] {
        std::fs::write(&path, invalid).unwrap();
        assert_position(None);
    }
    std::fs::write(&path, format!("{json}{}", " ".repeat(4 * 1024 * 1024))).unwrap();
    assert_position(Some(position));
    std::fs::write(&path, format!("{json}{}x", " ".repeat(4 * 1024 * 1024))).unwrap();
    assert_position(None);
    let mut legacy = valid;
    legacy.as_object_mut().unwrap().remove("output_entries");
    legacy.as_object_mut().unwrap().remove("position");
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let cache = SourceDigestCache::open(workspace.path());
    assert_eq!(cache.digest(workspace.path(), "source.rs").unwrap(), digest);
    assert_position(None);
}

#[tokio::test]
async fn restoring_a_tree_preserves_a_matching_newer_child() {
    use struo_cas::{CacheProvider, Cas};
    use struo_core::{Action, CopyPathMode, WorkspacePath};

    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(Cas::open(workspace.path().join("cache")));
    let digests = SourceDigestCache::open(workspace.path());
    std::fs::create_dir(workspace.path().join("seed")).unwrap();
    std::fs::write(workspace.path().join("seed/file"), "old").unwrap();
    let tree = Action::CopyPath {
        sources: vec![WorkspacePath::try_from("seed").unwrap()],
        destination: WorkspacePath::try_from("out/tree").unwrap(),
        mode: CopyPathMode::Tree,
        input_digest: None,
    };
    let mut result = struo_core::run_uncached(&tree, workspace.path(), &cache, false)
        .await
        .unwrap();
    let original_tree = result.clone();
    digests.record_outputs(&result, workspace.path());
    let child = Action::WriteFile {
        path: WorkspacePath::try_from("out/tree/file").unwrap(),
        bytes: bytes::Bytes::from_static(b"new"),
        input_digest: None,
    };
    let updated = struo_core::run_uncached(&child, workspace.path(), &cache, false)
        .await
        .unwrap();
    digests.record_outputs(&updated, workspace.path());
    result.outputs.extend(updated.outputs.clone());
    digests
        .materialize_outputs(&result, workspace.path(), &cache, None)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("out/tree/file")).unwrap(),
        "new"
    );
    digests
        .materialize_outputs(&original_tree, workspace.path(), &cache, None)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("out/tree/file")).unwrap(),
        "old"
    );
    digests.with_known_changes(KnownChanges::Since {
        position: None,
        sources: Some(BTreeSet::new()),
        outputs: Some(BTreeSet::new()),
    });
    digests
        .materialize_outputs(&updated, workspace.path(), &cache, None)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("out/tree/file")).unwrap(),
        "new"
    );
}

#[tokio::test]
async fn a_restored_snapshot_stays_in_place_while_its_contents_match() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = struo_cas::CacheProvider::open_local(workspace.path().join("cache"));
    std::fs::write(workspace.path().join("served"), "original").unwrap();
    let fetch = struo_core::Action::FetchResponse {
        url: reqwest::Url::from_file_path(workspace.path().join("served"))
            .unwrap()
            .to_string(),
        git_revision: None,
        git_object_prefix: false,
        destination: "out/response".try_into().unwrap(),
        trust_identity: "public".into(),
        refresh_identity: "first".into(),
        max_bytes: 1024,
        record_sha256: false,
        request_headers: std::collections::BTreeMap::new(),
        response_headers: Vec::new(),
        allow_not_found: false,
        capture_errors: false,
        follow_redirects: false,
        cache_only: false,
        integrity: None,
        authorization_env: None,
        input_digest: None,
        resources: struo_core::ResourceRequest::network(0),
    };
    let options = struo_core::RunOpts::default();
    let result = struo_core::run_with_cache(&fetch, workspace.path(), &cache, options)
        .await
        .unwrap()
        .result;
    std::fs::remove_dir_all(workspace.path().join("out")).unwrap();
    let digests = SourceDigestCache::open(workspace.path());
    let restore = || digests.materialize_outputs(&result, workspace.path(), &cache, None);
    let file = workspace.path().join("out/response/body");
    let modified = || std::fs::metadata(&file).unwrap().modified().unwrap();

    restore().await.unwrap();
    let restored = modified();
    std::thread::sleep(std::time::Duration::from_millis(50));
    restore().await.unwrap();
    assert_eq!(modified(), restored, "a matching snapshot was rewritten");

    std::fs::write(&file, "modified").unwrap();
    restore().await.unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");
}

// `CopyFile` keeps the destination's file ID and copies the source's change
// time, so sources written in one clock tick leave identical metadata.
#[cfg(windows)]
#[tokio::test]
async fn an_output_overwritten_by_a_copy_with_identical_metadata_does_not_match() {
    let workspace = tempfile::tempdir().unwrap();
    let path = |name: &str| workspace.path().join(name);
    let modified = |name: &str| std::fs::metadata(path(name)).unwrap().modified().unwrap();
    loop {
        std::fs::write(path("debug"), "debug!!").unwrap();
        std::fs::write(path("release"), "release").unwrap();
        if modified("debug") == modified("release") {
            break;
        }
    }
    std::fs::copy(path("debug"), path("output")).unwrap();
    let expected = struo_core::digest_output_file(&path("output"))
        .unwrap()
        .unwrap();
    std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
    let cache = SourceDigestCache::open(workspace.path());
    cache.record_output(workspace.path(), "output", expected);
    assert!(cache.output_matches(workspace.path(), "output", expected));

    std::fs::copy(path("release"), path("output")).unwrap();

    assert_eq!(modified("output"), modified("debug"));
    assert!(!cache.output_matches(workspace.path(), "output", expected));
}

#[test]
#[cfg(unix)]
fn settling_outputs_spares_the_next_build_from_reading_them() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let record = |cache: &SourceDigestCache, name: &str| {
        std::fs::write(root.join(name), "built").unwrap();
        let digest = struo_core::digest_output_file(&root.join(name))
            .unwrap()
            .unwrap();
        cache.record_output(root, name, digest);
        digest
    };
    let built = SourceDigestCache::open(root);
    let kept = record(&built, "kept");
    let edited = record(&built, "edited");
    drop(built);
    std::fs::write(root.join("edited"), "other").unwrap();
    std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
    // A build that has to read the output records what it found.
    let reads = |name: &str, digest| {
        let cache = SourceDigestCache::open(root);
        let matches = cache.verify_output(root, name, digest);
        let read = cache.inner.dirty.swap(false, Ordering::Relaxed);
        (matches, read)
    };

    SourceDigestCache::open(root).settle_outputs(root, || true);
    assert_eq!(reads("kept", kept), (true, true));

    SourceDigestCache::open(root).settle_outputs(root, || false);
    assert_eq!(reads("kept", kept), (true, false));
    assert_eq!(reads("edited", edited), (false, false));
}

#[test]
#[cfg(unix)]
fn a_generated_input_is_read_again_only_after_it_moved() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let path = root.join("library");
    std::fs::write(&path, "one").unwrap();
    let digest = struo_core::digest_output_file(&path).unwrap().unwrap();
    let check = || {
        let cache = SourceDigestCache::open(root);
        let same = cache.stamp_generated(root, "library", digest).is_some();
        (same, cache.inner.dirty.load(Ordering::Relaxed))
    };
    assert_eq!(
        check(),
        (true, false),
        "too new to tell a later write apart"
    );
    std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
    assert_eq!(check(), (true, false), "may not be on disk yet");
    std::thread::sleep(MAPPED_WRITE_WINDOW * 2);
    assert_eq!(check(), (true, true));
    assert_eq!(check(), (true, false));

    // A description recorded after an edit must not vouch for the old digest.
    let modified = path.metadata().unwrap().modified().unwrap();
    std::fs::write(&path, "two").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    std::thread::sleep(MAPPED_WRITE_WINDOW * 2);
    let cache = SourceDigestCache::open(root);
    cache.record_output(root, "library", digest);
    drop(cache);
    assert_eq!(check(), (false, false));

    #[cfg(target_os = "linux")]
    assert!(!struo_core::writes_move_metadata("/proc".as_ref()));
}

/// The process that settles outputs can be frozen at any point while builds go on.
#[test]
#[cfg(unix)]
fn settling_an_output_that_a_build_replaces_meanwhile_keeps_no_old_digest() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let output = root.join("output");
    std::fs::write(&output, "built").unwrap();
    let digest = struo_core::digest_output_file(&output).unwrap().unwrap();
    for replace_at in 0..3 {
        let built = SourceDigestCache::open(root);
        // A slow machine can take so long that there is nothing left to settle.
        loop {
            std::fs::write(&output, "built").unwrap();
            built.record_output(root, "output", digest);
            let entries = built.inner.output_entries.read().unwrap();
            if entries["output"].fingerprint.unsettled.is_some() {
                break;
            }
        }
        drop(built);
        std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);

        let asked = std::cell::Cell::new(0);
        SourceDigestCache::open(root).settle_outputs(root, || {
            if asked.replace(asked.get() + 1) == replace_at {
                std::fs::write(&output, "other").unwrap();
                std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
            }
            false
        });
        assert!(asked.get() > replace_at);
        assert!(
            !SourceDigestCache::open(root).verify_output(root, "output", digest),
            "replaced at {replace_at}"
        );
    }
}

/// Reading a large output takes long enough for a build to replace it.
#[test]
#[cfg(unix)]
fn an_output_replaced_while_it_is_read_keeps_no_old_digest() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let output = root.join("output");
    let next = root.join("next");
    let write = |path: &std::path::Path, first: &str| {
        std::fs::write(path, first).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_len(1 << 31).unwrap();
    };
    write(&output, "built");
    write(&next, "other");
    let digest = struo_core::digest_output_file(&output).unwrap().unwrap();
    std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);

    let cache = SourceDigestCache::open(root);
    std::thread::scope(|scope| {
        scope.spawn(|| cache.verify_output(root, "output", digest));
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::rename(&next, &output).unwrap();
    });
    assert!(!cache.verify_output(root, "output", digest));
}

#[test]
fn unchanged_files_reuse_the_persisted_digest() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("source.rs"), "one").unwrap();

    let first = SourceDigestCache::open(workspace.path());
    let digest = first.digest(workspace.path(), "source.rs").unwrap();
    drop(first);

    let second = SourceDigestCache::open(workspace.path());
    assert_eq!(
        second.inner.entries.read().unwrap().len(),
        1,
        "the reopened cache should load its persisted entry"
    );
    assert!(!second.inner.dirty.load(Ordering::Relaxed));
    assert_eq!(
        second.digest(workspace.path(), "source.rs").unwrap(),
        digest
    );
    assert!(!second.inner.dirty.load(Ordering::Relaxed));
}

#[test]
fn same_length_content_changes_invalidate_the_digest() {
    let workspace = tempfile::tempdir().unwrap();
    let path = workspace.path().join("source.rs");
    std::fs::write(&path, "one").unwrap();
    let cache = SourceDigestCache::open(workspace.path());
    let first = cache.digest(workspace.path(), "source.rs").unwrap();

    std::fs::write(&path, "two").unwrap();

    assert_ne!(cache.digest(workspace.path(), "source.rs").unwrap(), first);
}

// The change tracker does not follow symbolic links, so it never reports an
// edit made behind a linked directory, such as a package linked from outside
// the workspace.
#[cfg(unix)]
#[test]
fn watcher_cannot_vouch_for_sources_behind_linked_directories() {
    let workspace = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("index.js"), "one").unwrap();
    std::fs::create_dir(workspace.path().join("node_modules")).unwrap();
    std::os::unix::fs::symlink(
        elsewhere.path(),
        workspace.path().join("node_modules/linked"),
    )
    .unwrap();
    std::fs::write(workspace.path().join("local.js"), "one").unwrap();
    let cache = SourceDigestCache::open(workspace.path());
    let linked = cache
        .digest(workspace.path(), "node_modules/linked/index.js")
        .unwrap();
    let local = cache.digest(workspace.path(), "local.js").unwrap();
    cache.with_known_changes(KnownChanges::Since {
        position: None,
        sources: Some(BTreeSet::new()),
        outputs: Some(BTreeSet::new()),
    });

    std::fs::write(elsewhere.path().join("index.js"), "two").unwrap();

    assert_ne!(
        cache
            .digest(workspace.path(), "node_modules/linked/index.js")
            .unwrap(),
        linked
    );
    assert_eq!(cache.digest(workspace.path(), "local.js").unwrap(), local);
}

#[cfg(unix)]
#[test]
fn a_linked_source_changes_when_the_file_it_points_to_changes() {
    for (watched, inside, source) in [
        (false, false, "src/Demo.txt"),
        (true, false, "src/Demo.txt"),
        (false, true, "src/Demo.txt"),
        (true, true, "src/Demo.txt"),
        (false, true, "src"),
        (true, true, "src"),
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let elsewhere = if inside { &workspace } else { &external };
        std::fs::write(elsewhere.path().join("Demo.txt"), "red").unwrap();
        std::fs::create_dir(workspace.path().join("src")).unwrap();
        std::os::unix::fs::symlink(
            elsewhere.path().join("Demo.txt"),
            workspace.path().join("src/Demo.txt"),
        )
        .unwrap();
        let cache = SourceDigestCache::open(workspace.path());
        let first = cache.digest(workspace.path(), source).unwrap();
        if watched {
            cache.with_known_changes(KnownChanges::Since {
                position: None,
                sources: Some(BTreeSet::new()),
                outputs: Some(BTreeSet::new()),
            });
        }

        std::fs::write(elsewhere.path().join("Demo.txt"), "blue").unwrap();

        assert_ne!(
            cache.digest(workspace.path(), source).unwrap(),
            first,
            "watched={watched} inside={inside} source={source}"
        );
    }
}

#[test]
fn malformed_cache_files_are_ignored() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir(workspace.path().join(".struo")).unwrap();
    std::fs::write(
        workspace.path().join(".struo/source-digests.json"),
        "not json",
    )
    .unwrap();
    std::fs::write(workspace.path().join("source.rs"), "content").unwrap();

    let cache = SourceDigestCache::open(workspace.path());

    assert!(cache.digest(workspace.path(), "source.rs").is_ok());
}

#[tokio::test]
async fn changed_outputs_do_not_reuse_the_recorded_digest() {
    let workspace = tempfile::tempdir().unwrap();
    let relative = ".struo/out/library.rlib";
    std::fs::create_dir_all(workspace.path().join(".struo/out")).unwrap();
    std::fs::write(workspace.path().join(relative), "first").unwrap();
    let provider =
        struo_cas::CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cache")));
    let outputs = struo_core::capture_outputs_admitted(
        &[struo_core::WorkspacePath::try_from(relative).unwrap()],
        workspace.path(),
        &provider,
        struo_core::OutputSymlinkMode::default(),
        None,
    )
    .await
    .unwrap();
    std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
    let expected = outputs[relative];
    let cache = SourceDigestCache::open(workspace.path());
    cache.record_output(workspace.path(), relative, expected);

    assert!(cache.output_matches(workspace.path(), relative, expected));
    assert!(cache.verify_output(workspace.path(), relative, expected));

    let modified = std::fs::metadata(workspace.path().join(relative))
        .unwrap()
        .modified()
        .unwrap();
    std::fs::write(workspace.path().join(relative), "other").unwrap();
    std::fs::File::options()
        .write(true)
        .open(workspace.path().join(relative))
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();

    assert!(!cache.output_matches(workspace.path(), relative, expected));
    drop(cache);
    let cache = SourceDigestCache::open(workspace.path());
    cache.with_known_changes(KnownChanges::Since {
        position: None,
        sources: Some(BTreeSet::new()),
        outputs: Some(BTreeSet::new()),
    });
    // The watcher reports nothing for a dependency's output it never watched.
    assert!(!cache.output_matches(workspace.path(), relative, expected));
    assert!(!cache.verify_output(workspace.path(), relative, expected));
}

/// One look at an output answers for the rest of the build, until an action
/// writes the output, something beneath it, or a directory that holds it.
#[test]
fn an_output_is_looked_at_again_after_an_action_may_have_written_it() {
    let tree = ".struo/out/tool/tree";
    for touched in [
        ".struo/out/tool/tree",
        ".struo/out/tool/tree/file",
        ".struo/out/tool/",
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let file = workspace.path().join(tree).join("file");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "first").unwrap();
        std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
        let expected = struo_cas::Digest::of_bytes(b"encoded tree");
        SourceDigestCache::open(workspace.path()).record_output(workspace.path(), tree, expected);
        let cache = SourceDigestCache::open(workspace.path());
        cache.with_known_changes(KnownChanges::Since {
            position: None,
            sources: Some(BTreeSet::new()),
            outputs: Some(BTreeSet::new()),
        });
        assert!(cache.output_matches(workspace.path(), tree, expected));

        cache.forget_outputs([touched]);
        std::fs::write(&file, "other").unwrap();

        assert!(
            !cache.output_matches(workspace.path(), tree, expected),
            "{touched}"
        );
    }
}

#[tokio::test]
async fn freshly_recorded_directory_outputs_are_verified_before_restoring() {
    let workspace = tempfile::tempdir().unwrap();
    let relative = ".struo/out/response";
    let directory = workspace.path().join(relative);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("body"), "original").unwrap();
    let provider = struo_cas::CacheProvider::open_local(workspace.path().join("cache"));
    let outputs = struo_core::capture_outputs_admitted(
        &[struo_core::WorkspacePath::try_from(relative).unwrap()],
        workspace.path(),
        &provider,
        struo_core::OutputSymlinkMode::Preserve,
        None,
    )
    .await
    .unwrap();
    let expected = outputs[relative];
    let cache = SourceDigestCache::open(workspace.path());
    cache.record_output(workspace.path(), relative, expected);

    assert!(cache.output_matches(workspace.path(), relative, expected));
    std::fs::write(directory.join("body"), "modified").unwrap();
    assert!(!cache.output_matches(workspace.path(), relative, expected));
}

#[tokio::test]
async fn verifies_directory_outputs_with_separately_declared_children() {
    let workspace = tempfile::tempdir().unwrap();
    let directory = ".struo/out/build";
    let child = ".struo/out/build/status";
    std::fs::create_dir_all(workspace.path().join(directory)).unwrap();
    std::fs::write(workspace.path().join(child), "0").unwrap();
    let provider =
        struo_cas::CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cache")));
    let outputs = struo_core::capture_outputs_admitted(
        &[directory, child].map(|path| struo_core::WorkspacePath::try_from(path).unwrap()),
        workspace.path(),
        &provider,
        struo_core::OutputSymlinkMode::default(),
        None,
    )
    .await
    .unwrap();
    let expected = outputs[directory];
    let result = struo_cas::ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs,
    };
    let cache = SourceDigestCache::open(workspace.path());
    cache.record_outputs(&result, workspace.path());
    assert!(cache.verify_output(workspace.path(), directory, expected));

    std::fs::write(workspace.path().join(child), "1").unwrap();
    assert!(!cache.verify_output(workspace.path(), directory, expected));
}

#[cfg(target_os = "linux")]
#[test]
fn changed_directory_outputs_do_not_hash_external_symlink_targets() {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    use std::io::Read;

    let workspace = tempfile::tempdir().unwrap();
    let external = tempfile::NamedTempFile::new().unwrap();
    let relative = ".struo/out/source";
    let source = workspace.path().join(relative);
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("data"), "original").unwrap();
    let expected = struo_cas::Digest::of_bytes(b"retained atomic snapshot");
    let cache = SourceDigestCache::open(workspace.path());
    cache.record_output(workspace.path(), relative, expected);
    std::fs::remove_file(source.join("data")).unwrap();
    std::os::unix::fs::symlink(external.path(), source.join("data")).unwrap();
    let descriptor = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).unwrap();
    inotify::add_watch(
        &descriptor,
        external.path(),
        WatchFlags::OPEN | WatchFlags::ACCESS,
    )
    .unwrap();
    let mut events = std::fs::File::from(descriptor);

    assert!(!cache.output_matches(workspace.path(), relative, expected));
    assert!(!cache.verify_output(workspace.path(), relative, expected));
    assert_eq!(
        events.read(&mut [0_u8; 4096]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn removed_outputs_do_not_reuse_watcher_trusted_digests() {
    let workspace = tempfile::tempdir().unwrap();
    let relative = ".struo/out/library.rlib";
    std::fs::create_dir_all(workspace.path().join(".struo/out")).unwrap();
    std::fs::write(workspace.path().join(relative), "first").unwrap();
    let expected = struo_cas::Digest::of_bytes(b"encoded output");
    let cache = SourceDigestCache::open(workspace.path());
    cache.record_output(workspace.path(), relative, expected);
    cache.with_known_changes(KnownChanges::Since {
        position: None,
        sources: Some(BTreeSet::new()),
        outputs: Some(BTreeSet::new()),
    });

    std::fs::remove_file(workspace.path().join(relative)).unwrap();

    assert!(!cache.output_matches(workspace.path(), relative, expected));
}

#[test]
fn receipt_observations_include_only_reported_changes() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("one.rs"), "one").unwrap();
    std::fs::write(workspace.path().join("two.rs"), "two").unwrap();
    let cache = SourceDigestCache::open(workspace.path());
    let one = cache.digest(workspace.path(), "one.rs").unwrap();
    cache.digest(workspace.path(), "two.rs").unwrap();

    assert_eq!(
        cache.observed_digests_for(Some(&["one.rs".to_string()])),
        std::collections::BTreeMap::from([("one.rs".to_string(), one)])
    );
    assert!(cache.observed_digests_for(None).is_empty());
}

/// Another action may have read the file before the edit the cover saw.
#[test]
fn covering_a_file_does_not_accept_an_edit_made_during_the_build() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("LICENSE"), "edited").unwrap();
    let cache = SourceDigestCache::open(workspace.path());
    let changes = ["LICENSE".to_string()];

    cache.cover_files(workspace.path(), &changes);

    assert!(!cache.watcher_cannot_vouch("LICENSE"));
    assert!(!cache.changes_match(workspace.path(), Some(&changes)));
}

#[test]
fn changes_match_ignores_disappeared_unobserved_temporary_files() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = SourceDigestCache::open(workspace.path());

    assert!(cache.changes_match(workspace.path(), Some(&["temporary.rmeta".to_string()])));

    std::fs::write(workspace.path().join("temporary.rmeta"), "metadata").unwrap();

    assert!(!cache.changes_match(workspace.path(), Some(&["temporary.rmeta".to_string()])));
}

#[test]
fn changes_match_requires_observed_inputs_to_retain_their_digest() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("source.rs"), "one").unwrap();
    let cache = SourceDigestCache::open(workspace.path());
    cache.digest(workspace.path(), "source.rs").unwrap();

    assert!(cache.changes_match(workspace.path(), Some(&["source.rs".to_string()])));

    std::fs::write(workspace.path().join("source.rs"), "two").unwrap();

    assert!(!cache.changes_match(workspace.path(), Some(&["source.rs".to_string()])));
}

#[tokio::test]
async fn projections_last_across_builds_unless_they_cover_files_elsewhere() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir(workspace.path().join(".struo")).unwrap();
    let digest = |text: &str| struo_cas::Digest::of_bytes(text.as_bytes());
    let keys = ["inside", "outside", "huge", "late"];
    let stored = |cache: &SourceDigestCache| {
        keys.map(|key| cache.projection(digest(key)).get().map(|p| p.sources.len()))
    };
    let cache = SourceDigestCache::open(workspace.path());
    for (key, follows_links, paths) in [
        ("inside", false, 2),
        ("outside", true, 2),
        ("huge", false, super::MAX_PROJECTED_PATHS + 1),
    ] {
        let sources = (0..paths).map(|i| (format!("out/{i}"), digest(key)));
        let projected = super::ProjectedSources {
            sources: sources.collect(),
            follows_links,
        };
        assert!(cache.projection(digest(key)).set(projected).is_ok());
    }
    assert_eq!(
        stored(&cache),
        [Some(2), Some(2), Some(super::MAX_PROJECTED_PATHS + 1), None]
    );
    drop(cache);

    // A build that uses none of them keeps them for the next one.
    let unused = SourceDigestCache::open(workspace.path());
    unused.inner.dirty.store(true, Ordering::Relaxed);
    drop(unused);
    let cache = SourceDigestCache::open(workspace.path());
    assert_eq!(stored(&cache), [Some(2), None, None, None]);
}
