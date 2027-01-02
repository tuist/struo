//! A local store fronting any keyed remote blob store.
//!
//! [`RemoteStore`] is the transport contract: get, head, and put opaque
//! objects by key. [`RemoteCache`] owns everything else, so every backend
//! gets the same local-first reads, integrity verification, transfer
//! budgets, and best-effort ordinary cache publication. Immutable results
//! instead read and conditionally establish records in the authoritative remote
//! tier, propagating publication failures.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use base64::Engine as _;
use bytes::Bytes;
use futures::{FutureExt, StreamExt, TryStreamExt};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::Semaphore;

use crate::transfer::{self, TransferDirection};
use crate::tuist::Flights;
use crate::{
    ActionCacheHit, ActionResult, Cas, Digest, Error, ErrorKind, LazyActionCacheHit, Result,
    TransferBudget,
};

mod aws_credentials;
mod bundle;
mod http;
pub(crate) mod local_only;
mod object_storage;
pub(crate) mod oidc;
mod publication;
mod sprites;

pub use self::bundle::PrefetchedFile;
pub use self::http::{BazelHttpRemote, HttpCacheAuth, HttpCacheConnection, HttpCacheRemote};
pub use self::object_storage::ObjectStoreRemote;
pub use self::oidc::{IdentitySource, OidcCredential, OidcGrant, OidcSettings, OIDC_TOKEN_ENV};
pub use self::sprites::SpritesCacheRemote;

/// Authentication configured for an HTTP or REAPI remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteAuth<'a> {
    /// `Authorization: Bearer <token>` from an environment variable.
    Bearer {
        /// Environment variable holding the bearer token.
        token_env: &'a str,
    },
    /// `Authorization: Basic` from username and password environment variables.
    Basic {
        /// Environment variable holding the user name.
        username_env: &'a str,
        /// Environment variable holding the password.
        password_env: &'a str,
    },
    /// Authenticate with the environment's `OpenID Connect` workload identity.
    Oidc(OidcSettings),
}

/// Largest action record a remote may return. Records only list digests, so
/// anything larger is not a record this client wrote.
const MAX_ACTION_RECORD_BYTES: u64 = 16 * 1024 * 1024;
/// Memory a streamed download holds: transport chunks, the ingest chunk, and
/// the pipe to the encoder.
const DOWNLOAD_MEMORY_BYTES: u64 = crate::MIN_TRANSFER_MEMORY_BYTES;
const DEFAULT_MAX_CONCURRENT_TRANSFERS: usize = 8;
/// Record size an action lookup reserves memory for before the store
/// declares the real size. Records list digests, so nearly all are smaller;
/// a larger one is requested again once its full reservation is available.
const EXPECTED_ACTION_RECORD_BYTES: u64 = 64 * 1024;
/// Largest single small blob piggybacked inside an action record so remote
/// hits avoid a second round trip for tiny outputs such as discovered-input
/// records or build-script flags.
const MAX_INLINE_BLOB_BYTES: u64 = 32 * 1024;
/// Cumulative uncompressed limit for all inline blobs in one action record,
/// keeping the encoded JSON comfortably within `EXPECTED_ACTION_RECORD_BYTES`.
const MAX_TOTAL_INLINE_BYTES: u64 = 40 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
struct RemoteActionRecord {
    #[serde(flatten)]
    result: ActionResult,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    inline_blobs: BTreeMap<String, String>,
}

/// Memory reading and decoding a `size`-byte action record holds: the bytes
/// read, one more to detect an overlong body, and the decoded record.
fn record_memory(size: u64) -> u64 {
    (size + 1) * 2
}
pub(crate) const MAX_HEAD_BATCH_KEYS: usize = 64;

/// A streamed object body and the size the store declared for it.
pub struct RemoteBody {
    /// Bytes the store says the body holds. Ingest rejects a body of any
    /// other length.
    pub size: u64,
    /// The body. Dropping it cancels the transfer. `InvalidData` read errors
    /// indicate corrupt content; other read errors indicate transport failures.
    pub reader: Pin<Box<dyn AsyncRead + Send>>,
}

impl fmt::Debug for RemoteBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteBody")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// A remote store that holds opaque objects by key.
///
/// Keys are `cas/<blake3-hex>` for content and `ac/<action-hex>` for JSON
/// action records; a store maps them into its own versioned namespace.
///
/// Only `Ok(None)` from [`head`](Self::head) or [`get`](Self::get) means
/// the object is absent. Report everything else as an [`Error`] classified
/// with [`ErrorKind`]: rejected credentials or denied access as
/// [`ErrorKind::Refused`], outages and throttling as
/// [`ErrorKind::Unavailable`], and unusable configuration as
/// [`ErrorKind::Misconfigured`].
///
/// A put must never make a partial object readable. A put to a key that
/// already exists, or that another writer is publishing, may keep the other
/// value and still return `Ok(())`: content keys are immutable, and a reader
/// treats an object that is not readable yet as a miss.
// async_trait marks its boxed futures `#[must_use]` again.
#[allow(clippy::double_must_use)]
#[async_trait::async_trait]
pub trait RemoteStore: Send + Sync + fmt::Debug + 'static {
    /// Short label used in errors and logs, such as `s3`.
    fn provider(&self) -> &'static str;

    /// Optional private HTTP connection for direct transfers by trusted workers.
    /// Other stores retain coordinator-mediated transfers.
    async fn http_connection(&self) -> Result<Option<HttpCacheConnection>> {
        Ok(None)
    }

    /// Size of the object at `key`, or `None` when it is absent.
    async fn head(&self, key: &str) -> Result<Option<u64>>;

    /// Sizes of several objects, in request order. Stores with a batched
    /// lookup override this; the default asks concurrently.
    async fn head_many(&self, keys: &[String]) -> Result<Vec<Option<u64>>> {
        let lookups: Vec<_> = keys.iter().map(|key| self.head(key)).collect();
        futures::stream::iter(lookups)
            .buffered(self.max_concurrent_transfers().max(1))
            .try_collect()
            .await
    }

    /// Keys that fit in one admitted metadata transfer. A store advertising
    /// more than one must use one wire request or serialize its fallback.
    fn max_head_batch_keys(&self) -> usize {
        1
    }

    /// Stream the object at `key`, or `None` when it is absent.
    async fn get(&self, key: &str) -> Result<Option<RemoteBody>>;

    /// Stream the object at `key`, returning whether the body is already a
    /// zstd frame whose decoded length is `RemoteBody.size`. Stores that keep
    /// blobs zstd-compressed override this so local CAS mirroring verifies the
    /// decoded digest without re-compressing.
    async fn get_zstd(&self, key: &str) -> Result<Option<(RemoteBody, bool)>> {
        Ok(self.get(key).await?.map(|body| (body, false)))
    }

    /// Store `bytes` at `key`.
    async fn put_bytes(&self, key: &str, bytes: Bytes) -> Result<()>;

    /// Whether this store provides atomic create-if-absent with readable winners.
    fn supports_conditional_create(&self) -> bool {
        false
    }

    /// Atomically publish complete bytes only when absent. Returns true for the
    /// creator, false when an existing readable object won. Never overwrites.
    async fn create_bytes(&self, _key: &str, _bytes: Bytes) -> Result<bool> {
        Err(Error::InvalidConfig {
            provider: self.provider(),
            message: "immutable action results require atomic conditional creation".into(),
        })
    }

    /// Store the `size`-byte file at `path` under `key`, streaming it.
    async fn put_file(&self, key: &str, path: &Path, size: u64) -> Result<()>;

    /// Most memory [`put_file`](Self::put_file) buffers for a `size`-byte
    /// file. The cache reserves it from the transfer budget first.
    fn upload_memory(&self, size: u64) -> u64;

    /// Transfers this store runs at once.
    fn max_concurrent_transfers(&self) -> usize {
        DEFAULT_MAX_CONCURRENT_TRANSFERS
    }
}

/// Environment variable that makes every remote cache tier read only when set
/// to `1` or `true`.
pub const STRUO_CACHE_READ_ONLY_ENV: &str = "STRUO_CACHE_READ_ONLY";

/// Whether a remote cache may publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RemoteAccess {
    /// Read from and publish to the remote store.
    #[default]
    ReadWrite,
    /// Read only. Local writes still succeed and are never published, so an
    /// untrusted job cannot place records other jobs reuse.
    ReadOnly,
}

impl RemoteAccess {
    /// Access for a provider configured with `read_only`, made read only by
    /// [`STRUO_CACHE_READ_ONLY_ENV`] as well. The environment can only narrow
    /// access.
    pub fn from_config(read_only: bool) -> Result<Self> {
        Self::resolve(
            read_only,
            std::env::var(STRUO_CACHE_READ_ONLY_ENV).ok().as_deref(),
        )
    }

    fn resolve(read_only: bool, env: Option<&str>) -> Result<Self> {
        let env_read_only = match env.map(str::trim) {
            None | Some("" | "0" | "false") => false,
            Some("1" | "true") => true,
            Some(other) => {
                return Err(Error::InvalidConfig {
                    provider: "remote",
                    message: format!(
                        "{STRUO_CACHE_READ_ONLY_ENV} must be `1`, `true`, `0`, or `false`, not `{other}`"
                    ),
                })
            }
        };
        Ok(if read_only || env_read_only {
            Self::ReadOnly
        } else {
            Self::ReadWrite
        })
    }
}

/// A local store fronting a [`RemoteStore`].
///
/// Reads consult the local tier first and verify remote content against its
/// digest and declared size before it enters the local tier. Writes land
/// locally first; publishing them is best effort.
#[derive(Debug, Clone)]
pub struct RemoteCache {
    local: Cas,
    store: Arc<dyn RemoteStore>,
    access: RemoteAccess,
    budget: TransferBudget,
    transfers: Arc<Semaphore>,
    downloads: Arc<Flights>,
    bundles: Arc<bundle::BundleState>,
    local_only: Arc<local_only::LocalOnly>,
    publications: Option<Arc<publication::Publications>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Publication {
    Ordinary,
    BlobsUploaded,
    Immutable,
}

impl RemoteCache {
    /// Front `store` with `local`.
    pub fn new(local: Cas, store: Arc<dyn RemoteStore>, access: RemoteAccess) -> Self {
        Self::with_state(local, store, access, Arc::default())
    }

    /// A cache built without a credential, on its local tier from the start.
    pub(crate) fn without_credential(local: Cas, error: &Error) -> Self {
        let provider = match error {
            Error::RemoteFailure { provider, .. } | Error::InvalidConfig { provider, .. } => {
                provider
            }
            _ => "remote",
        };
        Self::with_state(
            local,
            Arc::new(local_only::NoCredentialStore { provider }),
            RemoteAccess::ReadWrite,
            Arc::new(local_only::LocalOnly::because(provider, error)),
        )
    }

    fn with_state(
        local: Cas,
        store: Arc<dyn RemoteStore>,
        access: RemoteAccess,
        state: Arc<local_only::LocalOnly>,
    ) -> Self {
        let transfers = Arc::new(Semaphore::new(store.max_concurrent_transfers().max(1)));
        Self {
            local,
            store: Arc::new(local_only::LocalOnlyStore {
                inner: store,
                state: Arc::clone(&state),
            }),
            access,
            budget: TransferBudget::default(),
            transfers,
            downloads: Arc::default(),
            bundles: Arc::default(),
            local_only: state,
            publications: None,
        }
    }

    /// Why the cache has no remote tier, when it found no credential.
    pub(crate) fn missing_credential(&self) -> Option<Error> {
        self.local_only.error()
    }

    /// Whether local results go to the remote tier.
    fn publishes(&self) -> bool {
        self.access == RemoteAccess::ReadWrite && !self.local_only.active()
    }

    /// The local tier.
    pub fn local(&self) -> &Cas {
        &self.local
    }

    pub(crate) fn local_mut(&mut self) -> &mut Cas {
        &mut self.local
    }

    /// The remote store.
    pub fn store(&self) -> &Arc<dyn RemoteStore> {
        &self.store
    }

    /// Whether this cache publishes.
    pub fn access(&self) -> RemoteAccess {
        self.access
    }

    pub(crate) fn set_transfer_budget(&mut self, budget: TransferBudget) {
        self.budget = budget;
    }

    pub(crate) fn transfer_budget(&self) -> &TransferBudget {
        &self.budget
    }

    pub(crate) async fn put_blob(&self, bytes: &[u8]) -> Result<Digest> {
        let digest = self.local.put_blob(bytes).await?;
        if self.publishes() && !self.defer_blobs(&[digest]) {
            if let Err(error) = self.upload_bytes(&digest, bytes).await {
                tracing::warn!(
                    provider = self.store.provider(),
                    blob_digest = %digest,
                    error = %error,
                    "failed to upload blob to remote cache"
                );
            }
        }
        Ok(digest)
    }

    /// Publish a blob the local tier holds. Best effort.
    pub(crate) async fn publish_local_blob(&self, digest: &Digest) {
        if !self.publishes() || self.defer_blobs(&[*digest]) {
            return;
        }
        if let Err(error) = self.upload_local_blob(digest).await {
            tracing::warn!(
                provider = self.store.provider(),
                blob_digest = %digest,
                error = %error,
                "failed to upload blob to remote cache"
            );
        }
    }

    pub(crate) async fn publish_local_blobs(&self, digests: &[Digest]) {
        if !self.publishes() || self.defer_blobs(digests) {
            return;
        }
        if let Err(error) = self.upload_local_blobs(digests).await {
            tracing::warn!(provider = self.store.provider(), error = %error, "failed to upload blobs to remote cache");
        }
    }

    pub(crate) async fn prefetch_action_bundle(&self, key: &Digest) -> Result<usize> {
        self.prefetch_action_bundle_with_outputs(key, None, None)
            .await
    }

    pub(crate) async fn prefetch_action_bundle_with_outputs(
        &self,
        key: &Digest,
        staging_dir: Option<PathBuf>,
        strip_header: Option<(&'static [u8], usize)>,
    ) -> Result<usize> {
        let remote_key = bundle::bundle_key(key);
        let permit = self
            .transfers
            .acquire()
            .await
            .expect("transfer semaphore remains open");
        let Some(body) = self.store.get(&remote_key).await? else {
            return Ok(0);
        };
        if body.size > bundle::MAX_BUNDLE_ENCODED_BYTES {
            return Ok(0);
        }
        let mut bytes = Vec::with_capacity(usize::try_from(body.size).unwrap_or_default());
        body.reader
            .take(bundle::MAX_BUNDLE_ENCODED_BYTES.saturating_add(1))
            .read_to_end(&mut bytes)
            .await
            .map_err(|error| {
                self.error(
                    "get action bundle",
                    ErrorKind::Unavailable,
                    format!("reading action bundle {key}: {error}"),
                )
            })?;
        drop(permit);
        if bytes.len() as u64 != body.size {
            return Ok(0);
        }
        let bundles = Arc::clone(&self.bundles);
        let (count, prefetch_blobs) =
            tokio::task::spawn_blocking(move || bundles.decode_and_load(&bytes))
                .await
                .unwrap_or(None)
                .unwrap_or((0, Vec::new()));
        if count > 0 {
            tracing::debug!(
                provider = self.store.provider(),
                bundle_key = %key,
                actions = count,
                prefetch_blobs = prefetch_blobs.len(),
                encoded_bytes = body.size,
                "prefetched remote action result bundle"
            );
            // Even an exact key can precede validation of discovered inputs.
            if let Ok(mut hints) = self.bundles.output_hints.lock() {
                let destination = bundle::PrefetchDestination {
                    staging_dir,
                    strip_header,
                };
                for digest in prefetch_blobs {
                    hints.insert(digest, destination.clone());
                }
            }
        }
        Ok(count)
    }

    pub(crate) fn use_validated_result(&self, action: &Digest, result: &ActionResult) {
        if self.bundles.lookup_action(action).as_ref() == Some(result) {
            self.mirror_bundled_result(action, result, true);
        }
        let Ok(mut hints) = self.bundles.output_hints.lock() else {
            return;
        };
        for &digest in result.outputs.values() {
            let Some(destination) = hints.remove(&digest) else {
                continue;
            };
            if is_empty_blob(&digest) || self.bundles.has_blob(&digest) {
                continue;
            }
            let Some(tx) = self.bundles.register_file_prefetch(digest) else {
                continue;
            };
            // Clone only transport handles (not `self.bundles`) so BundleState::drop
            // can abort any unclaimed prefetch tasks without a reference cycle.
            let local = self.local.clone();
            let store = Arc::clone(&self.store);
            let budget = self.budget.clone();
            let transfers = Arc::clone(&self.transfers);
            let downloads = Arc::clone(&self.downloads);
            let dir = destination
                .staging_dir
                .unwrap_or_else(|| self.local.scratch_dir());
            let handle = tokio::spawn(async move {
                let result = prefetch_single_blob(
                    local,
                    store,
                    budget,
                    transfers,
                    downloads,
                    digest,
                    dir,
                    destination.strip_header,
                )
                .await;
                let _ = tx.send(result);
            });
            self.bundles.track_prefetch_task(handle);
        }
    }

    pub(crate) async fn take_prefetched_file(&self, digest: &Digest) -> Option<PrefetchedFile> {
        let rx = self.bundles.take_file_prefetch_rx(digest)?;
        rx.await.ok().flatten()
    }

    pub(crate) fn cancel_unclaimed_prefetches(&self) {
        self.bundles.cancel_unclaimed_prefetches();
    }

    pub(crate) async fn flush_pending_mirrors(&self) {
        let batch = self.bundles.take_pending_mirrors();
        if batch.is_empty() {
            return;
        }
        mirror_action_batch(self.local.clone(), batch).await;
    }

    pub(crate) async fn publish_action_bundle(
        &self,
        key: &Digest,
        prefetch_blobs: &[Digest],
    ) -> Result<()> {
        if !self.publishes() {
            return Ok(());
        }
        let Some(encoded) = self.bundles.encode(&self.local, prefetch_blobs).await? else {
            return Ok(());
        };
        let remote_key = bundle::bundle_key(key);
        let encoded_len = encoded.len();
        let permit = self
            .transfers
            .acquire()
            .await
            .expect("transfer semaphore remains open");
        let result = self.store.put_bytes(&remote_key, encoded).await;
        drop(permit);
        match result {
            Ok(()) => {
                tracing::debug!(
                    provider = self.store.provider(),
                    bundle_key = %key,
                    prefetch_blobs = prefetch_blobs.len(),
                    encoded_bytes = encoded_len,
                    "published remote action result bundle"
                );
            }
            Err(error) => {
                tracing::debug!(
                    provider = self.store.provider(),
                    bundle_key = %key,
                    error = %error,
                    "failed to publish remote action result bundle"
                );
            }
        }
        Ok(())
    }

    pub(crate) async fn get_blob(&self, digest: &Digest) -> Result<Vec<u8>> {
        match self.local.get_blob(digest).await {
            Ok(bytes) => return Ok(bytes),
            Err(Error::BlobNotFound(_)) => {}
            Err(error) if error.is_corrupt() => {
                tracing::warn!(blob_digest = %digest, error = %error, "refetching a corrupt local blob");
            }
            Err(error) => return Err(error),
        }
        if let Some(bytes) = self.bundles.lookup_blob(digest) {
            let _ = self.local.mirror_blob(digest, &bytes).await;
            return Ok(bytes);
        }
        self.ensure_blob_local_guarded(digest, ()).await?;
        self.local.get_blob(digest).await
    }

    pub(crate) async fn copy_blob_to_file(
        &self,
        digest: &Digest,
        destination: &Path,
    ) -> Result<()> {
        self.ensure_blob_local_guarded(digest, ()).await?;
        match self.local.copy_blob_to_file(digest, destination).await {
            Err(error) if error.is_corrupt() => {
                tracing::warn!(blob_digest = %digest, error = %error, "refetching a corrupt local blob");
                self.ensure_blob_local_guarded(digest, ()).await?;
                self.local.copy_blob_to_file(digest, destination).await
            }
            result => result,
        }
    }

    pub(crate) async fn prefetch_blobs_guarded<G: Clone + Send + Sync + 'static>(
        &self,
        digests: &[Digest],
        guard: G,
    ) -> Result<()> {
        let mut digests = digests.to_vec();
        digests.sort_unstable_by_key(|digest| *digest.as_bytes());
        digests.dedup();
        futures::stream::iter(digests)
            .map(|digest| {
                let guard = guard.clone();
                async move { self.ensure_blob_local_guarded(&digest, guard).await }
            })
            .buffer_unordered(self.store.max_concurrent_transfers().max(1))
            .try_collect::<()>()
            .await
    }

    /// Fetch a blob into the local tier unless it is already there.
    pub(crate) async fn ensure_blob_local_guarded<G: Send + 'static>(
        &self,
        digest: &Digest,
        guard: G,
    ) -> Result<()> {
        if self.local.has_blob(digest).await? {
            return Ok(());
        }
        if is_empty_blob(digest) {
            self.local.mirror_blob(digest, &[]).await?;
            return Ok(());
        }
        if let Some(bytes) = self.bundles.lookup_blob(digest) {
            self.local.mirror_blob(digest, &bytes).await?;
            return Ok(());
        }
        let _flight = self.downloads.acquire(*digest).await;
        if self.local.has_blob(digest).await? {
            return Ok(());
        }
        let key = blob_key(digest);
        let mut staged = None;
        loop {
            let memory = self.budget.reserve_memory(DOWNLOAD_MEMORY_BYTES).await?;
            let permit = Arc::clone(&self.transfers)
                .acquire_owned()
                .await
                .expect("transfer semaphore remains open");
            let Some((body, compressed)) = self.store.get_zstd(&key).await? else {
                return Err(Error::BlobNotFound(*digest));
            };
            let staging = if let Some((size, reservation)) = staged.take() {
                if body.size != size {
                    return Err(self.error(
                        "get blob",
                        ErrorKind::Protocol,
                        "object size changed while waiting for staging".into(),
                    ));
                }
                reservation
            } else if let Some(reservation) = self
                .budget
                .reserve_staging(staging_bytes(body.size))
                .now_or_never()
            {
                reservation?
            } else {
                // Never wait for staging with an open response: its server may
                // be blocking a transfer that holds the staging we need.
                let size = body.size;
                drop((body, permit, memory));
                staged = Some((
                    size,
                    self.budget.reserve_staging(staging_bytes(size)).await?,
                ));
                continue;
            };
            return self
                .store_blob(digest, body, compressed, (guard, permit, memory, staging))
                .await;
        }
    }

    /// Download (if missing locally) and verify a blob, streaming its decoded
    /// bytes straight into `sink` in a single pass while mirroring the blob
    /// into local CAS.
    pub(crate) async fn restore_blob_to_sink_guarded<
        W: std::io::Write + Send + 'static,
        G: Send + 'static,
    >(
        &self,
        digest: &Digest,
        mut sink: W,
        guard: G,
    ) -> Result<W> {
        if self.local.has_blob(digest).await? {
            match self
                .local
                .stream_blob_to_sink_guarded(digest, sink, guard)
                .await
            {
                Ok(sink) => return Ok(sink),
                Err(error) => return Err(error),
            }
        }
        if is_empty_blob(digest) {
            self.local.mirror_blob(digest, &[]).await?;
            return Ok(sink);
        }
        if let Some(bytes) = self.bundles.lookup_blob(digest) {
            self.local.mirror_blob(digest, &bytes).await?;
            sink.write_all(&bytes).map_err(|source| Error::Io {
                path: self.local.blob_path(digest),
                source,
            })?;
            sink.flush().map_err(|source| Error::Io {
                path: self.local.blob_path(digest),
                source,
            })?;
            return Ok(sink);
        }
        let _flight = self.downloads.acquire(*digest).await;
        if self.local.has_blob(digest).await? {
            return self
                .local
                .stream_blob_to_sink_guarded(digest, sink, guard)
                .await;
        }
        let key = blob_key(digest);
        let mut staged = None;
        loop {
            let memory = self.budget.reserve_memory(DOWNLOAD_MEMORY_BYTES).await?;
            let permit = Arc::clone(&self.transfers)
                .acquire_owned()
                .await
                .expect("transfer semaphore remains open");
            let Some((body, compressed)) = self.store.get_zstd(&key).await? else {
                return Err(Error::BlobNotFound(*digest));
            };
            let staging = if let Some((size, reservation)) = staged.take() {
                if body.size != size {
                    return Err(self.error(
                        "get blob",
                        ErrorKind::Protocol,
                        "object size changed while waiting for staging".into(),
                    ));
                }
                reservation
            } else if let Some(reservation) = self
                .budget
                .reserve_staging(staging_bytes(body.size))
                .now_or_never()
            {
                reservation?
            } else {
                let size = body.size;
                drop((body, permit, memory));
                staged = Some((
                    size,
                    self.budget.reserve_staging(staging_bytes(size)).await?,
                ));
                continue;
            };
            let started = Instant::now();
            let size = body.size;
            let (stored, sink) = self
                .local
                .mirror_remote_verified_with_tee(
                    RemoteReader(body.reader),
                    size,
                    compressed,
                    Some(*digest),
                    None,
                    sink,
                    (guard, permit, memory, staging),
                )
                .await
                .map_err(|error| self.ingest_error(digest, error, compressed))?;
            if stored != *digest {
                return Err(self.error(
                    "get blob",
                    ErrorKind::Corrupt,
                    format!("remote blob {digest} hashed to {stored}"),
                ));
            }
            transfer::record(
                TransferDirection::Download,
                *digest,
                size,
                started.elapsed(),
            );
            return Ok(sink);
        }
    }

    async fn store_blob<G: Send + 'static>(
        &self,
        digest: &Digest,
        body: RemoteBody,
        compressed: bool,
        guard: G,
    ) -> Result<()> {
        let started = Instant::now();
        let stored = self
            .local
            .mirror_remote_verified(
                RemoteReader(body.reader),
                body.size,
                compressed,
                Some(*digest),
                None,
                guard,
            )
            .await
            .map_err(|error| self.ingest_error(digest, error, compressed))?;
        if stored != *digest {
            return Err(self.error(
                "get blob",
                ErrorKind::Corrupt,
                format!("remote blob {digest} did not match its digest"),
            ));
        }
        transfer::record(
            TransferDirection::Download,
            *digest,
            body.size,
            started.elapsed(),
        );
        Ok(())
    }

    pub(crate) async fn has_blob(&self, digest: &Digest) -> Result<bool> {
        if is_empty_blob(digest)
            || self.bundles.has_blob(digest)
            || self.local.has_blob(digest).await?
        {
            return Ok(true);
        }
        Ok(self.head_remote(&blob_key(digest)).await?.is_some())
    }

    pub(crate) async fn lookup_action_result(
        &self,
        action: &Digest,
    ) -> Result<Option<ActionCacheHit>> {
        Ok(self
            .lookup_action_result_inner(action, true)
            .await?
            .map(|hit| ActionCacheHit {
                result: hit.result,
                blobs_available: hit.blobs_available,
            }))
    }

    /// Look up an action result without probing remote output blobs up front.
    /// Callers using this rely on lazy materialization and recovery when a
    /// referenced blob has been evicted.
    pub(crate) async fn lookup_action_result_lazy(
        &self,
        action: &Digest,
    ) -> Result<Option<LazyActionCacheHit>> {
        self.lookup_action_result_inner(action, false).await
    }

    /// Queue a bundled result for the local cache. It replaces a readable
    /// local record only once the caller has `validated` it: an action that
    /// discovers its inputs keeps one key across edits, so until then the
    /// local record may be the one that matches the sources.
    fn mirror_bundled_result(&self, action: &Digest, result: &ActionResult, validated: bool) {
        let replaces = std::fs::read(self.local.action_path(action)).ok();
        let readable = replaces
            .as_deref()
            .is_some_and(|bytes| serde_json::from_slice::<ActionResult>(bytes).is_ok());
        if readable != validated {
            return;
        }
        let mirror = bundle::PendingMirror {
            action: *action,
            result: result.clone(),
            replaces,
        };
        if self.bundles.queue_mirror(mirror) >= 64 {
            let batch = self.bundles.take_pending_mirrors();
            if !batch.is_empty() {
                let local = self.local.clone();
                let handle = tokio::spawn(mirror_action_batch(local, batch));
                self.bundles.track_prefetch_task(handle);
            }
        }
    }

    async fn lookup_action_result_inner(
        &self,
        action: &Digest,
        verify_blobs: bool,
    ) -> Result<Option<LazyActionCacheHit>> {
        if !verify_blobs {
            if let Some(result) = self.bundles.lookup_action(action) {
                tracing::debug!(action_digest = %action, tier = "remote-bundle", "action cache hit");
                self.bundles.record_observed(*action, &result);
                self.mirror_bundled_result(action, &result, false);
                return Ok(Some(LazyActionCacheHit {
                    result,
                    blobs_available: false,
                    remote_unchecked: true,
                }));
            }
        }
        if let Some(result) = self.local.get_action_result(action).await? {
            tracing::debug!(action_digest = %action, tier = "local", "action cache hit");
            self.bundles.record_observed(*action, &result);
            return Ok(Some(LazyActionCacheHit {
                result,
                blobs_available: false,
                remote_unchecked: false,
            }));
        }
        let Some((result, inline_blobs)) =
            self.get_action_result_remote_with_inline(action).await?
        else {
            return Ok(None);
        };
        if verify_blobs && !self.referenced_blobs_available(&result).await? {
            tracing::debug!(
                provider = self.store.provider(),
                action_digest = %action,
                "remote action result references evicted content"
            );
            return Ok(None);
        }
        tracing::debug!(action_digest = %action, tier = "remote", "action cache hit");
        self.bundles.record_observed(*action, &result);
        if !verify_blobs {
            for (digest, bytes) in inline_blobs {
                if !self.local.has_blob(&digest).await.unwrap_or(false) {
                    let _ = self.local.put_blob(&bytes).await;
                }
            }
        }
        if let Err(error) = self
            .local
            .mirror_action_result_atomic(action, &result)
            .await
        {
            tracing::warn!(
                action_digest = %action,
                error = %error,
                "failed to persist remote action result locally"
            );
        }
        Ok(Some(LazyActionCacheHit {
            result,
            blobs_available: verify_blobs,
            remote_unchecked: !verify_blobs,
        }))
    }

    pub(crate) async fn put_action_result(
        &self,
        action: &Digest,
        result: &ActionResult,
    ) -> Result<()> {
        self.local.put_action_result(action, result).await?;
        self.bundles.record_observed(*action, result);
        self.bundles.update_prefetched_action(*action, result);
        if !self.publishes() || self.defer_result(action, result).await {
            return Ok(());
        }
        if let Err(error) = self
            .publish_action_result_remote(action, result, Publication::Ordinary)
            .await
        {
            tracing::warn!(
                provider = self.store.provider(),
                action_digest = %action,
                error = %error,
                "failed to upload action result to remote cache"
            );
        }
        Ok(())
    }

    pub(crate) async fn retained_action_result(
        &self,
        action: &Digest,
    ) -> Result<Option<ActionResult>> {
        if self.local_only.active() {
            return self.local.get_action_result(action).await;
        }
        let found = self.get_action_result_remote(action).await?;
        if self.local_only.active() {
            return self.local.get_action_result(action).await;
        }
        self.require_conditional_create()?;
        Ok(found)
    }

    pub(crate) async fn establish_action_result(
        &self,
        action: &Digest,
        result: &ActionResult,
    ) -> Result<ActionResult> {
        if self.local_only.active() {
            return self.local.establish_action_result(action, result).await;
        }
        if let Some(winner) = self.retained_action_result(action).await? {
            return Ok(winner);
        }
        if self.local_only.active() {
            return self.local.establish_action_result(action, result).await;
        }
        if self.access == RemoteAccess::ReadOnly {
            return Err(self.error(
                "establish action result",
                ErrorKind::Refused,
                "cannot establish an immutable result in a read-only remote cache".into(),
            ));
        }
        let published = self
            .publish_action_result_remote(action, result, Publication::Immutable)
            .await;
        if self.local_only.active() {
            return self.local.establish_action_result(action, result).await;
        }
        published?;
        let winner = self.retained_action_result(action).await?.ok_or_else(|| {
            self.error(
                "establish action result",
                ErrorKind::Protocol,
                "conditionally established action result is not readable".into(),
            )
        })?;
        Ok(winner)
    }

    fn require_conditional_create(&self) -> Result<()> {
        if self.store.supports_conditional_create() {
            Ok(())
        } else {
            Err(Error::InvalidConfig {
                provider: self.store.provider(),
                message: "immutable action results require atomic conditional creation".into(),
            })
        }
    }

    async fn get_action_result_remote(&self, action: &Digest) -> Result<Option<ActionResult>> {
        Ok(self
            .get_action_result_remote_with_inline(action)
            .await?
            .map(|(result, _)| result))
    }

    async fn get_action_result_remote_with_inline(
        &self,
        action: &Digest,
    ) -> Result<Option<(ActionResult, Vec<(Digest, Vec<u8>)>)>> {
        let key = action_key(action);
        let mut expected = EXPECTED_ACTION_RECORD_BYTES;
        let (body, _held) = loop {
            let memory = self.budget.reserve_memory(record_memory(expected)).await?;
            let permit = self
                .transfers
                .acquire()
                .await
                .expect("transfer semaphore remains open");
            let Some(body) = self.store.get(&key).await? else {
                return Ok(None);
            };
            let size = body.size;
            if size > MAX_ACTION_RECORD_BYTES {
                return Err(self.error(
                    "get action result",
                    ErrorKind::Protocol,
                    format!("action record {action} is {size} bytes"),
                ));
            }
            if size <= expected {
                break (body, (permit, memory, None));
            }
            let extra = record_memory(size) - record_memory(expected);
            if let Some(extra) = self.budget.reserve_memory(extra).now_or_never() {
                break (body, (permit, memory, Some(extra?)));
            }
            // Never wait for memory with an open response: its server may be
            // blocking a transfer that holds the memory we need.
            drop((body, permit, memory));
            expected = size;
        };
        let size = body.size;
        let mut bytes = Vec::with_capacity(usize::try_from(size + 1).unwrap_or_default());
        body.reader
            .take(body.size.saturating_add(1))
            .read_to_end(&mut bytes)
            .await
            .map_err(|error| {
                self.error(
                    "get action result",
                    ErrorKind::Unavailable,
                    format!("reading action record {action}: {error}"),
                )
            })?;
        if bytes.len() as u64 != body.size {
            return Err(self.error(
                "get action result",
                ErrorKind::Protocol,
                format!(
                    "action record {action} declared {} bytes and returned {}",
                    body.size,
                    bytes.len()
                ),
            ));
        }
        let decoded: RemoteActionRecord = serde_json::from_slice(&bytes).map_err(|error| {
            self.error(
                "get action result",
                ErrorKind::Protocol,
                format!("action record {action} is malformed: {error}"),
            )
        })?;
        let inline_blobs = self.decode_inline_blobs(action, decoded.inline_blobs)?;
        Ok(Some((decoded.result, inline_blobs)))
    }

    fn decode_inline_blobs(
        &self,
        action: &Digest,
        entries: BTreeMap<String, String>,
    ) -> Result<Vec<(Digest, Vec<u8>)>> {
        let mut inline_blobs = Vec::with_capacity(entries.len());
        let mut inline_total = 0_u64;
        for (hex_digest, encoded) in entries {
            let digest: Digest = hex_digest.parse().map_err(|_| {
                self.error(
                    "get action result",
                    ErrorKind::Corrupt,
                    format!(
                        "inline blob key `{hex_digest}` in action record {action} is malformed"
                    ),
                )
            })?;
            let raw = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|error| {
                    self.error(
                        "get action result",
                        ErrorKind::Corrupt,
                        format!(
                            "inline blob {digest} in action record {action} is malformed: {error}"
                        ),
                    )
                })?;
            inline_total = inline_total.saturating_add(raw.len() as u64);
            if raw.len() as u64 > MAX_INLINE_BLOB_BYTES || inline_total > MAX_TOTAL_INLINE_BYTES {
                return Err(self.error(
                    "get action result",
                    ErrorKind::Protocol,
                    format!("inline blobs in action record {action} exceed size limit"),
                ));
            }
            if Digest::of_bytes(&raw) != digest {
                return Err(self.error(
                    "get action result",
                    ErrorKind::Corrupt,
                    format!("inline blob digest mismatch in action record {action} for {digest}"),
                ));
            }
            inline_blobs.push((digest, raw));
        }
        Ok(inline_blobs)
    }

    async fn referenced_blobs_available(&self, result: &ActionResult) -> Result<bool> {
        let mut keys = Vec::new();
        for digest in referenced_blobs(result) {
            if !is_empty_blob(digest) && !self.local.has_blob(digest).await? {
                keys.push(blob_key(digest));
            }
        }
        keys.sort_unstable();
        keys.dedup();
        if keys.is_empty() {
            return Ok(true);
        }
        Ok(self
            .head_remote_many(&keys)
            .await?
            .iter()
            .all(Option::is_some))
    }

    /// Upload every referenced blob, then the record, so a reader never sees
    /// a record before its content.
    async fn publish_action_result_remote(
        &self,
        action: &Digest,
        result: &ActionResult,
        publication: Publication,
    ) -> Result<()> {
        let mut digests: Vec<Digest> = referenced_blobs(result).copied().collect();
        digests.sort_unstable_by_key(|digest| *digest.as_bytes());
        digests.dedup();
        if publication != Publication::BlobsUploaded {
            self.upload_local_blobs(&digests).await?;
        }
        let conditional = publication == Publication::Immutable;
        let mut base_size = RecordSize(0);
        serde_json::to_writer(&mut base_size, result).expect("ActionResult is serializable");
        if base_size.0 > MAX_ACTION_RECORD_BYTES {
            return Err(self.error(
                "put action result",
                ErrorKind::Exhausted,
                "action record exceeds the maximum supported size".to_string(),
            ));
        }
        let mut inline_blobs = BTreeMap::new();
        if !conditional && base_size.0 + 128 < EXPECTED_ACTION_RECORD_BYTES {
            let mut inline_raw_bytes = 0_u64;
            let mut estimated_json_bytes = base_size.0 + 32;
            for digest in &digests {
                if is_empty_blob(digest) {
                    continue;
                }
                let Ok(blob_len) = self.local.blob_size(digest).await else {
                    continue;
                };
                if blob_len == 0
                    || blob_len > MAX_INLINE_BLOB_BYTES
                    || inline_raw_bytes + blob_len > MAX_TOTAL_INLINE_BYTES
                {
                    continue;
                }
                let encoded_len = blob_len.div_ceil(3) * 4 + 80;
                if estimated_json_bytes + encoded_len > EXPECTED_ACTION_RECORD_BYTES {
                    continue;
                }
                if let Ok(raw) = self.local.get_blob(digest).await {
                    if raw.len() as u64 == blob_len {
                        inline_raw_bytes += blob_len;
                        estimated_json_bytes += encoded_len;
                        inline_blobs.insert(
                            digest.to_string(),
                            base64::engine::general_purpose::STANDARD.encode(&raw),
                        );
                    }
                }
            }
        }
        let wire = RemoteActionRecord {
            result: result.clone(),
            inline_blobs,
        };
        let mut size = RecordSize(0);
        serde_json::to_writer(&mut size, &wire).expect("RemoteActionRecord is serializable");
        if size.0 > MAX_ACTION_RECORD_BYTES {
            return Err(self.error(
                "put action result",
                ErrorKind::Exhausted,
                "action record exceeds the maximum supported size".to_string(),
            ));
        }
        let memory = self.budget.reserve_memory(size.0).await?;
        let mut record =
            Vec::with_capacity(usize::try_from(size.0).expect("record is at most 16 MiB"));
        serde_json::to_writer(&mut record, &wire).expect("RemoteActionRecord is serializable");
        let permit = Arc::clone(&self.transfers)
            .acquire_owned()
            .await
            .expect("transfer semaphore remains open");
        let store = Arc::clone(&self.store);
        let key = action_key(action);
        self.finish_upload(async move {
            let _owner = (memory, permit);
            if conditional {
                store
                    .create_bytes(&key, Bytes::from(record))
                    .await
                    .map(|_| ())
            } else {
                store.put_bytes(&key, Bytes::from(record)).await
            }
        })
        .await
    }

    async fn upload_bytes(&self, digest: &Digest, bytes: &[u8]) -> Result<()> {
        if is_empty_blob(digest) {
            return Ok(());
        }
        let key = blob_key(digest);
        let size = bytes.len() as u64;
        if self.head_remote(&key).await? == Some(size) {
            return Ok(());
        }
        let memory = self.budget.reserve_memory(size).await?;
        let permit = Arc::clone(&self.transfers)
            .acquire_owned()
            .await
            .expect("transfer semaphore remains open");
        let bytes = Bytes::copy_from_slice(bytes);
        let store = Arc::clone(&self.store);
        self.finish_upload(async move {
            let _owner = (memory, permit);
            store.put_bytes(&key, bytes).await
        })
        .await
    }

    /// Publish a local blob from a verified copy in temporary space, which
    /// counts against the staging budget like a download does. A blob the
    /// store already holds at the same size is not sent again.
    pub(crate) async fn upload_local_blob(&self, digest: &Digest) -> Result<()> {
        if is_empty_blob(digest) {
            return Ok(());
        }
        let key = blob_key(digest);
        let size = self.local.blob_size(digest).await?;
        if self.head_remote(&key).await? == Some(size) {
            return Ok(());
        }
        self.upload_missing_local_blob(digest, size).await
    }

    async fn upload_local_blobs(&self, digests: &[Digest]) -> Result<()> {
        let concurrency = self.store.max_concurrent_transfers().max(1);
        let chunk = self.store.max_head_batch_keys().max(concurrency);
        let mut outcome = Ok(());
        for digests in digests.chunks(chunk) {
            let mut blobs = Vec::with_capacity(digests.len());
            for digest in digests {
                if !is_empty_blob(digest) {
                    match self.local.blob_size(digest).await {
                        Ok(size) => blobs.push((*digest, size)),
                        Err(error) => outcome = outcome.and(Err(error)),
                    }
                }
            }
            if blobs.is_empty() {
                continue;
            }
            let keys = blobs
                .iter()
                .map(|(digest, _)| blob_key(digest))
                .collect::<Vec<_>>();
            let sizes = match self.head_remote_many(&keys).await {
                Ok(sizes) => Some(sizes),
                Err(error) if blobs.len() == 1 => {
                    outcome = outcome.and(Err(error));
                    continue;
                }
                Err(error) => {
                    tracing::warn!(%error, "batch lookup failed, checking blobs individually");
                    None
                }
            };
            // A failed sibling must not detach an in-flight PUT from the flush barrier.
            let sizes = sizes.as_deref();
            let keys = &keys;
            outcome = futures::stream::iter(blobs.into_iter().enumerate())
                .map(|(index, (digest, size))| async move {
                    let remote_size = match sizes {
                        Some(sizes) => sizes[index],
                        None => self.head_remote(&keys[index]).await?,
                    };
                    if remote_size == Some(size) {
                        return Ok(());
                    }
                    self.upload_missing_local_blob(&digest, size).await
                })
                .buffer_unordered(concurrency)
                .fold(outcome, |prior, next| {
                    futures::future::ready(prior.and(next))
                })
                .await;
        }
        outcome
    }

    async fn upload_missing_local_blob(&self, digest: &Digest, size: u64) -> Result<()> {
        let key = blob_key(digest);
        let staging = self.budget.reserve_staging(size).await?;
        let memory = self
            .budget
            .reserve_memory(self.store.upload_memory(size).max(DOWNLOAD_MEMORY_BYTES))
            .await?;
        let permit = Arc::clone(&self.transfers)
            .acquire_owned()
            .await
            .expect("transfer semaphore remains open");
        let directory = tempfile::tempdir().map_err(|source| Error::Io {
            path: std::env::temp_dir(),
            source,
        })?;
        let path = directory.path().join("blob");
        let owner = Arc::new((directory, permit, memory, staging));
        self.local
            .copy_blob_to_file_guarded(digest, &path, Arc::clone(&owner), |reader, writer| {
                let mut reader = std::io::BufReader::with_capacity(512 * 1024, reader);
                std::io::copy(&mut reader, writer).map(|_| ())
            })
            .await?;
        let store = Arc::clone(&self.store);
        self.finish_upload(async move {
            let _owner = owner;
            store.put_file(&key, &path, size).await
        })
        .await
    }

    async fn finish_upload(
        &self,
        upload: impl std::future::Future<Output = Result<()>> + Send + 'static,
    ) -> Result<()> {
        // Backends can detach blocking writes on cancellation. Keep their
        // future and admission alive until those writes actually finish.
        tokio::spawn(transfer::propagate(upload))
            .await
            .map_err(|_| self.error("put", ErrorKind::Unavailable, "upload task failed".into()))?
    }

    async fn head_remote(&self, key: &str) -> Result<Option<u64>> {
        let _permit = self
            .transfers
            .acquire()
            .await
            .expect("transfer semaphore remains open");
        self.store.head(key).await
    }

    async fn head_remote_many(&self, keys: &[String]) -> Result<Vec<Option<u64>>> {
        let batch_size = self.store.max_head_batch_keys().max(1);
        futures::stream::iter((0..keys.len()).step_by(batch_size))
            .map(|offset| {
                let keys = keys[offset..keys.len().min(offset.saturating_add(batch_size))].to_vec();
                async move {
                    let _permit = self
                        .transfers
                        .acquire()
                        .await
                        .expect("transfer semaphore remains open");
                    let sizes = self.store.head_many(&keys).await?;
                    if sizes.len() != keys.len() {
                        return Err(self.error(
                            "head many",
                            ErrorKind::Protocol,
                            "availability response count does not match request".into(),
                        ));
                    }
                    Ok((offset, sizes))
                }
            })
            .buffer_unordered(self.store.max_concurrent_transfers().max(1))
            .try_fold(
                vec![None; keys.len()],
                |mut sizes, (offset, batch)| async move {
                    sizes[offset..offset + batch.len()].copy_from_slice(&batch);
                    Ok(sizes)
                },
            )
            .await
    }

    fn ingest_error(&self, digest: &Digest, error: Error, compressed: bool) -> Error {
        let Error::Io { source, .. } = &error else {
            return error;
        };
        if let Some(read) = source
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<RemoteReadFailed>())
        {
            return self.error(
                "get blob",
                ErrorKind::Unavailable,
                format!("reading remote blob {digest}: {}", read.0),
            );
        }
        let corrupt_decode = compressed
            && source.raw_os_error().is_none()
            && matches!(
                source.kind(),
                std::io::ErrorKind::Other | std::io::ErrorKind::Unsupported
            );
        if error.kind() == ErrorKind::Io
            && (corrupt_decode
                || matches!(
                    source.kind(),
                    std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof
                ))
        {
            return self.error(
                "get blob",
                ErrorKind::Corrupt,
                format!("remote blob {digest} failed verification: {source}"),
            );
        }
        error
    }

    fn error(&self, operation: &'static str, kind: ErrorKind, message: String) -> Error {
        Error::remote(self.store.provider(), operation, kind, message)
    }
}

/// Marks transport failures so ingest can tell them from verification
/// failures, which surface as I/O errors too.
struct RemoteReader(Pin<Box<dyn AsyncRead + Send>>);

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct RemoteReadFailed(std::io::Error);

impl AsyncRead for RemoteReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        self.0.as_mut().poll_read(cx, buf).map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData {
                error
            } else {
                std::io::Error::other(RemoteReadFailed(error))
            }
        })
    }
}

struct RecordSize(u64);

impl std::io::Write for RecordSize {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len() as u64);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn referenced_blobs(result: &ActionResult) -> impl Iterator<Item = &Digest> {
    result
        .stdout
        .iter()
        .chain(result.stderr.iter())
        .chain(result.outputs.values())
}

fn staging_bytes(raw: u64) -> u64 {
    // Ingest stages the raw body and may also stage its compressed form.
    raw.saturating_mul(2).saturating_add(64 * 1024)
}

/// Key a store holds content under.
pub fn blob_key(digest: &Digest) -> String {
    format!("cas/{}", digest.to_hex())
}

/// Key a store holds an action record under.
pub fn action_key(action: &Digest) -> String {
    format!("ac/{}", action.to_hex())
}

async fn mirror_action_batch(local: Cas, batch: Vec<bundle::PendingMirror>) {
    let _ = tokio::task::spawn_blocking(move || {
        use std::collections::HashSet;
        use std::io::Write as _;

        let mut created_dirs = HashSet::new();
        for mirror in batch {
            let path = local.action_path(&mirror.action);
            // A result stored since the lookup is newer than this one.
            if std::fs::read(&path).ok() != mirror.replaces {
                continue;
            }
            let Some(parent) = path.parent() else {
                continue;
            };
            if created_dirs.insert(parent.to_path_buf()) {
                let _ = std::fs::create_dir_all(parent);
            }
            let Ok(bytes) = serde_json::to_vec(&mirror.result) else {
                continue;
            };
            let Ok(mut temp) = tempfile::NamedTempFile::new_in(parent) else {
                continue;
            };
            if temp.write_all(&bytes).is_ok() {
                let _ = temp.persist(&path);
            }
        }
    })
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn prefetch_single_blob(
    local: Cas,
    store: Arc<dyn RemoteStore>,
    budget: TransferBudget,
    transfers: Arc<Semaphore>,
    downloads: Arc<Flights>,
    digest: Digest,
    staging_dir: PathBuf,
    strip_header: Option<(&'static [u8], usize)>,
) -> Option<PrefetchedFile> {
    if crate::filesystem::ensure_dir(&staging_dir).await.is_err() {
        return None;
    }
    let sink = bundle::PrefetchedBlobSink::new(staging_dir, strip_header);
    if local.has_blob(&digest).await.unwrap_or(false) {
        let sink = local
            .stream_blob_to_sink_guarded(&digest, sink, ())
            .await
            .ok()?;
        return sink.finish().ok();
    }
    let _flight = downloads.acquire(digest).await;
    if local.has_blob(&digest).await.unwrap_or(false) {
        let sink = local
            .stream_blob_to_sink_guarded(&digest, sink, ())
            .await
            .ok()?;
        return sink.finish().ok();
    }
    let key = blob_key(&digest);
    let mut staged = None;
    loop {
        let memory = budget.reserve_memory(DOWNLOAD_MEMORY_BYTES).await.ok()?;
        let permit = Arc::clone(&transfers).acquire_owned().await.ok()?;
        let (body, compressed) = store.get_zstd(&key).await.ok()??;
        let staging = if let Some((size, reservation)) = staged.take() {
            if body.size != size {
                return None;
            }
            reservation
        } else if let Some(reservation) = budget
            .reserve_staging(staging_bytes(body.size))
            .now_or_never()
        {
            reservation.ok()?
        } else {
            let size = body.size;
            drop((body, permit, memory));
            staged = Some((
                size,
                budget.reserve_staging(staging_bytes(size)).await.ok()?,
            ));
            continue;
        };
        let started = Instant::now();
        let size = body.size;
        let (stored, sink) = local
            .mirror_remote_verified_with_tee(
                RemoteReader(body.reader),
                size,
                compressed,
                Some(digest),
                None,
                sink,
                (permit, memory, staging),
            )
            .await
            .ok()?;
        if stored != digest {
            return None;
        }
        transfer::record(TransferDirection::Download, digest, size, started.elapsed());
        return sink.finish().ok();
    }
}

fn is_empty_blob(digest: &Digest) -> bool {
    *digest == Digest::of_bytes(&[])
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod admission_tests;

#[cfg(test)]
mod upload_tests;

#[cfg(test)]
mod establishment_tests;
