//! Workload identity for remote caches and execution services. The
//! environment Struo runs in issues an `OpenID Connect` token for the
//! service's audience; Struo sends it as a bearer token, or first trades it
//! at an `OAuth` authorization server with a JWT bearer grant (RFC 7523, the
//! grant Workload Authorization Grants use) or a token exchange (RFC 8693).

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use tokio::sync::{Mutex, OnceCell};
use tokio::time::Instant;

use crate::{Error, ErrorKind, Result};

/// Environment variable holding an identity token the job already minted,
/// such as a GitLab CI `id_tokens` entry. It wins over detection.
pub const OIDC_TOKEN_ENV: &str = "STRUO_OIDC_TOKEN";

const JWT_BEARER_GRANT: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";
const TOKEN_EXCHANGE_GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const JWT_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:jwt";
const ACCESS_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:access_token";
const METADATA_PATH: &str = ".well-known/oauth-authorization-server";
const OIDC_DISCOVERY_PATH: &str = ".well-known/openid-configuration";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_RETRIES: u32 = 3;
/// Tokens are replaced this long before they expire, or halfway through
/// a shorter lifetime.
const REFRESH_MARGIN: Duration = Duration::from_secs(60);
/// Lifetime assumed for a token that states none.
const DEFAULT_LIFETIME: Duration = Duration::from_mins(5);

/// How the identity token is traded for an access token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OidcGrant {
    /// RFC 7523 JWT bearer grant, the form Workload Authorization Grants use.
    JwtBearer,
    /// RFC 8693 token exchange.
    TokenExchange,
}

/// The `oidc` settings of an infrastructure, before defaults apply.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OidcSettings {
    /// Audience the identity token is issued for. Defaults to the
    /// authorization server when exchanging, else the service's origin.
    pub audience: Option<String>,
    /// Issuer identifier of the authorization server to exchange the token
    /// at. Its token endpoint is discovered through RFC 8414 metadata.
    pub authorization_server: Option<String>,
    /// Grant used at the authorization server; JWT bearer by default.
    pub grant: Option<OidcGrant>,
    /// RFC 8707 resource the access token is requested for.
    pub resource: Option<String>,
    /// Space-separated scopes requested with the access token.
    pub scope: Option<String>,
}

/// Where the identity token comes from.
#[derive(Clone)]
pub enum IdentitySource {
    /// The GitHub Actions token service, which mints a token per audience.
    GitHubActions {
        /// `ACTIONS_ID_TOKEN_REQUEST_URL`.
        request_url: String,
        /// `ACTIONS_ID_TOKEN_REQUEST_TOKEN`.
        request_token: String,
    },
    /// `amp orb id-token`, inside an Amp orb.
    Amp,
    /// A token the job minted itself, in [`OIDC_TOKEN_ENV`].
    Environment,
}

impl fmt::Debug for IdentitySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::GitHubActions { .. } => "GitHubActions",
            Self::Amp => "Amp",
            Self::Environment => "Environment",
        })
    }
}

impl IdentitySource {
    /// The source the current environment offers.
    pub fn detect() -> Result<Self> {
        Self::detect_with(|name| crate::credentials::var(name).ok())
    }

    fn detect_with(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let get = |name: &str| lookup(name).filter(|value| !value.trim().is_empty());
        if get(OIDC_TOKEN_ENV).is_some() {
            return Ok(Self::Environment);
        }
        if let (Some(request_url), Some(request_token)) = (
            get("ACTIONS_ID_TOKEN_REQUEST_URL"),
            get("ACTIONS_ID_TOKEN_REQUEST_TOKEN"),
        ) {
            return Ok(Self::GitHubActions {
                request_url,
                request_token,
            });
        }
        if get("AMP_ORB").is_some_and(|value| matches!(value.as_str(), "1" | "true")) {
            return Ok(Self::Amp);
        }
        Err(Error::remote(
            PROVIDER,
            "detect workload identity",
            ErrorKind::Unauthenticated,
            format!(
                "no OpenID Connect token is available here; run on GitHub Actions with \
             `permissions: id-token: write`, in an Amp orb, or set `{OIDC_TOKEN_ENV}` to a \
             token issued for this service"
            ),
        ))
    }

    async fn fetch(&self, client: &reqwest::Client, audience: &str) -> Result<String> {
        let token = match self {
            Self::Environment => {
                let token = crate::credentials::var(OIDC_TOKEN_ENV)
                    .ok()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| misconfigured(format!("`{OIDC_TOKEN_ENV}` is not set")))?;
                if !jwt_has_audience(&token, audience) {
                    return Err(misconfigured(format!(
                        "`{OIDC_TOKEN_ENV}` does not carry an `aud` claim for `{audience}`"
                    )));
                }
                token
            }
            Self::GitHubActions {
                request_url,
                request_token,
            } => {
                let mut url = Url::parse(request_url)
                    .map_err(|_| misconfigured("invalid GitHub Actions token request URL"))?;
                url.query_pairs_mut().append_pair("audience", audience);
                let response = send(client.get(url).bearer_auth(request_token)).await?;
                let status = response.status();
                let body = read_body(response).await?;
                if !status.is_success() {
                    return Err(remote_status("fetch identity token", status, &body));
                }
                serde_json::from_slice::<GitHubTokenResponse>(&body)
                    .map_err(|_| protocol("fetch identity token", "malformed token response"))?
                    .value
            }
            Self::Amp => {
                let output = tokio::time::timeout(
                    REQUEST_TIMEOUT,
                    tokio::process::Command::new("amp")
                        .args(["orb", "id-token", "--audience", audience])
                        .stdin(std::process::Stdio::null())
                        .kill_on_drop(true)
                        .output(),
                )
                .await
                .map_err(|_| {
                    unavailable(
                        "fetch identity token",
                        "`amp orb id-token` timed out".to_string(),
                    )
                })?
                .map_err(|source| unavailable("fetch identity token", source.to_string()))?;
                if !output.status.success() {
                    return Err(unavailable(
                        "fetch identity token",
                        format!("`amp orb id-token` exited with {}", output.status),
                    ));
                }
                String::from_utf8_lossy(&output.stdout).trim().to_string()
            }
        };
        if !is_token(&token) {
            return Err(protocol(
                "fetch identity token",
                "the identity token is empty or not a header value",
            ));
        }
        Ok(token)
    }
}

/// A bearer token derived from the environment's workload identity, cached
/// until shortly before it expires. Cheap to clone; clones share the cache.
#[derive(Clone)]
pub struct OidcCredential {
    inner: Arc<Inner>,
}

struct Inner {
    audience: String,
    exchange: Option<Exchange>,
    /// Detected on first use when `None`, so configuring a credential where
    /// no token is available fails only when a request needs one.
    source: Option<IdentitySource>,
    /// What the cache was opened with in place of environment variables.
    credentials: crate::Credentials,
    provider: &'static str,
    client: reqwest::Client,
    cached: Mutex<Option<(String, Instant)>>,
    generation: AtomicU64,
}

struct Exchange {
    issuer_id: String,
    issuer: Url,
    grant: OidcGrant,
    resource: Option<String>,
    scope: Option<String>,
    token_endpoint: OnceCell<Url>,
}

impl fmt::Debug for OidcCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcCredential")
            .field("audience", &self.inner.audience)
            .field(
                "authorization_server",
                &self.inner.exchange.as_ref().map(|e| e.issuer_id.as_str()),
            )
            .finish_non_exhaustive()
    }
}

impl OidcCredential {
    /// A credential for the service at `service_url`, with the identity
    /// token taken from whatever the environment offers when first needed.
    pub fn new(service_url: &str, settings: OidcSettings, provider: &'static str) -> Result<Self> {
        Self::with_source(service_url, settings, None, provider)
    }

    pub(crate) fn with_source(
        service_url: &str,
        settings: OidcSettings,
        source: Option<IdentitySource>,
        provider: &'static str,
    ) -> Result<Self> {
        let service = Url::parse(service_url.trim())
            .map_err(|_| misconfigured("`oidc` needs a valid service URL"))?;
        if has_userinfo(&service) {
            return Err(misconfigured(
                "URL credentials are not supported with `oidc`",
            ));
        }
        if !is_secure(&service) {
            return Err(misconfigured(
                "`oidc` sends credentials, so the URL must use TLS (https:// or grpcs://) unless it is a loopback address",
            ));
        }
        let exchange = match settings.authorization_server {
            None => {
                if settings.grant.is_some()
                    || settings.resource.is_some()
                    || settings.scope.is_some()
                {
                    return Err(misconfigured(
                        "`oidc` `grant`, `resource`, and `scope` need `authorization_server`",
                    ));
                }
                None
            }
            Some(server) => {
                let issuer_id = server.trim().to_string();
                let issuer = Url::parse(&issuer_id).map_err(|_| {
                    misconfigured("`oidc` `authorization_server` must be an absolute URL")
                })?;
                if !matches!(issuer.scheme(), "https" | "http")
                    || !is_secure(&issuer)
                    || has_userinfo(&issuer)
                    || issuer.query().is_some()
                    || issuer.fragment().is_some()
                {
                    return Err(misconfigured(
                        "`oidc` `authorization_server` must be an https:// issuer identifier without credentials or a query",
                    ));
                }
                Some(Exchange {
                    issuer_id,
                    issuer,
                    grant: settings.grant.unwrap_or(OidcGrant::JwtBearer),
                    resource: settings.resource,
                    scope: settings.scope,
                    token_endpoint: OnceCell::new(),
                })
            }
        };
        let audience = match (settings.audience, &exchange) {
            (Some(audience), _) => audience.trim().to_string(),
            (None, Some(exchange)) => exchange.issuer_id.clone(),
            (None, None) => origin(&service),
        };
        if audience.is_empty() {
            return Err(misconfigured("`oidc` `audience` must not be empty"));
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|source| misconfigured(format!("building HTTP client: {source}")))?;
        Ok(Self {
            inner: Arc::new(Inner {
                audience,
                exchange,
                source,
                credentials: crate::Credentials::current(),
                provider,
                client,
                cached: Mutex::new(None),
                generation: AtomicU64::new(0),
            }),
        })
    }

    /// The current bearer token, minted again shortly before it expires.
    /// Concurrent callers wait for one refresh.
    pub async fn token(&self) -> Result<String> {
        Ok(self.token_with_generation().await?.0)
    }

    /// The current bearer token and the generation counter for that mint.
    pub async fn token_with_generation(&self) -> Result<(String, u64)> {
        let mut cached = self.inner.cached.lock().await;
        if let Some((token, refresh_at)) = cached.as_ref() {
            if Instant::now() < *refresh_at {
                return Ok((token.clone(), self.inner.generation.load(Ordering::Acquire)));
            }
        }
        let token = self.mint_into(&mut cached).await?;
        Ok((token, self.inner.generation.load(Ordering::Acquire)))
    }

    /// Mint a fresh token if no other caller has already refreshed past
    /// `seen_generation`, so many concurrent refusals cause one refresh.
    pub async fn refresh_after(&self, seen_generation: u64) -> Result<()> {
        if seen_generation == 0 {
            return Ok(());
        }
        let mut cached = self.inner.cached.lock().await;
        if self.inner.generation.load(Ordering::Acquire) == seen_generation {
            self.mint_into(&mut cached).await?;
        }
        Ok(())
    }

    /// Discard the cached token after a service rejected `rejected`, or
    /// whatever is cached when `None`. A token minted since is kept, so many
    /// requests refused at once cause one refresh.
    pub async fn invalidate(&self, rejected: Option<&str>) {
        let mut cached = self.inner.cached.lock().await;
        if rejected.is_none_or(|rejected| cached.as_ref().is_some_and(|(t, _)| t == rejected)) {
            *cached = None;
        }
    }

    async fn mint_into(&self, cached: &mut Option<(String, Instant)>) -> Result<String> {
        let (token, lifetime) = self.mint().await?;
        let refresh_after = lifetime.saturating_sub(REFRESH_MARGIN.min(lifetime / 2));
        tracing::debug!(
            provider = self.inner.provider,
            exchanged = self.inner.exchange.is_some(),
            lifetime_secs = lifetime.as_secs(),
            "minted workload identity credential"
        );
        *cached = Some((token.clone(), Instant::now() + refresh_after));
        self.inner.generation.fetch_add(1, Ordering::Release);
        Ok(token)
    }

    async fn mint(&self) -> Result<(String, Duration)> {
        let source = match &self.inner.source {
            Some(source) => source.clone(),
            None => self
                .inner
                .credentials
                .clone()
                .sync_scope(IdentitySource::detect)?,
        };
        let Some(exchange) = &self.inner.exchange else {
            let identity = self.fetch(&source).await?;
            let lifetime = jwt_lifetime(&identity).unwrap_or(DEFAULT_LIFETIME);
            return Ok((identity, lifetime));
        };
        // Discovery comes first, so a misconfigured server costs no token.
        let endpoint = exchange
            .token_endpoint
            .get_or_try_init(|| self.discover(exchange))
            .await?;
        let identity = self.fetch(&source).await?;
        self.exchange(exchange, endpoint, &identity).await
    }

    async fn fetch(&self, source: &IdentitySource) -> Result<String> {
        self.inner
            .credentials
            .clone()
            .scope(source.fetch(&self.inner.client, &self.inner.audience))
            .await
    }

    async fn exchange(
        &self,
        exchange: &Exchange,
        endpoint: &Url,
        identity: &str,
    ) -> Result<(String, Duration)> {
        let mut form: Vec<(&str, &str)> = match exchange.grant {
            OidcGrant::JwtBearer => vec![("grant_type", JWT_BEARER_GRANT), ("assertion", identity)],
            OidcGrant::TokenExchange => vec![
                ("grant_type", TOKEN_EXCHANGE_GRANT),
                ("subject_token", identity),
                ("subject_token_type", JWT_TOKEN_TYPE),
                ("requested_token_type", ACCESS_TOKEN_TYPE),
            ],
        };
        if let Some(resource) = &exchange.resource {
            form.push(("resource", resource));
        }
        if let Some(scope) = &exchange.scope {
            form.push(("scope", scope));
        }
        let mut attempt = 0;
        let body = loop {
            let request = self
                .inner
                .client
                .post(endpoint.clone())
                .header(reqwest::header::ACCEPT, "application/json")
                .form(&form);
            let outcome = match send(request).await {
                Ok(response) => {
                    let status = response.status();
                    let body = read_body(response).await?;
                    if status.is_success() {
                        Ok(body)
                    } else {
                        Err(remote_status("exchange identity token", status, &body))
                    }
                }
                Err(error) => Err(error),
            };
            match outcome {
                Err(error) if error.kind() == ErrorKind::Unavailable && attempt < MAX_RETRIES => {
                    tokio::time::sleep(Duration::from_millis(100 << attempt)).await;
                    attempt += 1;
                }
                outcome => break outcome?,
            }
        };
        let response: TokenResponse = serde_json::from_slice(&body)
            .map_err(|_| protocol("exchange identity token", "malformed token response"))?;
        if response
            .token_type
            .as_deref()
            .is_some_and(|kind| !kind.eq_ignore_ascii_case("bearer"))
        {
            return Err(protocol(
                "exchange identity token",
                "the authorization server issued a token that is not a bearer token",
            ));
        }
        if !is_token(&response.access_token) {
            return Err(protocol(
                "exchange identity token",
                "the access token is empty or not a header value",
            ));
        }
        let lifetime = response
            .expires_in
            .map_or(DEFAULT_LIFETIME, Duration::from_secs);
        Ok((response.access_token, lifetime))
    }

    /// The token endpoint from the issuer's RFC 8414 metadata (falling back
    /// to `OpenID` Connect Discovery on 404), which must name the configured
    /// issuer and, when it lists grants, this one.
    async fn discover(&self, exchange: &Exchange) -> Result<Url> {
        let operation = "discover authorization server";
        let response = send(self.inner.client.get(metadata_url(&exchange.issuer))).await?;
        let (status, body) = if response.status() == StatusCode::NOT_FOUND {
            let fallback = send(
                self.inner
                    .client
                    .get(openid_configuration_url(&exchange.issuer)),
            )
            .await?;
            let status = fallback.status();
            (status, read_body(fallback).await?)
        } else {
            let status = response.status();
            (status, read_body(response).await?)
        };
        if !status.is_success() {
            return Err(remote_status(operation, status, &body));
        }
        let metadata: Metadata = serde_json::from_slice(&body)
            .map_err(|_| protocol(operation, "malformed authorization server metadata"))?;
        if metadata.issuer != exchange.issuer_id {
            return Err(misconfigured(
                "the authorization server's metadata names another issuer",
            ));
        }
        let grant = match exchange.grant {
            OidcGrant::JwtBearer => JWT_BEARER_GRANT,
            OidcGrant::TokenExchange => TOKEN_EXCHANGE_GRANT,
        };
        if metadata
            .grant_types_supported
            .is_some_and(|grants| !grants.iter().any(|supported| supported == grant))
        {
            return Err(misconfigured(format!(
                "the authorization server does not support the `{grant}` grant"
            )));
        }
        let allow_loopback_http = exchange.issuer.scheme() == "http";
        let endpoint = Url::parse(&metadata.token_endpoint)
            .ok()
            .filter(|url| {
                !has_userinfo(url)
                    && (url.scheme() == "https" || (allow_loopback_http && is_secure(url)))
            })
            .ok_or_else(|| protocol(operation, "the token endpoint is not an https:// URL"))?;
        Ok(endpoint)
    }
}

/// RFC 8414 inserts the well-known path between the host and the issuer's path.
fn metadata_url(issuer: &Url) -> Url {
    let mut url = issuer.clone();
    let path = issuer.path().trim_matches('/');
    url.set_path(&if path.is_empty() {
        format!("/{METADATA_PATH}")
    } else {
        format!("/{METADATA_PATH}/{path}")
    });
    url
}

/// `OpenID` Connect Discovery appends the well-known path after the issuer's path.
fn openid_configuration_url(issuer: &Url) -> Url {
    let mut url = issuer.clone();
    let path = issuer.path().trim_end_matches('/');
    url.set_path(&format!("{path}/{OIDC_DISCOVERY_PATH}"));
    url
}

/// `scheme://host[:port]`, with gRPC schemes named by their HTTP equivalents
/// and default ports omitted.
fn origin(url: &Url) -> String {
    let scheme = match url.scheme() {
        "grpcs" => "https",
        "grpc" => "http",
        other => other,
    };
    let host = url.host_str().unwrap_or_default();
    match (scheme, url.port()) {
        ("https", Some(443)) | ("http", Some(80)) | (_, None) => format!("{scheme}://{host}"),
        (_, Some(port)) => format!("{scheme}://{host}:{port}"),
    }
}

fn has_userinfo(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

fn is_secure(url: &Url) -> bool {
    match url.scheme() {
        "https" | "grpcs" => true,
        "http" | "grpc" => url.host_str().is_some_and(|host| {
            host == "localhost"
                || host
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        }),
        _ => false,
    }
}

fn is_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_graphic())
}

fn jwt_claims(token: &str) -> Option<Claims> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice::<Claims>(&bytes).ok()
}

/// Time left before the JWT's `exp`, read without verifying it: the service
/// verifies the token, and this only decides when to fetch a new one.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn jwt_lifetime(token: &str) -> Option<Duration> {
    let exp = jwt_claims(token)?.exp?;
    if !exp.is_finite() || exp < 0.0 {
        return None;
    }
    let exp = exp.floor() as u64;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(Duration::from_secs(exp.saturating_sub(now)))
}

fn jwt_has_audience(token: &str, expected: &str) -> bool {
    match jwt_claims(token).and_then(|claims| claims.aud) {
        Some(AudienceClaim::One(audience)) => audience == expected,
        Some(AudienceClaim::Many(audiences)) => audiences.iter().any(|aud| aud == expected),
        None => false,
    }
}

async fn send(request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
    request
        .send()
        .await
        .map_err(|error| unavailable("reach identity service", error.without_url().to_string()))
}

async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| unavailable("read identity response", error.without_url().to_string()))?
    {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(protocol(
                "read identity response",
                "the response is too large",
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A refusal names the status and the `OAuth` error code only: the
/// description and the rest of the body are server-written and may echo the
/// token.
fn remote_status(operation: &'static str, status: StatusCode, body: &[u8]) -> Error {
    let kind = match status {
        StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            ErrorKind::Refused
        }
        StatusCode::TOO_MANY_REQUESTS | StatusCode::REQUEST_TIMEOUT => ErrorKind::Unavailable,
        status if status.is_server_error() => ErrorKind::Unavailable,
        _ => ErrorKind::Protocol,
    };
    let code = serde_json::from_slice::<OAuthError>(body)
        .ok()
        .map(|error| error.error)
        .filter(|code| {
            code.len() <= 64 && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        });
    let message = match code {
        Some(code) => format!("HTTP {}: {code}", status.as_u16()),
        None => format!("HTTP {}", status.as_u16()),
    };
    Error::remote(PROVIDER, operation, kind, message)
}

const PROVIDER: &str = "oidc";

fn misconfigured(message: impl Into<String>) -> Error {
    Error::InvalidConfig {
        provider: PROVIDER,
        message: message.into(),
    }
}

fn protocol(operation: &'static str, message: &str) -> Error {
    Error::remote(PROVIDER, operation, ErrorKind::Protocol, message)
}

fn unavailable(operation: &'static str, message: String) -> Error {
    Error::remote(PROVIDER, operation, ErrorKind::Unavailable, message)
}

#[derive(Deserialize)]
struct GitHubTokenResponse {
    value: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct Metadata {
    issuer: String,
    token_endpoint: String,
    #[serde(default)]
    grant_types_supported: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Claims {
    #[serde(default)]
    exp: Option<f64>,
    #[serde(default)]
    aud: Option<AudienceClaim>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AudienceClaim {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct OAuthError {
    error: String,
}

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
