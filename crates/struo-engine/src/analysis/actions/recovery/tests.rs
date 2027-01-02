use std::path::PathBuf;

use struo_core::{EvidenceCacheState, SandboxMode};
use struo_frontend::analysis::{AnalysisObservations, AnalysisResult, DeclaredAction};
use struo_frontend::GraphTarget;

use super::super::runner::run_declared_actions;
use super::super::source_check::Inputs;
use super::*;

#[cfg(unix)]
mod admission;
#[cfg(unix)]
mod arg_files;
#[cfg(unix)]
mod fingerprint_outputs;

#[test]
fn wide_validation_excludes_child_writers_and_leaves_other_trees_available() {
    let workspace = tempfile::tempdir().unwrap();
    let digest = Digest::of_bytes(b"wide");
    let mut paths = (0..2048)
        .map(|i| format!("out/group/{i}"))
        .collect::<Vec<_>>();
    for (child, unrelated) in [("out/group/1", Some("out/other")), ("another", None)] {
        paths.push(child.to_owned());
        let readers =
            OutputLock::open_shared(workspace.path(), paths.iter().map(String::as_str)).unwrap();
        assert!(try_lock_all(&readers).unwrap().is_none());
        for path in [child, "out/group/511", "out"] {
            let writer = OutputLock::open_all(workspace.path(), digest, [path]).unwrap();
            assert!(try_lock_all(&writer).unwrap().is_some());
        }
        if let Some(path) = unrelated {
            let writer = OutputLock::open_all(workspace.path(), digest, [path]).unwrap();
            assert!(try_lock_all(&writer).unwrap().is_none());
        }
    }
}

#[test]
fn writing_a_tree_invalidates_verified_ancestors_and_children_only() {
    let producers = Producers::default();
    let digest = Digest::of_bytes(b"content");
    let mut verified = lock(&producers.inner.verified_outputs);
    for path in ["out", "out/a", "out/a/b/c", "out/a.txt", "out/a0"] {
        verified.insert(path.to_owned(), digest);
    }
    drop(verified);
    producers.invalidate_verified_outputs(["out/a/"]);
    let verified = lock(&producers.inner.verified_outputs);
    assert_eq!(verified.keys().collect::<Vec<_>>(), ["out/a.txt", "out/a0"]);
}

#[tokio::test]
async fn the_graph_can_expand_while_a_machine_holds_all_it_can_get() {
    const EXPANSION: u64 = crate::analysis::scheduler::EXPANSION_MEMORY_BYTES;
    let limits = struo_core::ResourceLimits::new(4, 8 << 30);
    let pool = Arc::new(ResourcePool::new(limits));
    let producers = Producers::default();
    let admission = struo_session::discovery_handoff::DiscoveryHandoff::default()
        .admission(&pool, &struo_frontend::LoadingInputs::default())
        .unwrap();
    producers.set_discovery_admission(admission);
    // Retained after the usable memory was measured.
    let _retained = pool.try_reserve_memory(1).unwrap();

    let resources = struo_core::ExecutorResources::new(Arc::clone(&pool));
    let request = ResourceRequest::new(4, 16 << 30);
    let machine = producers
        .acquire_machine(&resources, &request)
        .now_or_never()
        .expect("the machine starts")
        .unwrap();
    assert!(machine.host_request().memory_bytes > 6 << 30);
    pool.acquire_required(ResourceRequest::new(1, EXPANSION))
        .now_or_never()
        .expect("the graph expands beside the machine")
        .unwrap();
}

#[tokio::test]
async fn missing_observation_content_never_reobserves_or_replaces_retained_identity() {
    let workspace = Workspace::new();
    let producers = Producers::default();
    let source = workspace.path().join("metadata");
    std::fs::write(&source, "changed-origin").unwrap();
    let action = struo_core::Action::FetchResponse {
        url: format!("file://{}", source.display()),
        git_revision: None,
        git_object_prefix: false,
        destination: struo_core::WorkspacePath::try_from("response").unwrap(),
        trust_identity: "fixture".into(),
        refresh_identity: "epoch-1".into(),
        max_bytes: 1024,
        request_headers: std::collections::BTreeMap::default(),
        response_headers: Vec::new(),
        allow_not_found: false,
        capture_errors: false,
        follow_redirects: false,
        cache_only: false,
        integrity: None,
        record_sha256: false,
        authorization_env: None,
        input_digest: None,
        resources: struo_core::ResourceRequest::network(0),
    };
    let digest = action.digest();
    let retained = single_output("response", Digest::of_bytes(b"retained observation"));
    workspace
        .cache
        .put_action_result(&digest, &retained)
        .await
        .unwrap();
    let producer = Producer {
        target_id: "metadata".into(),
        verb: "build".into(),
        index: 0,
        identifier: "observe".into(),
        report: ProducerReport::default(),
        action: producers
            .store_action(&action, digest, &Inputs::default())
            .unwrap(),
        setup: None,
        inputs: BTreeMap::new(),
        outputs: retained.outputs.clone(),
    };
    let repair = Repair {
        workspace: workspace.path(),
        cache: &workspace.cache,
        source_digest_cache: None,
        resources: &workspace.resources,
        producers: &producers,
    };
    let error = repair.rerun(&producer, 0).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("refresh_identity"),
        "{error:#}"
    );
    assert!(!workspace.path().join("response").exists());
    assert_eq!(
        workspace.cache.get_action_result(&digest).await.unwrap(),
        Some(retained)
    );
}

#[test]
fn only_confirmed_absence_counts_as_a_missing_blob() {
    let digest = Digest::of_bytes(b"gone");
    let absent = anyhow::Error::from(struo_cas::Error::BlobNotFound(digest)).context("restoring");
    assert_eq!(confirmed_missing_blob(&absent), Some(digest));
    let through_core = anyhow::Error::from(struo_core::Error::Cas(struo_cas::Error::BlobNotFound(
        digest,
    )))
    .context("materializing");
    assert_eq!(confirmed_missing_blob(&through_core), Some(digest));

    let unavailable = anyhow::Error::from(struo_cas::Error::Remote {
        provider: "tuist",
        operation: "get_blob",
        message: "UNAVAILABLE".to_string(),
    });
    assert_eq!(confirmed_missing_blob(&unavailable), None);
    let unreadable = anyhow::Error::from(struo_core::Error::Cas(struo_cas::Error::Io {
        path: PathBuf::from("blob"),
        source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
    }));
    assert_eq!(confirmed_missing_blob(&unreadable), None);
    let misconfigured = anyhow::Error::from(struo_cas::Error::InvalidConfig {
        provider: "tuist",
        message: "token rejected".to_string(),
    });
    assert_eq!(confirmed_missing_blob(&misconfigured), None);
}

#[test]
fn only_absence_or_classified_unavailability_allows_output_recomputation() {
    for kind in [
        struo_cas::ErrorKind::Unavailable,
        struo_cas::ErrorKind::Refused,
        struo_cas::ErrorKind::Corrupt,
        struo_cas::ErrorKind::Protocol,
        struo_cas::ErrorKind::Misconfigured,
        struo_cas::ErrorKind::Exhausted,
        struo_cas::ErrorKind::Io,
        struo_cas::ErrorKind::Other,
    ] {
        for through_core in [false, true] {
            let error = struo_cas::Error::RemoteFailure {
                provider: "tuist",
                operation: "get blob",
                kind,
                message: "test failure".into(),
            };
            let error = if through_core {
                anyhow::Error::from(struo_core::Error::Cas(error))
            } else {
                anyhow::Error::from(error)
            }
            .context("restoring declared output");
            assert_eq!(
                can_recompute_output(&error),
                kind == struo_cas::ErrorKind::Unavailable,
                "{kind}"
            );
            assert_eq!(
                confirmed_missing_blob(&error),
                None,
                "an outage never proves absence"
            );
        }
    }
}

#[test]
fn local_io_errors_do_not_inherit_unavailability_from_their_source() {
    let unavailable = || struo_cas::Error::RemoteFailure {
        provider: "test",
        operation: "read",
        kind: struo_cas::ErrorKind::Unavailable,
        message: "unavailable".into(),
    };
    let errors = [
        anyhow::Error::from(struo_cas::Error::Io {
            path: "output".into(),
            source: std::io::Error::other(unavailable()),
        }),
        anyhow::Error::from(struo_core::Error::ReadOutput {
            path: "output".into(),
            source: std::io::Error::other(unavailable()),
        }),
    ];
    for error in errors {
        assert!(!can_recompute_output(
            &error.context("local output operation failed")
        ));
    }
}

fn target() -> GraphTarget {
    GraphTarget {
        deferred: None,
        definition_deps: std::sync::Arc::default(),
        generated_by: None,
        label: struo_frontend::TargetLabel {
            package: "tools".to_string(),
            name: "recovering".to_string(),
            id: "tools/recovering".to_string(),
        },
        kind: "demo_kind".to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: std::collections::BTreeMap::new(),
        attrs: BTreeMap::new(),
        verbs: Vec::new(),
        providers: Vec::new(),
        tools: Vec::new(),
        diagnostics: Vec::new(),
    }
}

#[test]
fn a_target_is_placed_only_where_its_exec_properties_choose_the_machine() {
    let mut target = target();
    let place = |target: &GraphTarget, executor: &str| {
        let producers = Producers::default();
        let mut execution = struo_core::RemoteExecution::provider(executor);
        execution.environment = Some("image".into());
        producers.set_execution(execution);
        producers
            .place(target)
            .map_err(|error| format!("{error:#}"))
    };
    place(&target, "e2b").unwrap();
    target.exec_properties = [("OSFamily".to_string(), "Darwin".to_string())].into();
    for executor in ["tuist", "reapi"] {
        place(&target, executor).unwrap();
    }
    for executor in ["e2b", "daytona", "tuist-sandbox"] {
        let error = place(&target, executor).unwrap_err();
        assert!(
            error.contains("tools/recovering")
                && error.contains("does not support exec_properties"),
            "{error}"
        );
    }
}

fn action(value: serde_json::Value) -> DeclaredAction {
    let mut value = value;
    let defaults = serde_json::json!({
        "success_exit_codes": [0],
        "depends_on_prior_actions": false,
    });
    for (key, default) in defaults.as_object().unwrap() {
        value
            .as_object_mut()
            .unwrap()
            .entry(key.clone())
            .or_insert_with(|| default.clone());
    }
    serde_json::from_value(value).unwrap()
}

const PRODUCED: &str = ".struo/out/produced.txt";

#[cfg(unix)]
#[tokio::test]
async fn cached_zip_output_restores_without_materializing_its_generated_archive() {
    const ARCHIVE: &str = ".struo/out/generated.zip";
    const EXTRACTED: &str = ".struo/out/extracted";
    let workspace = Workspace::new();
    std::fs::write(
        workspace.path().join("example.zip"),
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../struo-frontend/prelude/examples/archive-extract-minimal/example.zip"
        )),
    )
    .unwrap();
    let analysis = || AnalysisResult {
        actions: vec![
            action(serde_json::json!({
                "identifier": "produce_archive",
                "argv": ["/bin/cp", "example.zip", ARCHIVE],
                "inputs": ["example.zip"],
                "outputs": [ARCHIVE],
                "cacheable": true,
            })),
            action(serde_json::json!({
                "identifier": "extract_archive",
                "operation": {"kind": "extract_zip", "source": ARCHIVE, "destination": EXTRACTED},
                "inputs": [ARCHIVE],
                "outputs": [EXTRACTED],
                "cacheable": true,
            })),
        ],
        provider: serde_json::json!({}),
        declared_outputs: vec![],
        observations: AnalysisObservations::default(),
    };
    workspace
        .build_with(analysis(), &Producers::default(), None)
        .await
        .unwrap();
    std::fs::remove_dir_all(workspace.path().join(".struo/out")).unwrap();
    let producers = Producers::default();
    let warm = workspace
        .build_with(analysis(), &producers, None)
        .await
        .unwrap();
    assert_eq!(warm.cache_state, EvidenceCacheState::Hit);
    let mut result = warm.result;
    result.outputs.retain(|path, _| path == EXTRACTED);
    assert_eq!(result.outputs.len(), 1);
    Repair {
        workspace: workspace.path(),
        cache: &workspace.cache,
        source_digest_cache: Some(&workspace.digests),
        resources: &workspace.resources,
        producers: &producers,
    }
    .restore(&result)
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.path().join(EXTRACTED).join("hello.txt")).unwrap(),
        "Hello from a ZIP archive.\n"
    );
    assert!(!workspace.path().join(ARCHIVE).exists());
}

/// A cacheable producer, an uncacheable action that cleans what it produced,
/// and an uncacheable consumer that reads it, so the consumer always needs
/// the producer's output restored after the cache probe said it was there.
fn analysis(producer_command: &str) -> AnalysisResult {
    AnalysisResult {
        actions: vec![
            action(serde_json::json!({
                "identifier": "produce",
                "argv": ["/bin/sh", "-c", producer_command],
                "outputs": [PRODUCED],
                "create_dirs": [".struo/out"],
                "cacheable": true,
            })),
            action(serde_json::json!({
                "identifier": "clean",
                "argv": ["/bin/sh", "-c", "printf cleaned > .struo/out/cleaned.txt"],
                "outputs": [".struo/out/cleaned.txt"],
                "clean_paths": [PRODUCED],
                "cacheable": false,
            })),
            action(serde_json::json!({
                "identifier": "consume",
                "argv": ["/bin/sh", "-c", format!("cat {PRODUCED} > .struo/out/consumed.txt")],
                "inputs": [PRODUCED],
                "outputs": [".struo/out/consumed.txt"],
                "cacheable": false,
            })),
        ],
        provider: serde_json::json!({}),
        declared_outputs: Vec::new(),
        observations: AnalysisObservations::default(),
    }
}

fn counting(content: &str) -> String {
    format!("printf {content} > {PRODUCED}; printf run >> runs.log")
}

struct Workspace {
    directory: tempfile::TempDir,
    cache: CacheProvider,
    digests: SourceDigestCache,
    resources: Arc<ResourcePool>,
}

impl Workspace {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let cache = CacheProvider::Local(struo_cas::Cas::open(directory.path().join("cas")));
        let digests = SourceDigestCache::open(directory.path());
        Self {
            directory,
            cache,
            digests,
            resources: Self::resources(),
        }
    }

    /// Another checkout that shares this one's local cache.
    fn sharing_cache_with(other: &Self) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let cache = CacheProvider::Local(struo_cas::Cas::open(other.path().join("cas")));
        let digests = SourceDigestCache::open(directory.path());
        Self {
            directory,
            cache,
            digests,
            resources: Self::resources(),
        }
    }

    fn path(&self) -> &Path {
        self.directory.path()
    }

    fn resources() -> Arc<ResourcePool> {
        Arc::new(ResourcePool::new(struo_core::ResourceLimits::new(4, 0)))
    }

    /// Build with a registry the test keeps, so it can repair afterwards.
    async fn build_with(
        &self,
        analysis: AnalysisResult,
        producers: &Producers,
        bus: Option<&RunEventBus>,
    ) -> Result<super::super::BuildOutcome> {
        let resources = Arc::clone(&self.resources);
        let workers = struo_session::bus_events::WorkerSlots::new(4);
        super::super::run_declared_actions_with(
            None,
            self.path(),
            &self.cache,
            Digest::of_bytes(b"modules"),
            &target(),
            "build",
            analysis,
            BTreeMap::new(),
            &BTreeMap::new(),
            Some(&self.digests),
            SandboxMode::default(),
            &resources,
            None,
            bus,
            &workers,
            producers,
            None,
        )
        .await
    }

    /// Lose the producer's output from both the disk and the cache.
    fn lose(&self, digest: Digest) {
        std::fs::remove_file(self.path().join(PRODUCED)).unwrap();
        std::fs::remove_file(self.blob_path(digest)).unwrap();
    }

    async fn restore(&self, producers: &Producers, digest: Digest) -> Result<()> {
        let resources = Arc::clone(&self.resources);
        Repair {
            workspace: self.path(),
            cache: &self.cache,
            source_digest_cache: Some(&self.digests),
            resources: &resources,
            producers,
        }
        .restore(&single_output(PRODUCED, digest))
        .await
    }

    async fn build(&self, analysis: AnalysisResult) -> Result<super::super::BuildOutcome> {
        let resources = Arc::clone(&self.resources);
        let workers = struo_session::bus_events::WorkerSlots::new(4);
        run_declared_actions(
            None,
            self.path(),
            &self.cache,
            Digest::of_bytes(b"modules"),
            &target(),
            "build",
            analysis,
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
            Some(&self.digests),
            SandboxMode::default(),
            &resources,
            None,
            None,
            &workers,
        )
        .await
    }

    fn runs(&self) -> usize {
        std::fs::read_to_string(self.path().join("runs.log"))
            .unwrap_or_default()
            .matches("run")
            .count()
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.path().join(path)).unwrap()
    }

    fn blob_path(&self, digest: Digest) -> PathBuf {
        let hex = digest.to_hex();
        let (prefix, rest) = hex.split_at(2);
        self.path().join("cas/cas").join(prefix).join(rest)
    }
}

#[cfg(unix)]
#[tokio::test]
async fn cached_output_readers_share_validation_but_recheck_after_writers() {
    let workspace = Workspace::new();
    let producers = Producers::default();
    let outcome = workspace
        .build_with(analysis(&counting("first")), &producers, None)
        .await
        .unwrap();
    let digest = outcome.result.outputs[PRODUCED];
    let readers = OutputLock::open_shared(workspace.path(), [PRODUCED]).unwrap();
    assert!(try_lock_all(&readers).unwrap().is_none());
    tokio::time::timeout(
        Duration::from_secs(1),
        workspace.restore(&producers, digest),
    )
    .await
    .expect("existing readers must not block validation")
    .unwrap();
    drop(readers);

    for path in [PRODUCED, ".struo/out"] {
        let writers = OutputLock::open_all(workspace.path(), digest, [path]).unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(busy) = try_lock_all(&writers).unwrap() {
                wait_for_action_lock(&writers[busy], digest).await.unwrap();
            }
        })
        .await
        .expect("writer must acquire the locks after restoration cleanup");
        let restore = workspace.restore(&producers, digest);
        tokio::pin!(restore);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut restore)
                .await
                .is_err()
        );
        std::fs::write(workspace.path().join(PRODUCED), b"replaced by writer").unwrap();
        drop(writers);
        tokio::time::timeout(Duration::from_secs(5), restore)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(workspace.read(PRODUCED), "first");
    }

    std::fs::remove_file(workspace.path().join(PRODUCED)).unwrap();
    workspace.restore(&producers, digest).await.unwrap();
    assert_eq!(workspace.read(PRODUCED), "first");
    assert_eq!(workspace.runs(), 1);
}

/// A crate that links hundreds of others starts as soon as its last dependency
/// publishes early metadata, while that compiler still writes beside them.
#[tokio::test]
async fn reading_many_outputs_does_not_wait_for_a_command_writing_another() {
    let workspace = Workspace::new();
    let digest = workspace
        .cache
        .local_tier()
        .put_blob(b"library")
        .await
        .unwrap();
    let result = ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs: (0..1100)
            .map(|i| (format!(".struo/out/crate{i}/lib"), digest))
            .collect(),
    };
    for path in result.outputs.keys() {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"library").unwrap();
    }
    workspace.digests.record_outputs(&result, workspace.path());
    let writer =
        OutputLock::open_all(workspace.path(), digest, [".struo/out/compiling/lib"]).unwrap();
    assert!(try_lock_all(&writer).unwrap().is_none());

    let producers = Producers::default();
    let repair = Repair {
        workspace: workspace.path(),
        cache: &workspace.cache,
        source_digest_cache: Some(&workspace.digests),
        resources: &workspace.resources,
        producers: &producers,
    };
    tokio::time::timeout(Duration::from_secs(10), repair.restore(&result))
        .await
        .expect("a command writing another output must not block validation")
        .unwrap();
    drop(writer);

    let mut paths = result.outputs.keys();
    for path in [paths.next().unwrap(), paths.next_back().unwrap()] {
        std::fs::write(workspace.path().join(path), b"changed").unwrap();
        repair.restore(&result).await.unwrap();
        assert_eq!(workspace.read(path), "library");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_output_replaced_by_a_later_action_is_restored_for_its_reader() {
    let workspace = Workspace::new();

    let outcome = workspace.build(analysis(&counting("first"))).await.unwrap();

    assert_eq!(outcome.cache_state, EvidenceCacheState::Bypass);
    assert_eq!(workspace.read(".struo/out/consumed.txt"), "first");
    assert_eq!(workspace.runs(), 1);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn actions_with_different_digests_for_the_same_output_never_run_at_once() {
    let workspace = Workspace::new();
    let writer = |content: &str| AnalysisResult {
        actions: vec![action(serde_json::json!({
            "identifier": "produce",
            "argv": ["/bin/sh", "-c", format!(
                "mkdir .struo/out/running && sleep 0.5 && printf {content} > {PRODUCED} && rmdir .struo/out/running"
            )],
            "outputs": [PRODUCED],
            "create_dirs": [".struo/out"],
            "cacheable": true,
        }))],
        provider: serde_json::json!({}),
        declared_outputs: Vec::new(),
        observations: AnalysisObservations::default(),
    };

    let (first, second) = tokio::join!(
        workspace.build(writer("first")),
        workspace.build(writer("second")),
    );

    first.unwrap();
    second.unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn checkouts_sharing_a_cache_run_an_identical_action_once() {
    let first = Workspace::new();
    let second = Workspace::sharing_cache_with(&first);
    let slow = format!("sleep 0.5; {}", counting("first"));

    let (one, two) = tokio::join!(first.build(analysis(&slow)), second.build(analysis(&slow)));

    one.unwrap();
    two.unwrap();
    assert_eq!(
        first.runs() + second.runs(),
        1,
        "one checkout reused the other's result"
    );
    assert_eq!(first.read(".struo/out/consumed.txt"), "first");
    assert_eq!(second.read(".struo/out/consumed.txt"), "first");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn checkouts_with_different_discovered_inputs_do_not_wait_for_each_other() {
    let first = Workspace::new();
    let second = Workspace::sharing_cache_with(&first);
    std::fs::write(first.path().join("source.txt"), "first").unwrap();
    std::fs::write(second.path().join("source.txt"), "second").unwrap();
    let signals = tempfile::tempdir().unwrap();
    // Identical commands keep one action key; only the candidate differs.
    // Each run succeeds only once the other has started beside it.
    let mut discovering = analysis("");
    discovering.actions[0] = action(serde_json::json!({
        "identifier": "produce",
        "argv": ["/bin/sh", "-c", format!(
            "cat source.txt > {PRODUCED}; printf '{PRODUCED}: source.txt\\n' > .struo/out/produced.d; \
             touch {signals}/$(cat source.txt); \
             if [ \"$(cat source.txt)\" = first ]; then other=second; else other=first; fi; i=0; \
             while [ ! -f {signals}/$other ] && [ $i -lt 1000 ]; do sleep 0.01; i=$((i+1)); done; \
             [ -f {signals}/$other ] && printf run >> runs.log",
            signals = signals.path().display(),
        )],
        "inputs": ["source.txt"],
        "outputs": [PRODUCED],
        "create_dirs": [".struo/out"],
        "cacheable": true,
        "input_discovery": {
            "depfile": ".struo/out/produced.d",
            "record": ".struo/out/produced.struo-inputs",
            "candidates": ["source.txt"],
        },
    }));

    let (one, two) = tokio::join!(first.build(discovering.clone()), second.build(discovering));

    let waited = "a checkout ran alone, so it waited for a result it cannot reuse";
    one.expect(waited);
    two.expect(waited);
    assert_eq!(first.read(".struo/out/consumed.txt"), "first");
    assert_eq!(second.read(".struo/out/consumed.txt"), "second");
}

#[cfg(unix)]
#[tokio::test]
async fn a_blob_evicted_after_the_probe_reruns_its_producer_once() {
    let workspace = Workspace::new();
    let first = workspace.build(analysis(&counting("first"))).await.unwrap();
    let blob = workspace.blob_path(first.result.outputs[PRODUCED]);
    std::fs::remove_file(&blob).unwrap();

    let second = workspace.build(analysis(&counting("first"))).await.unwrap();

    assert_eq!(workspace.read(".struo/out/consumed.txt"), "first");
    assert_eq!(workspace.runs(), 2, "the producer ran again exactly once");
    assert!(blob.exists(), "running the producer put its bytes back");
    assert_eq!(
        second.per_action_outcomes[0].cache_state,
        EvidenceCacheState::Hit,
        "the producer's own probe still reported the hit it was"
    );
}

/// `seed` writes `y`, `produce` reads it into `x`, `replace` writes `y`
/// again, `evict` removes whatever blob `evict.txt` names, and `consume`
/// reads `x`.
fn replacing(replace_cacheable: bool) -> AnalysisResult {
    AnalysisResult {
        actions: vec![
            action(serde_json::json!({
                "identifier": "seed",
                "argv": ["/bin/sh", "-c", "printf old > .struo/out/y.txt"],
                "inputs": ["seed.txt"],
                "outputs": [".struo/out/y.txt"],
                "create_dirs": [".struo/out"],
                "cacheable": true,
            })),
            action(serde_json::json!({
                "identifier": "produce",
                "argv": ["/bin/sh", "-c", "printf x: > .struo/out/x.txt; cat .struo/out/y.txt >> .struo/out/x.txt"],
                "inputs": [".struo/out/y.txt"],
                "outputs": [".struo/out/x.txt"],
                "cacheable": true,
            })),
            action(serde_json::json!({
                "identifier": "replace",
                "argv": ["/bin/sh", "-c", "printf new > .struo/out/y.txt"],
                "outputs": [".struo/out/y.txt"],
                "cacheable": replace_cacheable,
            })),
            action(serde_json::json!({
                "identifier": "evict",
                "argv": ["/bin/sh", "-c", "if [ -f evict.txt ]; then rm -- \"$(cat evict.txt)\"; fi; : > .struo/out/evicted.txt"],
                "outputs": [".struo/out/evicted.txt"],
                "cacheable": false,
                "sandbox": "off",
            })),
            action(serde_json::json!({
                "identifier": "consume",
                "argv": ["/bin/cp", ".struo/out/x.txt", ".struo/out/z.txt"],
                "inputs": [".struo/out/x.txt"],
                "outputs": [".struo/out/z.txt"],
                "cacheable": false,
            })),
        ],
        provider: serde_json::json!({}),
        declared_outputs: Vec::new(),
        observations: AnalysisObservations::default(),
    }
}

/// Prime the cache, then change `seed`'s input so it runs again while
/// `produce` stays a hit whose blob `evict` will remove mid-build.
async fn prime_replacing(workspace: &Workspace, replace_cacheable: bool) {
    std::fs::write(workspace.path().join("seed.txt"), "first").unwrap();
    let first = workspace.build(replacing(replace_cacheable)).await.unwrap();
    assert_eq!(workspace.read(".struo/out/z.txt"), "x:old");
    std::fs::write(workspace.path().join("seed.txt"), "second").unwrap();
    let blob = workspace.blob_path(first.result.outputs[".struo/out/x.txt"]);
    std::fs::write(workspace.path().join("evict.txt"), blob.to_str().unwrap()).unwrap();
    std::fs::remove_file(workspace.path().join(".struo/out/x.txt")).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_repair_fails_instead_of_overwriting_an_input_a_later_action_replaced() {
    let workspace = Workspace::new();
    prime_replacing(&workspace, false).await;

    let error = workspace.build(replacing(false)).await.unwrap_err();

    assert!(
        format!("{error:#}").contains("which a later action in this build replaced"),
        "{error:#}"
    );
    assert_eq!(
        workspace.read(".struo/out/y.txt"),
        "new",
        "the repair kept the later action's bytes"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_repair_succeeds_when_the_later_writer_is_a_pending_cache_hit() {
    let workspace = Workspace::new();
    prime_replacing(&workspace, true).await;

    let second = workspace.build(replacing(true)).await.unwrap();

    let states = second
        .per_action_outcomes
        .iter()
        .map(|outcome| outcome.cache_state)
        .collect::<Vec<_>>();
    assert_eq!(
        states,
        [
            EvidenceCacheState::Miss,
            EvidenceCacheState::Hit,
            EvidenceCacheState::Hit,
            EvidenceCacheState::Bypass,
            EvidenceCacheState::Bypass,
        ]
    );
    assert_eq!(workspace.read(".struo/out/z.txt"), "x:old");
    let producers = Producers::default();
    Repair {
        workspace: workspace.path(),
        cache: &workspace.cache,
        source_digest_cache: Some(&workspace.digests),
        resources: &workspace.resources,
        producers: &producers,
    }
    .restore(&second.result)
    .await
    .unwrap();
    assert_eq!(workspace.read(".struo/out/y.txt"), "new");
}

#[cfg(unix)]
#[tokio::test]
async fn a_corrupt_blob_is_not_mistaken_for_a_missing_one() {
    let workspace = Workspace::new();
    let first = workspace.build(analysis(&counting("first"))).await.unwrap();
    std::fs::write(
        workspace.blob_path(first.result.outputs[PRODUCED]),
        b"garbage",
    )
    .unwrap();

    let error = workspace
        .build(analysis(&counting("first")))
        .await
        .unwrap_err();

    assert_eq!(workspace.runs(), 1, "corruption must not run the producer");
    assert!(confirmed_missing_blob(&error).is_none(), "{error:#}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_producer_with_discovered_inputs_is_repaired_with_the_same_record() {
    let workspace = Workspace::new();
    std::fs::write(workspace.path().join("source.txt"), "from-source").unwrap();
    let mut discovering = analysis("");
    discovering.actions[0] = action(serde_json::json!({
        "identifier": "produce",
        "argv": ["/bin/sh", "-c", format!(
            "cat source.txt > {PRODUCED}; printf '{PRODUCED}: source.txt\\n' > .struo/out/produced.d; printf run >> runs.log"
        )],
        "inputs": ["source.txt"],
        "outputs": [PRODUCED],
        "create_dirs": [".struo/out"],
        "cacheable": true,
        "input_discovery": {
            "depfile": ".struo/out/produced.d",
            "record": ".struo/out/produced.struo-inputs",
            "candidates": ["source.txt"],
        },
    }));
    let first = workspace.build(discovering.clone()).await.unwrap();
    assert!(first
        .result
        .outputs
        .contains_key(".struo/out/produced.struo-inputs"));
    std::fs::remove_file(workspace.blob_path(first.result.outputs[PRODUCED])).unwrap();

    workspace.build(discovering.clone()).await.unwrap();

    assert_eq!(workspace.read(".struo/out/consumed.txt"), "from-source");
    assert_eq!(workspace.runs(), 2, "the producer ran again exactly once");

    // A damaged record cannot vouch for the result it describes.
    let record = first.result.outputs[".struo/out/produced.struo-inputs"];
    std::fs::write(workspace.blob_path(record), b"garbage").unwrap();
    workspace.build(discovering).await.unwrap();
    assert_eq!(workspace.runs(), 3);
}

#[cfg(unix)]
#[tokio::test]
async fn a_producer_that_writes_different_bytes_fails_closed() {
    let workspace = Workspace::new();
    // Keyed identically on every run, but no longer reproduces its cached
    // bytes once it has run before: a consumer keyed on the cached bytes
    // must not be handed these.
    let drifting = format!(
        "if [ -f runs.log ]; then printf second > {PRODUCED}; else printf first > {PRODUCED}; fi; printf run >> runs.log"
    );
    let first = workspace.build(analysis(&drifting)).await.unwrap();
    std::fs::remove_file(workspace.blob_path(first.result.outputs[PRODUCED])).unwrap();

    let error = workspace.build(analysis(&drifting)).await.unwrap_err();

    assert_eq!(workspace.runs(), 2);
    assert!(
        format!("{error:#}").contains("different bytes than its cached result"),
        "{error:#}"
    );

    // The new result replaced the one whose bytes are gone, so another build
    // can use it instead of failing the same way.
    workspace.build(analysis(&drifting)).await.unwrap();
    assert_eq!(workspace.read(".struo/out/consumed.txt"), "second");
    assert_eq!(workspace.runs(), 2);
}

#[cfg(unix)]
#[tokio::test]
async fn restoring_a_cached_directory_waits_for_its_running_writer() {
    let workspace = Workspace::new();
    let produce = |command: &str| AnalysisResult {
        actions: vec![action(serde_json::json!({
            "identifier": "produce",
            "argv": ["/bin/sh", "-ec", command],
            "outputs": [".struo/out/build"],
            "clean_paths": [".struo/out/build"],
            "create_dirs": [".struo/out/build"],
            "cacheable": true,
        }))],
        provider: serde_json::json!({}),
        declared_outputs: Vec::new(),
        observations: AnalysisObservations::default(),
    };
    let cached = workspace
        .build(produce("printf cached > .struo/out/build/value"))
        .await
        .unwrap();
    let writing = produce(
        "printf fresh > .struo/out/build/value.part; touch started; \
         while [ ! -f release ]; do sleep 0.01; done; \
         mv .struo/out/build/value.part .struo/out/build/value",
    );
    let mut writer = Box::pin(workspace.build(writing));
    tokio::select! {
        result = &mut writer => panic!("writer finished before release: {result:?}"),
        () = async {
            while !workspace.path().join("started").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        } => {}
    }
    let producers = Producers::default();
    let repair = Repair {
        workspace: workspace.path(),
        cache: &workspace.cache,
        source_digest_cache: Some(&workspace.digests),
        resources: &workspace.resources,
        producers: &producers,
    };
    let mut restore = Box::pin(repair.restore(&cached.result));
    let early = tokio::time::timeout(Duration::from_millis(100), &mut restore).await;
    std::fs::write(workspace.path().join("release"), b"").unwrap();
    let (written, restored) = tokio::join!(writer, async {
        match early {
            Ok(result) => result,
            Err(_) => restore.await,
        }
    });
    written.expect("cache restoration deleted a running writer's temporary file");
    restored.unwrap();
    assert_eq!(workspace.read(".struo/out/build/value"), "cached");
}

#[cfg(unix)]
#[tokio::test]
async fn an_action_queued_behind_its_own_run_reuses_that_result() {
    let mut workspace = Workspace::new();
    workspace.resources = Arc::new(ResourcePool::new(struo_core::ResourceLimits::new(
        1,
        1 << 30,
    )));
    let command = format!("printf run >> runs.log; sleep 0.5; printf first > {PRODUCED}");
    let produce = || AnalysisResult {
        actions: vec![action(serde_json::json!({
            "identifier": "produce",
            "argv": ["/bin/sh", "-c", command],
            "outputs": [PRODUCED],
            "create_dirs": [".struo/out"],
            "cacheable": true,
        }))],
        provider: serde_json::json!({}),
        declared_outputs: Vec::new(),
        observations: AnalysisObservations::default(),
    };
    // The second build probes the cache while the first holds the only
    // execution slot, then waits for that slot, which the first releases
    // together with the action lock once it has stored its result.
    let queued = async {
        while workspace.runs() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        workspace.build(produce()).await
    };

    let (first, second) = tokio::join!(workspace.build(produce()), queued);

    first.unwrap();
    assert_eq!(workspace.runs(), 1, "the queued build ran the action again");
    assert_eq!(
        second.unwrap().per_action_outcomes[0].cache_state,
        EvidenceCacheState::Hit
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_cancelled_waiter_leaves_the_repair_running_and_it_is_not_run_twice() {
    let workspace = Workspace::new();
    let producers = Producers::default();
    let command = format!("sleep 1; printf first > {PRODUCED}; printf run >> runs.log");
    let first = workspace
        .build_with(analysis(&command), &producers, None)
        .await
        .unwrap();
    let digest = first.result.outputs[PRODUCED];
    workspace.lose(digest);

    let cancelled = tokio::time::timeout(
        Duration::from_millis(100),
        workspace.restore(&producers, digest),
    )
    .await;
    assert!(cancelled.is_err(), "the first waiter gave up");
    workspace.restore(&producers, digest).await.unwrap();

    assert_eq!(workspace.runs(), 2, "the repair ran once, for both waiters");
    assert_eq!(workspace.read(PRODUCED), "first");
}

#[cfg(unix)]
#[tokio::test]
async fn starting_over_waits_for_repairs_and_retries_what_a_lookup_may_help() {
    let workspace = Workspace::new();
    let producers = Producers::with_limits(RepairLimits {
        executions: 1,
        ..RepairLimits::default()
    })
    .for_build(true);
    let first = workspace
        .build_with(analysis(&counting("first")), &producers, None)
        .await
        .unwrap();
    let digest = first.result.outputs[PRODUCED];
    workspace.lose(digest);
    let recorded = producers.producer_of(PRODUCED, digest).unwrap();
    let missing = BTreeMap::from([("missing".to_string(), Digest::of_bytes(b"missing"))]);
    let producer = |inputs| Producer {
        target_id: recorded.target_id.clone(),
        verb: recorded.verb.clone(),
        index: recorded.index,
        identifier: recorded.identifier.clone(),
        report: ProducerReport::default(),
        action: producers
            .store_action(
                &recorded.action.load().unwrap().0,
                recorded.action.digest,
                &Inputs::default(),
            )
            .unwrap(),
        setup: None,
        inputs,
        outputs: recorded.outputs.clone(),
    };

    // Nobody recorded what makes `missing`, and the only task that waits for
    // this repair stops before it hears that.
    producers.record(producer(missing));
    let mut waiter = Box::pin(workspace.restore(&producers, digest));
    while lock(&producers.inner.repairs).is_empty() {
        assert!(futures::poll!(&mut waiter).is_pending());
        tokio::task::yield_now().await;
    }
    drop(waiter);
    // A source changed under this action, and the next run repeats it.
    producers.note_unkeyed(digest, Digest::of_bytes(b"changed"));
    producers.start_over().await;
    assert!(lock(&producers.inner.repairs).is_empty());
    assert_eq!(producers.later_key(digest), None);

    // The lookup found it, so the producer has all it needs.
    producers.record(producer(BTreeMap::new()));
    workspace.restore(&producers, digest).await.unwrap();
    assert_eq!(workspace.read(PRODUCED), "first");
    assert_eq!(workspace.runs(), 2);
}

/// The command may write files it doesn't declare, which a step before it
/// removes again.
#[tokio::test]
async fn starting_over_runs_an_uncached_command_again() {
    let workspace = Workspace::new();
    let producers = Producers::default().for_build(true);
    std::fs::write(workspace.path().join("stamp"), "done").unwrap();
    let runs = std::cell::Cell::new(0);
    let run = async || {
        let command = async || {
            runs.set(runs.get() + 1);
            Ok(single_output("stamp", Digest::of_bytes(b"done")))
        };
        producers
            .run_uncached_once(workspace.path(), Digest::of_bytes(b"command"), command)
            .await
            .unwrap();
        runs.get()
    };

    assert_eq!(run().await, 1);
    assert_eq!(run().await, 1, "another target declares it too");
    producers.start_over().await;
    assert_eq!(run().await, 2);
}

/// The next run removes and replaces outputs again, in its own order.
#[cfg(unix)]
#[tokio::test]
async fn starting_over_forgets_which_outputs_are_on_disk_and_who_wrote_them() {
    let workspace = Workspace::new();
    let producers = Producers::default().for_build(true);
    let lease = struo_core::WorkspaceExecutionLease::acquire(workspace.path(), true)
        .await
        .unwrap();
    producers.set_local_reuse(lease, None);
    let first = workspace
        .build_with(analysis(&counting("first")), &producers, None)
        .await
        .unwrap();
    let digest = first.result.outputs[PRODUCED];
    workspace.restore(&producers, digest).await.unwrap();
    let replaced = single_output(PRODUCED, Digest::of_bytes(b"replaced"));
    producers.note_written(&replaced.outputs);

    producers.start_over().await;
    workspace.lose(digest);
    workspace.restore(&producers, digest).await.unwrap();
    assert_eq!(workspace.read(PRODUCED), "first");
    assert_eq!(workspace.runs(), 2);
}

/// The next run may run a command here that this one restored, and then no
/// failure can blame the cache for it.
#[tokio::test]
async fn starting_over_forgets_which_commands_another_machine_ran() {
    let producers = Producers::default().for_build(true);
    producers.restored().insert(
        "install".to_owned(),
        super::super::restored::Commands::default(),
    );
    producers.start_over().await;
    assert!(producers.restored().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn a_repair_that_runs_out_of_time_fails_and_is_not_attempted_again() {
    let workspace = Workspace::new();
    let producers = Producers::with_limits(RepairLimits {
        deadline: Some(Duration::from_millis(300)),
        ..RepairLimits::default()
    });
    let command = format!(
        "printf run >> runs.log; if [ -f slow ]; then sleep 30; fi; printf first > {PRODUCED}"
    );
    let first = workspace
        .build_with(analysis(&command), &producers, None)
        .await
        .unwrap();
    let digest = first.result.outputs[PRODUCED];
    workspace.lose(digest);
    std::fs::write(workspace.path().join("slow"), b"").unwrap();

    let started = Instant::now();
    let error = workspace.restore(&producers, digest).await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(
        format!("{error:#}").contains("did not finish within"),
        "{error:#}"
    );
    std::fs::remove_file(workspace.path().join("slow")).unwrap();
    let again = workspace.restore(&producers, digest).await.unwrap_err();

    assert!(
        format!("{again:#}").contains("did not finish within"),
        "{again:#}"
    );
    assert_eq!(
        workspace.runs(),
        2,
        "the timed-out repair is never run again"
    );
    assert!(!workspace.path().join(PRODUCED).exists());
}

#[cfg(unix)]
#[tokio::test]
async fn an_exhausted_repair_budget_fails_without_running_the_producer() {
    let workspace = Workspace::new();
    let producers = Producers::with_limits(RepairLimits {
        executions: 0,
        ..RepairLimits::default()
    });
    let first = workspace
        .build_with(analysis(&counting("first")), &producers, None)
        .await
        .unwrap();
    let digest = first.result.outputs[PRODUCED];
    workspace.lose(digest);

    let error = workspace.restore(&producers, digest).await.unwrap_err();

    assert!(
        format!("{error:#}").contains("faster than it can be repaired"),
        "{error:#}"
    );
    assert_eq!(workspace.runs(), 1);
}

#[tokio::test]
async fn producers_that_need_each_other_fail_instead_of_waiting_forever() {
    let workspace = Workspace::new();
    let producers = Producers::default();
    let (left, right) = (".struo/out/left", ".struo/out/right");
    let (left_digest, right_digest) = (Digest::of_bytes(b"left"), Digest::of_bytes(b"right"));
    let producer = |name: &str, output: (&str, Digest), input: (&str, Digest)| {
        let declared = action(serde_json::json!({
            "identifier": name,
            "argv": ["/bin/sh", "-c", format!("printf {name} > {}", output.0)],
            "outputs": [output.0],
            "cacheable": true,
        }));
        Producer {
            target_id: "tools/recovering".to_string(),
            verb: "build".to_string(),
            index: 0,
            identifier: name.to_string(),
            report: ProducerReport::default(),
            action: {
                let action = super::super::declared_to_action(
                    workspace.path(),
                    &declared,
                    Digest::of_bytes(b"modules"),
                    &[],
                    SandboxMode::Off,
                )
                .unwrap();
                producers
                    .store_action(&action, action.digest(), &Inputs::default())
                    .unwrap()
            },
            setup: None,
            inputs: BTreeMap::from([(input.0.to_string(), input.1)]),
            outputs: BTreeMap::from([(output.0.to_string(), output.1)]),
        }
    };
    producers.record(producer("left", (left, left_digest), (right, right_digest)));
    producers.record(producer(
        "right",
        (right, right_digest),
        (left, left_digest),
    ));
    let resources = Arc::clone(&workspace.resources);
    let repair = Repair {
        workspace: workspace.path(),
        cache: &workspace.cache,
        source_digest_cache: None,
        resources: &resources,
        producers: &producers,
    };

    let error = tokio::time::timeout(
        Duration::from_secs(10),
        repair.restore(&single_output(left, left_digest)),
    )
    .await
    .expect("a cycle is refused rather than awaited")
    .unwrap_err();

    assert!(format!("{error:#}").contains("form a cycle"), "{error:#}");
    assert!(!workspace.path().join(left).exists());
}

#[cfg(unix)]
#[tokio::test]
async fn ordered_pending_inputs_reassert_current_bytes_after_producer_repair() {
    use super::super::{pending_outputs, AvailableInput, PendingResults};

    for repair_in_first_pass in [false, true] {
        let workspace = Workspace::new();
        let producers = Producers::default();
        let old = workspace.cache.put_blob(b"old").await.unwrap();
        let current = workspace.cache.put_blob(b"current").await.unwrap();
        std::fs::write(workspace.path().join("a.txt"), b"a:old").unwrap();
        let produced = struo_core::capture_outputs_admitted(
            &[struo_core::WorkspacePath::from_package_relative("", "a.txt").unwrap()],
            workspace.path(),
            &workspace.cache,
            struo_core::OutputSymlinkMode::default(),
            None,
        )
        .await
        .unwrap()["a.txt"];
        std::fs::remove_file(workspace.path().join("a.txt")).unwrap();
        std::fs::remove_file(workspace.blob_path(produced)).unwrap();
        std::fs::write(workspace.path().join("z.txt"), b"old").unwrap();
        let declared = action(serde_json::json!({
            "identifier": "produce-a",
            "argv": ["/bin/sh", "-c", "printf a: > a.txt; cat z.txt >> a.txt; printf run >> runs.log"],
            "inputs": ["z.txt"],
            "outputs": ["a.txt"],
        }));
        let command = super::super::declared_to_action(
            workspace.path(),
            &declared,
            Digest::of_bytes(b"modules"),
            &[],
            SandboxMode::Off,
        )
        .unwrap();
        producers.record(Producer {
            target_id: "tools/recovering".into(),
            verb: "build".into(),
            index: 0,
            identifier: "produce-a".into(),
            report: ProducerReport::default(),
            action: producers
                .store_action(&command, command.digest(), &Inputs::default())
                .unwrap(),
            setup: None,
            inputs: BTreeMap::from([("z.txt".into(), old)]),
            outputs: BTreeMap::from([("a.txt".into(), produced)]),
        });
        let mut pending = vec![single_output("z.txt", current)];
        if repair_in_first_pass {
            pending.push(single_output("a.txt", produced));
        }
        let available = BTreeMap::from([
            (
                "a.txt".into(),
                AvailableInput {
                    blob_digest: produced,
                    same_target: true,
                    materialized: false,
                },
            ),
            (
                "z.txt".into(),
                AvailableInput {
                    blob_digest: current,
                    same_target: true,
                    materialized: false,
                },
            ),
        ]);
        let consumer = action(serde_json::json!({
            "inputs": ["a.txt", "z.txt"],
            "outputs": ["copy.txt"],
            "depends_on_prior_actions": true,
        }));
        let repair = Repair {
            workspace: workspace.path(),
            cache: &workspace.cache,
            source_digest_cache: None,
            resources: &workspace.resources,
            producers: &producers,
        };
        pending_outputs::restore_admitted(
            &repair,
            PendingResults {
                restored_at_end: &pending,
                intermediate: &[],
            },
            &available,
            &consumer,
        )
        .await
        .unwrap();

        assert!(repair.has_repairs());
        assert_eq!(workspace.runs(), 1);
        assert_eq!(workspace.read("a.txt"), "a:old");
        assert_eq!(
            workspace.read("z.txt"),
            "current",
            "repair_in_first_pass={repair_in_first_pass}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_repair_is_reported_as_another_attempt_of_the_same_action() {
    let workspace = Workspace::new();
    let producers = Producers::default();
    let bus = RunEventBus::new(1024);
    let mut events = bus.subscribe();
    let mut reported = analysis(&counting("first"));
    reported.actions[0].display_name = Some("Produce the file".to_string());
    reported.actions[0].source_files = vec!["src/produced.in".to_string()];
    let first = workspace
        .build_with(reported, &producers, Some(&bus))
        .await
        .unwrap();
    let digest = first.result.outputs[PRODUCED];
    workspace.lose(digest);
    while events.try_recv().is_ok() {}

    workspace.restore(&producers, digest).await.unwrap();

    let mut started = None;
    let mut completed = None;
    while let Ok(event) = events.try_recv() {
        match event {
            RunEvent::ActionAttemptStarted {
                attempt,
                action_index,
                ..
            } => {
                started = Some((attempt, action_index));
            }
            RunEvent::ActionCompleted {
                identifier,
                display_name,
                source_files,
                selected_attempt,
                was_cached,
                cache_key,
                ..
            } => {
                completed = Some((
                    identifier,
                    display_name,
                    source_files,
                    selected_attempt,
                    was_cached,
                    cache_key,
                ));
            }
            _ => {}
        }
    }
    assert_eq!(started, Some((REPAIR_ATTEMPT, 0)));
    let (identifier, display_name, source_files, selected_attempt, was_cached, cache_key) =
        completed.expect("the repair completed as an action");
    assert_eq!(identifier.as_deref(), Some("produce"));
    assert_eq!(display_name.as_deref(), Some("Produce the file"));
    assert_eq!(source_files, ["src/produced.in"]);
    assert_eq!(selected_attempt, REPAIR_ATTEMPT);
    assert!(!was_cached);
    assert_eq!(
        cache_key,
        first.per_action_outcomes[0].action_digest.to_string()
    );
}

#[tokio::test]
async fn shared_uncached_result_is_reused_only_while_its_outputs_are_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path();
    let cache = CacheProvider::Local(struo_cas::Cas::open(workspace.join("cas")));
    let write = struo_core::Action::WriteFile {
        path: struo_core::WorkspacePath::try_from("out/shared").unwrap(),
        bytes: bytes::Bytes::from_static(b"shared"),
        input_digest: None,
    };
    let producers = Producers::default();
    let runs = AtomicUsize::new(0);
    let run = || async {
        runs.fetch_add(1, Ordering::SeqCst);
        super::super::uncached::run_uncached_action(&write, workspace, &cache, false).await
    };
    let digest = write.digest();
    producers
        .run_uncached_once(workspace, digest, run)
        .await
        .unwrap();
    producers
        .run_uncached_once(workspace, digest, run)
        .await
        .unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    std::fs::write(workspace.join("out/shared"), "replaced").unwrap();
    producers
        .run_uncached_once(workspace, digest, run)
        .await
        .unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    assert_eq!(
        std::fs::read_to_string(workspace.join("out/shared")).unwrap(),
        "shared"
    );
}
