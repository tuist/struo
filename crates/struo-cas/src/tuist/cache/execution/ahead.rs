//! Work started before the build reaches it.
//!
//! The execution service names an action's outputs by digest as soon as the
//! action finishes, so the action that reads them can start while they are
//! still downloading. The build joins that work when it arrives at the same
//! action digest, and otherwise never notices it.
//!
//! Only weak references are kept here: whoever started the work holds it, and
//! dropping it cancels the work and releases its execution slot.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use futures::future::{BoxFuture, Shared, WeakShared};
use futures::FutureExt as _;

use super::{
    digest_key, reapi, Digest, Error, Executed, OwnedSemaphorePermit, Result, TuistExecution,
};

/// An execution started ahead. `None` when it could not finish, in which case
/// the build runs the action itself.
pub type AheadExecution = Shared<BoxFuture<'static, Option<Executed>>>;
/// Blobs downloading ahead, by remote digest. `None` when a download failed.
pub type AheadDownload = Shared<BoxFuture<'static, Option<Arc<HashMap<String, Digest>>>>>;

type WeakExecution = WeakShared<BoxFuture<'static, Option<Executed>>>;
type WeakDownload = WeakShared<BoxFuture<'static, Option<Arc<HashMap<String, Digest>>>>>;

#[derive(Default)]
struct Executions {
    ahead: HashMap<String, WeakExecution>,
    /// Actions the build already reached, which must not start again.
    reached: HashSet<String>,
}

#[derive(Default)]
struct Downloads {
    ahead: HashMap<String, WeakDownload>,
    /// Blobs the build is reading itself, which need no second download.
    reading: HashSet<String>,
}

impl Downloads {
    fn ahead(&self, key: &str) -> Option<AheadDownload> {
        self.ahead.get(key).and_then(WeakShared::upgrade)
    }
}

#[derive(Default)]
pub(super) struct Ahead {
    executions: Mutex<Executions>,
    downloads: Mutex<Downloads>,
}

impl std::fmt::Debug for Ahead {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Ahead").finish_non_exhaustive()
    }
}

impl TuistExecution {
    /// An execution slot, if one is free now. Work ahead of the build never
    /// waits for one, so it cannot hold back an action the build has reached.
    pub fn try_admit(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.slots).try_acquire_owned().ok()
    }

    /// Offer `run`, the execution of `action`, to the build. Returns `None`
    /// when the action already started.
    pub fn offer_ahead(
        &self,
        action: &reapi::Digest,
        run: BoxFuture<'static, Option<Executed>>,
    ) -> Option<AheadExecution> {
        let key = digest_key(action);
        let mut executions = self.ahead.executions.lock().expect("executions ahead");
        if executions.reached.contains(&key)
            || executions
                .ahead
                .get(&key)
                .is_some_and(|started| started.upgrade().is_some())
        {
            return None;
        }
        let run = run.shared();
        executions.ahead.insert(key, run.downgrade()?);
        Some(run)
    }

    /// Record that the build reached `action`, and return its execution when
    /// one started ahead.
    pub fn reach(&self, action: &reapi::Digest) -> Option<AheadExecution> {
        let key = digest_key(action);
        let mut executions = self.ahead.executions.lock().expect("executions ahead");
        let started = executions.ahead.remove(&key).and_then(|run| run.upgrade());
        executions.reached.insert(key);
        started
    }

    /// Copy blobs into the local store ahead of the build, which joins the
    /// download when it asks for one of them. Blobs already on their way are
    /// left to whoever asked first, so the build never waits for the files of
    /// a later action to get a blob both share, such as an empty log.
    pub fn download_ahead(&self, mut digests: Vec<reapi::Digest>) -> AheadDownload {
        let mut downloads = self.ahead.downloads.lock().expect("downloads ahead");
        digests.retain(|digest| {
            let key = digest_key(digest);
            digest.size_bytes > 0
                && !downloads.reading.contains(&key)
                && downloads.ahead(&key).is_none()
        });
        let keys = digests.iter().map(digest_key).collect::<Vec<_>>();
        let this = self.clone();
        let download = async move {
            let local = this
                .refreshing(|| {
                    this.cas
                        .mirror_reapi_blobs(&digests, "read execution output")
                })
                .await
                .inspect_err(|error| tracing::debug!(%error, "download ahead failed"))
                .ok()?;
            Some(Arc::new(
                digests.iter().map(digest_key).zip(local).collect(),
            ))
        }
        .boxed()
        .shared();
        if let Some(weak) = download.downgrade() {
            downloads
                .ahead
                .extend(keys.into_iter().map(|key| (key, weak.clone())));
        }
        download
    }

    /// Copy blobs into the local store for the build, joining the downloads
    /// ahead that cover them. Returns local digests by remote digest.
    pub(super) async fn mirror_joining(
        &self,
        digests: &[reapi::Digest],
    ) -> Result<HashMap<String, Digest>> {
        let mut joined = Vec::new();
        let mut rest = Vec::new();
        {
            let mut downloads = self.ahead.downloads.lock().expect("downloads ahead");
            for digest in digests {
                let key = digest_key(digest);
                if let Some(download) = downloads.ahead(&key) {
                    joined.push((digest, download));
                } else {
                    downloads.reading.insert(key);
                    rest.push(digest.clone());
                }
            }
        }
        let read = async {
            let local = self.mirror_now(&rest).await;
            let mut downloads = self.ahead.downloads.lock().expect("downloads ahead");
            for digest in &rest {
                downloads.reading.remove(&digest_key(digest));
            }
            local
        };
        let join = async {
            let mut found = HashMap::new();
            let mut failed = Vec::new();
            for (digest, download) in joined {
                let key = digest_key(digest);
                match download.await.and_then(|local| local.get(&key).copied()) {
                    Some(local) => {
                        found.insert(key, local);
                    }
                    None => failed.push(digest.clone()),
                }
            }
            found.extend(self.mirror_now(&failed).await?);
            Ok::<_, Error>(found)
        };
        let (mut local, joined) = futures::future::try_join(read, join).await?;
        local.extend(joined);
        Ok(local)
    }

    async fn mirror_now(&self, digests: &[reapi::Digest]) -> Result<HashMap<String, Digest>> {
        if digests.is_empty() {
            return Ok(HashMap::new());
        }
        let local = self
            .refreshing(|| {
                self.cas
                    .mirror_reapi_blobs(digests, "read execution output")
            })
            .await?;
        Ok(digests.iter().map(digest_key).zip(local).collect())
    }
}
