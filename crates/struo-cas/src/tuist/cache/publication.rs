//! Publishing to the remote tier behind the work that produced the results.
//!
//! A build that waits for each result to reach the remote cache pays several
//! round trips per action before the next one can start, although nothing in
//! that build reads the result back from there. A deferring cache stores
//! locally, queues the remote write, and leaves the owner of the build to
//! flush before it ends.

use futures::StreamExt as _;
use tokio::sync::watch;

use super::*;
use crate::transfer::{Transfer, TransferObserver};

/// How long results gather before they are published together. Actions that
/// run side by side finish within moments of each other.
const BURST: Duration = Duration::from_millis(20);
/// Batches published at once, so results do not wait for the round trips of
/// the ones before them. Beyond this, a slow link makes batches larger instead
/// of requests more numerous.
const MAX_BATCHES: usize = 4;

/// Writes waiting for the publisher. At most one publisher runs, and it takes
/// everything queued each time around.
#[derive(Debug)]
pub(super) struct Publications {
    queue: std::sync::Mutex<Queue>,
    publishing: watch::Sender<bool>,
}

impl Default for Publications {
    fn default() -> Self {
        Self {
            queue: std::sync::Mutex::default(),
            publishing: watch::Sender::new(false),
        }
    }
}

#[derive(Default)]
struct Queue {
    blobs: Vec<Digest>,
    results: Vec<(Digest, ActionResult)>,
    observers: HashMap<Digest, Arc<dyn TransferObserver>>,
}

impl std::fmt::Debug for Queue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Queue")
            .field("blobs", &self.blobs.len())
            .field("results", &self.results.len())
            .finish_non_exhaustive()
    }
}

impl Queue {
    fn is_empty(&self) -> bool {
        self.blobs.is_empty() && self.results.is_empty()
    }
}

/// Reports each upload of a batch to the observer in scope when its blob was
/// queued.
struct Attributed(HashMap<Digest, Arc<dyn TransferObserver>>);

impl TransferObserver for Attributed {
    fn observe(&self, transfer: Transfer) {
        if let Some(observer) = self.0.get(&transfer.digest) {
            observer.observe(transfer);
        }
    }
}

/// Marks the publisher stopped however its task ends, so a flush never waits
/// for one that is gone.
struct Publishing {
    publications: Arc<Publications>,
    stopped: bool,
}

impl Drop for Publishing {
    fn drop(&mut self) {
        // Once stopped, the flag may already belong to the next publisher.
        if !self.stopped {
            self.publications.publishing.send_replace(false);
        }
    }
}

impl TuistCache {
    /// This cache with remote writes queued instead of awaited. The caller
    /// must call [`flush_publications`](Self::flush_publications) before the
    /// process ends, or queued results never reach the remote tier.
    pub(crate) fn deferring_publication(&self) -> Self {
        let mut cache = self.clone();
        cache.publications = Some(Arc::default());
        cache
    }

    /// Queue blobs the local tier holds. `false` means this cache does not
    /// defer, so the caller publishes them itself.
    pub(super) fn defer_blobs(&self, digests: &[Digest]) -> bool {
        self.defer(digests.iter().copied(), None)
    }

    /// Queue an action result with the blobs it names. `false` means this
    /// cache does not defer.
    pub(super) fn defer_result(&self, action: &Digest, result: &ActionResult) -> bool {
        self.defer(result_blobs(result), Some((*action, result)))
    }

    fn defer(
        &self,
        blobs: impl Iterator<Item = Digest>,
        result: Option<(Digest, &ActionResult)>,
    ) -> bool {
        let Some(publications) = &self.publications else {
            return false;
        };
        let observer = transfer::current_observer();
        let mut queue = publications.queue.lock().expect("publication queue");
        for digest in blobs {
            if let Some(observer) = &observer {
                queue
                    .observers
                    .entry(digest)
                    .or_insert_with(|| Arc::clone(observer));
            }
            queue.blobs.push(digest);
        }
        queue
            .results
            .extend(result.map(|(action, result)| (action, result.clone())));
        // Decided under the queue lock, which the publisher holds when it
        // finds the queue empty and stops.
        if !queue.is_empty() && !publications.publishing.send_replace(true) {
            let publishing = Publishing {
                publications: Arc::clone(publications),
                stopped: false,
            };
            let mut cache = self.clone();
            cache.publications = None;
            tokio::spawn(async move { cache.publish_queued(publishing).await });
        }
        true
    }

    async fn publish_queued(&self, mut publishing: Publishing) {
        let publications = Arc::clone(&publishing.publications);
        let mut running = stream::FuturesUnordered::new();
        loop {
            let gathered = tokio::time::sleep(BURST);
            tokio::pin!(gathered);
            loop {
                tokio::select! {
                    () = &mut gathered => break,
                    Some(()) = running.next(), if !running.is_empty() => {
                        if running.is_empty() {
                            break;
                        }
                    }
                }
            }
            if running.len() == MAX_BATCHES {
                continue;
            }
            let batch = {
                let mut queue = publications.queue.lock().expect("publication queue");
                if queue.is_empty() && running.is_empty() {
                    publishing.stopped = true;
                    publications.publishing.send_replace(false);
                    return;
                }
                std::mem::take(&mut *queue)
            };
            if !batch.is_empty() {
                running.push(self.publish_batch(batch));
            }
        }
    }

    async fn publish_batch(&self, batch: Queue) {
        let observer = Arc::new(Attributed(batch.observers));
        transfer::observe(observer, async {
            self.publish_local_blobs(&batch.blobs).await;
            stream::iter(&batch.results)
                .for_each_concurrent(MAX_CONCURRENT_MAPPINGS, |(action, result)| {
                    self.publish_action_result(action, result)
                })
                .await;
        })
        .await;
    }

    /// Wait until everything queued so far was published or given up on.
    pub(crate) async fn flush_publications(&self) {
        if let Some(publications) = &self.publications {
            let _ = publications
                .publishing
                .subscribe()
                .wait_for(|publishing| !publishing)
                .await;
        }
    }
}

fn result_blobs(result: &ActionResult) -> impl Iterator<Item = Digest> + '_ {
    result
        .stdout
        .iter()
        .chain(&result.stderr)
        .chain(result.outputs.values())
        .copied()
}

#[cfg(test)]
mod tests {
    use super::super::fault_server::{connected_cache, FaultServer};
    use super::*;

    async fn result(cache: &TuistCache, body: &[u8]) -> (Digest, ActionResult) {
        let output = cache.put_blob(body).await.unwrap();
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([("out".to_string(), output)]),
        };
        (Digest::of_bytes(&[b"action ", body].concat()), result)
    }

    #[tokio::test]
    async fn flushed_results_reach_other_machines_and_uploads_keep_their_observer() {
        let temp = tempfile::tempdir().unwrap();
        let server = FaultServer::default();
        let url = server.serve().await;
        let cache = connected_cache(&temp, "producer", &url)
            .await
            .deferring_publication();
        // One blob on each side of the batch size.
        let bodies = [
            vec![1; 10],
            vec![2; usize::try_from(SMALL_BLOB_BYTES).unwrap() + 1],
        ];
        let mut published = Vec::new();
        let mut recorders = Vec::new();
        for body in &bodies {
            let recorder = Arc::new(crate::transfer::Recorder::default());
            let (action, result) = transfer::observe(recorder.clone(), async {
                let (action, result) = result(&cache, body).await;
                cache.put_action_result(&action, &result).await.unwrap();
                (action, result)
            })
            .await;
            published.push((action, result));
            recorders.push(recorder);
        }
        cache.flush_publications().await;

        let other = connected_cache(&temp, "consumer", &url).await;
        for (((action, expected), body), recorder) in published.iter().zip(&bodies).zip(&recorders)
        {
            let restored = other.get_action_result(action).await.unwrap();
            assert_eq!(restored.as_ref(), Some(expected));
            assert_eq!(
                &other.get_blob(&expected.outputs["out"]).await.unwrap(),
                body
            );
            let uploaded = recorder.transfers();
            assert_eq!(uploaded.len(), 1);
            assert_eq!(uploaded[0].digest, expected.outputs["out"]);
        }
    }

    #[tokio::test]
    async fn a_refused_publication_ends_the_flush_and_the_next_result_is_published() {
        let temp = tempfile::tempdir().unwrap();
        let server = FaultServer::default();
        let url = server.serve().await;
        let cache = connected_cache(&temp, "producer", &url)
            .await
            .deferring_publication();
        server
            .fail(
                "update_action",
                vec![Status::invalid_argument("refused"); 8],
            )
            .await;
        let (refused, first) = result(&cache, b"refused").await;
        cache.put_action_result(&refused, &first).await.unwrap();
        tokio::time::timeout(Duration::from_secs(30), cache.flush_publications())
            .await
            .expect("a refused publication does not hold the flush");
        assert_eq!(
            cache.local.get_action_result(&refused).await.unwrap(),
            Some(first)
        );

        server.fail("update_action", Vec::new()).await;
        let (accepted, second) = result(&cache, b"accepted").await;
        cache.put_action_result(&accepted, &second).await.unwrap();
        cache.flush_publications().await;
        let other = connected_cache(&temp, "consumer", &url).await;
        assert_eq!(
            other.get_action_result(&accepted).await.unwrap(),
            Some(second)
        );
        assert_eq!(other.get_action_result(&refused).await.unwrap(), None);
    }
}
