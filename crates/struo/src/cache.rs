use std::path::{Path, PathBuf};

use struo_cas::{
    ActionResult, CacheProvider, Digest, ErrorKind, GcReport, Stats, TuistCacheConfig,
};

/// Result alias for every fallible SDK operation.
pub type Result<T> = std::result::Result<T, Error>;

/// Everything that can go wrong in the embeddable cache surface.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A hex digest string was not 64 valid hex characters.
    #[error("invalid digest: {0}")]
    InvalidDigest(String),
    /// The underlying local or remote cache failed.
    #[error(transparent)]
    Cache(#[from] struo_cas::Error),
    /// Struo could not stage, run, or capture an action.
    #[error(transparent)]
    Execution(Box<dyn std::error::Error + Send + Sync>),
    /// The workspace or user configuration could not be resolved, or asks
    /// for something the SDK does not support.
    #[error(transparent)]
    Configuration(Box<dyn std::error::Error + Send + Sync>),
    /// A path was absolute, escaped its root, or was otherwise not a
    /// relative path inside the action root.
    #[error("invalid action path `{path}`: {message}")]
    InvalidPath {
        /// The path as given.
        path: String,
        /// Why it was rejected.
        message: String,
    },
    /// The graph is invalid, or one of its targets failed to build.
    #[error(transparent)]
    Build(Box<crate::BuildFailure>),
    /// An argument from another language cannot be used as it is.
    #[doc(hidden)]
    #[error("{0}")]
    InvalidArgument(String),
    /// No provider in the pool can run the action; each entry names a
    /// provider and why it was skipped.
    #[error("no execution provider can run this action: {}", describe_rejections(.rejections))]
    Unplaceable {
        /// Provider names and their reasons, in pool order.
        rejections: Vec<(String, String)>,
    },
}

impl Error {
    /// Whether a cache or provider did not answer. Trying again later may
    /// succeed.
    pub fn is_unavailable(&self) -> bool {
        self.kind_name() == "unavailable"
    }

    /// The name every other language gives this kind of error.
    #[doc(hidden)]
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::InvalidDigest(_) => "invalid_digest",
            Self::InvalidPath { .. } => "invalid_path",
            Self::InvalidArgument(_) => "invalid_argument",
            Self::Unplaceable { .. } => "unplaceable",
            Self::Configuration(_) => "misconfigured",
            Self::Cache(error) => error_kind_name(error.kind()),
            Self::Execution(error) => match error.downcast_ref::<struo_core::Error>() {
                Some(error) if error.kind() != ErrorKind::Other => error_kind_name(error.kind()),
                _ => "execution",
            },
            Self::Build(failure) => failure.kind.name(),
        }
    }
}

pub(crate) fn error_kind_name(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::NotFound => "not_found",
        ErrorKind::Unavailable => "unavailable",
        ErrorKind::Refused => "refused",
        ErrorKind::Unauthenticated => "unauthenticated",
        ErrorKind::Corrupt => "corrupt",
        ErrorKind::Protocol => "protocol",
        ErrorKind::Misconfigured => "misconfigured",
        ErrorKind::Exhausted => "exhausted",
        ErrorKind::Io => "io",
        _ => "other",
    }
}

impl From<struo_core::Error> for Error {
    fn from(error: struo_core::Error) -> Self {
        Self::Execution(Box::new(error))
    }
}

impl From<struo_frontend::Error> for Error {
    fn from(error: struo_frontend::Error) -> Self {
        Self::Configuration(Box::new(error))
    }
}

fn remote_auth(
    config: Option<&struo_frontend::InfrastructureAuthConfig>,
) -> Option<struo_cas::RemoteAuth<'_>> {
    config.map(|config| match config {
        struo_frontend::InfrastructureAuthConfig::Bearer { token_env } => {
            struo_cas::RemoteAuth::Bearer { token_env }
        }
        struo_frontend::InfrastructureAuthConfig::Basic {
            username_env,
            password_env,
        } => struo_cas::RemoteAuth::Basic {
            username_env,
            password_env,
        },
        struo_frontend::InfrastructureAuthConfig::Oidc(oidc) => {
            struo_cas::RemoteAuth::Oidc(struo_cas::OidcSettings {
                audience: oidc.audience.clone(),
                authorization_server: oidc.authorization_server.clone(),
                grant: oidc.grant.map(|grant| match grant {
                    struo_frontend::OidcGrantConfig::JwtBearer => struo_cas::OidcGrant::JwtBearer,
                    struo_frontend::OidcGrantConfig::TokenExchange => {
                        struo_cas::OidcGrant::TokenExchange
                    }
                }),
                resource: oidc.resource.clone(),
                scope: oidc.scope.clone(),
            })
        }
    })
}

fn describe_rejections(rejections: &[(String, String)]) -> String {
    if rejections.is_empty() {
        return "the pool is empty".into();
    }
    rejections
        .iter()
        .map(|(provider, reason)| format!("`{provider}`: {reason}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Embeddable Struo cache client.
///
/// `Cache` is cheap to clone and can be reused across many cache
/// operations. The default constructor opens the local filesystem cache
/// at `$XDG_CACHE_HOME/struo/cas`, or `$HOME/.cache/struo/cas` when
/// `XDG_CACHE_HOME` is not set.
#[derive(Clone)]
pub struct Cache {
    cache: CacheProvider,
}

impl Cache {
    /// Create a client backed by Struo's default base-directory local cache.
    pub fn new() -> Self {
        Self::with_provider(CacheProvider::open_local(default_cache_root()))
    }

    /// Create a client backed by a caller-owned local cache root.
    pub fn local(root: impl Into<PathBuf>) -> Self {
        Self::with_provider(CacheProvider::open_local(root))
    }

    /// Create a client using the effective provider for a workspace.
    ///
    /// Provider selection matches the command line: the process override,
    /// workspace infrastructure, legacy Tuist project configuration, and the
    /// user default are considered in that order.
    pub fn from_workspace(workspace: impl AsRef<Path>) -> Result<Self> {
        struo_host_tree::program::embed();
        let xdg = struo_core::Xdg::from_env();
        let config = struo_frontend::resolve_cache_provider(
            workspace.as_ref(),
            &xdg.config_home.join("struo").join("config.toml"),
            std::env::var("STRUO_CACHE_PROVIDER").ok(),
        )
        .map_err(|error| struo_cas::Error::InvalidConfig {
            provider: "workspace",
            message: error.to_string(),
        })?;
        let root = xdg.struo_cas();
        let provider = match Self::build_provider(&xdg, config) {
            // A machine without the provider's credential still caches locally.
            Err(error) if error.kind() == struo_cas::ErrorKind::Unauthenticated => {
                CacheProvider::without_credential(root, &error)
            }
            provider => provider?,
        };
        Ok(Self::with_provider(provider))
    }

    fn build_provider(
        xdg: &struo_core::Xdg,
        config: struo_frontend::ResolvedCacheProviderConfig,
    ) -> struo_cas::Result<CacheProvider> {
        Ok(match config {
            struo_frontend::ResolvedCacheProviderConfig::Local => {
                CacheProvider::open_local(xdg.struo_cas())
            }
            struo_frontend::ResolvedCacheProviderConfig::Tuist(config) => {
                let oauth_client_id =
                    non_empty_env(struo_cas::TUIST_OAUTH_CLIENT_ID_ENV).or(config.oauth_client_id);
                CacheProvider::tuist(
                    xdg.struo_cas(),
                    xdg.config_home.join("struo").join("credentials"),
                    TuistCacheConfig {
                        url: config.url,
                        account: config.account,
                        project: config.project,
                        oauth_client_id,
                        provider_name: config.provider_name,
                    },
                )?
            }
            struo_frontend::ResolvedCacheProviderConfig::ObjectStore(config) => {
                CacheProvider::remote(
                    xdg.struo_cas(),
                    std::sync::Arc::new(struo_cas::ObjectStoreRemote::from_url(
                        &config.store.url,
                        &config.store.options,
                    )?),
                    struo_cas::RemoteAccess::from_config(config.store.read_only)?,
                )
            }
            struo_frontend::ResolvedCacheProviderConfig::Sprites(config) => CacheProvider::remote(
                xdg.struo_cas(),
                std::sync::Arc::new(struo_cas::SpritesCacheRemote::from_env(
                    &xdg.config_home.join("struo").join("credentials"),
                    config.cache_max_size_bytes,
                )?),
                struo_cas::RemoteAccess::from_config(config.read_only)?,
            ),
            struo_frontend::ResolvedCacheProviderConfig::Reapi(config) => {
                let service = config.service;
                let (headers, bearer) = struo_cas::ReapiConfig::credentials_from_env(
                    &service.url,
                    remote_auth(service.auth.as_deref()),
                    &service.headers_env,
                )?;
                CacheProvider::reapi(
                    xdg.struo_cas(),
                    struo_cas::ReapiConfig {
                        url: service.url,
                        instance_name: service.instance_name,
                        headers,
                        bearer,
                        execution_root: service.execution_root,
                        max_concurrency: service.max_concurrency.unwrap_or(64),
                        provider_name: config.provider_name,
                        read_only: service.read_only,
                    },
                )?
            }
            struo_frontend::ResolvedCacheProviderConfig::HttpCache(config) => {
                let cache = config.cache;
                let http = struo_cas::HttpCacheRemote::from_auth(
                    &cache.url,
                    cache.key_prefix.as_deref(),
                    remote_auth(cache.auth.as_deref()),
                )?;
                CacheProvider::remote(
                    xdg.struo_cas(),
                    std::sync::Arc::new(http),
                    struo_cas::RemoteAccess::from_config(cache.read_only)?,
                )
            }
        })
    }

    /// Create a client with an explicit cache provider.
    pub fn with_provider(cache: CacheProvider) -> Self {
        Self { cache }
    }

    /// Cache provider used by this client.
    pub fn provider(&self) -> &CacheProvider {
        &self.cache
    }

    /// Root directory used by the underlying provider.
    pub fn root(&self) -> &Path {
        self.cache.root()
    }

    /// Store a blob and return its content digest.
    pub async fn put_blob(&self, bytes: &[u8]) -> Result<Digest> {
        Ok(self.cache.put_blob(bytes).await?)
    }

    /// Store bytes from an asynchronous reader with bounded memory use.
    pub async fn put_stream<R>(&self, reader: R) -> Result<Digest>
    where
        R: tokio::io::AsyncRead + Unpin,
    {
        Ok(self.cache.put_stream(reader).await?)
    }

    /// Store a file without loading the complete file into memory.
    pub async fn put_file(&self, path: impl AsRef<Path>) -> Result<Digest> {
        let path = path.as_ref();
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|source| struo_cas::Error::Io {
                path: path.to_path_buf(),
                source,
            })?;
        self.put_stream(file).await
    }

    /// Store a file or a whole directory, with executable modes and safe
    /// symbolic links, and return the digest an action input takes.
    pub async fn put_tree(&self, path: impl AsRef<Path>) -> Result<Digest> {
        let path = path.as_ref();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| Error::InvalidPath {
                path: path.display().to_string(),
                message: "must name a file or directory".into(),
            })?;
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let output =
            struo_core::WorkspacePath::try_from(name).map_err(|error| Error::InvalidPath {
                path: path.display().to_string(),
                message: error.to_string(),
            })?;
        let captured = struo_core::capture_outputs_admitted(
            std::slice::from_ref(&output),
            parent,
            &self.cache,
            struo_core::OutputSymlinkMode::default(),
            None,
        )
        .await?;
        captured
            .get(output.as_str())
            .copied()
            .ok_or_else(|| Error::InvalidPath {
                path: path.display().to_string(),
                message: "does not exist".into(),
            })
    }

    /// Restore a file or directory stored by [`Cache::put_tree`] or
    /// produced as an action output at `path`.
    pub async fn get_tree(&self, digest: Digest, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| Error::InvalidPath {
                path: path.display().to_string(),
                message: "must name a file or directory".into(),
            })?;
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|source| struo_cas::Error::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        let io_error = |path: &Path| {
            let path = path.to_path_buf();
            move |source| struo_cas::Error::Io { path, source }
        };
        // Restore next to `path`, so the rename stays on one filesystem and
        // the restore's own state leaves nothing in the caller's directory.
        let staging = tempfile::Builder::new()
            .prefix(".struo-restore-")
            .tempdir_in(parent)
            .map_err(io_error(parent))?;
        let tree = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: [(name.to_string(), digest)].into(),
        };
        struo_core::materialize_outputs(&tree, staging.path(), &self.cache).await?;
        match tokio::fs::symlink_metadata(path).await {
            Ok(existing) if existing.is_dir() => tokio::fs::remove_dir_all(path).await,
            Ok(_) => tokio::fs::remove_file(path).await,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
        .map_err(io_error(path))?;
        tokio::fs::rename(staging.path().join(name), path)
            .await
            .map_err(io_error(path))?;
        Ok(())
    }

    /// Read a blob by digest.
    pub async fn get_blob(&self, digest: Digest) -> Result<Vec<u8>> {
        Ok(self.cache.get_blob(&digest).await?)
    }

    /// Materialize a blob at a file path and return the number of bytes written.
    pub async fn get_blob_to_file(&self, digest: Digest, path: impl AsRef<Path>) -> Result<u64> {
        let path = path.as_ref();
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|source| struo_cas::Error::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
        }
        self.cache.copy_blob_to_file(&digest, path).await?;
        let bytes = tokio::fs::metadata(path)
            .await
            .map_err(|source| struo_cas::Error::Io {
                path: path.to_path_buf(),
                source,
            })?;
        Ok(bytes.len())
    }

    /// Return whether a blob exists.
    pub async fn has_blob(&self, digest: Digest) -> Result<bool> {
        Ok(self.cache.has_blob(&digest).await?)
    }

    /// Store the cached result for an action digest.
    pub async fn put_action_result(&self, action: Digest, result: &ActionResult) -> Result<()> {
        Ok(self.cache.put_action_result(&action, result).await?)
    }

    /// Read the cached result for an action digest.
    pub async fn get_action_result(&self, action: Digest) -> Result<Option<ActionResult>> {
        Ok(self.cache.get_action_result(&action).await?)
    }

    /// Remove one cached action result, leaving referenced blobs intact.
    pub async fn forget_action(&self, action: Digest) -> Result<bool> {
        Ok(self.cache.forget_action(&action).await?)
    }

    /// Return local cache statistics.
    pub async fn stats(&self) -> Result<Stats> {
        Ok(self.cache.stats().await?)
    }

    /// Remove the least recently used local entries until the cache holds at
    /// most `max_bytes`. Entries used within the last hour are kept, so work
    /// running at the same time does not lose its inputs, and a remote cache
    /// is never touched.
    pub async fn collect_garbage(&self, max_bytes: u64) -> Result<GcReport> {
        Ok(self
            .cache
            .gc(max_bytes, struo_cas::AUTOMATIC_GC_GRACE, false)
            .await?)
    }
}

impl Default for Cache {
    fn default() -> Self {
        Self::new()
    }
}

/// Parse a 64-character lowercase hex string into a [`Digest`].
///
/// Useful for turning a digest that crossed a process or language
/// boundary back into a value the cache accepts.
pub fn digest_from_hex(hex: &str) -> Result<Digest> {
    Digest::from_hex(hex).ok_or_else(|| Error::InvalidDigest(hex.to_string()))
}

fn default_cache_root() -> PathBuf {
    struo_core::Xdg::from_env().struo_cas()
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

#[cfg(test)]
mod tests;
