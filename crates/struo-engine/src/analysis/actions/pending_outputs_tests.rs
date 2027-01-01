use struo_frontend::analysis::{DeclaredArgFileFormat, DeclaredCopyPathMode};

use super::super::*;

#[cfg(not(windows))]
#[tokio::test]
async fn parallel_index_shards_resolve_pending_blob_paths_once() {
    use super::super::super::materialization::RESOLUTIONS;

    const SHARDS: usize = 4;
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    let blobs = || (0..SHARDS).map(|shard| write(&format!("blobs/shard-{shard}"), b"blob", false));
    run(workspace.path(), &cache, blobs().collect()).await;
    std::fs::remove_dir_all(workspace.path().join("blobs")).unwrap();
    let index = (0..SHARDS).map(|shard| write(&format!("index/part-{shard}"), b"index", false));

    RESOLUTIONS.set(0);
    let outcome = run(workspace.path(), &cache, blobs().chain(index).collect()).await;
    let resolutions = RESOLUTIONS.get();

    assert_eq!(outcome.result.exit_code, 0);
    assert_eq!(outcome.cached_results.len(), SHARDS);
    assert!(!workspace.path().join("blobs").exists());
    for shard in 0..SHARDS {
        assert_eq!(
            std::fs::read(workspace.path().join(format!("index/part-{shard}"))).unwrap(),
            b"index"
        );
    }
    assert!(
        resolutions <= 2 * SHARDS,
        "expected at most one resolution per pending path and output, got {resolutions}"
    );
}

#[tokio::test]
async fn a_batched_miss_does_not_mark_its_cached_sibling_materialized() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    let actions = |bytes: &[u8], destination: &str| {
        vec![
            write("cached", b"cached bytes", false),
            write("miss", bytes, false),
            copy("cached", destination, false),
        ]
    };
    run(workspace.path(), &cache, actions(b"first", "first-copy")).await;
    for path in ["cached", "miss", "first-copy"] {
        std::fs::remove_file(workspace.path().join(path)).unwrap();
    }
    let outcome = run(workspace.path(), &cache, actions(b"second", "second-copy")).await;
    assert_eq!(outcome.result.exit_code, 0);
    assert_eq!(
        std::fs::read(workspace.path().join("second-copy")).unwrap(),
        b"cached bytes"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("miss")).unwrap(),
        b"second"
    );
}

#[tokio::test]
async fn a_batch_restores_inputs_only_for_the_actions_that_miss() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    let actions = |last: &str| {
        let mut actions = vec![
            write("a", b"first", false),
            write("b", b"second", false),
            copy("a", "a-copy", false),
            copy("b", last, false),
        ];
        for source in &mut actions[..2] {
            source.intermediate = true;
        }
        actions
    };
    run(workspace.path(), &cache, actions("b-copy")).await;
    for path in ["a", "b", "a-copy", "b-copy"] {
        std::fs::remove_file(workspace.path().join(path)).unwrap();
    }

    let unchanged = run(workspace.path(), &cache, actions("b-copy")).await;
    assert_eq!(unchanged.cache_state, EvidenceCacheState::Hit);
    assert!(!workspace.path().join("a").exists());
    assert!(!workspace.path().join("b").exists());

    let edited = run(workspace.path(), &cache, actions("b-moved")).await;
    assert_eq!(edited.result.exit_code, 0);
    assert!(!workspace.path().join("a").exists());
    assert_eq!(
        std::fs::read(workspace.path().join("b-moved")).unwrap(),
        b"second"
    );
}

#[tokio::test]
async fn cached_files_written_into_a_waiting_directory_reach_its_readers() {
    for (count, ordered, intermediate) in [1, 2].into_iter().flat_map(|count| {
        [(true, false), (false, false), (true, true), (false, true)]
            .map(|(ordered, intermediate)| (count, ordered, intermediate))
    }) {
        let workspace = tempfile::tempdir().unwrap();
        let cache_root = tempfile::tempdir().unwrap();
        let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
        std::fs::create_dir(workspace.path().join("base")).unwrap();
        std::fs::write(workspace.path().join("base/kept"), b"kept").unwrap();
        std::fs::write(workspace.path().join("base/file-0"), b"replaced").unwrap();
        let actions = |destination: &str, bytes: &[u8]| {
            let mut actions = vec![tree("base", "stage", false)];
            actions[0].intermediate = intermediate;
            actions.extend(
                (0..count).map(|index| write(&format!("stage/file-{index}"), bytes, false)),
            );
            actions.push(tree("stage", destination, ordered));
            actions
        };
        let read = |path: &str| std::fs::read(workspace.path().join(path)).ok();
        run(workspace.path(), &cache, actions("first", b"later")).await;
        for directory in ["stage", "first"] {
            std::fs::remove_dir_all(workspace.path().join(directory)).unwrap();
        }

        run(workspace.path(), &cache, actions("second", b"later")).await;

        let case = format!("files: {count}, ordered: {ordered}, intermediate: {intermediate}");
        assert_eq!(read("second/kept").as_deref(), Some(b"kept".as_slice()));
        for index in 0..count {
            assert_eq!(
                read(&format!("second/file-{index}")).as_deref(),
                Some(b"later".as_slice()),
                "{case}"
            );
        }

        let edited = run(workspace.path(), &cache, actions("second", b"edited")).await;
        materialize_prior_cached_results(workspace.path(), &cache, &edited.cached_results, None)
            .await
            .unwrap();
        for index in 0..count {
            assert_eq!(
                read(&format!("second/file-{index}")).as_deref(),
                Some(b"edited".as_slice()),
                "after an edit, {case}"
            );
        }
    }
}

#[tokio::test]
async fn a_cached_file_written_into_a_directory_reaches_readers_in_other_targets() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    std::fs::create_dir(workspace.path().join("base")).unwrap();
    std::fs::write(workspace.path().join("base/file"), b"replaced").unwrap();
    let producer = |bytes: &[u8]| {
        vec![
            tree("base", "stage", false),
            write("stage/file", bytes, false),
        ]
    };
    run(workspace.path(), &cache, producer(b"later")).await;
    std::fs::remove_dir_all(workspace.path().join("stage")).unwrap();

    for bytes in [b"later".as_slice(), b"edited"] {
        let stage = run(workspace.path(), &cache, producer(bytes)).await;
        let reader = run_after(
            workspace.path(),
            &cache,
            vec![tree("stage", "read", false)],
            None,
            &stage.available_inputs,
        )
        .await;
        materialize_prior_cached_results(workspace.path(), &cache, &reader.cached_results, None)
            .await
            .unwrap();

        assert_eq!(
            std::fs::read(workspace.path().join("read/file")).unwrap(),
            bytes
        );
    }
}

#[tokio::test]
async fn assembled_directory_inputs_include_deferred_children_and_keep_their_key() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    run(
        workspace.path(),
        &cache,
        vec![write("stage/a", b"alpha", false)],
    )
    .await;
    std::fs::remove_dir_all(workspace.path().join("stage")).unwrap();
    let actions = || {
        vec![
            write("stage/a", b"alpha", false),
            write("stage/nested/b", b"beta", false),
            write("published/MANIFEST", b"intermediate", false),
            tree("stage", "published", false),
        ]
    };
    let digests = SourceDigestCache::open(workspace.path());
    let first = run_with_digests(workspace.path(), &cache, actions(), Some(&digests)).await;
    for directory in ["stage", "published"] {
        std::fs::remove_dir_all(workspace.path().join(directory)).unwrap();
    }
    digests.with_known_changes(
        super::super::super::source_digest_cache::KnownChanges::Since {
            position: None,
            sources: Some(BTreeSet::new()),
            outputs: Some(BTreeSet::new()),
        },
    );
    let restored = run_with_digests(workspace.path(), &cache, actions(), Some(&digests)).await;
    materialize_prior_cached_results(
        workspace.path(),
        &cache,
        &restored.cached_results,
        Some(&digests),
    )
    .await
    .unwrap();
    assert_eq!(first.action_digest, restored.action_digest);
    assert_eq!(restored.cache_state, EvidenceCacheState::Hit);
    assert_eq!(
        std::fs::read(workspace.path().join("published/a")).unwrap(),
        b"alpha"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("published/nested/b")).unwrap(),
        b"beta"
    );
}

fn write(path: &str, bytes: &[u8], ordered: bool) -> DeclaredAction {
    serde_json::from_value(serde_json::json!({
        "outputs": [path], "depends_on_prior_actions": ordered, "identifier": path,
        "operation": {"kind": "write_file", "path": path, "bytes": bytes}
    }))
    .unwrap()
}

fn copy(source: &str, destination: &str, ordered: bool) -> DeclaredAction {
    serde_json::from_value(serde_json::json!({
        "inputs": [source], "outputs": [destination], "depends_on_prior_actions": ordered,
        "identifier": destination,
        "operation": {"kind": "copy_path", "sources": [source], "destination": destination, "mode": "file"}
    })).unwrap()
}

fn tree(source: &str, destination: &str, ordered: bool) -> DeclaredAction {
    let mut tree = copy(source, destination, ordered);
    if let Some(DeclaredActionOperation::CopyPath { mode, .. }) = &mut tree.operation {
        *mode = DeclaredCopyPathMode::Tree;
    }
    tree
}

async fn run(
    workspace: &Path,
    cache: &CacheProvider,
    actions: Vec<DeclaredAction>,
) -> BuildOutcome {
    run_with_digests(workspace, cache, actions, None).await
}

async fn run_with_digests(
    workspace: &Path,
    cache: &CacheProvider,
    actions: Vec<DeclaredAction>,
    digests: Option<&SourceDigestCache>,
) -> BuildOutcome {
    run_after(workspace, cache, actions, digests, &BTreeMap::new()).await
}

async fn run_after(
    workspace: &Path,
    cache: &CacheProvider,
    actions: Vec<DeclaredAction>,
    digests: Option<&SourceDigestCache>,
    dependency_inputs: &BTreeMap<String, AvailableInput>,
) -> BuildOutcome {
    let target: GraphTarget = serde_json::from_value(serde_json::json!({
        "label": {"package": "", "name": "pending", "id": "pending"}, "kind": "fixture", "verbs": []
    }))
    .unwrap();
    let analysis = AnalysisResult {
        actions,
        provider: serde_json::json!({}),
        declared_outputs: Vec::new(),
        observations: struo_frontend::analysis::AnalysisObservations::default(),
    };
    let resources = Arc::new(ResourcePool::new(struo_core::ResourceLimits::new(
        4,
        1024 * 1024 * 1024,
    )));
    let workers = struo_session::bus_events::WorkerSlots::new(4);
    run_declared_actions(
        None,
        workspace,
        cache,
        Digest::of_bytes(b"pending-tests"),
        &target,
        "build",
        analysis,
        &[],
        dependency_inputs,
        &BTreeMap::new(),
        digests,
        SandboxMode::Off,
        &resources,
        None,
        None,
        &workers,
    )
    .await
    .unwrap()
}

fn prefix() -> Vec<DeclaredAction> {
    vec![
        write("prior.txt", b"prior", true),
        write("needed.txt", b"needed", true),
    ]
}

async fn prime(workspace: &Path, cache: &CacheProvider) {
    run(workspace, cache, prefix()).await;
    std::fs::remove_file(workspace.join("prior.txt")).unwrap();
    std::fs::remove_file(workspace.join("needed.txt")).unwrap();
}

#[tokio::test]
async fn independent_misses_and_bypasses_keep_unconsumed_cached_outputs() {
    for cacheable in [true, false] {
        let workspace = tempfile::tempdir().unwrap();
        let cache_root = tempfile::tempdir().unwrap();
        let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
        prime(workspace.path(), &cache).await;
        let mut actions = prefix();
        let mut last = copy("needed.txt", "copy.txt", false);
        last.cacheable = cacheable;
        actions.push(last);
        let outcome = run(workspace.path(), &cache, actions).await;
        assert_eq!(
            std::fs::read(workspace.path().join("copy.txt")).unwrap(),
            b"needed"
        );
        if super::super::super::materialization::disjoint_paths(
            workspace.path(),
            &BTreeSet::from(["needed.txt".into()]),
            &BTreeSet::from(["copy.txt".into()]),
        ) {
            assert!(outcome.available_inputs["needed.txt"].materialized);
        }
        if super::super::super::materialization::disjoint_paths(
            workspace.path(),
            &BTreeSet::from(["prior.txt".into()]),
            &BTreeSet::from(["copy.txt".into()]),
        ) {
            assert!(!workspace.path().join("prior.txt").exists());
            assert_eq!(
                outcome
                    .cached_results
                    .iter()
                    .flat_map(|result| result.outputs.keys())
                    .collect::<Vec<_>>(),
                vec!["prior.txt"]
            );
        }
        materialize_prior_cached_results(workspace.path(), &cache, &outcome.cached_results, None)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(workspace.path().join("prior.txt")).unwrap(),
            b"prior"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn ordered_action_after_an_independent_miss_sees_implicit_cached_inputs() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    prime(workspace.path(), &cache).await;
    let mut actions = prefix();
    actions.push(copy("needed.txt", "copy.txt", false));
    actions.push(serde_json::from_value(serde_json::json!({
        "argv": ["/bin/cp", "prior.txt", "final.txt"], "outputs": ["final.txt"], "identifier": "implicit"
    })).unwrap());
    let outcome = run(workspace.path(), &cache, actions).await;
    assert_eq!(
        std::fs::read(workspace.path().join("final.txt")).unwrap(),
        b"prior"
    );
    assert!(outcome.cached_results.is_empty());
}

#[tokio::test]
async fn parallel_independent_misses_preserve_pending_prior_outputs() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    prime(workspace.path(), &cache).await;
    let mut actions = prefix();
    actions.extend([
        copy("needed.txt", "a.txt", false),
        copy("needed.txt", "b.txt", false),
    ]);
    let outcome = run(workspace.path(), &cache, actions).await;
    for path in ["a.txt", "b.txt"] {
        assert_eq!(
            std::fs::read(workspace.path().join(path)).unwrap(),
            b"needed"
        );
    }
    materialize_prior_cached_results(workspace.path(), &cache, &outcome.cached_results, None)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("prior.txt")).unwrap(),
        b"prior"
    );
}

#[tokio::test]
async fn child_mutation_restores_its_cached_tree_before_execution() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    std::fs::create_dir(workspace.path().join("seed")).unwrap();
    std::fs::write(workspace.path().join("seed/item.txt"), b"old").unwrap();
    std::fs::write(workspace.path().join("seed/keep.txt"), b"keep").unwrap();
    let tree: DeclaredAction = serde_json::from_value(serde_json::json!({
        "inputs": ["seed"], "outputs": ["tree"], "identifier": "tree",
        "operation": {"kind": "copy_path", "sources": ["seed"], "destination": "tree", "mode": "tree"}
    })).unwrap();
    run(workspace.path(), &cache, vec![tree.clone()]).await;
    std::fs::remove_dir_all(workspace.path().join("tree")).unwrap();
    let outcome = run(
        workspace.path(),
        &cache,
        vec![tree, write("tree/item.txt", b"fresh", false)],
    )
    .await;
    materialize_prior_cached_results(workspace.path(), &cache, &outcome.cached_results, None)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("tree/item.txt")).unwrap(),
        b"fresh"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("tree/keep.txt")).unwrap(),
        b"keep"
    );
    assert!(outcome.available_inputs["tree"].materialized);
}

#[tokio::test]
async fn arg_file_mutation_restores_its_cached_tree_before_execution() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    std::fs::create_dir(workspace.path().join("seed")).unwrap();
    std::fs::write(workspace.path().join("seed/item.txt"), b"old").unwrap();
    std::fs::write(workspace.path().join("seed/keep.txt"), b"keep").unwrap();
    let tree: DeclaredAction = serde_json::from_value(serde_json::json!({
        "inputs": ["seed"], "outputs": ["tree"], "identifier": "tree",
        "operation": {"kind": "copy_path", "sources": ["seed"], "destination": "tree", "mode": "tree"}
    })).unwrap();
    run(workspace.path(), &cache, vec![tree.clone()]).await;
    std::fs::remove_dir_all(workspace.path().join("tree")).unwrap();
    let mut action = write("marker.txt", b"fresh", false);
    action.arg_files.push(DeclaredArgFile {
        path: "tree/item.txt".into(),
        format: DeclaredArgFileFormat::LineDelimited,
        args: vec!["replacement".into()].into(),
    });
    let outcome = run(workspace.path(), &cache, vec![tree, action]).await;
    materialize_prior_cached_results(workspace.path(), &cache, &outcome.cached_results, None)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("tree/item.txt")).unwrap(),
        b"replacement\n"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("tree/keep.txt")).unwrap(),
        b"keep"
    );
}

#[tokio::test]
async fn a_reader_of_a_cached_tree_restores_the_overlays_inside_it() {
    for (later_reader, raw) in [(false, false), (true, false), (false, true)] {
        if raw && cfg!(windows) {
            continue;
        }
        let workspace = tempfile::tempdir().unwrap();
        let cache_root = tempfile::tempdir().unwrap();
        let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
        std::fs::create_dir(workspace.path().join("seed")).unwrap();
        std::fs::write(workspace.path().join("seed/item.txt"), b"parent bytes").unwrap();
        let tree: DeclaredAction = serde_json::from_value(serde_json::json!({
            "inputs": ["seed"], "outputs": ["tree"], "identifier": "tree",
            "operation": {"kind": "copy_path", "sources": ["seed"], "destination": "tree", "mode": "tree"}
        })).unwrap();
        let overlay = if raw {
            std::fs::write(workspace.path().join("replacement"), b"overlay bytes").unwrap();
            serde_json::from_value(serde_json::json!({
                "argv": ["/bin/cp", "replacement", "tree/item.txt"], "inputs": ["replacement"],
                "outputs": ["tree/item.txt"], "identifier": "overlay", "cacheable": false
            }))
            .unwrap()
        } else {
            write("tree/item.txt", b"overlay bytes", true)
        };
        let prefix = vec![tree, overlay];
        run(workspace.path(), &cache, prefix.clone()).await;
        std::fs::remove_dir_all(workspace.path().join("tree")).unwrap();
        let mut actions = prefix;
        actions.push(serde_json::from_value(serde_json::json!({
            "inputs": ["tree"], "outputs": ["copy"], "identifier": "copy",
            "depends_on_prior_actions": false,
            "operation": {"kind": "copy_path", "sources": ["tree"], "destination": "copy", "mode": "tree"}
        })).unwrap());
        if later_reader {
            actions.push(copy("tree/item.txt", "read.txt", true));
        }
        let outcome = run(workspace.path(), &cache, actions.clone()).await;
        assert_eq!(
            std::fs::read(workspace.path().join("copy/item.txt")).unwrap(),
            b"overlay bytes"
        );
        if later_reader {
            assert_eq!(
                std::fs::read(workspace.path().join("read.txt")).unwrap(),
                b"overlay bytes"
            );
        } else {
            assert!(outcome.available_inputs["tree/item.txt"].materialized);
        }
        materialize_prior_cached_results(workspace.path(), &cache, &outcome.cached_results, None)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(workspace.path().join("tree/item.txt")).unwrap(),
            b"overlay bytes"
        );
        let unchanged = run(workspace.path(), &cache, actions).await;
        if raw {
            assert!(unchanged
                .cached_results
                .iter()
                .any(|result| result.outputs.contains_key("copy")));
        } else {
            assert_eq!(unchanged.cache_state, EvidenceCacheState::Hit);
        }
    }
}

#[tokio::test]
async fn miss_overwriting_cached_output_cannot_be_replaced_by_late_replay() {
    let workspace = tempfile::tempdir().unwrap();
    let cache_root = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(cache_root.path()));
    prime(workspace.path(), &cache).await;
    let mut actions = prefix();
    actions.push(write("prior.txt", b"fresh", false));
    let outcome = run(workspace.path(), &cache, actions).await;
    materialize_prior_cached_results(workspace.path(), &cache, &outcome.cached_results, None)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("prior.txt")).unwrap(),
        b"fresh"
    );
}

#[test]
fn a_command_reads_the_outputs_behind_the_paths_it_names() {
    let available = [
        (".struo/out/lib/a.h", false),
        (".struo/out/lib/b.h", false),
        (".struo/out/library/c.h", false),
        (".struo/out/My App/d.h", false),
        (".struo/out/tree", false),
        (".struo/out/own/e.h", true),
        (".struo/out/last/f.h", false),
    ]
    .map(|(path, same_target)| {
        let input = AvailableInput {
            blob_digest: struo_cas::Digest::of_bytes(path.as_bytes()),
            same_target,
            materialized: false,
        };
        (path.to_string(), input)
    })
    .into();
    let read = |arg: &str, sandbox: Option<&str>| {
        let mut action = write("out", b"", false);
        action.operation = None;
        action.argv = vec!["cc".to_string(), arg.to_string()].into();
        action.sandbox = sandbox.map(str::to_string);
        super::outputs_read_by(&action, &available)
            .into_keys()
            .map(|path| path.trim_start_matches(".struo/out/").to_string())
            .collect::<Vec<_>>()
    };
    for (arg, expected) in [
        (".struo/out/lib", vec!["lib/a.h", "lib/b.h"]),
        ("-I.struo/out/lib/", vec!["lib/a.h", "lib/b.h"]),
        ("/work/.struo/out/lib/b.h", vec!["lib/b.h"]),
        ("-I.struo/out/My App", vec!["My App/d.h"]),
        (
            "cat .struo/out/lib/a.h;ls .struo/out/library",
            vec!["lib/a.h", "library/c.h"],
        ),
        ("dependency=.struo/out/tree/deep", vec!["tree"]),
        ("(cat <.struo/out/lib/a.h)>log", vec!["lib/a.h"]),
        (
            ".struo/out/li:.struo/out/a:.struo/out/b:.struo/out/c:.struo/out/d:\
             .struo/out/e:.struo/out/f:.struo/out/g:.struo/out/h:.struo/out/last",
            vec!["last/f.h"],
        ),
        (".struo/out/own", vec![]),
        (".struo/out/li", vec![]),
        (".struo/out/", vec![]),
    ] {
        assert_eq!(read(arg, None), expected, "{arg}");
        assert!(read(arg, Some("inputs")).is_empty(), "{arg}");
    }
}
