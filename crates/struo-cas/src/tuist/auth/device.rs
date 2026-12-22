//! `struo auth login` through Tuist's device sign-in, the one `tuist auth
//! login` uses. The person checks a short code in the browser, and the
//! session it yields goes to the credentials file every Tuist client shares,
//! so one sign-in serves Struo and the Tuist CLI with the person's full
//! project permissions.

use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::blocking::{Client, Response};
use reqwest::header::ACCEPT;
use reqwest::redirect::Policy;
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use serde_json::Value;

use super::super::{join_url, redact, status};
use super::classify::auth_error;
use super::cli_session::{acquire, expires_at, CredentialsFile, Session};
use super::{TuistAuth, TuistAuthPrompt, PROVIDER_NAME};
use crate::{Error, ErrorKind, Result};

const OPERATION: &str = "sign in with a device code";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_EXPIRY_SECONDS: u64 = 300;
/// Longest user code shown; Tuist's are eight characters and a dash.
const MAX_USER_CODE_LENGTH: usize = 32;
/// Consecutive failed polls after which the server counts as unreachable.
const MAX_TRANSPORT_FAILURES: u32 = 5;

#[derive(Deserialize)]
struct DeviceAuthorization {
    device_code: String,
    user_code: String,
    verification_uri: String,
    verification_uri_complete: Option<String>,
    expires_in: Option<u64>,
    interval: Option<u64>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
}

impl TuistAuth {
    /// Sign in with a device code. `Ok(false)` when the server predates the
    /// device sign-in, so the caller can fall back to OAuth.
    pub(super) fn login_with_device_code(
        &self,
        open_browser_after_prompt: bool,
        handler: &mut dyn FnMut(TuistAuthPrompt),
    ) -> Result<bool> {
        // Know where the session goes before the person approves it.
        let file =
            CredentialsFile::locate(&self.config.url).ok_or_else(|| Error::InvalidConfig {
                provider: PROVIDER_NAME,
                message: "the Tuist credentials folder could not be found; set HOME".into(),
            })?;
        let client = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(Policy::none())
            .build()
            .map_err(|source| {
                auth_error(OPERATION, ErrorKind::Misconfigured, source.to_string())
            })?;
        let response = send(
            client
                .post(join_url(&self.config.url, "api/auth/device_codes")?)
                .json(&serde_json::json!({})),
        )?;
        let code = response.status();
        if matches!(code, StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED) {
            return Ok(false);
        }
        if !code.is_success() {
            return Err(auth_error(
                OPERATION,
                status::http_kind(code),
                redact::http_status(code),
            ));
        }
        let device: DeviceAuthorization = response.json().map_err(|_| malformed())?;
        // The code is shown in the terminal, so it must not carry anything a
        // terminal would act on.
        if device.user_code.is_empty()
            || device.user_code.len() > MAX_USER_CODE_LENGTH
            || !device
                .user_code
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
        {
            return Err(malformed());
        }

        // Both addresses come from the server, so only a page on its own
        // origin opens.
        let complete = device
            .verification_uri_complete
            .as_deref()
            .filter(|address| same_origin(address, &self.config.url));
        // Shown and opened as parsed, so characters the server sent are
        // percent-encoded rather than passed to the terminal or browser.
        let page = match complete {
            Some(address) => Url::parse(address).map_err(|_| malformed())?.to_string(),
            None if same_origin(&device.verification_uri, &self.config.url) => {
                Url::parse(&device.verification_uri)
                    .map_err(|_| malformed())?
                    .to_string()
            }
            None => join_url(&self.config.url, "auth/device")?.to_string(),
        };
        handler(TuistAuthPrompt {
            authorize_url: page.clone(),
            redirect_uri: None,
            user_code: Some(device.user_code.clone()),
            code_prefilled: complete.is_some(),
            opens_browser: open_browser_after_prompt,
        });
        if open_browser_after_prompt {
            if let Err(error) = schlussel::callback::open_browser(&page) {
                tracing::debug!(%error, "could not open a browser for the device sign-in");
            }
        }

        let tokens = self.poll(&client, &device)?;
        let access = tokens.access_token.trim();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |now| now.as_secs_f64());
        if access.is_empty() || expires_at(access).is_none_or(|expiry| expiry <= now) {
            return Err(malformed());
        }

        let mut session = Session::new();
        session.insert("accessToken".into(), Value::String(access.to_owned()));
        if let Some(refresh) = tokens
            .refresh_token
            .filter(|token| !token.trim().is_empty())
        {
            session.insert("refreshToken".into(), Value::String(refresh));
        }
        // An explicit sign-in replaces a rejected or unreadable session.
        let _lock = acquire(&file.lock)?;
        file.write(session)?;
        Ok(true)
    }

    /// Poll until the person approves, the code expires, or the server stays
    /// unreachable. No request outlives the code.
    fn poll(&self, client: &Client, device: &DeviceAuthorization) -> Result<Tokens> {
        let interval = Duration::from_secs(device.interval.unwrap_or(1).max(1));
        let now = Instant::now();
        let deadline = device
            .expires_in
            .and_then(|seconds| now.checked_add(Duration::from_secs(seconds)))
            .unwrap_or_else(|| now + Duration::from_secs(DEFAULT_EXPIRY_SECONDS));
        let mut url = join_url(&self.config.url, "api/auth/device_code/")?;
        url.path_segments_mut()
            .map_err(|()| malformed())?
            .pop_if_empty()
            .push(&device.device_code);
        let mut failures = 0;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match client
                .get(url.clone())
                .header(ACCEPT, "application/json")
                .timeout(remaining.min(REQUEST_TIMEOUT))
                .send()
            {
                Ok(response) if response.status() == StatusCode::OK => {
                    return response.json().map_err(|_| malformed());
                }
                Ok(response) if response.status() == StatusCode::ACCEPTED => failures = 0,
                // The server may falter while the person signs in; keep
                // waiting, as Tuist's other clients do.
                Ok(response) if retryable(response.status()) => failures = 0,
                Ok(response) if response.status() == StatusCode::BAD_REQUEST => {
                    return Err(auth_error(
                        OPERATION,
                        ErrorKind::Refused,
                        "the sign-in code expired or was already used; run `struo auth login` again",
                    ))
                }
                Ok(response) => {
                    let code = response.status();
                    return Err(auth_error(
                        OPERATION,
                        status::http_kind(code),
                        redact::http_status(code),
                    ));
                }
                Err(error) => {
                    failures += 1;
                    if failures >= MAX_TRANSPORT_FAILURES {
                        return Err(auth_error(
                            OPERATION,
                            ErrorKind::Unavailable,
                            redact::transport(&error),
                        ));
                    }
                    tracing::debug!(error = %redact::transport(&error), "device sign-in poll failed");
                }
            }
            if let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
                thread::sleep(interval.min(remaining));
            }
        }
        Err(auth_error(
            OPERATION,
            ErrorKind::Refused,
            "the sign-in was not approved in time; run `struo auth login` again",
        ))
    }
}

fn send(request: reqwest::blocking::RequestBuilder) -> Result<Response> {
    request
        .header(ACCEPT, "application/json")
        .send()
        .map_err(|source| {
            auth_error(
                OPERATION,
                ErrorKind::Unavailable,
                redact::transport(&source),
            )
        })
}

fn retryable(code: StatusCode) -> bool {
    code == StatusCode::REQUEST_TIMEOUT
        || code == StatusCode::TOO_MANY_REQUESTS
        || code.is_server_error()
}

fn malformed() -> Error {
    auth_error(
        OPERATION,
        ErrorKind::Protocol,
        "the device sign-in response was malformed",
    )
}

/// Whether `address` opens a page on `server`'s origin. Browsers read `\`
/// as `/` and skip some whitespace, so an address with either, or with user
/// information, could open a host other than the one parsed.
fn same_origin(address: &str, server: &str) -> bool {
    if address
        .chars()
        .any(|character| character == '\\' || character <= ' ' || character == '\u{7f}')
    {
        return false;
    }
    let (Ok(address), Ok(server)) = (Url::parse(address), Url::parse(server)) else {
        return false;
    };
    address.username().is_empty()
        && address.password().is_none()
        && address.scheme() == server.scheme()
        && address.host_str().map(str::to_lowercase) == server.host_str().map(str::to_lowercase)
        && address.port_or_known_default() == server.port_or_known_default()
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use base64::Engine as _;
    use tempfile::TempDir;

    use super::super::tests::{dynamic_config, with_ci_env, MultiShotHttpServer};
    use super::super::{TuistAuth, TuistAuthPrompt};

    fn token_expiring_in(seconds: u64) -> String {
        let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let claims = serde_json::json!({ "exp": now + seconds, "type": "user" });
        format!(
            "{}.{}.signature",
            engine.encode(br#"{"alg":"none"}"#),
            engine.encode(claims.to_string())
        )
    }

    fn leak(value: &serde_json::Value) -> &'static str {
        Box::leak(value.to_string().into_boxed_str())
    }

    fn shared_file(home: &Path, server_url: &str) -> PathBuf {
        let host = reqwest::Url::parse(server_url)
            .unwrap()
            .host_str()
            .unwrap()
            .to_string();
        home.join(".config/tuist/credentials")
            .join(format!("{host}.json"))
    }

    fn read_json(path: &Path) -> serde_json::Value {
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

    /// A server whose sign-in page lives at `page` on `page_origin` and that
    /// approves the device after one pending poll.
    fn approving_server(
        page_origin: Option<&str>,
        access: &str,
        page: &str,
    ) -> (MultiShotHttpServer, String) {
        let placeholder = "__ORIGIN__";
        let complete = format!("{}{page}", page_origin.unwrap_or(placeholder));
        let server = MultiShotHttpServer::new_with(|origin| {
            vec![
                (
                    200,
                    leak(&serde_json::json!({
                        "device_code": "secret-device-code",
                        "user_code": "ABCD-EFGH",
                        "verification_uri": format!("{origin}/auth/device"),
                        "verification_uri_complete": complete.replace(placeholder, origin),
                        "expires_in": 600,
                        "interval": 1
                    })),
                ),
                (202, "{}"),
                (
                    200,
                    leak(&serde_json::json!({
                        "access_token": access,
                        "refresh_token": "refresh-1"
                    })),
                ),
            ]
        });
        let origin = server.base_url();
        (server, origin)
    }

    #[test]
    fn device_login_shows_the_code_and_saves_the_shared_session() {
        let access = token_expiring_in(3600);
        let (server, origin) = approving_server(None, &access, "/auth/device?code=ABCD-EFGH");
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(origin.clone()));
        let mut prompts = Vec::new();

        with_ci_env(&home_env(home.path()), || {
            let mut handler = |prompt: TuistAuthPrompt| prompts.push(prompt);
            auth.login_with_handler(false, &mut handler).unwrap();
        });
        let requests = server.requests();

        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].user_code.as_deref(), Some("ABCD-EFGH"));
        assert!(prompts[0].code_prefilled);
        assert_eq!(
            prompts[0].authorize_url,
            format!("{origin}/auth/device?code=ABCD-EFGH")
        );
        assert!(
            requests[0].starts_with("POST /api/auth/device_codes "),
            "{}",
            requests[0]
        );
        assert!(
            requests[1].starts_with("GET /api/auth/device_code/secret-device-code "),
            "{}",
            requests[1]
        );
        let stored = read_json(&shared_file(home.path(), &origin));
        assert_eq!(stored["accessToken"], access.as_str());
        assert_eq!(stored["refreshToken"], "refresh-1");
        assert_eq!(stored["origin"], origin.as_str());
        let token = with_ci_env(&home_env(home.path()), || auth.token().unwrap());
        assert_eq!(token, access);
    }

    #[test]
    fn a_sign_in_page_on_another_origin_is_never_opened() {
        let access = token_expiring_in(3600);
        let (server, origin) = approving_server(
            Some("https://evil.example"),
            &access,
            "/auth/device?code=ABCD-EFGH",
        );
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(origin.clone()));
        let mut prompts = Vec::new();

        with_ci_env(&home_env(home.path()), || {
            let mut handler = |prompt: TuistAuthPrompt| prompts.push(prompt);
            auth.login_with_handler(false, &mut handler).unwrap();
        });
        let _ = server.requests();

        assert_eq!(prompts[0].authorize_url, format!("{origin}/auth/device"));
        assert!(!prompts[0].code_prefilled);
    }

    #[test]
    fn an_expired_code_fails_without_saving_anything() {
        let server = MultiShotHttpServer::new_with(|origin| {
            vec![
                (
                    200,
                    leak(&serde_json::json!({
                        "device_code": "d",
                        "user_code": "ABCD-EFGH",
                        "verification_uri": format!("{origin}/auth/device"),
                        "expires_in": 600,
                        "interval": 1
                    })),
                ),
                (400, r#"{"message":"The device code has expired."}"#),
            ]
        });
        let origin = server.base_url();
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(origin.clone()));

        let error = with_ci_env(&home_env(home.path()), || {
            let mut handler = |_: TuistAuthPrompt| {};
            auth.login_with_handler(false, &mut handler).unwrap_err()
        });
        let _ = server.requests();

        assert!(error.to_string().contains("struo auth login"), "{error}");
        assert!(!shared_file(home.path(), &origin).exists());
    }

    #[test]
    fn only_pages_on_the_servers_exact_origin_count_as_its_own() {
        let server = "https://tuist.dev";
        for address in [
            "https://tuist.dev/auth/device",
            "https://TUIST.dev:443/auth/device?code=A",
        ] {
            assert!(super::same_origin(address, server), "{address}");
        }
        for address in [
            "http://tuist.dev/auth/device",
            "https://tuist.dev:8443/auth/device",
            "https://tuist.dev.evil.example/auth/device",
            "https://user@tuist.dev/auth/device",
            "https://tuist.dev\\@evil.example/auth/device",
            "https://evil.example\\.tuist.dev/auth/device",
            "https://tuist.dev/auth/device\n",
            "/auth/device",
        ] {
            assert!(!super::same_origin(address, server), "{address:?}");
        }
    }

    #[test]
    fn a_server_that_refuses_the_device_request_method_falls_back_to_oauth() {
        let server = MultiShotHttpServer::new_with(|_| vec![(405, "{}"), (500, "{}")]);
        let origin = server.base_url();
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(origin));

        with_ci_env(&home_env(home.path()), || {
            let mut handler = |_: TuistAuthPrompt| {};
            auth.login_with_handler(false, &mut handler).unwrap_err()
        });
        let requests = server.requests();

        assert!(
            requests[1].starts_with("POST /oauth2/register "),
            "{}",
            requests[1]
        );
    }

    /// A server that issues a device code expiring in `expires_in` seconds,
    /// then either holds every poll open without answering or, with `hang`
    /// false, stops listening so each poll fails to connect.
    fn device_server(expires_in: u64, hang: bool) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let body = serde_json::json!({
            "device_code": "d",
            "user_code": "ABCD-EFGH",
            "verification_uri": format!("{origin}/auth/device"),
            "expires_in": expires_in,
            "interval": 1
        })
        .to_string();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0_u8; 4096];
            let _ = stream.read(&mut buffer);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            drop(stream);
            if !hang {
                return;
            }
            let mut held = Vec::new();
            for stream in listener.incoming() {
                held.push(stream);
            }
        });
        origin
    }

    fn device_login_error(origin: String) -> (crate::Error, std::time::Duration) {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(origin));
        with_ci_env(&home_env(home.path()), || {
            let started = std::time::Instant::now();
            let mut handler = |_: TuistAuthPrompt| {};
            let error = auth.login_with_handler(false, &mut handler).unwrap_err();
            (error, started.elapsed())
        })
    }

    #[test]
    fn terminal_control_characters_from_the_server_never_reach_the_prompt() {
        let server = MultiShotHttpServer::new_with(|origin| {
            vec![(
                200,
                leak(&serde_json::json!({
                    "device_code": "d",
                    "user_code": "ABCD-EFGH\u{1b}]52;c;cHduZWQ=\u{7}",
                    "verification_uri": format!("{origin}/auth/device"),
                    "expires_in": 600,
                    "interval": 1
                })),
            )]
        });
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));
        let mut prompts = Vec::new();

        let error = with_ci_env(&home_env(home.path()), || {
            let mut handler = |prompt: TuistAuthPrompt| prompts.push(prompt);
            auth.login_with_handler(false, &mut handler).unwrap_err()
        });
        let _ = server.requests();

        assert!(prompts.is_empty());
        assert!(error.to_string().contains("malformed"), "{error}");
    }

    #[test]
    fn the_sign_in_page_is_shown_as_a_normalized_url() {
        let access = token_expiring_in(3600);
        let (server, origin) =
            approving_server(None, &access, "/auth/device?code=\u{9b}31mABCD-EFGH");
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(origin.clone()));
        let mut prompts = Vec::new();

        with_ci_env(&home_env(home.path()), || {
            let mut handler = |prompt: TuistAuthPrompt| prompts.push(prompt);
            auth.login_with_handler(false, &mut handler).unwrap();
        });
        let _ = server.requests();

        let url = &prompts[0].authorize_url;
        assert!(
            url.starts_with(&format!("{origin}/auth/device?code=")),
            "{url}"
        );
        assert!(
            url.chars().all(|character| character.is_ascii_graphic()),
            "{url:?}"
        );
    }

    #[test]
    fn an_absurd_expiry_from_the_server_does_not_crash_the_sign_in() {
        let access = token_expiring_in(3600);
        let server = MultiShotHttpServer::new_with(|origin| {
            vec![
                (
                    200,
                    leak(&serde_json::json!({
                        "device_code": "d",
                        "user_code": "ABCD-EFGH",
                        "verification_uri": format!("{origin}/auth/device"),
                        "expires_in": u64::MAX,
                        "interval": 1
                    })),
                ),
                (200, leak(&serde_json::json!({ "access_token": access }))),
            ]
        });
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(server.base_url()));

        with_ci_env(&home_env(home.path()), || {
            let mut handler = |_: TuistAuthPrompt| {};
            auth.login_with_handler(false, &mut handler).unwrap();
        });
        let _ = server.requests();
    }

    #[test]
    fn a_poll_that_never_answers_ends_when_the_code_expires() {
        let (error, elapsed) = device_login_error(device_server(2, true));

        assert!(elapsed < std::time::Duration::from_secs(8), "{elapsed:?}");
        assert!(error.to_string().contains("struo auth login"), "{error}");
    }

    #[test]
    fn an_unreachable_server_ends_the_device_sign_in() {
        let (error, elapsed) = device_login_error(device_server(600, false));

        assert!(elapsed < std::time::Duration::from_secs(30), "{elapsed:?}");
        assert_eq!(error.kind(), crate::ErrorKind::Unavailable, "{error}");
    }

    #[test]
    fn a_server_without_device_sign_in_falls_back_to_oauth() {
        let server = MultiShotHttpServer::new_with(|_| {
            vec![(404, "{}"), (201, r#"{"client_id":"dynamic-client-id"}"#)]
        });
        let origin = server.base_url();
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(origin));

        // Deny the OAuth authorization at once, so the login ends.
        let error = with_ci_env(&home_env(home.path()), || {
            let mut handler = |prompt: TuistAuthPrompt| {
                let url = reqwest::Url::parse(&prompt.authorize_url).unwrap();
                let state = url
                    .query_pairs()
                    .find(|(key, _)| key == "state")
                    .unwrap()
                    .1
                    .into_owned();
                let callback =
                    reqwest::Url::parse(prompt.redirect_uri.as_deref().unwrap()).unwrap();
                let address = format!(
                    "{}:{}",
                    callback.host_str().unwrap(),
                    callback.port().unwrap()
                );
                let path = format!("{}?error=access_denied&state={state}", callback.path());
                std::thread::spawn(move || {
                    let mut stream = std::net::TcpStream::connect(address).unwrap();
                    write!(
                        stream,
                        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                    let mut response = String::new();
                    let _ = stream.read_to_string(&mut response);
                });
            };
            auth.login_with_handler(false, &mut handler).unwrap_err()
        });
        let requests = server.requests();

        assert!(requests[0].starts_with("POST /api/auth/device_codes "));
        assert!(requests[1].starts_with("POST /oauth2/register "));
        assert!(error.to_string().contains("access_denied"), "{error}");
    }

    #[test]
    fn logout_removes_this_origins_shared_session_only() {
        let home = TempDir::new().unwrap();
        let credentials = TempDir::new().unwrap();
        let url = "https://tuist.dev".to_string();
        let auth = TuistAuth::new(credentials.path(), &dynamic_config(url.clone()));
        let path = shared_file(home.path(), &url);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();

        std::fs::write(
            &path,
            serde_json::json!({ "accessToken": "a", "origin": "https://tuist.dev:8443" })
                .to_string(),
        )
        .unwrap();
        let removed = with_ci_env(&home_env(home.path()), || auth.logout().unwrap());
        assert!(!removed);
        assert!(path.exists());

        std::fs::write(
            &path,
            serde_json::json!({ "accessToken": "a", "origin": "https://tuist.dev:443" })
                .to_string(),
        )
        .unwrap();
        let removed = with_ci_env(&home_env(home.path()), || auth.logout().unwrap());
        assert!(removed);
        assert!(!path.exists());
    }
}
