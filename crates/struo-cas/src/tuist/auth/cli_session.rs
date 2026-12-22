//! The session `tuist auth login` keeps, which Struo uses before its own.
//!
//! The Tuist CLI, its apps, and its Bazel and Gradle integrations share one
//! credentials file per server and one refresh lock, so a person signs in
//! once and no two processes spend the same refresh token. Struo reads that
//! file, refreshes it under the same lock when it expires, and writes the
//! rotated tokens back in the same format.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use reqwest::blocking::Client;
use reqwest::header::ACCEPT;
use reqwest::redirect::Policy;
use reqwest::StatusCode;
use serde_json::{Map, Value};

use super::super::{env_token, join_url, redact, status};
use super::classify::auth_error;
use super::oidc;
use super::{
    TuistAuth, OIDC_TOKEN_REFRESH_WINDOW_SECONDS, TUIST_APP_OAUTH_CLIENT_ID,
    TUIST_OAUTH_CLIENT_ID_ENV,
};
use crate::{ErrorKind, Result};

const OPERATION: &str = "use the shared Tuist session";
const LOCK_TIMEOUT: Duration = Duration::from_secs(30);
const LOCK_RETRY: Duration = Duration::from_millis(100);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) type Session = Map<String, Value>;

impl TuistAuth {
    /// The Tuist CLI's access token for this server, refreshed when it has
    /// expired. `None` when there is no usable session to fall back from.
    pub(super) fn cli_session_token(&self) -> Result<Option<String>> {
        let Some(file) = CredentialsFile::locate(&self.config.url) else {
            return Ok(None);
        };
        let Some(session) = file.usable() else {
            return Ok(None);
        };
        if let Some(token) = fresh_access_token(&session) {
            return Ok(Some(token));
        }
        if !renewable(&session) {
            return Ok(None);
        }

        let _lock = acquire(&file.lock)?;
        // Another Tuist client may have refreshed while this one waited.
        let Some(session) = file.usable() else {
            return Ok(None);
        };
        if let Some(token) = fresh_access_token(&session) {
            return Ok(Some(token));
        }
        // A session exchanged from a workload identity has no refresh token;
        // the Tuist CLI renews it by exchanging the identity again.
        if is_workload_session(&session) {
            if !oidc::has_workload_identity() || !self.shares_workload_session() {
                return Ok(None);
            }
            let token = self.exchange_workload_identity()?;
            if file.read().as_ref() == Some(&session) {
                let mut renewed = session;
                renewed.insert(
                    "accessToken".into(),
                    Value::String(token.access_token.clone()),
                );
                if let Err(error) = file.write(renewed) {
                    tracing::warn!(%error, "could not save the renewed Tuist session");
                }
            }
            return Ok(Some(token.access_token));
        }
        let Some(refresh) = refresh_token(&session) else {
            return Ok(None);
        };
        match self.refresh_cli_session(&session, &refresh)? {
            Refreshed::Tokens { access, refresh } => {
                // A client that writes without the lock may have rotated or
                // removed the session meanwhile; never overwrite its change.
                if file.read().as_ref() == Some(&session) {
                    let mut rotated = session;
                    rotated.insert("accessToken".into(), Value::String(access.clone()));
                    rotated.insert("refreshToken".into(), Value::String(refresh));
                    // The old refresh token is spent either way, so this run
                    // keeps the new access token even when saving fails.
                    if let Err(error) = file.write(rotated) {
                        tracing::warn!(%error, "could not save the refreshed Tuist CLI session");
                    }
                }
                Ok(Some(access))
            }
            Refreshed::Rejected => {
                if file.read().as_ref() == Some(&session) {
                    let mut rejected = session;
                    rejected.insert("rejected".into(), Value::Bool(true));
                    file.write(rejected)?;
                }
                Ok(None)
            }
        }
    }

    /// Whether a session exists that can yield a token without signing in:
    /// one that is still valid or can be renewed.
    pub(super) fn has_cli_session(&self) -> bool {
        CredentialsFile::locate(&self.config.url)
            .and_then(|file| file.usable())
            .is_some_and(|session| fresh_access_token(&session).is_some() || renewable(&session))
    }

    /// Where no Tuist client has signed in to this server, sign in with the
    /// environment's workload identity and keep the session in the shared
    /// file, under the lock the Tuist CLI takes for the same sign-in.
    pub(super) fn sign_in_with_workload_identity_if_signed_out(&self) -> Result<Option<String>> {
        if !self.shares_workload_session() {
            return Ok(None);
        }
        let Some(file) = CredentialsFile::locate(&self.config.url) else {
            return Ok(None);
        };
        if file.path.exists() {
            return Ok(None);
        }
        let key = format!("workload-identity-sign-in-{}", self.config.url);
        // A home Struo cannot write to, such as on a sandboxed runner, leaves
        // the exchange to Struo's own store, as before.
        let _lock = match acquire(&file.named_lock(&key)) {
            Ok(lock) => lock,
            Err(error) if error.kind() == ErrorKind::Io => {
                tracing::debug!(%error, "cannot take the Tuist sign-in lock");
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        if file.path.exists() {
            return Ok(None);
        }
        let token = self.exchange_workload_identity()?;
        if let Err(error) = file.write(new_session(&token.access_token)) {
            tracing::warn!(%error, "could not save the Tuist session");
        }
        self.remember_ci_token(&token)?;
        Ok(Some(token.access_token))
    }

    /// Remove this server's session from the shared file, as `tuist auth
    /// logout` does, under every spelling of its host: a session that belongs
    /// to another origin stays, and a file that cannot be read goes. Returns
    /// whether one was removed.
    pub(super) fn remove_cli_session(&self) -> Result<bool> {
        let Some(file) = CredentialsFile::locate(&self.config.url) else {
            return Ok(false);
        };
        let paths = file.spellings();
        if paths.is_empty() {
            return Ok(false);
        }
        let _lock = acquire(&file.lock)?;
        let mut removed = false;
        for path in paths {
            // A session Struo would never send to this server stays; one it
            // cannot read goes.
            let other_origin = fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Session>(&bytes).ok())
                .is_some_and(|session| !file.belongs(&session));
            if other_origin {
                continue;
            }
            match fs::remove_file(&path) {
                Ok(()) => removed = true,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(auth_error(OPERATION, ErrorKind::Io, error.to_string())),
            }
        }
        Ok(removed)
    }

    /// Keep an exchanged session in the shared file when no session is
    /// there yet. Returns whether it did.
    pub(super) fn store_workload_session(&self, access_token: &str) -> bool {
        if !self.shares_workload_session() {
            return false;
        }
        let Some(file) = CredentialsFile::locate(&self.config.url) else {
            return false;
        };
        !file.path.exists() && file.write(new_session(access_token)).is_ok()
    }

    fn refresh_cli_session(&self, session: &Session, refresh: &str) -> Result<Refreshed> {
        let oauth = jwt_claims(refresh)
            .and_then(|claims| {
                claims
                    .get("type")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .as_deref()
            == Some("account");
        let client = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(Policy::none())
            .build()
            .map_err(|source| {
                auth_error(OPERATION, ErrorKind::Misconfigured, source.to_string())
            })?;
        let request = if oauth {
            let client_id = session
                .get("oauthClientID")
                .and_then(Value::as_str)
                .filter(|id| !id.trim().is_empty())
                .map(str::to_owned)
                .or_else(|| env_token(TUIST_OAUTH_CLIENT_ID_ENV))
                .unwrap_or_else(|| TUIST_APP_OAUTH_CLIENT_ID.to_owned());
            client
                .post(join_url(&self.config.url, "oauth2/token")?)
                .form(&[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh),
                    ("client_id", client_id.as_str()),
                ])
        } else {
            client
                .post(join_url(&self.config.url, "api/auth/refresh_token")?)
                .json(&serde_json::json!({ "refresh_token": refresh }))
        };
        let response = request
            .header(ACCEPT, "application/json")
            .send()
            .map_err(|source| {
                auth_error(
                    OPERATION,
                    ErrorKind::Unavailable,
                    redact::transport(&source),
                )
            })?;
        let code = response.status();
        let body: Value = response.json().unwrap_or(Value::Null);
        if !code.is_success() {
            let invalid_grant = body.get("error").and_then(Value::as_str) == Some("invalid_grant");
            let refused = matches!(code, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
                || (code == StatusCode::BAD_REQUEST && (!oauth || invalid_grant));
            if refused {
                return Ok(Refreshed::Rejected);
            }
            return Err(auth_error(
                OPERATION,
                status::http_kind(code),
                redact::http_status(code),
            ));
        }
        let field = |name: &str| {
            body.get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        match (field("access_token"), field("refresh_token")) {
            (Some(access), Some(refresh)) => Ok(Refreshed::Tokens { access, refresh }),
            _ => Err(auth_error(
                OPERATION,
                ErrorKind::Protocol,
                "the refresh response did not include a token pair",
            )),
        }
    }
}

enum Refreshed {
    Tokens { access: String, refresh: String },
    Rejected,
}

/// One server's credentials file and the lock that guards its refresh.
pub(super) struct CredentialsFile {
    path: PathBuf,
    directory: PathBuf,
    host: String,
    canonical: PathBuf,
    pub(super) lock: PathBuf,
    state: PathBuf,
    origin: String,
}

impl CredentialsFile {
    pub(super) fn locate(server_url: &str) -> Option<Self> {
        let url = reqwest::Url::parse(server_url).ok()?;
        let host = normalized_host(url.host_str()?);
        let origin = match url.port_or_known_default() {
            Some(port) => format!("{}://{host}:{port}", url.scheme()),
            None => format!("{}://{host}", url.scheme()),
        };
        let (config, state) = directories(|name| std::env::var(name).ok())?;
        let directory = config.join("credentials");
        let canonical = directory.join(format!("{host}.json"));
        let lock = lock_path(&state, &canonical);
        let path = if canonical.exists() {
            canonical.clone()
        } else {
            aliases(&directory, &host)
                .into_iter()
                .next()
                .unwrap_or_else(|| canonical.clone())
        };
        Some(Self {
            path,
            directory,
            host,
            canonical,
            lock,
            state,
            origin,
        })
    }

    /// Files are named by host alone, so a session only goes to the origin
    /// it records. One that records none, written by an older client, goes
    /// only to the host's default HTTPS port or to a loopback development
    /// server, so neither a cleartext URL nor another port of the same host
    /// receives it.
    fn belongs(&self, session: &Session) -> bool {
        match session.get("origin").and_then(Value::as_str) {
            Some(stored) => stored == self.origin,
            None => {
                (self.origin.starts_with("https://") && self.origin.ends_with(":443"))
                    || ["http://localhost:", "http://127.0.0.1:", "http://[::1]:"]
                        .iter()
                        .any(|prefix| self.origin.starts_with(prefix))
            }
        }
    }

    /// The stored session, unless it is missing, unreadable, or lacks an
    /// access token.
    fn read(&self) -> Option<Session> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
            Err(error) => {
                tracing::debug!(%error, "Tuist CLI credentials are unreadable");
                return None;
            }
        };
        let session: Session = serde_json::from_slice(&bytes)
            .inspect_err(|_| tracing::debug!("Tuist CLI credentials are not valid JSON"))
            .ok()?;
        session
            .get("accessToken")
            .and_then(Value::as_str)
            .is_some_and(|token| !token.trim().is_empty())
            .then_some(session)
    }

    /// The stored session, unless it belongs to another origin, the server
    /// has rejected it, or its access token is not a token with an expiry.
    fn usable(&self) -> Option<Session> {
        self.read().filter(|session| {
            self.belongs(session)
                && session.get("rejected").and_then(Value::as_bool) != Some(true)
                && session
                    .get("accessToken")
                    .and_then(Value::as_str)
                    .and_then(expires_at)
                    .is_some()
        })
    }

    /// Save the session where every Tuist client looks first, recording the
    /// origin it belongs to, as the Tuist CLI does.
    pub(super) fn write(&self, mut session: Session) -> Result<()> {
        session.insert("origin".into(), Value::String(self.origin.clone()));
        let bytes = serde_json::to_vec(&session)
            .map_err(|source| auth_error(OPERATION, ErrorKind::Other, source.to_string()))?;
        write_private(&self.canonical, &bytes)
            .map_err(|source| auth_error(OPERATION, ErrorKind::Io, source.to_string()))
    }

    /// Every existing file that holds this host's session, canonical first.
    fn spellings(&self) -> Vec<PathBuf> {
        let mut paths = aliases(&self.directory, &self.host);
        paths.retain(|path| path != &self.canonical);
        if self.canonical.exists() {
            paths.insert(0, self.canonical.clone());
        }
        paths
    }

    /// The lock the Tuist CLI's value store takes for `key`.
    fn named_lock(&self, key: &str) -> PathBuf {
        self.state
            .join("cached_value_store")
            .join(format!("{}.lock", key.replace(['/', ':', ' '], "_")))
    }
}

/// Take a Tuist client lock: an exclusive `flock` polled every 100
/// milliseconds for up to 30 seconds, as the Tuist CLI's value store does.
pub(super) fn acquire(path: &Path) -> Result<File> {
    let io_error = |source: io::Error| auth_error(OPERATION, ErrorKind::Io, source.to_string());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io_error)?;
    let deadline = Instant::now() + LOCK_TIMEOUT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(LOCK_RETRY);
            }
            Err(TryLockError::WouldBlock) => {
                return Err(auth_error(
                    OPERATION,
                    ErrorKind::Unavailable,
                    "another Tuist client still holds the session lock",
                ))
            }
            Err(TryLockError::Error(source)) => return Err(io_error(source)),
        }
    }
}

/// The Tuist config and state directories, resolved as the Tuist CLI does:
/// `TUIST_`-prefixed XDG variables first, then XDG, then the home directory.
/// On Linux the CLI keeps credentials under `~/.config` regardless of XDG.
fn directories(env: impl Fn(&str) -> Option<String>) -> Option<(PathBuf, PathBuf)> {
    let absolute = |name: &str| {
        env(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .map(|path| path.components().collect::<PathBuf>())
    };
    let xdg = |name: &str| absolute(&format!("TUIST_{name}")).or_else(|| absolute(name));
    let home = absolute("HOME");
    let under_home = |relative: &str| home.as_ref().map(|home| home.join(relative));
    let (config, state) = if cfg!(windows) {
        let local = || absolute("LOCALAPPDATA").or_else(|| under_home("AppData/Local"));
        (
            xdg("XDG_CONFIG_HOME").or_else(local)?,
            xdg("XDG_STATE_HOME").or_else(local)?,
        )
    } else {
        let config = if cfg!(target_os = "macos") {
            xdg("XDG_CONFIG_HOME").or_else(|| under_home(".config"))?
        } else {
            under_home(".config")?
        };
        (
            config,
            xdg("XDG_STATE_HOME").or_else(|| under_home(".local/state"))?,
        )
    };
    Some((config.join("tuist"), state.join("tuist")))
}

fn normalized_host(host: &str) -> String {
    host.to_lowercase().trim_end_matches('.').to_owned()
}

/// The credentials files saved under any casing or dot-terminated spelling
/// of the same host, sorted.
fn aliases(directory: &Path, host: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut aliases: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| normalized_host(stem) == host)
        })
        .collect();
    aliases.sort();
    aliases
}

/// The lock every Tuist client takes before spending a refresh token: an
/// FNV-1a hash of the canonical credentials path.
fn lock_path(state: &Path, credentials: &Path) -> PathBuf {
    let hash = credentials
        .to_string_lossy()
        .bytes()
        .fold(14_695_981_039_346_656_037_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211)
        });
    state
        .join("cached_value_store")
        .join(format!("credential-refresh-{hash:x}.lock"))
}

fn fresh_access_token(session: &Session) -> Option<String> {
    let token = session.get("accessToken")?.as_str()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    #[allow(clippy::cast_precision_loss)]
    let window = OIDC_TOKEN_REFRESH_WINDOW_SECONDS as f64;
    (expires_at(token)? > now + window).then(|| token.to_owned())
}

pub(super) fn expires_at(token: &str) -> Option<f64> {
    jwt_claims(token)?.get("exp")?.as_f64()
}

fn new_session(access_token: &str) -> Session {
    let mut session = Session::new();
    session.insert("accessToken".into(), Value::String(access_token.to_owned()));
    session
}

fn token_type(token: &str) -> Option<String> {
    jwt_claims(token)?.get("type")?.as_str().map(str::to_owned)
}

/// An account session without an account refresh token, such as one
/// exchanged from a workload identity, as the Tuist CLI classifies it.
fn is_workload_session(session: &Session) -> bool {
    let access = session.get("accessToken").and_then(Value::as_str);
    access.and_then(token_type).as_deref() == Some("account")
        && refresh_token(session)
            .and_then(|refresh| token_type(&refresh))
            .as_deref()
            != Some("account")
}

/// Whether an expired session can get a new access token without the person.
fn renewable(session: &Session) -> bool {
    if is_workload_session(session) {
        oidc::has_workload_identity()
    } else {
        refresh_token(session).is_some()
    }
}

fn refresh_token(session: &Session) -> Option<String> {
    session
        .get("refreshToken")?
        .as_str()
        .filter(|token| !token.trim().is_empty())
        .map(str::to_owned)
}

fn jwt_claims(token: &str) -> Option<Map<String, Value>> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Replace `path` atomically with a file only its owner can read.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::Builder::new()
        .prefix(".credentials-")
        .tempfile_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use base64::Engine as _;
    use schlussel::{SessionStorage, Token};
    use tempfile::TempDir;

    use super::super::tests::{dynamic_config, with_ci_env, OneShotHttpServer};
    use super::super::TuistAuth;

    fn jwt(claims: &serde_json::Value) -> String {
        let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        format!(
            "{}.{}.signature",
            engine.encode(br#"{"alg":"none"}"#),
            engine.encode(claims.to_string())
        )
    }

    fn token_expiring_in(seconds: i64, kind: &str) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let exp = i64::try_from(now).unwrap() + seconds;
        jwt(&serde_json::json!({ "exp": exp, "type": kind }))
    }

    fn credentials_file(home: &Path, server_url: &str) -> PathBuf {
        let host = reqwest::Url::parse(server_url)
            .unwrap()
            .host_str()
            .unwrap()
            .to_string();
        home.join(".config/tuist/credentials")
            .join(format!("{host}.json"))
    }

    fn write_session(home: &Path, server_url: &str, session: &serde_json::Value) -> PathBuf {
        let path = credentials_file(home, server_url);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, session.to_string()).unwrap();
        path
    }

    fn read_session(path: &Path) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// A home whose Tuist directories are where every platform looks:
    /// Linux always reads `~/.config`, and macOS and Windows honor XDG.
    fn home_env(home: &Path) -> Vec<(&'static str, String)> {
        vec![
            ("HOME", home.display().to_string()),
            (
                "XDG_CONFIG_HOME",
                home.join(".config").display().to_string(),
            ),
            (
                "XDG_STATE_HOME",
                home.join(".local/state").display().to_string(),
            ),
        ]
    }

    #[test]
    fn uses_the_tuist_cli_session_before_struos_own() {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let url = "https://tuist.dev".to_string();
        let access = token_expiring_in(3600, "user");
        write_session(
            home.path(),
            &url,
            &serde_json::json!({ "accessToken": access, "refreshToken": "r" }),
        );
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(url));
        let storage = auth.storage().unwrap();
        storage
            .save(
                &auth.storage_key(),
                &Token::new("struo-session", "Bearer").with_expiration(Some(3600)),
            )
            .unwrap();

        let token = with_ci_env(&home_env(home.path()), || auth.token().unwrap());

        assert_eq!(token, access);
        assert!(with_ci_env(&home_env(home.path()), || auth.has_stored_session()));
    }

    #[test]
    fn a_rejected_tuist_cli_session_is_skipped() {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let url = "https://tuist.dev".to_string();
        write_session(
            home.path(),
            &url,
            &serde_json::json!({
                "accessToken": token_expiring_in(3600, "user"),
                "rejected": true
            }),
        );
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(url));

        let error = with_ci_env(&home_env(home.path()), || auth.token().unwrap_err());

        assert!(error.to_string().contains("struo auth login"), "{error}");
    }

    #[test]
    fn refreshes_an_expired_cli_session_and_keeps_its_other_fields() {
        let fresh = token_expiring_in(3600, "user");
        let body: &'static str = Box::leak(
            serde_json::json!({ "access_token": fresh, "refresh_token": "refresh-2" })
                .to_string()
                .into_boxed_str(),
        );
        let server = OneShotHttpServer::new(200, body);
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let path = write_session(
            home.path(),
            &server.base_url(),
            &serde_json::json!({
                "accessToken": token_expiring_in(-10, "user"),
                "refreshToken": token_expiring_in(86_400, "user"),
                "account": "kept"
            }),
        );
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));

        let token = with_ci_env(&home_env(home.path()), || auth.token().unwrap());
        assert_eq!(token, fresh);
        let request = server.request();

        assert!(
            request.starts_with("POST /api/auth/refresh_token "),
            "{request}"
        );
        assert!(request.contains("\"refresh_token\":"), "{request}");
        let stored = read_session(&path);
        assert_eq!(stored["accessToken"], fresh.as_str());
        assert_eq!(stored["refreshToken"], "refresh-2");
        assert_eq!(stored["account"], "kept");
        assert!(home
            .path()
            .join(".local/state/tuist/cached_value_store")
            .read_dir()
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("credential-refresh-")));
    }

    #[test]
    fn refreshes_an_oauth_cli_session_with_its_own_client() {
        let fresh = token_expiring_in(3600, "account");
        let body: &'static str = Box::leak(
            serde_json::json!({ "access_token": fresh, "refresh_token": "refresh-2" })
                .to_string()
                .into_boxed_str(),
        );
        let server = OneShotHttpServer::new(200, body);
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let path = write_session(
            home.path(),
            &server.base_url(),
            &serde_json::json!({
                "accessToken": token_expiring_in(-10, "account"),
                "refreshToken": token_expiring_in(86_400, "account"),
                "oauthClientID": "cli-client"
            }),
        );
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));

        let token = with_ci_env(&home_env(home.path()), || auth.token().unwrap());
        assert_eq!(token, fresh);
        let request = server.request();

        assert!(request.starts_with("POST /oauth2/token "), "{request}");
        assert!(request.contains("grant_type=refresh_token"), "{request}");
        assert!(request.contains("client_id=cli-client"), "{request}");
        assert_eq!(read_session(&path)["oauthClientID"], "cli-client");
    }

    #[test]
    fn a_refused_refresh_marks_the_cli_session_rejected_and_falls_back() {
        let server = OneShotHttpServer::new(401, r#"{"error":"invalid_grant"}"#);
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let path = write_session(
            home.path(),
            &server.base_url(),
            &serde_json::json!({
                "accessToken": token_expiring_in(-10, "user"),
                "refreshToken": token_expiring_in(86_400, "user")
            }),
        );
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));

        let error = with_ci_env(&home_env(home.path()), || auth.token().unwrap_err());

        assert_eq!(read_session(&path)["rejected"], true);
        assert!(error.to_string().contains("struo auth login"), "{error}");
        assert!(server
            .request()
            .starts_with("POST /api/auth/refresh_token "));
    }

    #[test]
    fn a_session_never_goes_to_another_scheme_or_port_of_its_host() {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let access = token_expiring_in(3600, "user");
        write_session(
            home.path(),
            "https://tuist.dev",
            &serde_json::json!({ "accessToken": access }),
        );
        let cleartext = TuistAuth::new(
            credentials.path(),
            &dynamic_config("http://tuist.dev".to_string()),
        );
        let error = with_ci_env(&home_env(home.path()), || cleartext.token().unwrap_err());
        assert!(error.to_string().contains("struo auth login"), "{error}");
        // Without a recorded origin, another HTTPS port of the host is
        // another server.
        let other_https_port = TuistAuth::new(
            credentials.path(),
            &dynamic_config("https://tuist.dev:8443".to_string()),
        );
        let error = with_ci_env(&home_env(home.path()), || {
            other_https_port.token().unwrap_err()
        });
        assert!(error.to_string().contains("struo auth login"), "{error}");

        write_session(
            home.path(),
            "https://tuist.dev",
            &serde_json::json!({ "accessToken": access, "origin": "https://tuist.dev:8443" }),
        );
        let other_port = TuistAuth::new(
            credentials.path(),
            &dynamic_config("https://tuist.dev".to_string()),
        );
        let error = with_ci_env(&home_env(home.path()), || other_port.token().unwrap_err());
        assert!(error.to_string().contains("struo auth login"), "{error}");

        write_session(
            home.path(),
            "https://tuist.dev",
            &serde_json::json!({ "accessToken": access, "origin": "https://tuist.dev:443" }),
        );
        let token = with_ci_env(&home_env(home.path()), || other_port.token().unwrap());
        assert_eq!(token, access);
    }

    #[test]
    fn logout_removes_every_spelling_of_the_servers_file_but_other_origins() {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let access = token_expiring_in(3600, "user");
        let directory = home.path().join(".config/tuist/credentials");
        std::fs::create_dir_all(&directory).unwrap();
        let session = |origin: Option<&str>| {
            let mut session = serde_json::json!({ "accessToken": access });
            if let Some(origin) = origin {
                session["origin"] = origin.into();
            }
            session.to_string()
        };
        let canonical = directory.join("tuist.dev.json");
        let uppercase = directory.join("TUIST.dev.json");
        let dotted = directory.join("tuist.dev..json");
        let other = directory.join("Tuist.Dev.json");
        std::fs::write(&canonical, session(Some("https://tuist.dev:443"))).unwrap();
        // Windows and macOS file names ignore case, so only one casing exists.
        let case_sensitive = !uppercase.exists();
        if case_sensitive {
            std::fs::write(&uppercase, session(None)).unwrap();
            std::fs::write(&other, session(Some("https://tuist.dev:8443"))).unwrap();
        }
        std::fs::write(&dotted, "not json").unwrap();
        let auth = TuistAuth::new(
            credentials.path(),
            &dynamic_config("https://tuist.dev".to_string()),
        );

        let removed = with_ci_env(&home_env(home.path()), || auth.logout().unwrap());

        assert!(removed);
        assert!(!canonical.exists());
        assert!(!dotted.exists());
        if case_sensitive {
            assert!(!uppercase.exists());
            assert!(other.exists());
        }
        let error = with_ci_env(&home_env(home.path()), || auth.token().unwrap_err());
        assert!(error.to_string().contains("struo auth login"), "{error}");
    }

    #[test]
    fn a_failed_refresh_falls_back_to_struos_session_without_rejecting() {
        let server = OneShotHttpServer::new(503, r#"{"error":"unavailable"}"#);
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let path = write_session(
            home.path(),
            &server.base_url(),
            &serde_json::json!({
                "accessToken": token_expiring_in(-10, "user"),
                "refreshToken": token_expiring_in(86_400, "user")
            }),
        );
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));
        auth.storage()
            .unwrap()
            .save(
                &auth.storage_key(),
                &Token::new("struo-session", "Bearer").with_expiration(Some(3600)),
            )
            .unwrap();

        let token = with_ci_env(&home_env(home.path()), || auth.token().unwrap());

        assert_eq!(token, "struo-session");
        assert!(read_session(&path).get("rejected").is_none());
        assert!(server
            .request()
            .starts_with("POST /api/auth/refresh_token "));
    }

    #[test]
    fn a_session_whose_refresh_is_rejected_leaves_the_build_on_the_local_cache() {
        let server = OneShotHttpServer::new(401, r#"{"error":"invalid_grant"}"#);
        let home = TempDir::new().unwrap();
        let root = TempDir::new().unwrap();
        write_session(
            home.path(),
            &server.base_url(),
            &serde_json::json!({
                "accessToken": token_expiring_in(-10, "user"),
                "refreshToken": token_expiring_in(86_400, "user")
            }),
        );
        let mut config = dynamic_config(server.base_url());
        config.account = Some("tuist".into());
        let cache = crate::tuist::TuistCache::new(
            crate::Cas::open(root.path().join("cas")),
            root.path().join("auth"),
            config,
        )
        .unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();

        let result = with_ci_env(&home_env(home.path()), || {
            runtime.block_on(cache.get_action_result(&crate::Digest::of_bytes(b"action")))
        });

        assert!(matches!(result, Ok(None)), "{result:?}");
        assert!(server
            .request()
            .starts_with("POST /api/auth/refresh_token "));
    }

    #[test]
    fn an_expired_struo_session_without_a_refresh_token_is_not_a_session() {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(
            credentials.path(),
            &dynamic_config("https://tuist.dev".into()),
        );
        let mut expired = Token::new("struo-session", "Bearer");
        expired.expires_at = Some(1);
        auth.storage()
            .unwrap()
            .save(&auth.storage_key(), &expired)
            .unwrap();

        assert!(!with_ci_env(&home_env(home.path()), || auth.has_stored_session()));
    }

    #[test]
    fn logout_keeps_a_session_without_an_origin_that_a_cleartext_server_never_gets() {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let path = write_session(
            home.path(),
            "https://tuist.dev",
            &serde_json::json!({ "accessToken": token_expiring_in(3600, "user") }),
        );
        let auth = TuistAuth::new(
            credentials.path(),
            &dynamic_config("http://tuist.dev:8080".into()),
        );

        with_ci_env(&home_env(home.path()), || auth.logout().unwrap());

        assert!(path.exists());
    }

    #[test]
    fn an_expired_session_without_a_refresh_token_is_not_a_session() {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let url = "https://tuist.dev".to_string();
        write_session(
            home.path(),
            &url,
            &serde_json::json!({ "accessToken": token_expiring_in(-10, "account") }),
        );
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(url));

        assert!(!with_ci_env(&home_env(home.path()), || auth.has_stored_session()));
    }

    fn exchange_body(access: &str) -> &'static str {
        Box::leak(
            serde_json::json!({ "access_token": access, "expires_in": 3600 })
                .to_string()
                .into_boxed_str(),
        )
    }

    #[test]
    fn a_workload_identity_signs_in_to_the_shared_session_when_signed_out() {
        let access = token_expiring_in(3600, "account");
        let server = OneShotHttpServer::new(200, exchange_body(&access));
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));
        let mut env = home_env(home.path());
        env.push(("TUIST_OIDC_TOKEN", " identity-token \n".to_string()));
        env.push(("TUIST_OIDC_ACCOUNT", "team".to_string()));

        let token = with_ci_env(&env, || auth.token().unwrap());
        assert_eq!(token, access);
        let origin = server.base_url();
        let request = server.request();

        assert!(
            request.starts_with("POST /api/auth/oidc/token "),
            "{request}"
        );
        assert!(request.contains(r#""token":"identity-token""#), "{request}");
        assert!(request.contains(r#""account_handle":"team""#), "{request}");
        let stored = read_session(&credentials_file(home.path(), &origin));
        assert_eq!(stored["accessToken"], access.as_str());
        assert_eq!(stored["origin"], origin.as_str());
        // The Tuist CLI's value store replaces `/`, `:` and spaces in its key.
        let port = origin.rsplit(':').next().unwrap();
        assert!(home
            .path()
            .join(".local/state/tuist/cached_value_store")
            .join(format!(
                "workload-identity-sign-in-http___127.0.0.1_{port}.lock"
            ))
            .exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_home_still_signs_in_with_the_workload_identity() {
        use std::os::unix::fs::PermissionsExt;

        let access = token_expiring_in(3600, "account");
        let server = OneShotHttpServer::new(200, exchange_body(&access));
        let home = TempDir::new().unwrap();
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));
        let mut env = home_env(home.path());
        env.push(("TUIST_OIDC_TOKEN", "identity-token".to_string()));

        let result = with_ci_env(&env, || auth.token());
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(result.unwrap(), access);
        assert!(server.request().starts_with("POST /api/auth/oidc/token "));
    }

    #[cfg(unix)]
    #[test]
    fn an_amp_session_for_the_manifest_account_stays_out_of_the_shared_file() {
        use std::os::unix::fs::PermissionsExt;

        let access = token_expiring_in(3600, "account");
        let server = OneShotHttpServer::new(200, exchange_body(&access));
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));
        let bin = TempDir::new().unwrap();
        let amp = bin.path().join("amp");
        std::fs::write(&amp, "#!/bin/sh\necho amp-identity-token\n").unwrap();
        std::fs::set_permissions(&amp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut env = home_env(home.path());
        env.push(("AMP_ORB", "1".to_string()));

        let token = with_ci_env(&env, || {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut paths = vec![bin.path().to_path_buf()];
            paths.extend(std::env::split_paths(&path));
            std::env::set_var("PATH", std::env::join_paths(paths).unwrap());
            let token = auth.token();
            std::env::set_var("PATH", path);
            token.unwrap()
        });

        assert_eq!(token, access);
        assert!(server.request().contains(r#""account_handle":"acme""#));
        assert!(!credentials_file(home.path(), &auth.config.url).exists());
        assert!(auth
            .storage()
            .unwrap()
            .load(&auth.storage_key())
            .unwrap()
            .is_some());
    }

    #[test]
    fn a_workload_identity_never_replaces_a_signed_in_session() {
        let server = OneShotHttpServer::new(200, exchange_body("exchanged"));
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let human = token_expiring_in(3600, "user");
        write_session(
            home.path(),
            &server.base_url(),
            &serde_json::json!({ "accessToken": human, "refreshToken": "r" }),
        );
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));
        let mut env = home_env(home.path());
        env.push(("TUIST_OIDC_TOKEN", "identity-token".to_string()));

        let token = with_ci_env(&env, || auth.token().unwrap());

        assert_eq!(token, human);
    }

    #[test]
    fn an_expired_workload_session_renews_with_the_workload_identity() {
        let fresh = token_expiring_in(3600, "account");
        let server = OneShotHttpServer::new(200, exchange_body(&fresh));
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let path = write_session(
            home.path(),
            &server.base_url(),
            &serde_json::json!({ "accessToken": token_expiring_in(-10, "account") }),
        );
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));
        let mut env = home_env(home.path());
        env.push(("TUIST_OIDC_TOKEN", "identity-token".to_string()));

        let token = with_ci_env(&env, || auth.token().unwrap());
        assert_eq!(token, fresh);

        assert!(server.request().starts_with("POST /api/auth/oidc/token "));
        assert_eq!(read_session(&path)["accessToken"], fresh.as_str());
    }

    #[test]
    fn a_ci_machine_without_a_workload_identity_does_not_try_one() {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(
            credentials.path(),
            &dynamic_config("https://tuist.dev".to_string()),
        );
        let mut env = home_env(home.path());
        env.push(("CI", "true".to_string()));
        env.push(("GITHUB_RUN_ID", "1".to_string()));

        let error = with_ci_env(&env, || auth.token().unwrap_err());

        assert!(error.to_string().contains("struo auth login"), "{error}");
    }

    #[test]
    fn deprecated_tuist_token_variables_still_authenticate() {
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(
            credentials.path(),
            &dynamic_config("https://tuist.dev".to_string()),
        );
        for name in ["TUIST_CONFIG_TOKEN", "TUIST_CONFIG_CLOUD_TOKEN"] {
            let token = with_ci_env(&[(name, "project-token".to_string())], || {
                auth.token().unwrap()
            });
            assert_eq!(token, "project-token", "{name}");
        }
        let token = with_ci_env(
            &[
                ("TUIST_TOKEN", "current".to_string()),
                ("TUIST_CONFIG_TOKEN", "deprecated".to_string()),
            ],
            || auth.token().unwrap(),
        );
        assert_eq!(token, "current");
    }

    #[test]
    fn the_refresh_lock_is_the_one_tuist_clients_share() {
        assert_eq!(
            super::lock_path(
                Path::new("/Users/ana/.local/state/tuist"),
                Path::new("/Users/ana/.config/tuist/credentials/tuist.dev.json"),
            ),
            PathBuf::from(
                "/Users/ana/.local/state/tuist/cached_value_store/credential-refresh-990d81e8c70e3d4c.lock"
            )
        );
    }
}
