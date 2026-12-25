use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;

#[derive(Debug, Default)]
struct Store {
    active: AtomicUsize,
    peak: AtomicUsize,
    gets: AtomicUsize,
    puts: AtomicUsize,
    pending: bool,
    writers: std::sync::Mutex<Vec<tokio::io::DuplexStream>>,
}

impl Store {
    async fn request(&self) {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(active, Ordering::SeqCst);
        tokio::task::yield_now().await;
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl RemoteStore for Store {
    fn provider(&self) -> &'static str {
        "test"
    }
    async fn head(&self, _: &str) -> Result<Option<u64>> {
        self.request().await;
        Ok(Some(3))
    }
    async fn get(&self, _: &str) -> Result<Option<RemoteBody>> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        self.request().await;
        let reader: Pin<Box<dyn AsyncRead + Send>> = if self.pending {
            let (writer, reader) = tokio::io::duplex(64);
            self.writers.lock().unwrap().push(writer);
            Box::pin(reader)
        } else {
            Box::pin(std::io::Cursor::new(b"abc"))
        };
        Ok(Some(RemoteBody { size: 3, reader }))
    }
    async fn put_bytes(&self, _: &str, _: Bytes) -> Result<()> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn put_file(&self, _: &str, _: &Path, _: u64) -> Result<()> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn upload_memory(&self, _: u64) -> u64 {
        4096
    }
    fn max_concurrent_transfers(&self) -> usize {
        2
    }
}

fn cache(root: &Path, store: &Arc<Store>, budget: TransferBudget) -> RemoteCache {
    let mut cache = RemoteCache::new(
        Cas::open(root),
        Arc::clone(store) as Arc<dyn RemoteStore>,
        RemoteAccess::ReadWrite,
    );
    cache.set_transfer_budget(budget);
    cache
}

#[derive(Debug)]
struct SlowMetadata {
    record: Bytes,
    slow_key: String,
    started: tokio::sync::Notify,
    finished: tokio::sync::Notify,
    release: tokio::sync::Notify,
    puts: AtomicUsize,
}

#[async_trait::async_trait]
impl RemoteStore for SlowMetadata {
    fn provider(&self) -> &'static str {
        "test"
    }
    async fn head(&self, key: &str) -> Result<Option<u64>> {
        if key == self.slow_key {
            self.started.notify_one();
            self.release.notified().await;
            Ok(Some(3))
        } else {
            self.finished.notify_one();
            Ok(Some(7))
        }
    }
    async fn get(&self, _: &str) -> Result<Option<RemoteBody>> {
        Ok(Some(RemoteBody {
            size: self.record.len() as u64,
            reader: Box::pin(std::io::Cursor::new(self.record.clone())),
        }))
    }
    async fn put_bytes(&self, _: &str, _: Bytes) -> Result<()> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn put_file(&self, _: &str, _: &Path, _: u64) -> Result<()> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn upload_memory(&self, _: u64) -> u64 {
        4096
    }
    fn max_concurrent_transfers(&self) -> usize {
        2
    }
}

#[tokio::test]
async fn a_slow_availability_check_does_not_hold_completed_transfers() {
    let root = tempfile::tempdir().unwrap();
    let slow = Digest::of_bytes(b"slow");
    let result = ActionResult {
        exit_code: 0,
        stdout: Some(slow),
        stderr: Some(Digest::of_bytes(b"fast")),
        outputs: BTreeMap::new(),
    };
    let store = Arc::new(SlowMetadata {
        record: serde_json::to_vec(&result).unwrap().into(),
        slow_key: blob_key(&slow),
        started: tokio::sync::Notify::new(),
        finished: tokio::sync::Notify::new(),
        release: tokio::sync::Notify::new(),
        puts: AtomicUsize::new(0),
    });
    let provider = crate::CacheProvider::remote(root.path(), store.clone(), RemoteAccess::ReadOnly);
    let worker = provider.clone();
    let lookup = tokio::spawn(async move {
        worker
            .lookup_action_result(&Digest::of_bytes(b"action"))
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), store.started.notified())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), store.finished.notified())
        .await
        .unwrap();
    let unrelated = tokio::time::timeout(
        Duration::from_secs(1),
        provider.has_blob(&Digest::of_bytes(b"unrelated")),
    )
    .await;
    store.release.notify_one();
    assert!(lookup.await.unwrap().unwrap().is_some());
    assert!(unrelated
        .expect("a completed HEAD must release its admission")
        .unwrap());
}

#[tokio::test]
async fn out_of_order_availability_does_not_reupload_present_outputs() {
    let root = tempfile::tempdir().unwrap();
    let slow = Digest::of_bytes(b"abc");
    let store = Arc::new(SlowMetadata {
        record: Bytes::new(),
        slow_key: blob_key(&slow),
        started: tokio::sync::Notify::new(),
        finished: tokio::sync::Notify::new(),
        release: tokio::sync::Notify::new(),
        puts: AtomicUsize::new(0),
    });
    let provider =
        crate::CacheProvider::remote(root.path(), store.clone(), RemoteAccess::ReadWrite);
    let local = provider.local_tier();
    assert_eq!(local.put_blob(b"abc").await.unwrap(), slow);
    let fast = local.put_blob(b"longer!").await.unwrap();
    let upload = tokio::spawn(async move { provider.publish_blobs(&[slow, fast]).await });
    tokio::time::timeout(Duration::from_secs(2), store.started.notified())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), store.finished.notified())
        .await
        .unwrap();
    store.release.notify_one();
    upload.await.unwrap().unwrap();
    assert_eq!(store.puts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn concurrent_reads_share_admission_including_metadata_and_batches() {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::default());
    let cache = cache(root.path(), &store, TransferBudget::default());
    let digest = Digest::of_bytes(b"abc");
    let result = ActionResult {
        exit_code: 0,
        stdout: Some(digest),
        stderr: Some(Digest::of_bytes(b"second missing local blob")),
        outputs: BTreeMap::new(),
    };
    let jobs = (0..30).map(|i| {
        let cache = &cache;
        let result = &result;
        async move {
            match i % 4 {
                0 => assert!(cache.has_blob(&digest).await.unwrap()),
                1 => assert!(cache.referenced_blobs_available(result).await.unwrap()),
                2 => assert_eq!(
                    cache
                        .get_action_result_remote(&digest)
                        .await
                        .unwrap_err()
                        .kind(),
                    ErrorKind::Protocol
                ),
                _ => assert_eq!(cache.get_blob(&digest).await.unwrap(), b"abc"),
            }
        }
    });
    futures::future::join_all(jobs).await;
    assert!(store.peak.load(Ordering::SeqCst) <= 2);
    assert!(store.gets.load(Ordering::SeqCst) > 0);
}

#[tokio::test]
async fn inadequate_budgets_reject_before_get_decode_and_record_publication() {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::default());
    let cache = cache(root.path(), &store, TransferBudget::new(0, 1024 * 1024));
    let digest = Digest::of_bytes(b"abc");
    assert_eq!(
        cache.get_blob(&digest).await.unwrap_err().kind(),
        ErrorKind::Exhausted
    );
    assert_eq!(store.gets.load(Ordering::SeqCst), 0);
    let digest = cache.local.put_blob(b"abc").await.unwrap();
    // HEAD reports three bytes, so use a different local size to require upload.
    let digest = cache.local.put_blob(digest.as_bytes()).await.unwrap();
    std::fs::write(cache.local.blob_path(&digest), vec![0; 32]).unwrap();
    assert_eq!(
        cache.upload_local_blob(&digest).await.unwrap_err().kind(),
        ErrorKind::Exhausted
    );
    let result = ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs: BTreeMap::new(),
    };
    assert_eq!(
        cache
            .publish_action_result_remote(&digest, &result, Publication::Ordinary)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::Exhausted
    );
    assert_eq!(store.puts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn waiting_for_staging_releases_the_response_memory_and_transfer_slot() {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::default());
    let budget = TransferBudget::new(DOWNLOAD_MEMORY_BYTES, 128 * 1024);
    let held = budget
        .reserve_staging(budget.staging_bytes())
        .await
        .unwrap();
    let cache = cache(root.path(), &store, budget.clone());
    let reader = cache.clone();
    let task = tokio::spawn(async move { reader.get_blob(&Digest::of_bytes(b"abc")).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while store.gets.load(Ordering::SeqCst) == 0
            || budget.available().0 != budget.memory_bytes()
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!task.is_finished());
    assert_eq!(cache.transfers.available_permits(), 2);
    // Another transfer can make progress and release the staging we need.
    let memory = budget.reserve_memory(DOWNLOAD_MEMORY_BYTES).await.unwrap();
    drop((memory, held));
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        b"abc"
    );
    assert_eq!(
        budget.available(),
        (budget.memory_bytes(), budget.staging_bytes())
    );
}

struct DropGate {
    entered: Option<tokio::sync::oneshot::Sender<()>>,
    release: std::sync::mpsc::Receiver<()>,
}

impl Drop for DropGate {
    fn drop(&mut self) {
        let _ = self.entered.take().unwrap().send(());
        let _ = self.release.recv_timeout(Duration::from_secs(5));
    }
}

#[tokio::test]
async fn cancelled_download_keeps_budget_and_slot_until_worker_finishes() {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(Store {
        pending: true,
        ..Store::default()
    });
    let budget = TransferBudget::new(DOWNLOAD_MEMORY_BYTES, 1024 * 1024);
    let cache = cache(root.path(), &store, budget.clone());
    let (entered, dropping) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let guard = DropGate {
        entered: Some(entered),
        release: wait,
    };
    let worker_cache = cache.clone();
    let task = tokio::spawn(async move {
        worker_cache
            .ensure_blob_local_guarded(&Digest::of_bytes(b"abc"), guard)
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while std::fs::read_dir(cache.local.scratch_dir()).map_or(0, Iterator::count) != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(5), dropping)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(budget.available().0, 0);
    assert!(budget.available().1 < budget.staging_bytes());
    assert_eq!(cache.transfers.available_permits(), 1);
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while budget.available() != (budget.memory_bytes(), budget.staging_bytes()) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(cache.transfers.available_permits(), 2);
}

#[derive(Debug)]
struct Records {
    record: Bytes,
    gets: AtomicUsize,
}

#[async_trait::async_trait]
impl RemoteStore for Records {
    fn provider(&self) -> &'static str {
        "test"
    }
    async fn head(&self, _: &str) -> Result<Option<u64>> {
        Ok(None)
    }
    async fn get(&self, _: &str) -> Result<Option<RemoteBody>> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        Ok(Some(RemoteBody {
            size: self.record.len() as u64,
            reader: Box::pin(std::io::Cursor::new(self.record.clone())),
        }))
    }
    async fn put_bytes(&self, _: &str, _: Bytes) -> Result<()> {
        Ok(())
    }
    async fn put_file(&self, _: &str, _: &Path, _: u64) -> Result<()> {
        Ok(())
    }
    fn upload_memory(&self, _: u64) -> u64 {
        4096
    }
    fn max_concurrent_transfers(&self) -> usize {
        2
    }
}

fn records(
    root: &Path,
    result: &ActionResult,
    budget: TransferBudget,
) -> (RemoteCache, Arc<Records>) {
    let store = Arc::new(Records {
        record: Bytes::from(serde_json::to_vec(result).unwrap()),
        gets: AtomicUsize::new(0),
    });
    let mut cache = RemoteCache::new(
        Cas::open(root),
        Arc::clone(&store) as Arc<dyn RemoteStore>,
        RemoteAccess::ReadWrite,
    );
    cache.set_transfer_budget(budget);
    (cache, store)
}

#[tokio::test]
async fn action_lookups_reserve_memory_for_the_record_they_read() {
    let root = tempfile::tempdir().unwrap();
    let small = ActionResult {
        exit_code: 0,
        stdout: Some(Digest::of_bytes(b"out")),
        stderr: None,
        outputs: BTreeMap::new(),
    };
    let budget = TransferBudget::new(1024 * 1024, 1024 * 1024);
    let (cache, _) = records(root.path(), &small, budget.clone());
    let action = Digest::of_bytes(b"a");
    let lookups = (0..4).map(|_| cache.get_action_result_remote(&action));
    for found in futures::future::join_all(lookups).await {
        assert_eq!(found.unwrap(), Some(small.clone()));
    }
    assert_eq!(budget.available().0, budget.memory_bytes());
}

#[tokio::test]
async fn a_large_record_waits_for_memory_without_holding_its_response() {
    let root = tempfile::tempdir().unwrap();
    let large = ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs: (0..3000_u32)
            .map(|index| {
                (
                    format!("out/{index:05}"),
                    Digest::of_bytes(&index.to_le_bytes()),
                )
            })
            .collect(),
    };
    let budget = TransferBudget::new(1024 * 1024, 1024 * 1024);
    let held = budget.reserve_memory(700 * 1024).await.unwrap();
    let (cache, store) = records(root.path(), &large, budget.clone());
    let reader = cache.clone();
    let lookup = tokio::spawn(async move {
        reader
            .get_action_result_remote(&Digest::of_bytes(b"a"))
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while store.gets.load(Ordering::SeqCst) == 0 || cache.transfers.available_permits() != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    // The response is closed while the lookup waits for memory it cannot
    // have yet, so the transfer slot is free for the holder to finish.
    assert!(!lookup.is_finished());
    assert_eq!(cache.transfers.available_permits(), 2);
    drop(held);
    let found = tokio::time::timeout(Duration::from_secs(5), lookup)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(found, Some(large));
    assert_eq!(store.gets.load(Ordering::SeqCst), 2);
    assert_eq!(budget.available().0, budget.memory_bytes());
}
