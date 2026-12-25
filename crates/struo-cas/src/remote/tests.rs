use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use object_store::memory::InMemory;
use object_store::path::Path as ObjectPath;
use object_store::ObjectStoreExt;
use tempfile::TempDir;

use super::*;
use crate::CacheProvider;

#[derive(Debug, Default)]
struct Recorded {
    puts: Vec<String>,
    fail_reads: Option<ErrorKind>,
}

/// An in-memory bucket that records writes and can refuse reads.
#[derive(Debug)]
struct Bucket {
    inner: ObjectStoreRemote,
    state: Mutex<Recorded>,
}

impl Bucket {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: ObjectStoreRemote::new(
                Arc::new(InMemory::new()),
                ObjectPath::from("p"),
                "memory",
            ),
            state: Mutex::default(),
        })
    }

    fn puts(&self) -> Vec<String> {
        self.state.lock().unwrap().puts.clone()
    }

    fn check_reads(&self) -> Result<()> {
        match self.state.lock().unwrap().fail_reads {
            Some(kind) => Err(Error::remote("memory", "get", kind, "injected")),
            None => Ok(()),
        }
    }
}

#[async_trait::async_trait]
impl RemoteStore for Bucket {
    fn provider(&self) -> &'static str {
        "memory"
    }
    async fn head(&self, key: &str) -> Result<Option<u64>> {
        self.check_reads()?;
        self.inner.head(key).await
    }
    async fn get(&self, key: &str) -> Result<Option<RemoteBody>> {
        self.check_reads()?;
        self.inner.get(key).await
    }
    async fn put_bytes(&self, key: &str, bytes: Bytes) -> Result<()> {
        self.state.lock().unwrap().puts.push(key.to_string());
        self.inner.put_bytes(key, bytes).await
    }
    async fn put_file(&self, key: &str, path: &Path, size: u64) -> Result<()> {
        self.state.lock().unwrap().puts.push(key.to_string());
        self.inner.put_file(key, path, size).await
    }
    fn upload_memory(&self, size: u64) -> u64 {
        self.inner.upload_memory(size)
    }
}

fn client(root: &TempDir, bucket: &Arc<Bucket>, access: RemoteAccess) -> CacheProvider {
    CacheProvider::remote(
        root.path(),
        Arc::clone(bucket) as Arc<dyn RemoteStore>,
        access,
    )
}

fn result_with(stdout: Digest, output: Digest) -> ActionResult {
    ActionResult {
        exit_code: 3,
        stdout: Some(stdout),
        stderr: None,
        outputs: BTreeMap::from([("out/bin".to_string(), output)]),
    }
}

#[tokio::test]
async fn published_records_remain_readable_at_the_size_limit() {
    // One output with a 64-character digest, without escaped path characters.
    let overhead = r#"{"exit_code":0,"outputs":{"":""}}"#.len() + 64;
    for size in [
        MAX_ACTION_RECORD_BYTES - 1,
        MAX_ACTION_RECORD_BYTES,
        MAX_ACTION_RECORD_BYTES + 1,
    ] {
        let bucket = Bucket::new();
        let (first_root, second_root) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let writer = client(&first_root, &bucket, RemoteAccess::ReadWrite);
        let reader = client(&second_root, &bucket, RemoteAccess::ReadWrite);
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([(
                "x".repeat(usize::try_from(size).unwrap() - overhead),
                Digest::of_bytes(&[]),
            )]),
        };
        let action = Digest::of_bytes(&size.to_le_bytes());
        writer.put_action_result(&action, &result).await.unwrap();
        assert!(writer
            .lookup_action_result(&action)
            .await
            .unwrap()
            .is_some());
        let hit = reader.lookup_action_result(&action).await.unwrap();
        if size <= MAX_ACTION_RECORD_BYTES {
            assert_eq!(bucket.head(&action_key(&action)).await.unwrap(), Some(size));
            let hit = hit.expect("published record must be readable by a fresh client");
            assert!(hit.blobs_available);
            assert_eq!(hit.result, result);
        } else {
            assert!(
                hit.is_none(),
                "oversized record must stay local, not poison remote reads"
            );
            assert!(bucket.puts().is_empty());
        }
    }
}

#[tokio::test]
async fn a_second_client_reuses_published_results_and_content() {
    let bucket = Bucket::new();
    let (first_root, second_root) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let first = client(&first_root, &bucket, RemoteAccess::ReadWrite);
    // Larger than one multipart part, so the streamed upload path runs.
    let large: Vec<u8> = (0..9 * 1024 * 1024 + 17_u32)
        .map(|i| (i % 251) as u8)
        .collect();
    let output = first.put_stream(&large[..]).await.unwrap();
    let stdout = first.put_blob(b"log line").await.unwrap();
    let action = Digest::of_bytes(b"action");
    first
        .put_action_result(&action, &result_with(stdout, output))
        .await
        .unwrap();

    let puts = bucket.puts();
    assert_eq!(
        puts.last(),
        Some(&action_key(&action)),
        "record must be last: {puts:?}"
    );
    assert!(puts.contains(&blob_key(&output)), "{puts:?}");

    let second = client(&second_root, &bucket, RemoteAccess::ReadWrite);
    let hit = second.lookup_action_result(&action).await.unwrap().unwrap();
    assert!(hit.blobs_available);
    assert_eq!(hit.result, result_with(stdout, output));
    let restored = second_root.path().join("restored");
    second.copy_blob_to_file(&output, &restored).await.unwrap();
    assert_eq!(std::fs::read(&restored).unwrap(), large);
    assert_eq!(second.get_blob(&stdout).await.unwrap(), b"log line");
    assert!(second.has_local_blob(&output).await.unwrap());
}

#[tokio::test]
async fn evicted_content_makes_a_remote_result_a_miss() {
    let bucket = Bucket::new();
    let (first_root, second_root) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let first = client(&first_root, &bucket, RemoteAccess::ReadWrite);
    let stdout = first.put_blob(b"stdout").await.unwrap();
    let output = first.put_blob(b"output").await.unwrap();
    let action = Digest::of_bytes(b"action");
    first
        .put_action_result(&action, &result_with(stdout, output))
        .await
        .unwrap();
    bucket
        .inner
        .store
        .delete(&bucket.inner.location(&blob_key(&output)))
        .await
        .unwrap();

    let second = client(&second_root, &bucket, RemoteAccess::ReadWrite);
    assert!(second
        .lookup_action_result(&action)
        .await
        .unwrap()
        .is_none());
    let error = second
        .copy_blob_to_file(&output, &second_root.path().join("x"))
        .await
        .unwrap_err();
    assert!(error.is_not_found(), "{error}");
    assert!(!second.has_blob(&output).await.unwrap());
}

#[tokio::test]
async fn output_publication_preserves_deduplication_size_policy_and_read_only() {
    let bucket = Bucket::new();
    let root = TempDir::new().unwrap();
    let writer = client(&root, &bucket, RemoteAccess::ReadWrite);
    let local = writer.local_tier();
    let first = local.put_blob(b"first output").await.unwrap();
    let second = local.put_blob(b"second output").await.unwrap();
    let large = local.put_blob(&vec![0; 8 * 1024 * 1024 + 1]).await.unwrap();
    writer
        .publish_blobs(&[first, second, first, large])
        .await
        .unwrap();
    assert_eq!(bucket.puts().len(), 2);
    let fresh = TempDir::new().unwrap();
    let reader = client(&fresh, &bucket, RemoteAccess::ReadOnly);
    assert_eq!(reader.get_blob(&first).await.unwrap(), b"first output");
    assert_eq!(reader.get_blob(&second).await.unwrap(), b"second output");
    assert!(!reader.has_blob(&large).await.unwrap());
    let private = reader
        .local_tier()
        .put_blob(b"private output")
        .await
        .unwrap();
    reader.publish_blobs(&[private]).await.unwrap();
    assert_eq!(bucket.puts().len(), 2);
    assert!(bucket.head(&blob_key(&private)).await.unwrap().is_none());
    bucket
        .inner
        .store
        .delete(&bucket.inner.location(&blob_key(&first)))
        .await
        .unwrap();
    writer.publish_blobs(&[first, second]).await.unwrap();
    assert_eq!(bucket.puts().len(), 3);
    assert!(bucket.head(&blob_key(&first)).await.unwrap().is_some());
}

#[tokio::test]
async fn content_that_does_not_match_its_key_is_rejected() {
    let bucket = Bucket::new();
    let root = TempDir::new().unwrap();
    let claimed = Digest::of_bytes(b"expected bytes");
    for body in [&b"tampered bytes"[..], &b"expected byte"[..]] {
        bucket
            .inner
            .put_bytes(&blob_key(&claimed), Bytes::copy_from_slice(body))
            .await
            .unwrap();
        let provider = client(&root, &bucket, RemoteAccess::ReadWrite);
        let error = provider.get_blob(&claimed).await.unwrap_err();
        assert!(error.is_corrupt(), "{error}");
        assert!(!provider.has_local_blob(&claimed).await.unwrap());
    }
}

#[tokio::test]
async fn refused_reads_are_errors_not_misses() {
    let bucket = Bucket::new();
    let root = TempDir::new().unwrap();
    let provider = client(&root, &bucket, RemoteAccess::ReadWrite);
    bucket.state.lock().unwrap().fail_reads = Some(ErrorKind::Refused);
    let error = provider
        .lookup_action_result(&Digest::of_bytes(b"action"))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Refused);
    let error = provider
        .has_blob(&Digest::of_bytes(b"blob"))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Refused);
}

#[tokio::test]
async fn a_store_without_a_credential_leaves_the_cache_on_its_local_tier() {
    let bucket = Bucket::new();
    let root = TempDir::new().unwrap();
    let provider = client(&root, &bucket, RemoteAccess::ReadWrite);
    bucket.state.lock().unwrap().fail_reads = Some(ErrorKind::Unauthenticated);
    let action = Digest::of_bytes(b"action");

    assert!(provider
        .lookup_action_result(&action)
        .await
        .unwrap()
        .is_none());
    assert!(!provider.has_blob(&Digest::of_bytes(b"blob")).await.unwrap());
    let stdout = provider.put_blob(b"stdout").await.unwrap();
    let output = provider.put_stream(&b"output"[..]).await.unwrap();
    let result = result_with(stdout, output);
    provider.put_action_result(&action, &result).await.unwrap();

    assert!(bucket.puts().is_empty(), "{:?}", bucket.puts());
    assert_eq!(
        provider.get_action_result(&action).await.unwrap(),
        Some(result)
    );
}

#[tokio::test]
async fn a_cache_built_without_a_credential_uses_its_local_tier() {
    let root = TempDir::new().unwrap();
    let missing = Error::remote(
        "http",
        "read credential",
        ErrorKind::Unauthenticated,
        "environment variable `CACHE_TOKEN` is not set",
    );
    let provider = CacheProvider::without_credential(root.path(), &missing);
    let action = Digest::of_bytes(b"action");
    let recorder = Arc::new(crate::transfer::Recorder::default());

    let result = crate::transfer::observe(recorder.clone(), async {
        assert!(provider
            .lookup_action_result(&action)
            .await
            .unwrap()
            .is_none());
        let stdout = provider.put_blob(b"stdout").await.unwrap();
        let output = provider.put_stream(&b"output"[..]).await.unwrap();
        let result = result_with(stdout, output);
        provider.put_action_result(&action, &result).await.unwrap();
        provider.publish_blobs(&[stdout, output]).await.unwrap();
        result
    })
    .await;

    assert!(
        recorder.transfers().is_empty(),
        "{:?}",
        recorder.transfers()
    );
    assert!(!provider.has_remote());
    assert_eq!(
        provider.get_action_result(&action).await.unwrap(),
        Some(result)
    );
    let error = provider.missing_credential().unwrap();
    assert!(error.to_string().contains("CACHE_TOKEN"), "{error}");
}

#[tokio::test]
async fn read_only_clients_never_publish() {
    let bucket = Bucket::new();
    let root = TempDir::new().unwrap();
    let provider = client(&root, &bucket, RemoteAccess::ReadOnly);
    let stdout = provider.put_blob(b"stdout").await.unwrap();
    let output = provider.put_stream(&b"output"[..]).await.unwrap();
    let action = Digest::of_bytes(b"action");
    provider
        .put_action_result(&action, &result_with(stdout, output))
        .await
        .unwrap();
    assert!(bucket.puts().is_empty());
    assert!(provider
        .lookup_action_result(&action)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn a_record_is_not_published_when_its_content_upload_fails() {
    let bucket = Bucket::new();
    let root = TempDir::new().unwrap();
    let provider = client(&root, &bucket, RemoteAccess::ReadWrite);
    let output = provider.put_blob(b"output").await.unwrap();
    let missing = Digest::of_bytes(b"never stored locally");
    let action = Digest::of_bytes(b"action");
    provider
        .put_action_result(&action, &result_with(missing, output))
        .await
        .unwrap();
    assert!(!bucket.puts().contains(&action_key(&action)));
}

#[tokio::test]
async fn downloads_larger_than_the_staging_budget_are_exhausted() {
    let bucket = Bucket::new();
    let (first_root, second_root) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let digest = client(&first_root, &bucket, RemoteAccess::ReadWrite)
        .put_blob(&vec![7; 64 * 1024])
        .await
        .unwrap();
    let second = client(&second_root, &bucket, RemoteAccess::ReadWrite)
        .with_transfer_budget(TransferBudget::new(64 * 1024 * 1024, 64 * 1024));
    let error = second.get_blob(&digest).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Exhausted);
}

#[tokio::test]
async fn directory_stores_round_trip_multipart_uploads() {
    let directory = TempDir::new().unwrap();
    let url = format!("file://{}/cache", directory.path().display());
    let remote = ObjectStoreRemote::from_url(&url, &BTreeMap::new()).unwrap();
    let source = directory.path().join("source");
    let bytes: Vec<u8> = (0..8 * 1024 * 1024 + 3_u32)
        .map(|i| (i % 13) as u8)
        .collect();
    std::fs::write(&source, &bytes).unwrap();
    remote
        .put_file("cas/abc", &source, bytes.len() as u64)
        .await
        .unwrap();
    assert_eq!(
        remote.head("cas/abc").await.unwrap(),
        Some(bytes.len() as u64)
    );
    assert_eq!(remote.head("cas/missing").await.unwrap(), None);
    assert!(remote.get("cas/missing").await.unwrap().is_none());
    let stored = std::fs::read(directory.path().join("cache/v2/cas/abc")).unwrap();
    assert!(stored.starts_with(crate::blob::ZSTD_BLOB_MAGIC));
    assert!(
        stored.len() < bytes.len() / 4,
        "{} stored bytes",
        stored.len()
    );
    let mut body = remote.get("cas/abc").await.unwrap().unwrap();
    assert_eq!(body.size, bytes.len() as u64);
    let mut restored = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut body.reader, &mut restored)
        .await
        .unwrap();
    assert_eq!(restored, bytes);

    let record = br#"{"exit_code":0}"#.to_vec();
    remote
        .put_bytes("ac/abc", Bytes::from(record.clone()))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(directory.path().join("cache/v2/ac/abc")).unwrap(),
        record
    );
    assert_eq!(
        remote.head("ac/abc").await.unwrap(),
        Some(record.len() as u64)
    );
}

#[tokio::test]
async fn a_blob_object_without_its_header_is_corrupt_not_a_miss() {
    let directory = TempDir::new().unwrap();
    let url = format!("file://{}/cache", directory.path().display());
    let remote = ObjectStoreRemote::from_url(&url, &BTreeMap::new()).unwrap();
    std::fs::create_dir_all(directory.path().join("cache/v2/cas")).unwrap();
    std::fs::write(directory.path().join("cache/v2/cas/abc"), b"raw bytes").unwrap();
    assert_eq!(
        remote.head("cas/abc").await.unwrap_err().kind(),
        ErrorKind::Corrupt
    );
    assert_eq!(
        remote.get("cas/abc").await.err().unwrap().kind(),
        ErrorKind::Corrupt
    );
}

#[test]
fn the_environment_can_only_narrow_access() {
    let resolve = |configured, env| RemoteAccess::resolve(configured, env).unwrap();
    assert_eq!(resolve(false, None), RemoteAccess::ReadWrite);
    assert_eq!(resolve(false, Some("1")), RemoteAccess::ReadOnly);
    assert_eq!(resolve(true, Some("0")), RemoteAccess::ReadOnly);
    assert_eq!(
        RemoteAccess::resolve(false, Some("yes"))
            .unwrap_err()
            .kind(),
        ErrorKind::Misconfigured
    );
}

#[derive(Debug, Default)]
struct BatchCountingState {
    heads: Vec<String>,
    head_batches: Vec<Vec<String>>,
    puts: Vec<String>,
    fail_batch: bool,
}

#[derive(Debug)]
struct BatchCountingStore {
    inner: ObjectStoreRemote,
    state: Mutex<BatchCountingState>,
}

impl BatchCountingStore {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: ObjectStoreRemote::new(
                Arc::new(InMemory::new()),
                ObjectPath::from("p"),
                "memory",
            ),
            state: Mutex::default(),
        })
    }
}

#[async_trait::async_trait]
impl RemoteStore for BatchCountingStore {
    fn provider(&self) -> &'static str {
        "memory"
    }
    fn max_head_batch_keys(&self) -> usize {
        64
    }
    async fn head(&self, key: &str) -> Result<Option<u64>> {
        self.state.lock().unwrap().heads.push(key.to_string());
        self.inner.head(key).await
    }
    async fn head_many(&self, keys: &[String]) -> Result<Vec<Option<u64>>> {
        self.state.lock().unwrap().head_batches.push(keys.to_vec());
        if self.state.lock().unwrap().fail_batch {
            return Err(Error::remote(
                "memory",
                "head_many",
                ErrorKind::Unavailable,
                "injected",
            ));
        }
        let mut results = Vec::with_capacity(keys.len());
        for key in keys {
            results.push(self.inner.head(key).await?);
        }
        Ok(results)
    }
    async fn get(&self, key: &str) -> Result<Option<RemoteBody>> {
        self.inner.get(key).await
    }
    async fn put_bytes(&self, key: &str, bytes: Bytes) -> Result<()> {
        self.state.lock().unwrap().puts.push(key.to_string());
        self.inner.put_bytes(key, bytes).await
    }
    async fn put_file(&self, key: &str, path: &Path, size: u64) -> Result<()> {
        self.state.lock().unwrap().puts.push(key.to_string());
        self.inner.put_file(key, path, size).await
    }
    fn upload_memory(&self, size: u64) -> u64 {
        self.inner.upload_memory(size)
    }
}

#[tokio::test]
async fn deferred_publication_preserves_unrelated_blobs_when_local_content_is_missing() {
    let root = TempDir::new().unwrap();
    let store = BatchCountingStore::new();
    let local = Cas::open(root.path());
    let present = local.put_blob(b"available").await.unwrap();
    let missing = Digest::of_bytes(b"evicted");
    let cache =
        RemoteCache::new(local, store.clone(), RemoteAccess::ReadWrite).deferring_publication();
    cache.publish_local_blobs(&[missing, present]).await;
    cache.flush_publications().await;
    assert_eq!(store.state.lock().unwrap().puts, [blob_key(&present)]);
}

#[tokio::test]
async fn deferred_publication_checks_individual_keys_after_a_failed_batch_lookup() {
    let root = TempDir::new().unwrap();
    let store = BatchCountingStore::new();
    let base = RemoteCache::new(
        Cas::open(root.path()),
        store.clone(),
        RemoteAccess::ReadWrite,
    );
    let existing = base.put_blob(b"existing").await.unwrap();
    let new = base.local.put_blob(b"new").await.unwrap();
    *store.state.lock().unwrap() = BatchCountingState {
        fail_batch: true,
        ..Default::default()
    };
    let cache = base.deferring_publication();
    cache.publish_local_blobs(&[existing, new]).await;
    cache.flush_publications().await;
    let state = store.state.lock().unwrap();
    assert_eq!(state.head_batches.len(), 1);
    assert_eq!(state.heads.len(), 2);
    assert_eq!(state.puts, [blob_key(&new)]);
}

#[tokio::test]
async fn local_fallback_reports_no_uploads() {
    for deferred in [false, true] {
        let root = TempDir::new().unwrap();
        let bucket = Bucket::new();
        bucket.state.lock().unwrap().fail_reads = Some(ErrorKind::Unauthenticated);
        let mut cache = client(&root, &bucket, RemoteAccess::ReadWrite);
        if deferred {
            cache = cache.deferring_publication();
        }
        let recorder = Arc::new(transfer::Recorder::default());
        transfer::observe(recorder.clone(), cache.put_blob(b"local"))
            .await
            .unwrap();
        cache.flush_publications().await;
        assert!(bucket.puts().is_empty());
        assert!(recorder.transfers().is_empty());
    }
}

#[tokio::test]
async fn unobserved_duplicate_does_not_hide_an_observed_upload() {
    let root = TempDir::new().unwrap();
    let local = Cas::open(root.path());
    let digest = local.put_blob(b"shared").await.unwrap();
    let cache =
        RemoteCache::new(local, Bucket::new(), RemoteAccess::ReadWrite).deferring_publication();
    let recorder = Arc::new(transfer::Recorder::default());
    cache.publish_local_blob(&digest).await;
    transfer::observe(recorder.clone(), cache.publish_local_blob(&digest)).await;
    cache.flush_publications().await;
    assert_eq!(recorder.transfers().len(), 1);
}

#[tokio::test]
async fn deferred_publication_reports_each_upload_to_its_observer() {
    let root = TempDir::new().unwrap();
    let cache = client(&root, &Bucket::new(), RemoteAccess::ReadWrite).deferring_publication();
    let first = Arc::new(transfer::Recorder::default());
    let second = Arc::new(transfer::Recorder::default());
    let a = transfer::observe(first.clone(), cache.put_blob(b"first"))
        .await
        .unwrap();
    let b = transfer::observe(second.clone(), cache.put_blob(b"second"))
        .await
        .unwrap();
    cache.flush_publications().await;
    for (recorder, digest, size) in [(first, a, 5), (second, b, 6)] {
        let transfers = recorder.transfers();
        assert_eq!(transfers.len(), 1);
        assert_eq!(transfers[0].direction, TransferDirection::Upload);
        assert_eq!(transfers[0].digest, digest);
        assert_eq!(transfers[0].size_bytes, size);
    }
}

#[tokio::test]
async fn deferred_publication_batches_heads_and_repairs_evicted_blobs() {
    let store = BatchCountingStore::new();
    let writer_root = TempDir::new().unwrap();
    let base = CacheProvider::remote(writer_root.path(), store.clone(), RemoteAccess::ReadWrite);
    let deferred = base.deferring_publication();

    let shared = deferred.put_blob(&vec![42; 256 * 1024]).await.unwrap();
    let mut actions = Vec::new();
    for index in 0..5u8 {
        let unique = deferred
            .put_blob(format!("unique output {index}").as_bytes())
            .await
            .unwrap();
        let action = Digest::of_bytes(format!("action-{index}").as_bytes());
        let result = ActionResult {
            exit_code: 0,
            stdout: Some(shared),
            stderr: None,
            outputs: BTreeMap::from([("out.txt".to_string(), unique)]),
        };
        deferred.put_action_result(&action, &result).await.unwrap();
        actions.push((action, result));
    }
    deferred.flush_publications().await;

    store
        .inner
        .store
        .delete(&store.inner.location(&blob_key(&shared)))
        .await
        .unwrap();
    let reused_action = Digest::of_bytes(b"action-reused");
    let reused_result = ActionResult {
        exit_code: 0,
        stdout: Some(shared),
        stderr: None,
        outputs: actions[0].1.outputs.clone(),
    };
    deferred
        .put_action_result(&reused_action, &reused_result)
        .await
        .unwrap();
    deferred.flush_publications().await;

    {
        let observed = store.state.lock().unwrap();
        assert!(
            observed.heads.is_empty(),
            "deferred publication should use batched head_many instead of individual HEADs: {:?}",
            observed.heads
        );
        assert!(observed.head_batches.iter().any(|keys| keys.len() > 1));
        let blob_puts: Vec<_> = observed
            .puts
            .iter()
            .filter(|key| key.starts_with("cas/"))
            .collect();
        assert_eq!(
            blob_puts.len(),
            7,
            "only the evicted blob needs a second upload: {blob_puts:?}"
        );
        let action_puts: Vec<_> = observed
            .puts
            .iter()
            .filter(|key| key.starts_with("ac/"))
            .collect();
        assert_eq!(action_puts.len(), 6);
    }

    let reader_root = TempDir::new().unwrap();
    let reader = CacheProvider::remote(reader_root.path(), store, RemoteAccess::ReadOnly);
    for (action, expected) in &actions {
        let hit = reader.lookup_action_result(action).await.unwrap().unwrap();
        assert_eq!(&hit.result, expected);
    }
    let hit = reader
        .lookup_action_result(&reused_action)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hit.result, reused_result);
}
