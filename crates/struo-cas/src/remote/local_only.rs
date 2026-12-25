//! A remote tier without a credential leaves its cache on the local tier
//! alone, as if no remote were configured, so a build on a machine nobody
//! signed in to carries on. Every provider reports that case as
//! [`ErrorKind::Unauthenticated`]; this module decides what happens next.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use bytes::Bytes;

use super::{HttpCacheConnection, RemoteBody, RemoteStore};
use crate::{Error, ErrorKind, Result};

/// Providers whose fallback the person was already told about.
static NOTIFIED: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

/// Whether a cache has fallen back to its local tier, and why. Shared by the
/// cache's clones.
#[derive(Debug, Default)]
pub(crate) struct LocalOnly {
    reason: OnceLock<(&'static str, String)>,
}

impl LocalOnly {
    /// A cache that starts on its local tier because `error` says it has no
    /// credential.
    pub(crate) fn because(provider: &'static str, error: &Error) -> Self {
        let local_only = Self::default();
        local_only.record(provider, error);
        local_only
    }

    pub(crate) fn active(&self) -> bool {
        self.reason.get().is_some()
    }

    /// Fall back to the local tier when `error` says `provider`'s cache has
    /// no credential, telling the person once per provider. Returns whether
    /// the cache is on its local tier.
    pub(crate) fn record(&self, provider: &'static str, error: &Error) -> bool {
        if error.kind() != ErrorKind::Unauthenticated {
            return false;
        }
        let (provider, message) = self.reason.get_or_init(|| {
            let message = match error {
                Error::RemoteFailure { message, .. } => message.clone(),
                other => other.to_string(),
            };
            (provider, message)
        });
        let first = NOTIFIED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(provider);
        if first {
            tracing::warn!(
                "only the local cache is used because the `{provider}` cache has no credential: {message}"
            );
        }
        true
    }

    /// The error that made the cache local, for work that needs the remote.
    pub(crate) fn error(&self) -> Option<Error> {
        self.reason.get().map(|(provider, message)| {
            Error::remote(
                provider,
                "authenticate",
                ErrorKind::Unauthenticated,
                message.clone(),
            )
        })
    }
}

/// A store that, once it answers without a credential, reads as empty and
/// keeps nothing, which is what a cache without a remote tier sees.
#[derive(Debug)]
pub(super) struct LocalOnlyStore {
    pub(super) inner: Arc<dyn RemoteStore>,
    pub(super) state: Arc<LocalOnly>,
}

impl LocalOnlyStore {
    fn absent<T>(&self, result: Result<Option<T>>) -> Result<Option<T>> {
        match result {
            Err(error) if self.state.record(self.inner.provider(), &error) => Ok(None),
            result => result,
        }
    }

    fn finish_put(
        &self,
        key: &str,
        size: u64,
        started: std::time::Instant,
        result: Result<()>,
    ) -> Result<()> {
        match result {
            Ok(()) => {
                if let Some(digest) = key.strip_prefix("cas/").and_then(crate::Digest::from_hex) {
                    crate::transfer::record(
                        crate::transfer::TransferDirection::Upload,
                        digest,
                        size,
                        started.elapsed(),
                    );
                }
                Ok(())
            }
            Err(error) if self.state.record(self.inner.provider(), &error) => Ok(()),
            result => result,
        }
    }
}

#[async_trait::async_trait]
impl RemoteStore for LocalOnlyStore {
    fn provider(&self) -> &'static str {
        self.inner.provider()
    }

    async fn http_connection(&self) -> Result<Option<HttpCacheConnection>> {
        if self.state.active() {
            return Ok(None);
        }
        self.absent(self.inner.http_connection().await)
    }

    async fn head(&self, key: &str) -> Result<Option<u64>> {
        if self.state.active() {
            return Ok(None);
        }
        self.absent(self.inner.head(key).await)
    }

    async fn head_many(&self, keys: &[String]) -> Result<Vec<Option<u64>>> {
        if self.state.active() {
            return Ok(vec![None; keys.len()]);
        }
        match self.inner.head_many(keys).await {
            Err(error) if self.state.record(self.inner.provider(), &error) => {
                Ok(vec![None; keys.len()])
            }
            result => result,
        }
    }

    fn max_head_batch_keys(&self) -> usize {
        self.inner.max_head_batch_keys()
    }

    async fn get(&self, key: &str) -> Result<Option<RemoteBody>> {
        if self.state.active() {
            return Ok(None);
        }
        self.absent(self.inner.get(key).await)
    }

    async fn get_zstd(&self, key: &str) -> Result<Option<(RemoteBody, bool)>> {
        if self.state.active() {
            return Ok(None);
        }
        self.absent(self.inner.get_zstd(key).await)
    }

    async fn put_bytes(&self, key: &str, bytes: Bytes) -> Result<()> {
        if self.state.active() {
            return Ok(());
        }
        self.finish_put(
            key,
            bytes.len() as u64,
            std::time::Instant::now(),
            self.inner.put_bytes(key, bytes).await,
        )
    }

    fn supports_conditional_create(&self) -> bool {
        self.inner.supports_conditional_create()
    }

    async fn create_bytes(&self, key: &str, bytes: Bytes) -> Result<bool> {
        if let Some(error) = self.state.error() {
            return Err(error);
        }
        self.inner.create_bytes(key, bytes).await
    }

    async fn put_file(&self, key: &str, path: &Path, size: u64) -> Result<()> {
        if self.state.active() {
            return Ok(());
        }
        self.finish_put(
            key,
            size,
            std::time::Instant::now(),
            self.inner.put_file(key, path, size).await,
        )
    }

    fn upload_memory(&self, size: u64) -> u64 {
        self.inner.upload_memory(size)
    }

    fn max_concurrent_transfers(&self) -> usize {
        self.inner.max_concurrent_transfers()
    }
}

/// The remote tier of a cache built without a credential. The cache is on
/// its local tier from the start, so nothing calls it.
#[derive(Debug)]
pub(super) struct NoCredentialStore {
    pub(super) provider: &'static str,
}

impl NoCredentialStore {
    fn error(&self) -> Error {
        Error::remote(
            self.provider,
            "authenticate",
            ErrorKind::Unauthenticated,
            "no credential is available",
        )
    }
}

#[async_trait::async_trait]
impl RemoteStore for NoCredentialStore {
    fn provider(&self) -> &'static str {
        self.provider
    }

    async fn head(&self, _key: &str) -> Result<Option<u64>> {
        Err(self.error())
    }

    async fn get(&self, _key: &str) -> Result<Option<RemoteBody>> {
        Err(self.error())
    }

    async fn put_bytes(&self, _key: &str, _bytes: Bytes) -> Result<()> {
        Err(self.error())
    }

    async fn put_file(&self, _key: &str, _path: &Path, _size: u64) -> Result<()> {
        Err(self.error())
    }

    fn upload_memory(&self, _size: u64) -> u64 {
        0
    }
}
