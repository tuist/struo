//! A single writer orders successive updates to the same action key. Only
//! the current batch shares availability checks: the store can evict blobs.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use tokio::sync::{mpsc, oneshot};

use super::{referenced_blobs, ActionResult, Digest, Publication, RemoteCache};
use crate::transfer::{self, Transfer, TransferObserver};

const BATCH: usize = 128;
const MAX_REFERENCES: usize = 128;
const MAX_PATH_BYTES: usize = 16 * 1024;

#[derive(Debug)]
pub(super) struct Publications(mpsc::Sender<Write>);

enum Write {
    Blobs(Vec<Digest>, Option<Arc<dyn TransferObserver>>),
    Result(Digest, ActionResult, Option<Arc<dyn TransferObserver>>),
    Flush(oneshot::Sender<()>),
}

#[derive(Default)]
struct Observers(HashMap<Digest, Option<Arc<dyn TransferObserver>>>);

impl Observers {
    fn register(&mut self, digest: Digest, observer: Option<&Arc<dyn TransferObserver>>) {
        let slot = self.0.entry(digest).or_default();
        if slot.is_none() {
            *slot = observer.cloned();
        }
    }
}

impl TransferObserver for Observers {
    fn observe(&self, transfer: Transfer) {
        if let Some(Some(observer)) = self.0.get(&transfer.digest) {
            observer.observe(transfer);
        }
    }
}

impl RemoteCache {
    pub(crate) fn deferring_publication(&self) -> Self {
        let mut cache = self.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (sender, receiver) = mpsc::channel(BATCH);
            cache.publications = Some(Arc::new(Publications(sender)));
            runtime.spawn(self.clone().publish_queued(receiver));
        }
        cache
    }

    pub(super) fn defer_blobs(&self, blobs: &[Digest]) -> bool {
        let Some(queue) = &self.publications else {
            return false;
        };
        blobs.len() <= MAX_REFERENCES
            && queue
                .0
                .try_send(Write::Blobs(blobs.to_vec(), transfer::current_observer()))
                .is_ok()
    }

    pub(super) async fn defer_result(&self, action: &Digest, result: &ActionResult) -> bool {
        let Some(queue) = &self.publications else {
            return false;
        };
        if result.outputs.len() > MAX_REFERENCES
            || result.outputs.keys().map(String::len).sum::<usize>() > MAX_PATH_BYTES
        {
            self.flush_publications().await;
            return false;
        }
        let Ok(slot) = queue.0.reserve().await else {
            return false;
        };
        slot.send(Write::Result(
            *action,
            result.clone(),
            transfer::current_observer(),
        ));
        true
    }

    pub(crate) async fn flush_publications(&self) {
        if let Some(queue) = &self.publications {
            let (done, wait) = oneshot::channel();
            if queue.0.send(Write::Flush(done)).await.is_ok() {
                let _ = wait.await;
            }
        }
    }

    async fn publish_queued(self, mut receiver: mpsc::Receiver<Write>) {
        while let Some(mut write) = receiver.recv().await {
            let deadline = tokio::time::Instant::now() + Duration::from_millis(20);
            let mut observers = Observers::default();
            let mut results = HashMap::new();
            let mut flush = None;
            for index in 0..BATCH {
                match write {
                    Write::Blobs(blobs, observer) => {
                        for digest in blobs {
                            observers.register(digest, observer.as_ref());
                        }
                    }
                    Write::Result(action, result, observer) => {
                        for digest in referenced_blobs(&result) {
                            observers.register(*digest, observer.as_ref());
                        }
                        results.insert(action, result);
                    }
                    Write::Flush(done) => {
                        flush = Some(done);
                        break;
                    }
                }
                if index + 1 == BATCH {
                    break;
                }
                let Ok(Some(next)) = tokio::time::timeout_at(deadline, receiver.recv()).await
                else {
                    break;
                };
                write = next;
            }
            let blobs = observers.0.keys().copied().collect::<Vec<_>>();
            let concurrency = self.store.max_concurrent_transfers().max(1);
            let cache = &self;
            transfer::observe(Arc::new(observers), async {
                let publication = match cache.upload_local_blobs(&blobs).await {
                    Ok(()) => Publication::BlobsUploaded,
                    Err(error) => {
                        tracing::warn!(%error, "remote batch upload failed");
                        Publication::Ordinary
                    }
                };
                futures::stream::iter(results).for_each_concurrent(concurrency, |(action, result)| async move {
                    if let Err(error) = cache.publish_action_result_remote(&action, &result, publication).await {
                        tracing::warn!(provider = cache.store.provider(), action_digest = %action, %error, "remote publication failed");
                    }
                }).await;
            }).await;
            if let Some(done) = flush {
                let _ = done.send(());
            }
        }
    }
}
