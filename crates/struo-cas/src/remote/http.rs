//! A remote tier on any HTTP cache that stores opaque values with
//! `GET`, `HEAD`, and `PUT` on a key path, such as the `WebDAV` endpoints
//! Depot Cache and Namespace expose to CI jobs.

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_compression::codecs::zstd::params::DParameter;
use async_compression::tokio::bufread::ZstdDecoder;
use bytes::Bytes;
use futures::TryStreamExt;
use reqwest::header::{
    HeaderValue, ACCEPT_ENCODING, AUTHORIZATION, CONTENT_ENCODING, CONTENT_LENGTH,
};
use reqwest::{Method, StatusCode, Url};
use tokio::io::BufReader;
use tokio_util::io::{ReaderStream, StreamReader};

use super::{OidcCredential, RemoteAuth, RemoteBody, RemoteStore};
use crate::{Error, ErrorKind, Result};

mod bazel;

pub use bazel::BazelHttpRemote;

const PROVIDER: &str = "http_cache";
const NAMESPACE: &str = "v1.";
const UPLOAD_CHUNK_BYTES: usize = 64 * 1024;
const UPLOAD_BUFFERED_CHUNKS: u64 = 4;

/// Credentials sent with every request.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub enum HttpCacheAuth {
    /// No `Authorization` header.
    #[default]
    None,
    /// `Authorization: Bearer <token>`.
    Bearer(String),
    /// HTTP basic authentication.
    Basic {
        /// User name, such as an organization id.
        username: String,
        /// Password or token.
        password: String,
    },
    /// Headers holding credentials, such as `authorization` or an API key
    /// header, already read from the environment.
    Headers(Vec<(String, String)>),
}

impl HttpCacheAuth {
    /// Resolve static credentials from `auth`, returning any `OpenID Connect`
    /// credential separately. A named environment variable that is unset or
    /// empty means this machine has no credential, never an anonymous
    /// request.
    fn resolve(
        url: &str,
        auth: Option<RemoteAuth<'_>>,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<(Self, Option<OidcCredential>)> {
        let read = |name: &str| {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(misconfigured(
                    "credential environment variable name must not be empty",
                ));
            }
            lookup(trimmed)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    Error::remote(
                        PROVIDER,
                        "read credential",
                        ErrorKind::Unauthenticated,
                        format!("environment variable `{trimmed}` is not set"),
                    )
                })
        };
        match auth {
            None => Ok((Self::None, None)),
            Some(RemoteAuth::Bearer { token_env }) => Ok((Self::Bearer(read(token_env)?), None)),
            Some(RemoteAuth::Basic {
                username_env,
                password_env,
            }) => Ok((
                Self::Basic {
                    username: read(username_env)?,
                    password: read(password_env)?,
                },
                None,
            )),
            Some(RemoteAuth::Oidc(settings)) => {
                let normalized = base_url(url, true)?;
                let credential = OidcCredential::new(normalized.as_str(), settings, PROVIDER)?;
                Ok((Self::None, Some(credential)))
            }
        }
    }
}

impl fmt::Debug for HttpCacheAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Bearer(_) => "Bearer(<redacted>)",
            Self::Basic { .. } => "Basic(<redacted>)",
            Self::Headers(_) => "Headers(<redacted>)",
        })
    }
}

/// An HTTP key-value cache used as a [`RemoteStore`].
///
/// Keys are flattened into one versioned path segment under `url` and
/// `key_prefix` (`cas/<hex>` becomes `<prefix>v1.cas.<hex>`), so `WebDAV`
/// servers never need parent collections. The server must make a `PUT`
/// visible only once the
/// whole body arrived; Struo verifies every downloaded blob regardless.
#[derive(Debug, Clone)]
pub struct HttpCacheRemote {
    client: reqwest::Client,
    base: Url,
    key_prefix: String,
    auth: HttpCacheAuth,
    oidc: Option<OidcCredential>,
    head_many_supported: Arc<AtomicBool>,
    create_supported: Arc<AtomicBool>,
}

/// Private connection material for a trusted service performing cache transfers.
/// Never expose this value to action environments, manifests, or logs.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpCacheConnection {
    url: String,
    key_prefix: String,
    auth: HttpCacheAuth,
}

impl fmt::Debug for HttpCacheConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HttpCacheConnection(<redacted>)")
    }
}

impl HttpCacheConnection {
    /// Validate the connection and construct a redirect-disabled client.
    pub fn connect(&self) -> Result<HttpCacheRemote> {
        HttpCacheRemote::new(&self.url, Some(&self.key_prefix), self.auth.clone())
    }
}

impl HttpCacheRemote {
    /// Address a cache at `url`. Credentials are only sent over HTTPS, or
    /// plain HTTP to a loopback host.
    pub fn new(url: &str, key_prefix: Option<&str>, auth: HttpCacheAuth) -> Result<Self> {
        let base = base_url(url, !matches!(auth, HttpCacheAuth::None))?;
        let key_prefix = key_prefix.unwrap_or_default();
        if key_prefix
            .chars()
            .any(|c| c.is_control() || matches!(c, '?' | '#' | ':' | '\\'))
            || key_prefix.starts_with('/')
            || key_prefix.split('/').any(|part| matches!(part, "." | ".."))
        {
            return Err(misconfigured("key prefix must be a relative cache path"));
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(|source| misconfigured(format!("building HTTP client: {source}")))?;
        Ok(Self {
            client,
            base,
            key_prefix: key_prefix.to_string(),
            auth,
            oidc: None,
            head_many_supported: Arc::new(AtomicBool::new(false)),
            create_supported: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Address a cache at `url`, resolving credentials from the environment
    /// or `OpenID Connect`. Credentials are only sent over HTTPS, or plain
    /// HTTP to a loopback host.
    pub fn from_auth(
        url: &str,
        key_prefix: Option<&str>,
        auth: Option<RemoteAuth<'_>>,
    ) -> Result<Self> {
        let base = base_url(url, auth.is_some())?;
        let (static_auth, oidc) = HttpCacheAuth::resolve(base.as_str(), auth, |name| {
            crate::credentials::var(name).ok()
        })?;
        let mut remote = Self::new(base.as_str(), key_prefix, static_auth)?;
        if let Some(credential) = oidc {
            remote = remote.with_oidc(credential)?;
        }
        Ok(remote)
    }

    /// Authenticate every request with the environment's workload identity,
    /// in place of an `authorization` from static credentials.
    pub fn with_oidc(mut self, credential: OidcCredential) -> Result<Self> {
        let static_authorization = match &self.auth {
            HttpCacheAuth::None => false,
            HttpCacheAuth::Headers(headers) => headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("authorization")),
            HttpCacheAuth::Bearer(_) | HttpCacheAuth::Basic { .. } => true,
        };
        if static_authorization {
            return Err(misconfigured(
                "`auth` with `kind = \"oidc\"` cannot be combined with another `authorization` credential",
            ));
        }
        self.base = base_url(self.base.as_str(), true)?;
        self.oidc = Some(credential);
        Ok(self)
    }

    fn url(&self, key: &str) -> Result<Url> {
        self.path_url(&format!("{NAMESPACE}{}", key.replace('/', ".")))
    }

    /// `path` under the URL and key prefix.
    fn path_url(&self, path: &str) -> Result<Url> {
        let path = format!("{}{path}", self.key_prefix);
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| misconfigured("HTTP cache URL cannot contain path segments"))?
            .pop_if_empty()
            .extend(path.split('/'));
        Ok(url)
    }

    fn request(&self, method: Method, key: &str) -> Result<reqwest::RequestBuilder> {
        let encoding = if method == Method::GET && key.starts_with("cas/") {
            "zstd"
        } else {
            "identity"
        };
        Ok(self
            .authorized(method, self.url(key)?)?
            .header(ACCEPT_ENCODING, encoding))
    }

    fn authorized(&self, method: Method, url: Url) -> Result<reqwest::RequestBuilder> {
        let request = self.client.request(method, url);
        Ok(match &self.auth {
            HttpCacheAuth::None => request,
            HttpCacheAuth::Bearer(token) => {
                let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                    .map_err(|_| misconfigured("token is not a valid header value"))?;
                value.set_sensitive(true);
                request.header(AUTHORIZATION, value)
            }
            HttpCacheAuth::Basic { username, password } => {
                request.basic_auth(username, Some(password))
            }
            HttpCacheAuth::Headers(headers) => {
                let mut request = request;
                for (name, value) in headers {
                    let name =
                        reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| {
                            misconfigured(format!("`{name}` is not a valid header name"))
                        })?;
                    let mut value = HeaderValue::from_str(value).map_err(|_| {
                        misconfigured(format!("the value of `{name}` is not a valid header value"))
                    })?;
                    value.set_sensitive(true);
                    request = request.header(name, value);
                }
                request
            }
        })
    }

    async fn send(
        &self,
        operation: &'static str,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response> {
        let (request, bearer) = match &self.oidc {
            None => (request, None),
            Some(oidc) => {
                let token = oidc.token().await?;
                let mut value =
                    HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
                        misconfigured("the workload identity token is not a header value")
                    })?;
                value.set_sensitive(true);
                (request.header(AUTHORIZATION, value), Some(token))
            }
        };
        let response = request.send().await.map_err(|error| {
            Error::remote(
                PROVIDER,
                operation,
                ErrorKind::Unavailable,
                // `without_url` keeps key prefixes, which may embed
                // tenant names, out of logs.
                error.without_url().to_string(),
            )
        })?;
        if response.status() == StatusCode::UNAUTHORIZED {
            if let (Some(oidc), Some(token)) = (&self.oidc, bearer.as_deref()) {
                oidc.invalidate(Some(token)).await;
            }
        }
        if response
            .headers()
            .get("x-struo-head-many")
            .is_some_and(|value| value == "1")
        {
            self.head_many_supported.store(true, Ordering::Relaxed);
        }
        Ok(response)
    }

    fn finish_put(response: &reqwest::Response) -> Result<()> {
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        if status == StatusCode::CONFLICT {
            return Err(Error::remote(
                PROVIDER,
                "put",
                ErrorKind::Protocol,
                "HTTP 409; the server refused the key path, such as a WebDAV collection under key_prefix that it could not create",
            ));
        }
        Err(status_error("put", status))
    }

    /// Publish `size` bytes at `key`. A `WebDAV` server answers `409 Conflict`
    /// when a collection above the key is missing, so on a conflict the key is
    /// checked for the same content, the `key_prefix` collections are created,
    /// and the upload is sent once more.
    async fn put_with<F, Fut>(&self, key: &str, size: u64, request: F) -> Result<()>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<reqwest::RequestBuilder>>,
    {
        let response = self.send("put", request().await?).await?;
        if response.status() != StatusCode::CONFLICT {
            return Self::finish_put(&response);
        }
        if self.head(key).await? == Some(size) {
            return Ok(());
        }
        self.create_collections().await?;
        let response = self.send("put", request().await?).await?;
        Self::finish_put(&response)
    }

    /// `MKCOL` each directory of the key prefix, outermost first. A server
    /// without `WebDAV` refuses the method; the retried upload reports that.
    async fn create_collections(&self) -> Result<()> {
        let mkcol = Method::from_bytes(b"MKCOL").expect("MKCOL is a valid method");
        let mut path = String::new();
        for segment in self.key_prefix.split('/').filter(|part| !part.is_empty()) {
            path.push_str(segment);
            path.push('/');
            let mut url = self.base.clone();
            url.path_segments_mut()
                .map_err(|()| misconfigured("HTTP cache URL cannot contain path segments"))?
                .pop_if_empty()
                .extend(path.split('/'));
            let response = self
                .send("create collection", self.authorized(mkcol.clone(), url)?)
                .await?;
            tracing::debug!(
                status = response.status().as_u16(),
                "created HTTP cache collection"
            );
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl RemoteStore for HttpCacheRemote {
    fn provider(&self) -> &'static str {
        PROVIDER
    }

    /// Most requests a cached build makes are small lookups bound by round
    /// trips. This is lower than for an object store because one small server
    /// may answer every client, and each connection costs it memory.
    fn max_concurrent_transfers(&self) -> usize {
        32
    }

    async fn http_connection(&self) -> Result<Option<HttpCacheConnection>> {
        // A worker receives the current access token, not the credential.
        let auth = match &self.oidc {
            Some(oidc) => {
                let token = oidc.token().await?;
                match &self.auth {
                    HttpCacheAuth::Headers(headers) => HttpCacheAuth::Headers(
                        headers
                            .iter()
                            .cloned()
                            .chain([("authorization".into(), format!("Bearer {token}"))])
                            .collect(),
                    ),
                    _ => HttpCacheAuth::Bearer(token),
                }
            }
            None => self.auth.clone(),
        };
        Ok(Some(HttpCacheConnection {
            url: self.base.to_string(),
            key_prefix: self.key_prefix.clone(),
            auth,
        }))
    }

    async fn head(&self, key: &str) -> Result<Option<u64>> {
        let response = self.send("head", self.request(Method::HEAD, key)?).await?;
        match response.status() {
            StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => content_length(&response, "head").map(Some),
            status => Err(status_error("head", status)),
        }
    }

    async fn head_many(&self, keys: &[String]) -> Result<Vec<Option<u64>>> {
        let mut sizes = Vec::with_capacity(keys.len());
        for keys in keys.chunks(super::MAX_HEAD_BATCH_KEYS) {
            if keys.len() > 1 && self.head_many_supported.load(Ordering::Relaxed) {
                let wire_keys = keys
                    .iter()
                    .map(|key| format!("{NAMESPACE}{}", key.replace('/', ".")))
                    .collect::<Vec<_>>()
                    .join(",");
                let response = self
                    .send(
                        "head many",
                        self.request(Method::HEAD, &keys[0])?
                            .header("x-struo-head-keys", wire_keys),
                    )
                    .await?;
                if !response.status().is_success() && response.status() != StatusCode::NOT_FOUND {
                    return Err(status_error("head many", response.status()));
                }
                if let Some(header) = response.headers().get("x-struo-head-sizes") {
                    if response.status() != StatusCode::OK {
                        return Err(protocol_error("invalid batch response status"));
                    }
                    let values = header
                        .to_str()
                        .map_err(|_| protocol_error("invalid batch sizes"))?;
                    let batch = values
                        .split(',')
                        .take(keys.len() + 1)
                        .map(|value| {
                            if value == "-" {
                                Ok(None)
                            } else if !value.is_empty()
                                && value.bytes().all(|byte| byte.is_ascii_digit())
                            {
                                value
                                    .parse::<u64>()
                                    .map(Some)
                                    .map_err(|_| protocol_error("invalid batch size"))
                            } else {
                                Err(protocol_error("invalid batch size"))
                            }
                        })
                        .collect::<Result<Vec<_>>>()?;
                    if batch.len() != keys.len() {
                        return Err(protocol_error(
                            "availability response count does not match request",
                        ));
                    }
                    sizes.extend(batch);
                    continue;
                }
                // A rolling downgrade may stop supporting the advertised extension.
                self.head_many_supported.store(false, Ordering::Relaxed);
            }
            for key in keys {
                sizes.push(self.head(key).await?);
            }
        }
        Ok(sizes)
    }

    fn max_head_batch_keys(&self) -> usize {
        if self.head_many_supported.load(Ordering::Relaxed) {
            super::MAX_HEAD_BATCH_KEYS
        } else {
            1
        }
    }

    async fn get(&self, key: &str) -> Result<Option<RemoteBody>> {
        let blob = key.starts_with("cas/");
        let response = self.send("get", self.request(Method::GET, key)?).await?;
        if key.starts_with("ac/") {
            self.create_supported.store(
                response
                    .headers()
                    .get("x-struo-create")
                    .is_some_and(|v| v == "1"),
                Ordering::Relaxed,
            );
        }
        match response.status() {
            StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => {
                let compressed = match response.headers().get(CONTENT_ENCODING) {
                    None => false,
                    Some(value) if value.as_bytes().eq_ignore_ascii_case(b"identity") => false,
                    Some(value) if blob && value.as_bytes().eq_ignore_ascii_case(b"zstd") => true,
                    _ => return Err(protocol_error("unsupported Content-Encoding")),
                };
                let size = if compressed {
                    if let Some(value) = response.headers().get("x-struo-uncompressed-length") {
                        value
                            .to_str()
                            .ok()
                            .and_then(|value| value.parse().ok())
                            .ok_or_else(|| protocol_error("invalid uncompressed length"))?
                    } else {
                        // Generic HTTP servers need not know Struo's size header.
                        self.head(key)
                            .await?
                            .ok_or_else(|| protocol_error("compressed object vanished after GET"))?
                    }
                } else {
                    content_length(&response, "get")?
                };
                let stream = response
                    .bytes_stream()
                    .map_err(|error| std::io::Error::other(error.without_url()));
                let reader = StreamReader::new(stream);
                let reader: std::pin::Pin<Box<dyn tokio::io::AsyncRead + Send>> = if compressed {
                    let mut decoder = ZstdDecoder::with_params(
                        BufReader::new(reader),
                        &[DParameter::window_log_max(23)],
                    );
                    decoder.multiple_members(true);
                    let chunks = ReaderStream::new(decoder).map_err(|error| {
                        if matches!(error.get_ref(), Some(source) if source.is::<reqwest::Error>())
                        {
                            error
                        } else {
                            std::io::Error::new(std::io::ErrorKind::InvalidData, error)
                        }
                    });
                    Box::pin(StreamReader::new(chunks))
                } else {
                    Box::pin(reader)
                };
                Ok(Some(RemoteBody { size, reader }))
            }
            status => Err(status_error("get", status)),
        }
    }

    fn supports_conditional_create(&self) -> bool {
        self.create_supported.load(Ordering::Relaxed)
    }

    async fn create_bytes(&self, key: &str, bytes: Bytes) -> Result<bool> {
        if !self.supports_conditional_create() {
            return Err(misconfigured(
                "immutable action results require atomic conditional creation",
            ));
        }
        // Older servers ignore unknown headers on PUT, so use a distinct method.
        let request = self
            .request(Method::POST, key)?
            .header(CONTENT_LENGTH, bytes.len())
            .header("if-none-match", "*")
            .body(bytes);
        let response = self.send("create", request).await?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(true),
            StatusCode::PRECONDITION_FAILED => Ok(false),
            status => Err(status_error("create", status)),
        }
    }

    async fn put_bytes(&self, key: &str, bytes: Bytes) -> Result<()> {
        self.put_with(key, bytes.len() as u64, || {
            let bytes = bytes.clone();
            async move {
                Ok(self
                    .request(Method::PUT, key)?
                    .header(CONTENT_LENGTH, bytes.len())
                    .body(bytes))
            }
        })
        .await
    }

    async fn put_file(&self, key: &str, path: &Path, size: u64) -> Result<()> {
        self.put_with(key, size, || async move {
            let file = tokio::fs::File::open(path)
                .await
                .map_err(|source| Error::Io {
                    path: path.to_path_buf(),
                    source,
                })?;
            let body = reqwest::Body::wrap_stream(ReaderStream::with_capacity(
                tokio::io::AsyncReadExt::take(file, size),
                UPLOAD_CHUNK_BYTES,
            ));
            Ok(self
                .request(Method::PUT, key)?
                .header(CONTENT_LENGTH, size)
                .body(body))
        })
        .await
    }

    fn upload_memory(&self, size: u64) -> u64 {
        upload_memory(size)
    }
}

pub(super) fn upload_memory(size: u64) -> u64 {
    size.min(UPLOAD_CHUNK_BYTES as u64 * UPLOAD_BUFFERED_CHUNKS)
}

pub(super) fn base_url(url: &str, authenticated: bool) -> Result<Url> {
    let trimmed = url.trim();
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let mut base = Url::parse(&with_scheme).map_err(|_| misconfigured("invalid HTTP cache URL"))?;
    if !base.username().is_empty() || base.password().is_some() {
        return Err(misconfigured(
            "URL credentials are not supported; use credential environment variables",
        ));
    }
    if base.query().is_some() || base.fragment().is_some() {
        return Err(misconfigured(
            "HTTP cache URL must not contain a query or fragment",
        ));
    }
    let secure = match base.scheme() {
        "https" => true,
        "http" => is_loopback(&base),
        other => return Err(misconfigured(format!("unsupported URL scheme `{other}`"))),
    };
    if !secure && authenticated {
        return Err(misconfigured(
            "refusing to send credentials over plain HTTP; use https",
        ));
    }
    if !base.path().ends_with('/') {
        base.set_path(&format!("{}/", base.path()));
    }
    Ok(base)
}

fn content_length(response: &reqwest::Response, operation: &'static str) -> Result<u64> {
    response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| {
            Error::remote(
                PROVIDER,
                operation,
                ErrorKind::Protocol,
                "response has no Content-Length",
            )
        })
}

fn protocol_error(message: &str) -> Error {
    Error::remote(PROVIDER, "get", ErrorKind::Protocol, message)
}

fn status_error(operation: &'static str, status: StatusCode) -> Error {
    let kind = match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ErrorKind::Refused,
        StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS => ErrorKind::Unavailable,
        status if status.is_server_error() => ErrorKind::Unavailable,
        _ => ErrorKind::Protocol,
    };
    Error::remote(
        PROVIDER,
        operation,
        kind,
        format!("HTTP {}", status.as_u16()),
    )
}

fn misconfigured(message: impl Into<String>) -> Error {
    Error::InvalidConfig {
        provider: PROVIDER,
        message: message.into(),
    }
}

fn is_loopback(url: &Url) -> bool {
    match url.host_str() {
        Some("localhost") => true,
        Some(host) => host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

#[cfg(test)]
mod compression_tests;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::body::Body;
    use axum::extract::{Request, State};
    use axum::http::StatusCode as AxumStatus;
    use axum::response::Response;
    use tempfile::TempDir;

    use super::*;
    use crate::remote::{action_key, blob_key, RemoteAccess};
    use crate::{ActionResult, CacheProvider, Digest};

    #[derive(Default)]
    struct Server {
        objects: HashMap<String, Vec<u8>>,
        authorizations: Vec<Option<String>>,
        requests: Vec<(axum::http::Method, String)>,
        forced: Option<u16>,
        /// Refuse a `PUT` whose parent collection was never created, as
        /// `WebDAV` servers do.
        webdav: bool,
        collections: std::collections::HashSet<String>,
    }

    type Shared = Arc<Mutex<Server>>;

    async fn handle(State(state): State<Shared>, request: Request) -> Response {
        let path = request.uri().path().to_string();
        let method = request.method().clone();
        let authorization = request
            .headers()
            .get("authorization")
            .map(|value| value.to_str().unwrap().to_string());
        let forced = {
            let mut server = state.lock().unwrap();
            server.authorizations.push(authorization);
            server.requests.push((method.clone(), path.clone()));
            server.forced
        };
        if let Some(code) = forced {
            return status(code);
        }
        if method.as_str() == "MKCOL" {
            let collection = path.trim_end_matches('/').to_string();
            state.lock().unwrap().collections.insert(collection);
            return status(201);
        }
        if method == axum::http::Method::PUT {
            let parent = path
                .rsplit_once('/')
                .map_or("", |(parent, _)| parent)
                .to_string();
            let body = axum::body::to_bytes(request.into_body(), usize::MAX)
                .await
                .unwrap();
            let mut server = state.lock().unwrap();
            if server.webdav && parent != "/cache" && !server.collections.contains(&parent) {
                return status(409);
            }
            server.objects.insert(path, body.to_vec());
            return status(201);
        }
        let object = state.lock().unwrap().objects.get(&path).cloned();
        match object {
            None => status(404),
            Some(bytes) => Response::builder()
                .header("content-length", bytes.len())
                .body(if method == axum::http::Method::HEAD {
                    Body::empty()
                } else {
                    Body::from(bytes)
                })
                .unwrap(),
        }
    }

    fn status(code: u16) -> Response {
        Response::builder()
            .status(AxumStatus::from_u16(code).unwrap())
            .body(Body::empty())
            .unwrap()
    }

    async fn serve() -> (String, Shared) {
        let state = Shared::default();
        let app = axum::Router::new()
            .fallback(handle)
            .with_state(Arc::clone(&state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{address}/cache"), state)
    }

    fn remote(url: &str) -> Arc<HttpCacheRemote> {
        Arc::new(
            HttpCacheRemote::new(
                url,
                Some("team/"),
                HttpCacheAuth::Bearer("secret-token".into()),
            )
            .unwrap(),
        )
    }

    #[tokio::test]
    async fn a_second_client_reuses_results_through_flattened_keys() {
        let (url, state) = serve().await;
        let (first_root, second_root) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let first = CacheProvider::remote(first_root.path(), remote(&url), RemoteAccess::ReadWrite);
        // Larger than one upload chunk, so the streamed file body runs.
        let large: Vec<u8> = (0..3 * 1024 * 1024 + 5)
            .map(|i: u32| u8::try_from(i % 249).unwrap())
            .collect();
        let output = first.put_stream(&large[..]).await.unwrap();
        let stdout = first.put_blob(b"log").await.unwrap();
        let action = Digest::of_bytes(b"action");
        let result = ActionResult {
            exit_code: 2,
            stdout: Some(stdout),
            stderr: None,
            outputs: [("out/a".to_string(), output)].into(),
        };
        first.put_action_result(&action, &result).await.unwrap();

        {
            let server = state.lock().unwrap();
            let expected = format!("/cache/team/v1.cas.{}", output.to_hex());
            assert_eq!(server.objects.get(&expected), Some(&large));
            assert!(server
                .objects
                .contains_key(&format!("/cache/team/v1.ac.{}", action.to_hex())));
            assert!(server
                .authorizations
                .iter()
                .all(|value| value.as_deref() == Some("Bearer secret-token")));
        }

        let second =
            CacheProvider::remote(second_root.path(), remote(&url), RemoteAccess::ReadWrite);
        state.lock().unwrap().requests.clear();
        let hit = second.lookup_action_result(&action).await.unwrap().unwrap();
        assert!(hit.blobs_available);
        assert_eq!(hit.result, result);
        let restored = second_root.path().join("restored");
        second.copy_blob_to_file(&output, &restored).await.unwrap();
        assert_eq!(std::fs::read(restored).unwrap(), large);
        assert_eq!(second.get_blob(&stdout).await.unwrap(), b"log");
        let requests = &state.lock().unwrap().requests;
        assert_eq!(
            requests.len(),
            5,
            "one record GET, two availability HEADs, two blob GETs"
        );
        assert_eq!(
            requests
                .iter()
                .filter(|(method, _)| *method == axum::http::Method::HEAD)
                .count(),
            2
        );
        assert_eq!(requests[0].0, axum::http::Method::GET);
    }

    #[tokio::test]
    async fn statuses_keep_their_failure_category() {
        let (url, state) = serve().await;
        let store = remote(&url);
        let key = blob_key(&Digest::of_bytes(b"x"));
        assert_eq!(store.head(&key).await.unwrap(), None);
        assert!(store
            .get(&action_key(&Digest::of_bytes(b"a")))
            .await
            .unwrap()
            .is_none());
        for (code, kind) in [
            (401, ErrorKind::Refused),
            (403, ErrorKind::Refused),
            (429, ErrorKind::Unavailable),
            (503, ErrorKind::Unavailable),
            (400, ErrorKind::Protocol),
        ] {
            state.lock().unwrap().forced = Some(code);
            assert_eq!(store.head(&key).await.unwrap_err().kind(), kind, "{code}");
            assert_eq!(
                store
                    .put_bytes(&key, Bytes::from_static(b"x"))
                    .await
                    .unwrap_err()
                    .kind(),
                kind,
                "{code}"
            );
        }
        state.lock().unwrap().forced = Some(409);
        assert!(store
            .put_bytes(&key, Bytes::from_static(b"x"))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn webdav_collections_under_the_key_prefix_are_created_before_publishing() {
        let (url, state) = serve().await;
        state.lock().unwrap().webdav = true;
        let store = remote(&url);
        let key = blob_key(&Digest::of_bytes(b"x"));
        store
            .put_bytes(&key, Bytes::from_static(b"x"))
            .await
            .unwrap();
        assert_eq!(store.head(&key).await.unwrap(), Some(1));
        assert!(state
            .lock()
            .unwrap()
            .requests
            .iter()
            .any(|(method, path)| method.as_str() == "MKCOL" && path == "/cache/team/"));

        let file = TempDir::new().unwrap();
        let path = file.path().join("blob");
        std::fs::write(&path, b"file body").unwrap();
        let file_key = blob_key(&Digest::of_bytes(b"file body"));
        state.lock().unwrap().collections.clear();
        store.put_file(&file_key, &path, 9).await.unwrap();
        assert_eq!(store.head(&file_key).await.unwrap(), Some(9));
    }

    #[tokio::test]
    async fn batch_responses_are_validated_and_downgrades_fall_back() {
        for (value, code, expected) in [
            (Some("17,-,0"), 200, Ok(vec![Some(17), None, Some(0)])),
            (Some("17,-"), 200, Err(ErrorKind::Protocol)),
            (Some("17,invalid,0"), 200, Err(ErrorKind::Protocol)),
            (Some("17,+1,0"), 200, Err(ErrorKind::Protocol)),
            (Some("17,-,0"), 404, Err(ErrorKind::Protocol)),
            (Some("17,-,0"), 401, Err(ErrorKind::Refused)),
            (Some("17,-,0"), 503, Err(ErrorKind::Unavailable)),
            (None, 200, Ok(vec![Some(9); 3])),
        ] {
            let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let count = requests.clone();
            let app = axum::Router::new().fallback(move |request: Request| {
                let count = count.clone();
                async move {
                    count.fetch_add(1, Ordering::Relaxed);
                    let mut response = Response::builder().header("content-length", "9");
                    if request.headers().contains_key("x-struo-head-keys") {
                        response = response.status(code);
                        if let Some(value) = value {
                            response = response.header("x-struo-head-sizes", value);
                        }
                    } else if count.load(Ordering::Relaxed) == 1 {
                        response = response.header("x-struo-head-many", "1");
                    }
                    response.body(Body::empty()).unwrap()
                }
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let store = remote(&url);
            let keys = ["a", "b", "c"].map(|key| blob_key(&Digest::of_bytes(key.as_bytes())));
            store.head(&keys[0]).await.unwrap();
            let result = store.head_many(&keys).await.map_err(|error| error.kind());
            assert_eq!(result, expected);
            if value.is_none() {
                assert_eq!(requests.load(Ordering::Relaxed), 5);
                assert_eq!(store.head_many(&keys).await.unwrap(), vec![Some(9); 3]);
                assert_eq!(requests.load(Ordering::Relaxed), 8);
            } else {
                assert_eq!(requests.load(Ordering::Relaxed), 2);
            }
            task.abort();
        }
    }

    #[tokio::test]
    async fn an_unreachable_server_is_unavailable_not_a_miss() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let error = remote(&url).head("cas/x").await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unavailable);
        assert!(!error.to_string().contains("secret-token"));
    }

    #[test]
    fn prefixes_cannot_escape_the_configured_cache_path() {
        for prefix in [
            "http://other.example/",
            "https://other.example/",
            "//other.example/",
            "\\\\other.example\\",
            "../other/",
            "team/../../other/",
            "team/./",
        ] {
            let error = HttpCacheRemote::new(
                "https://cache.example/base",
                Some(prefix),
                HttpCacheAuth::Bearer("secret-token".into()),
            )
            .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Misconfigured, "{prefix}");
        }
        let store = HttpCacheRemote::new(
            "https://cache.example/base%20path",
            Some("team/%2e%2e/"),
            HttpCacheAuth::None,
        )
        .unwrap();
        assert_eq!(
            store.url("cas/abc").unwrap().as_str(),
            "https://cache.example/base%20path/team/%252e%252e/v1.cas.abc"
        );
    }

    #[test]
    fn urls_cannot_hide_credentials_or_leak_them_in_errors() {
        for url in [
            "http://user:private-password@cache.example/",
            "https://user:private-password@cache.example/",
            "https://user@cache.example/",
            "https://cache.example/?token=private-password",
            "https://cache.example/#private-password",
            "https://user:private-password@invalid host/",
        ] {
            let error = HttpCacheRemote::new(url, None, HttpCacheAuth::None).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Misconfigured);
            assert!(!format!("{error:?} {error}").contains("private-password"));
        }
    }

    #[tokio::test]
    async fn redirects_do_not_send_requests_to_another_cache() {
        let (target_url, target) = serve().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().fallback(move || async move {
            Response::builder()
                .status(307)
                .header("location", target_url)
                .body(Body::empty())
                .unwrap()
        });
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        for auth in [
            HttpCacheAuth::Bearer("secret-token".into()),
            HttpCacheAuth::Basic {
                username: "user".into(),
                password: "secret-token".into(),
            },
        ] {
            let store = HttpCacheRemote::new(&format!("http://{address}"), None, auth).unwrap();
            assert_eq!(
                store.head("cas/abc").await.unwrap_err().kind(),
                ErrorKind::Protocol
            );
            assert_eq!(
                store
                    .put_bytes("cas/abc", Bytes::from_static(b"private output"))
                    .await
                    .unwrap_err()
                    .kind(),
                ErrorKind::Protocol
            );
        }
        assert!(target.lock().unwrap().authorizations.is_empty());
        server.abort();
    }

    #[test]
    fn credentials_come_only_from_named_environment_variables() {
        let lookup = |name: &str| match name {
            "TOKEN" => Some("t".to_string()),
            "USER" => Some("org".to_string()),
            "EMPTY" => Some("  ".to_string()),
            _ => None,
        };
        let url = "https://cache.example.com";
        assert!(matches!(
            HttpCacheAuth::resolve(url, Some(RemoteAuth::Bearer { token_env: "TOKEN" }), lookup)
                .unwrap(),
            (HttpCacheAuth::Bearer(token), None) if token == "t"
        ));
        assert!(matches!(
            HttpCacheAuth::resolve(
                url,
                Some(RemoteAuth::Basic {
                    username_env: "USER",
                    password_env: "TOKEN",
                }),
                lookup,
            )
            .unwrap(),
            (HttpCacheAuth::Basic { username, password }, None)
                if username == "org" && password == "t"
        ));
        assert!(matches!(
            HttpCacheAuth::resolve(
                url,
                Some(RemoteAuth::Oidc(crate::OidcSettings::default())),
                lookup
            )
            .unwrap(),
            (HttpCacheAuth::None, Some(_))
        ));
        for auth in [
            RemoteAuth::Bearer {
                token_env: "MISSING",
            },
            RemoteAuth::Bearer { token_env: "EMPTY" },
            RemoteAuth::Bearer { token_env: "  " },
            RemoteAuth::Basic {
                username_env: "USER",
                password_env: "MISSING",
            },
        ] {
            let error = HttpCacheAuth::resolve(url, Some(auth.clone()), lookup).unwrap_err();
            // Naming no variable is a mistake in the manifest; a named one
            // without a value is a machine without the credential.
            let expected = match auth {
                RemoteAuth::Bearer { token_env } if token_env.trim().is_empty() => {
                    ErrorKind::Misconfigured
                }
                _ => ErrorKind::Unauthenticated,
            };
            assert_eq!(error.kind(), expected, "{auth:?}");
        }
    }

    #[tokio::test]
    async fn oidc_bearers_are_minted_for_the_cache_and_replaced_after_a_401() {
        let issuer = crate::remote::oidc::test_support::FakeIssuer::start().await;
        let (url, state) = serve().await;
        let credential = OidcCredential::with_source(
            &url,
            crate::OidcSettings {
                authorization_server: Some(issuer.url.clone()),
                ..crate::OidcSettings::default()
            },
            Some(issuer.source()),
            "test",
        )
        .unwrap();
        let store = HttpCacheRemote::new(&url, None, HttpCacheAuth::None)
            .unwrap()
            .with_oidc(credential.clone())
            .unwrap();
        let key = blob_key(&Digest::of_bytes(b"x"));
        store.head(&key).await.unwrap();
        state.lock().unwrap().forced = Some(401);
        for _ in 0..3 {
            assert_eq!(
                store.head(&key).await.unwrap_err().kind(),
                ErrorKind::Refused
            );
        }
        state.lock().unwrap().forced = None;
        store.head(&key).await.unwrap();
        let connection = store.http_connection().await.unwrap().unwrap();
        assert!(matches!(connection.auth, HttpCacheAuth::Bearer(ref token) if token == "access-4"));

        let seen = state.lock().unwrap().authorizations.clone();
        assert_eq!(
            seen,
            ["access-1", "access-1", "access-2", "access-3", "access-4"]
                .map(|token| Some(format!("Bearer {token}")))
        );
        assert!(!format!("{store:?}").contains("access-"));
        for auth in [
            HttpCacheAuth::Bearer("t".into()),
            HttpCacheAuth::Basic {
                username: "u".into(),
                password: "p".into(),
            },
        ] {
            let error = HttpCacheRemote::new(&url, None, auth)
                .unwrap()
                .with_oidc(credential.clone())
                .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Misconfigured);
        }
    }

    #[test]
    fn credentials_are_never_sent_in_clear_text_to_remote_hosts() {
        let auth = HttpCacheAuth::Bearer("secret-token".into());
        let error =
            HttpCacheRemote::new("http://cache.example.com", None, auth.clone()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Misconfigured);
        HttpCacheRemote::new("http://[::1]:8080", None, auth.clone()).unwrap();
        let bare = HttpCacheRemote::new("cache.depot.dev", None, auth).unwrap();
        assert_eq!(bare.base.scheme(), "https");
        assert!(!format!("{bare:?}").contains("secret-token"));
        let bare_oidc = HttpCacheRemote::from_auth(
            "cache.depot.dev",
            None,
            Some(RemoteAuth::Oidc(crate::OidcSettings::default())),
        )
        .unwrap();
        assert_eq!(bare_oidc.base.scheme(), "https");
    }
}
