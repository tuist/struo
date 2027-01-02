use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt};

use crate::remote::{RemoteAccess, RemoteCache, RemoteStore};
use crate::tuist::{TuistCache, TuistCacheConfig};
use crate::{ActionResult, Cas, Digest, Error, GcReport, Result, Stats, TransferBudget};

mod producer;

const STREAM_REMOTE_UPLOAD_LIMIT: u64 = 8 * 1024 * 1024;

/// The cache a command talks to: a local store, optionally fronting a
/// remote tier.
///
/// Every method dispatches to the selected tier, so callers do not branch
/// on which provider is configured.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum CacheProvider {
    /// Filesystem-backed store with no remote tier.
    Local(Cas),
    /// Local store fronting a Remote Execution API tier, either a Tuist
    /// project or a generic REAPI service, which is consulted on a local miss
    /// and mirrored to on write.
    Tuist(TuistCache),
    /// Local store fronting a keyed [`RemoteStore`], such as an object
    /// storage bucket, consulted on a local miss and published to on write.
    Remote(RemoteCache),
}

/// An action result and the availability established by this lookup.
#[derive(Debug)]
pub struct ActionCacheHit {
    /// The cached result, without changing its serialized representation.
    pub result: ActionResult,
    /// All referenced blobs were available when this lookup completed.
    ///
    /// Persisted local records do not establish this. Even when true, a
    /// restore must verify content and recover from subsequent eviction.
    pub blobs_available: bool,
}

/// An action result looked up without probing every remote output blob up front.
#[derive(Debug)]
pub struct LazyActionCacheHit {
    /// The cached result, without changing its serialized representation.
    pub result: ActionResult,
    /// All referenced blobs were verified present when this lookup completed.
    pub blobs_available: bool,
    /// The record came from a remote tier (or prefetched remote bundle) without
    /// verifying output blob existence; callers must recover on `BlobNotFound`.
    pub remote_unchecked: bool,
}

impl CacheProvider {
    /// Open a purely local store rooted at `root`.
    pub fn open_local(root: impl Into<PathBuf>) -> Self {
        Self::Local(Cas::open(root))
    }

    /// Open a local store backed by the Tuist remote tier.
    ///
    /// `auth_root` holds the credentials the remote tier authenticates
    /// with; it is kept separate from the cache root so clearing the
    /// cache never signs the user out.
    pub fn tuist(
        local_root: impl Into<PathBuf>,
        auth_root: impl AsRef<Path>,
        config: TuistCacheConfig,
    ) -> Result<Self> {
        Ok(Self::Tuist(TuistCache::new(
            Cas::open(local_root),
            auth_root,
            config,
        )?))
    }

    /// Open a local store backed by a generic REAPI service. Like Bazel's
    /// `--remote_cache`, an `http://` or `https://` URL selects Bazel's HTTP
    /// cache protocol instead of gRPC.
    pub fn reapi(local_root: impl Into<PathBuf>, config: crate::ReapiConfig) -> Result<Self> {
        let url = config.url.trim();
        if url.starts_with("http://") || url.starts_with("https://") {
            if !config.instance_name.is_empty() {
                return Err(crate::Error::InvalidConfig {
                    provider: "reapi",
                    message: "`instance_name` needs a grpc:// or grpcs:// URL; Bazel's HTTP cache protocol has no instance names".into(),
                });
            }
            let auth = if config.headers.is_empty() {
                crate::HttpCacheAuth::None
            } else {
                crate::HttpCacheAuth::Headers(config.headers)
            };
            let mut http = crate::HttpCacheRemote::new(url, None, auth)?;
            if let Some(bearer) = config.bearer {
                http = http.with_oidc(bearer)?;
            }
            return Ok(Self::remote(
                local_root,
                std::sync::Arc::new(crate::BazelHttpRemote::new(http)),
                crate::RemoteAccess::from_config(config.read_only)?,
            ));
        }
        Ok(Self::Tuist(TuistCache::reapi(
            Cas::open(local_root),
            config,
        )?))
    }

    /// Open a local store fronting `store`.
    pub fn remote(
        local_root: impl Into<PathBuf>,
        store: std::sync::Arc<dyn RemoteStore>,
        access: RemoteAccess,
    ) -> Self {
        Self::Remote(RemoteCache::new(Cas::open(local_root), store, access))
    }

    /// A cache whose remote tier could not be built because `error` says no
    /// credential is available. It uses its local tier alone, and
    /// [`missing_credential`](Self::missing_credential) reports `error` to
    /// work that needs the remote.
    pub fn without_credential(local_root: impl Into<PathBuf>, error: &Error) -> Self {
        Self::Remote(RemoteCache::without_credential(
            Cas::open(local_root),
            error,
        ))
    }

    /// Why this cache uses its local tier alone, when its remote tier has no
    /// credential.
    pub fn missing_credential(&self) -> Option<Error> {
        match self {
            Self::Local(_) => None,
            Self::Tuist(cache) => cache.missing_credential(),
            Self::Remote(cache) => cache.missing_credential(),
        }
    }

    /// Draw this provider's remote transfers, and those of every clone made
    /// from it afterwards, from `budget`.
    ///
    /// Without a budget each remote provider uses its own
    /// [`TransferBudget::default`]. Pass one budget to every provider that
    /// should share an allowance. A local-only provider moves no remote
    /// transfers and keeps no budget.
    #[must_use]
    pub fn with_transfer_budget(mut self, budget: TransferBudget) -> Self {
        match &mut self {
            Self::Local(_) => {}
            Self::Tuist(cache) => cache.set_transfer_budget(budget),
            Self::Remote(cache) => cache.set_transfer_budget(budget),
        }
        self
    }

    /// The budget remote transfers draw from, if this provider has a remote
    /// tier.
    pub fn transfer_budget(&self) -> Option<&TransferBudget> {
        match self {
            Self::Local(_) => None,
            Self::Tuist(cache) => Some(cache.transfer_budget()),
            Self::Remote(cache) => Some(cache.transfer_budget()),
        }
    }

    /// Open a provider with `open`, which gets the local store and reads
    /// environment variables from `credentials` first. Executors that run
    /// commands for this provider read them from there as well.
    pub fn with_credentials<E>(
        credentials: crate::Credentials,
        open: impl FnOnce() -> std::result::Result<Self, E>,
    ) -> std::result::Result<Self, E> {
        let mut provider = credentials.clone().sync_scope(open)?;
        let local = match &mut provider {
            Self::Local(cas) => cas,
            Self::Tuist(cache) => cache.local_mut(),
            Self::Remote(cache) => cache.local_mut(),
        };
        local.set_credentials(credentials);
        Ok(provider)
    }

    /// What this provider was opened with in place of environment variables.
    pub fn credentials(&self) -> &crate::Credentials {
        match self {
            Self::Local(cas) => cas,
            Self::Tuist(cache) => cache.local(),
            Self::Remote(cache) => cache.local(),
        }
        .credentials()
    }

    /// Filesystem root of the local tier, remote tier or not.
    pub fn root(&self) -> &Path {
        match self {
            Self::Local(cas) => cas.root(),
            Self::Tuist(cache) => cache.local().root(),
            Self::Remote(cache) => cache.local().root(),
        }
    }

    /// Whether this provider has a remote tier behind the local store.
    pub fn has_remote(&self) -> bool {
        !matches!(self, Self::Local(_)) && self.missing_credential().is_none()
    }

    /// Store a blob already held in memory and return its digest.
    ///
    /// Prefer [`put_stream`](Self::put_stream) for anything file-sized.
    pub fn put_blob<'a>(
        &'a self,
        bytes: &'a [u8],
    ) -> futures::future::BoxFuture<'a, Result<Digest>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.put_blob(bytes).await,
                Self::Tuist(cache) => cache.put_blob(bytes).await,
                Self::Remote(cache) => cache.put_blob(bytes).await,
            }
        })
    }

    /// Store a blob by streaming it, without holding it all in memory.
    ///
    /// Only blobs below an internal size limit are mirrored to a remote
    /// tier, so a huge stream stays local rather than stalling the write
    /// on a slow upload. The mirror streams from the local copy rather than
    /// reading it into memory.
    pub async fn put_stream<R: AsyncRead + Unpin>(&self, reader: R) -> Result<Digest> {
        self.put_stream_sized(reader, None).await
    }

    /// Like [`put_stream`](Self::put_stream), with a byte length validated
    /// before publication and supplied to the local compression encoder.
    pub async fn put_stream_sized<R: AsyncRead + Unpin>(
        &self,
        reader: R,
        expected: Option<u64>,
    ) -> Result<Digest> {
        match self {
            Self::Local(cas) => cas.put_stream_sized(reader, expected).await,
            Self::Tuist(cache) => {
                let digest = cache.local().put_stream_sized(reader, expected).await?;
                if cache.local().blob_size(&digest).await? <= STREAM_REMOTE_UPLOAD_LIMIT {
                    cache.publish_local_blob(&digest).await;
                }
                Ok(digest)
            }
            Self::Remote(cache) => {
                let digest = cache.local().put_stream_sized(reader, expected).await?;
                if cache.local().blob_size(&digest).await? <= STREAM_REMOTE_UPLOAD_LIMIT {
                    cache.publish_local_blob(&digest).await;
                }
                Ok(digest)
            }
        }
    }

    /// The local tier alone. Writes through it are not mirrored; pass their
    /// digests to [`publish_blobs`](Self::publish_blobs) to mirror them
    /// together.
    #[must_use]
    pub fn local_tier(&self) -> CacheProvider {
        match self {
            Self::Local(cas) => Self::Local(cas.clone()),
            Self::Tuist(cache) => Self::Local(cache.local().clone()),
            Self::Remote(cache) => Self::Local(cache.local().clone()),
        }
    }

    /// Mirror blobs written through [`local_tier`](Self::local_tier), with
    /// the same size policy as [`put_stream`](Self::put_stream). The Tuist
    /// tier checks which ones it lacks in one request per batch. Best effort,
    /// like every remote write.
    pub fn publish_blobs<'a>(
        &'a self,
        digests: &'a [Digest],
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let local = match self {
                Self::Local(_) => return Ok(()),
                Self::Tuist(cache) => cache.local(),
                Self::Remote(cache) => cache.local(),
            };
            let mut small = Vec::with_capacity(digests.len());
            for digest in digests {
                if local.blob_size(digest).await? <= STREAM_REMOTE_UPLOAD_LIMIT {
                    small.push(*digest);
                }
            }
            small.sort_unstable_by_key(|digest| *digest.as_bytes());
            small.dedup();
            match self {
                Self::Local(_) => {}
                Self::Tuist(cache) => cache.publish_local_blobs(&small).await,
                Self::Remote(cache) => cache.publish_local_blobs(&small).await,
            }
            Ok(())
        })
    }

    /// Read a whole blob into memory, consulting the remote tier on a
    /// local miss.
    ///
    /// Use [`copy_blob_to_file`](Self::copy_blob_to_file) or
    /// [`read_blob_limited`](Self::read_blob_limited) when the blob may
    /// be large.
    pub fn get_blob<'a>(
        &'a self,
        digest: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.get_blob(digest).await,
                Self::Tuist(cache) => cache.get_blob(digest).await,
                Self::Remote(cache) => cache.get_blob(digest).await,
            }
        })
    }

    /// Materialize a blob at `destination`, streaming it rather than
    /// buffering it in memory.
    ///
    /// The bytes are verified against `digest` while they are copied. Fails
    /// with [`Error::BlobNotFound`](crate::Error::BlobNotFound) only when the
    /// blob is confirmed absent; a local copy that fails verification is
    /// removed and reported as corrupt, after one refetch when a remote tier
    /// holds it.
    pub fn copy_blob_to_file<'a>(
        &'a self,
        digest: &'a Digest,
        destination: &'a Path,
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.copy_blob_to_file(digest, destination).await,
                Self::Tuist(cache) => cache.copy_blob_to_file(digest, destination).await,
                Self::Remote(cache) => cache.copy_blob_to_file(digest, destination).await,
            }
        })
    }

    /// Fetch missing remote blobs into the local tier in bounded collections.
    ///
    /// A local-only provider does nothing. This does not pin or verify existing
    /// local content; subsequent reads still verify and recover from eviction.
    pub fn prefetch_blobs<'a>(
        &'a self,
        digests: &'a [Digest],
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move { self.prefetch_blobs_guarded(digests, ()).await })
    }

    /// Prefetch while retaining an owner through any active ingestion work.
    pub async fn prefetch_blobs_guarded<G: Send + 'static>(
        &self,
        digests: &[Digest],
        guard: G,
    ) -> Result<()> {
        match self {
            Self::Local(_) => Ok(()),
            Self::Tuist(cache) => {
                let owner = std::sync::Arc::new(std::sync::Mutex::new(guard));
                cache.prefetch_blobs_guarded(digests, owner).await
            }
            Self::Remote(cache) => {
                let owner = std::sync::Arc::new(std::sync::Mutex::new(guard));
                cache.prefetch_blobs_guarded(digests, owner).await
            }
        }
    }

    /// Stage a blob for opaque read-only access under an existing directory.
    ///
    /// Raw immutable storage can be pinned without copying. Compressed storage
    /// and filesystems without hardlink support use bounded decoding instead.
    pub fn stage_blob<'a>(
        &'a self,
        digest: &'a Digest,
        parent: &'a Path,
    ) -> futures::future::BoxFuture<'a, Result<crate::StagedBlob>> {
        Box::pin(async move { self.stage_blob_guarded(digest, parent, ()).await })
    }

    /// Verify and stream a blob's decoded bytes directly into `sink` in a
    /// single pass, downloading from the remote tier when absent locally.
    pub async fn restore_blob_to_sink_guarded<
        W: std::io::Write + Send + 'static,
        G: Send + 'static,
    >(
        &self,
        digest: &Digest,
        sink: W,
        guard: G,
    ) -> Result<W> {
        match self {
            Self::Local(cas) => cas.stream_blob_to_sink_guarded(digest, sink, guard).await,
            Self::Remote(cache) => {
                cache
                    .restore_blob_to_sink_guarded(digest, sink, guard)
                    .await
            }
            Self::Tuist(cache) => {
                let owner = std::sync::Arc::new(std::sync::Mutex::new(guard));
                cache
                    .ensure_blob_local_guarded(digest, std::sync::Arc::clone(&owner))
                    .await?;
                cache
                    .local()
                    .stream_blob_to_sink_guarded(digest, sink, owner)
                    .await
            }
        }
    }

    /// Stage a blob while retaining an owner through blocking decoding work.
    ///
    /// Cancellation retains the owner through remote ingestion and local decoding,
    /// and retains private staging until decoding finishes. The completed lease
    /// does not retain the owner.
    pub async fn stage_blob_guarded<G: Send + 'static>(
        &self,
        digest: &Digest,
        parent: &Path,
        guard: G,
    ) -> Result<crate::StagedBlob> {
        match self {
            Self::Local(cas) => cas.stage_blob_guarded(digest, parent, guard).await,
            Self::Tuist(cache) => {
                // Share a Send-only guard without adding a Sync bound to the API.
                let owner = std::sync::Arc::new(std::sync::Mutex::new(guard));
                cache
                    .ensure_blob_local_guarded(digest, std::sync::Arc::clone(&owner))
                    .await?;
                match cache
                    .local()
                    .stage_blob_guarded(digest, parent, std::sync::Arc::clone(&owner))
                    .await
                {
                    Err(error) if error.is_corrupt() => {
                        cache
                            .ensure_blob_local_guarded(digest, std::sync::Arc::clone(&owner))
                            .await?;
                        cache
                            .local()
                            .stage_blob_guarded(digest, parent, owner)
                            .await
                    }
                    result => result,
                }
            }
            Self::Remote(cache) => {
                // Share a Send-only guard without adding a Sync bound to the API.
                let owner = std::sync::Arc::new(std::sync::Mutex::new(guard));
                cache
                    .ensure_blob_local_guarded(digest, std::sync::Arc::clone(&owner))
                    .await?;
                match cache
                    .local()
                    .stage_blob_guarded(digest, parent, std::sync::Arc::clone(&owner))
                    .await
                {
                    Err(error) if error.is_corrupt() => {
                        cache
                            .ensure_blob_local_guarded(digest, std::sync::Arc::clone(&owner))
                            .await?;
                        cache
                            .local()
                            .stage_blob_guarded(digest, parent, owner)
                            .await
                    }
                    result => result,
                }
            }
        }
    }

    /// Read at most `limit` bytes of a blob, from the start or, when
    /// `from_end` is set, from the tail.
    ///
    /// Returns the bytes and whether the blob was longer than `limit`.
    /// Reading the tail is what a caller wants when surfacing the end of
    /// a long log without paying for the whole thing.
    pub fn read_blob_limited<'a>(
        &'a self,
        digest: &'a Digest,
        limit: u64,
        from_end: bool,
    ) -> futures::future::BoxFuture<'a, Result<(Vec<u8>, bool)>> {
        Box::pin(async move {
            let directory = tempfile::tempdir().map_err(|source| crate::Error::Io {
                path: std::env::temp_dir(),
                source,
            })?;
            let path = directory.path().join("blob");
            self.copy_blob_to_file(digest, &path).await?;
            let mut file =
                tokio::fs::File::open(&path)
                    .await
                    .map_err(|source| crate::Error::Io {
                        path: path.clone(),
                        source,
                    })?;
            let len = file
                .metadata()
                .await
                .map_err(|source| crate::Error::Io {
                    path: path.clone(),
                    source,
                })?
                .len();
            let truncated = len > limit;
            if from_end && truncated {
                file.seek(SeekFrom::Start(len - limit))
                    .await
                    .map_err(|source| crate::Error::Io {
                        path: path.clone(),
                        source,
                    })?;
            }
            let capacity = usize::try_from(len.min(limit)).map_err(|_| crate::Error::Io {
                path: path.clone(),
                source: std::io::Error::other("blob limit exceeds addressable memory"),
            })?;
            let mut bytes = Vec::with_capacity(capacity);
            file.take(limit)
                .read_to_end(&mut bytes)
                .await
                .map_err(|source| crate::Error::Io { path, source })?;
            Ok((bytes, truncated))
        })
    }

    /// Size in bytes of a locally-held blob. Callers that want the
    /// size after a remote fetch should call [`get_blob`](Self::get_blob)
    /// first so the blob is present in the local tier.
    pub fn blob_size<'a>(
        &'a self,
        digest: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<u64>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.blob_size(digest).await,
                Self::Tuist(cache) => cache.local().blob_size(digest).await,
                Self::Remote(cache) => cache.local().blob_size(digest).await,
            }
        })
    }

    /// True if a content-addressed blob exists. For Tuist this consults
    /// the remote tier on local miss so it mirrors `get_blob`'s reach;
    /// scripts can probe `exists` then `get` without surprises.
    ///
    /// `false` means the blob is confirmed absent. A remote tier that cannot
    /// answer, or refuses to, is an error rather than `false`.
    pub fn has_blob<'a>(
        &'a self,
        digest: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.has_blob(digest).await,
                Self::Tuist(cache) => cache.has_blob(digest).await,
                Self::Remote(cache) => cache.has_blob(digest).await,
            }
        })
    }

    /// Whether the blob is already in the store this machine holds, asking no
    /// remote tier.
    ///
    /// Separate from [`has_blob`](Self::has_blob) so a caller with a cheaper
    /// local alternative can ask the free question first and only reach for the
    /// network when the answer matters.
    pub fn has_local_blob<'a>(
        &'a self,
        digest: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.has_blob(digest).await,
                Self::Tuist(cache) => cache.has_local_blob(digest).await,
                Self::Remote(cache) => cache.local().has_blob(digest).await,
            }
        })
    }

    /// Stage a bounded group of in-memory blobs in the local tier, then
    /// publish them durably if the callback succeeds. This performs blocking
    /// filesystem operations and does not upload blobs to a remote tier.
    pub fn put_local_blob_batch<T, E>(
        &self,
        write: impl FnOnce(&mut dyn FnMut(&[u8]) -> Result<Digest>) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E>
    where
        E: From<Error>,
    {
        let cas = match self {
            Self::Local(cas) => cas,
            Self::Tuist(cache) => cache.local(),
            Self::Remote(cache) => cache.local(),
        };
        cas.put_blob_batch(write)
    }

    /// Reuse an already stored local blob, refreshing its collection grace.
    /// Like a duplicate put, this checks presence, not contents. Reads still
    /// verify integrity. No remote request is made.
    pub fn reuse_local_blob<'a>(
        &'a self,
        digest: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let cas = match self {
                Self::Local(cas) => cas,
                Self::Tuist(cache) => cache.local(),
                Self::Remote(cache) => cache.local(),
            };
            if !cas.has_blob(digest).await? {
                return Ok(false);
            }
            crate::filesystem::mark_used(vec![cas.blob_path(digest)]).await;
            Ok(true)
        })
    }

    /// Record the result of an action under its action digest.
    pub fn put_action_result<'a>(
        &'a self,
        action: &'a Digest,
        result: &'a ActionResult,
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.put_action_result(action, result).await,
                Self::Tuist(cache) => cache.put_action_result(action, result).await,
                Self::Remote(cache) => cache.put_action_result(action, result).await,
            }
        })
    }

    /// Keep a hint in the local tier only. A crash may lose it, so nothing may
    /// rely on finding it again.
    pub fn put_local_hint<'a>(
        &'a self,
        action: &'a Digest,
        result: &'a ActionResult,
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let cas = match self {
                Self::Local(cas) => cas,
                Self::Tuist(cache) => cache.local(),
                Self::Remote(cache) => cache.local(),
            };
            cas.mirror_action_result_atomic(action, result).await
        })
    }

    /// Read the configured authoritative tier without filtering missing blobs.
    /// Object and HTTP stores must support conditional creation.
    pub fn retained_action_result<'a>(
        &'a self,
        action: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<Option<ActionResult>>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.get_action_result(action).await,
                Self::Remote(cache) => cache.retained_action_result(action).await,
                Self::Tuist(cache) => cache.retained_action_result(action).await,
            }
        })
    }

    /// Establish a first result and return the authoritative winner. Callers
    /// must restore the winner before exposing speculative outputs. Local and
    /// conditional-create stores do this atomically. A Remote Execution API
    /// cache can only overwrite, so simultaneous first writers may return
    /// different winners before every later lookup agrees on the last one.
    pub fn establish_action_result<'a>(
        &'a self,
        action: &'a Digest,
        result: &'a ActionResult,
    ) -> futures::future::BoxFuture<'a, Result<ActionResult>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.establish_action_result(action, result).await,
                Self::Remote(cache) => cache.establish_action_result(action, result).await,
                Self::Tuist(cache) => cache.establish_action_result(action, result).await,
            }
        })
    }

    /// Look up a cached action result.
    ///
    /// `None` is a confirmed miss: no entry is recorded, or a remote entry
    /// references a blob the remote tier confirms is gone. A remote tier that
    /// cannot answer, refuses the request, or returns a malformed entry is an
    /// error; use [`Error::kind`](crate::Error::kind) to tell them apart. A
    /// local record that fails to decode is reported as corrupt.
    pub fn get_action_result<'a>(
        &'a self,
        action: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<Option<ActionResult>>> {
        Box::pin(async move {
            Ok(self
                .lookup_action_result(action)
                .await?
                .map(|hit| hit.result))
        })
    }

    /// Look up an action result, retaining any provider-side availability check
    /// so execution does not have to repeat it once per referenced blob.
    pub fn lookup_action_result<'a>(
        &'a self,
        action: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<Option<ActionCacheHit>>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => {
                    Ok(cas
                        .get_action_result(action)
                        .await?
                        .map(|result| ActionCacheHit {
                            result,
                            blobs_available: false,
                        }))
                }
                Self::Tuist(cache) => cache.lookup_action_result(action).await,
                Self::Remote(cache) => cache.lookup_action_result(action).await,
            }
        })
    }

    /// Look up an action result without probing remote output blobs up front.
    /// Callers using this recover from evicted blobs lazily on materialization.
    pub fn lookup_action_result_lazy<'a>(
        &'a self,
        action: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<Option<LazyActionCacheHit>>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => {
                    Ok(cas
                        .get_action_result(action)
                        .await?
                        .map(|result| LazyActionCacheHit {
                            result,
                            blobs_available: false,
                            remote_unchecked: false,
                        }))
                }
                Self::Tuist(cache) => cache.lookup_action_result_lazy(action).await,
                Self::Remote(cache) => cache.lookup_action_result_lazy(action).await,
            }
        })
    }

    /// Abort any unclaimed speculative blob prefetches started by a remote bundle.
    pub fn cancel_unclaimed_prefetches(&self) {
        if let Self::Remote(cache) = self {
            cache.cancel_unclaimed_prefetches();
        }
    }

    /// Prefetch a remote action-result bundle into this provider's in-memory
    /// read-through map. Lookups still verify exact computed action digests.
    pub fn prefetch_action_bundle<'a>(
        &'a self,
        key: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<usize>> {
        Box::pin(async move {
            match self {
                Self::Remote(cache) => cache.prefetch_action_bundle(key).await,
                Self::Local(_) | Self::Tuist(_) => Ok(0),
            }
        })
    }

    /// Prefetch a remote action-result bundle and remember where to stage
    /// hinted outputs once the caller validates the action's inputs.
    pub fn prefetch_action_bundle_with_outputs<'a>(
        &'a self,
        key: &'a Digest,
        staging_dir: Option<PathBuf>,
        strip_header: Option<(&'static [u8], usize)>,
    ) -> futures::future::BoxFuture<'a, Result<usize>> {
        Box::pin(async move {
            match self {
                Self::Remote(cache) => {
                    cache
                        .prefetch_action_bundle_with_outputs(key, staging_dir, strip_header)
                        .await
                }
                Self::Local(_) | Self::Tuist(_) => Ok(0),
            }
        })
    }

    /// Tell the cache that the result it returned for `action` is reused:
    /// start streaming its hinted outputs, and keep it on this machine.
    pub fn use_validated_result(&self, action: &Digest, result: &ActionResult) {
        if let Self::Remote(cache) = self {
            cache.use_validated_result(action, result);
        }
    }

    /// Claim a prefetched output file, awaiting any in-flight download.
    pub fn take_prefetched_file<'a>(
        &'a self,
        digest: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Option<crate::PrefetchedFile>> {
        Box::pin(async move {
            match self {
                Self::Remote(cache) => cache.take_prefetched_file(digest).await,
                Self::Local(_) | Self::Tuist(_) => None,
            }
        })
    }

    /// This provider with writes to a remote tier queued behind the caller
    /// instead of awaited, so work that depends on a result does not wait for
    /// it to be published. Local writes still complete first.
    ///
    /// Clones share the queue. Call
    /// [`flush_publications`](Self::flush_publications) before the process
    /// ends, or queued results never reach the remote tier. Local-only
    /// providers are returned unchanged.
    #[must_use]
    pub fn deferring_publication(&self) -> Self {
        match self {
            Self::Tuist(cache) => Self::Tuist(cache.deferring_publication()),
            Self::Remote(cache) => Self::Remote(cache.deferring_publication()),
            Self::Local(_) => self.clone(),
        }
    }

    /// Wait until the remote writes a
    /// [`deferring_publication`](Self::deferring_publication) provider queued
    /// have finished or failed.
    pub fn flush_publications(&self) -> futures::future::BoxFuture<'_, ()> {
        Box::pin(async move {
            match self {
                Self::Tuist(cache) => cache.flush_publications().await,
                Self::Remote(cache) => cache.flush_publications().await,
                Self::Local(_) => {}
            }
        })
    }

    /// Flush any remote action-result hits queued for background local mirroring.
    pub fn flush_pending_mirrors(&self) -> futures::future::BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Self::Remote(cache) = self {
                cache.flush_pending_mirrors().await;
            }
        })
    }

    /// Publish this session's observed action results as one compressed remote
    /// prefetch bundle under `key`, tagging `prefetch_blobs` for eager download
    /// on fresh checkouts.
    pub fn publish_action_bundle<'a>(
        &'a self,
        key: &'a Digest,
        prefetch_blobs: &'a [Digest],
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            match self {
                Self::Remote(cache) => cache.publish_action_bundle(key, prefetch_blobs).await,
                Self::Local(_) | Self::Tuist(_) => Ok(()),
            }
        })
    }

    /// Drop a cached action result, returning whether one was present.
    pub fn forget_action<'a>(
        &'a self,
        action: &'a Digest,
    ) -> futures::future::BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.forget_action(action).await,
                Self::Tuist(cache) => cache.forget_action(action).await,
                Self::Remote(cache) => cache.local().forget_action(action).await,
            }
        })
    }

    /// Count what the local tier currently holds.
    pub fn stats(&self) -> futures::future::BoxFuture<'_, Result<Stats>> {
        Box::pin(async move {
            match self {
                Self::Local(cas) => cas.stats().await,
                Self::Tuist(cache) => cache.local().stats().await,
                Self::Remote(cache) => cache.local().stats().await,
            }
        })
    }

    /// Reclaim local disk space until it fits within `max_bytes`.
    ///
    /// Only the local tier is collected: the Tuist remote tier is shared
    /// and managed server-side, so `gc` never deletes from it.
    pub fn gc(
        &self,
        max_bytes: u64,
        grace: Duration,
        dry_run: bool,
    ) -> futures::future::BoxFuture<'_, Result<GcReport>> {
        Box::pin(async move {
            if !dry_run {
                self.local().remove_abandoned().await;
            }
            self.local().gc(max_bytes, grace, dry_run).await
        })
    }

    /// Record a use of each local action result that is present, for
    /// callers that reuse cached work through their own records instead of
    /// a lookup, so garbage collection treats it as recently used.
    pub async fn mark_actions_used(&self, actions: impl IntoIterator<Item = Digest>) {
        self.local().mark_actions_used(actions).await;
    }

    fn local(&self) -> &Cas {
        match self {
            Self::Local(cas) => cas,
            Self::Tuist(cache) => cache.local(),
            Self::Remote(cache) => cache.local(),
        }
    }

    /// Run GC only when the local tier is over its cap, evicting down
    /// to `cap_bytes * 4 / 5` for hysteresis so the next `put` does not
    /// immediately trip the check again. Returns `None` when the store
    /// is already within budget.
    ///
    /// Nothing used within `grace` is evicted; see [`Cas::gc`].
    pub fn maybe_evict_over_cap(
        &self,
        cap_bytes: u64,
        grace: Duration,
    ) -> futures::future::BoxFuture<'_, Result<Option<GcReport>>> {
        Box::pin(async move {
            if cap_bytes == 0 {
                return Ok(None);
            }
            let stats = self.stats().await?;
            let used = stats.blob_bytes.saturating_add(stats.action_bytes);
            if used <= cap_bytes {
                self.local().remove_abandoned().await;
                return Ok(None);
            }
            let target = cap_bytes.saturating_mul(4) / 5;
            let report = self.gc(target, grace, false).await?;
            Ok(Some(report))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use tempfile::TempDir;

    use std::time::Duration;

    use super::CacheProvider;
    use crate::{ActionResult, Digest};

    #[tokio::test]
    async fn open_local_roots_at_the_given_directory() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        assert_eq!(provider.root(), tmp.path());
    }

    #[tokio::test]
    async fn local_blob_roundtrips_through_the_provider() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        let digest = provider.put_blob(b"payload").await.unwrap();
        assert!(provider.has_blob(&digest).await.unwrap());
        assert_eq!(provider.get_blob(&digest).await.unwrap(), b"payload");
    }

    #[tokio::test]
    async fn streamed_local_blobs_verify_content_and_quarantine_corruption() {
        for payload in [b"raw".to_vec(), vec![b'x'; 1024 * 1024 + 7]] {
            let tmp = TempDir::new().unwrap();
            let provider = CacheProvider::open_local(tmp.path());
            for truncated in [false, true] {
                let digest = provider.put_blob(&payload).await.unwrap();
                let error = provider
                    .restore_blob_to_sink_guarded(&digest, std::io::Cursor::new([0_u8; 0]), ())
                    .await
                    .unwrap_err();
                assert!(!error.is_corrupt(), "{error}");
                assert!(provider.has_blob(&digest).await.unwrap());
                assert_eq!(
                    provider
                        .restore_blob_to_sink_guarded(&digest, Vec::new(), ())
                        .await
                        .unwrap(),
                    payload
                );
                let path = provider.local().blob_path(&digest);
                let mut stored = std::fs::read(&path).unwrap();
                if truncated {
                    stored.pop();
                } else {
                    *stored.last_mut().unwrap() ^= 0xff;
                }
                std::fs::write(&path, stored).unwrap();
                let error = provider
                    .restore_blob_to_sink_guarded(&digest, Vec::new(), ())
                    .await
                    .unwrap_err();
                assert!(error.is_corrupt(), "{error}");
                assert!(!provider.has_blob(&digest).await.unwrap());
            }
        }
    }

    #[tokio::test]
    async fn local_has_blob_is_false_for_unknown_digest() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        assert!(!provider
            .has_blob(&Digest::of_bytes(b"absent"))
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn local_put_stream_stores_and_addresses_by_content() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        let digest = provider.put_stream(&b"streamed"[..]).await.unwrap();
        assert_eq!(digest, Digest::of_bytes(b"streamed"));
        assert_eq!(provider.get_blob(&digest).await.unwrap(), b"streamed");
    }

    #[tokio::test]
    async fn limited_blob_reads_bound_prefixes_and_suffixes() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        let digest = provider.put_blob(b"0123456789").await.unwrap();

        assert_eq!(
            provider.read_blob_limited(&digest, 4, false).await.unwrap(),
            (b"0123".to_vec(), true)
        );
        assert_eq!(
            provider.read_blob_limited(&digest, 4, true).await.unwrap(),
            (b"6789".to_vec(), true)
        );
    }

    #[tokio::test]
    async fn local_action_result_roundtrips_and_forgets() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        let stdout = provider.put_blob(b"out").await.unwrap();
        let action = Digest::of_bytes(b"action");
        let result = ActionResult {
            exit_code: 0,
            stdout: Some(stdout),
            stderr: None,
            outputs: BTreeMap::new(),
        };
        provider.put_action_result(&action, &result).await.unwrap();
        assert_eq!(
            provider.get_action_result(&action).await.unwrap(),
            Some(result)
        );
        assert!(provider.forget_action(&action).await.unwrap());
        assert_eq!(provider.get_action_result(&action).await.unwrap(), None);
    }

    #[tokio::test]
    async fn local_stats_count_stored_blobs() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        provider.put_blob(b"a").await.unwrap();
        provider.put_blob(b"bb").await.unwrap();
        let stats = provider.stats().await.unwrap();
        assert_eq!(stats.blob_count, 2);
    }

    #[tokio::test]
    async fn maybe_evict_over_cap_is_a_noop_when_under_budget() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        provider.put_blob(b"small").await.unwrap();
        let report = provider
            .maybe_evict_over_cap(1_000_000, Duration::ZERO)
            .await
            .unwrap();
        assert!(
            report.is_none(),
            "expected no eviction when under cap, got {report:?}"
        );
        let stats = provider.stats().await.unwrap();
        assert_eq!(stats.blob_count, 1);
    }

    #[tokio::test]
    async fn maybe_evict_over_cap_reclaims_when_over_budget() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        // Four blobs of ~100 bytes each; force a tight cap so eviction fires
        // and the 80% hysteresis target lets some entries survive.
        for i in 0..4 {
            let payload = vec![i; 128];
            provider.put_blob(&payload).await.unwrap();
        }
        let before = provider.stats().await.unwrap();
        let report = provider
            .maybe_evict_over_cap(before.blob_bytes / 2, Duration::ZERO)
            .await
            .unwrap()
            .expect("eviction should fire when over cap");
        assert!(report.bytes_after <= report.bytes_before);
        assert!(report.removed >= 1, "expected at least one entry removed");
    }

    #[tokio::test]
    async fn maybe_evict_over_cap_skips_when_cap_is_zero() {
        let tmp = TempDir::new().unwrap();
        let provider = CacheProvider::open_local(tmp.path());
        provider.put_blob(b"payload").await.unwrap();
        let report = provider
            .maybe_evict_over_cap(0, Duration::ZERO)
            .await
            .unwrap();
        assert!(report.is_none());
    }
}
