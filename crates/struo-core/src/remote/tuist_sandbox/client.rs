//! The account's sandbox REST API, signed with the session the Tuist cache
//! uses.

use std::path::Path;
use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::json;
use struo_cas::CacheProvider;
use tokio_util::io::ReaderStream;

use super::{Spec, PROVIDER};
use crate::remote::http;
use crate::remote::infrastructure::supervision;
use crate::remote::PhasePermit;
use crate::{Error, ExecutionPermit, RemoteIoLimits, Result};

/// Largest file sent in the one request of `PUT .../files`. The service stores
/// that body before the sandbox downloads it, so a larger file goes to storage
/// directly, which takes three requests and sends 16 MB in a quarter of the time.
const MAX_DIRECT_UPLOAD: u64 = 1024 * 1024;
/// Longest a status request waits for a command to end.
const WAIT_SECONDS: u64 = 50;
/// Longest the request that starts a command waits for it to end.
const START_WAIT_SECONDS: u64 = 10;
const CONTROL_TIMEOUT: Duration = Duration::from_secs(60);
/// Requests resent after a transport failure or a gateway error. Command
/// requests carry a client-chosen ID, so a resend never starts a second run.
/// Every resend except a deletion's spends from the invocation's retry budget;
/// deletions bound the cost of a leaked sandbox, so they always get theirs.
const ATTEMPTS: u32 = 4;

#[derive(Clone)]
pub(super) struct Client {
    /// Always the Tuist cache, whose session signs the requests.
    tuist: CacheProvider,
    pub(super) limits: RemoteIoLimits,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct Sandbox {
    pub id: String,
    /// The image the sandbox booted, as a digest-pinned reference.
    #[serde(default)]
    pub template_tag: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Command {
    pub id: String,
    pub status: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub stdout: Option<String>,
}

#[derive(Deserialize)]
struct Upload {
    upload_url: String,
    download_url: String,
}

impl Client {
    pub(super) fn new(tuist: CacheProvider, limits: RemoteIoLimits) -> Self {
        Self { tuist, limits }
    }

    pub(super) async fn request(
        &self,
        method: Method,
        path: &str,
    ) -> Result<reqwest::RequestBuilder> {
        let CacheProvider::Tuist(tuist) = &self.tuist else {
            unreachable!("the client is built only from a Tuist cache")
        };
        Ok(tuist
            .account_request(method, &format!("sandboxes{path}"))
            .await?
            .timeout(CONTROL_TIMEOUT))
    }

    /// Send a request built by `build`, resending it after a transport
    /// failure or a gateway error. Only idempotent requests go through here.
    /// A `budgeted` request resends only while the invocation's retry budget
    /// lasts.
    pub(super) async fn send(
        &self,
        budgeted: bool,
        build: impl Fn() -> futures::future::BoxFuture<'static, Result<reqwest::RequestBuilder>>,
    ) -> Result<reqwest::Response> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let started = std::time::Instant::now();
            let outcome = build().await?.send().await;
            let retry = match &outcome {
                Err(error) => !error.is_builder(),
                Ok(response) => matches!(response.status().as_u16(), 502..=504),
            };
            let wait = Duration::from_millis(250 * u64::from(attempt));
            if !retry
                || attempt >= ATTEMPTS
                || (budgeted && !supervision().spend_retry(started.elapsed() + wait))
            {
                return outcome.map_err(|source| http::http_error(PROVIDER, source));
            }
            tracing::debug!(
                executor = PROVIDER,
                attempt,
                "resending a sandbox request after a lost response"
            );
            tokio::time::sleep(wait).await;
        }
    }

    pub(super) async fn decode<T: serde::de::DeserializeOwned>(
        &self,
        response: reqwest::Response,
    ) -> Result<T> {
        if !response.status().is_success() {
            return Err(self.api_error(response).await);
        }
        http::decode(
            response,
            PROVIDER,
            self.limits.max_response_bytes,
            self.limits,
        )
        .await
    }

    /// The service's stable error code and message, without the body's
    /// other contents.
    pub(super) async fn api_error(&self, response: reqwest::Response) -> Error {
        #[derive(Deserialize)]
        struct Body {
            #[serde(default)]
            code: Option<String>,
            #[serde(default)]
            message: Option<String>,
        }
        let status = response.status().as_u16();
        let body = http::body(response, PROVIDER, 64 * 1024, self.limits)
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Body>(&bytes).ok());
        match body {
            Some(Body {
                code,
                message: Some(message),
            }) => {
                let message = match code {
                    Some(code) => format!("{code}: {message}"),
                    None => message,
                };
                if matches!(status, 408 | 429 | 500..=599) {
                    Error::RemoteProviderUnavailable {
                        provider: PROVIDER.into(),
                        status,
                        message,
                    }
                } else {
                    Error::RemoteProviderApi {
                        provider: PROVIDER.into(),
                        message: format!("{message} (HTTP {status})"),
                    }
                }
            }
            _ => Error::RemoteProviderStatus {
                provider: PROVIDER.into(),
                status,
            },
        }
    }

    /// Boot a macOS sandbox. The service waits for a free host itself, so a
    /// busy fleet fails the action instead of being retried here.
    pub(super) async fn create(&self, spec: &Spec) -> Result<Sandbox> {
        let mut body = json!({
            "platform": "darwin",
            "lifetime_seconds": spec.lifetime_minutes * 60,
        });
        if let Some(xcode) = &spec.xcode {
            body["xcode_version"] = xcode.clone().into();
        }
        if let Some(os) = &spec.os {
            body["os_version"] = os.clone().into();
        }
        if let Some(memory_gb) = spec.memory_gb {
            body["memory_mb"] = (memory_gb * 1024).into();
        }
        self.create_from(&body).await
    }

    /// Boot the sandbox `body` describes.
    pub(super) async fn create_from(&self, body: &serde_json::Value) -> Result<Sandbox> {
        let response = self
            .request(Method::POST, "")
            .await?
            .timeout(Duration::from_secs(120))
            .json(body)
            .send()
            .await
            .map_err(|source| http::http_error(PROVIDER, source))?;
        self.decode(response).await
    }

    pub(super) async fn delete(&self, id: &str) -> Result<()> {
        let this = self.clone();
        let path = format!("/{id}");
        let response = self
            .send(false, move || {
                let (this, path) = (this.clone(), path.clone());
                Box::pin(async move { this.request(Method::DELETE, &path).await })
            })
            .await?;
        if response.status().is_success() || response.status() == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(self.api_error(response).await)
        }
    }

    /// Start the command `request` describes and wait for it to end. The
    /// command ID is chosen here, so resending after a lost response answers
    /// the command already running instead of starting another.
    pub(super) async fn run(
        &self,
        sandbox: &str,
        mut request: serde_json::Value,
    ) -> Result<Command> {
        request["id"] = uuid::Uuid::new_v4().to_string().into();
        request["wait_seconds"] = START_WAIT_SECONDS.into();
        let body = request;
        let this = self.clone();
        let path = format!("/{sandbox}/commands");
        let response = self
            .send(true, move || {
                let (this, path, body) = (this.clone(), path.clone(), body.clone());
                Box::pin(async move {
                    Ok(this
                        .request(Method::POST, &path)
                        .await?
                        .timeout(Duration::from_secs(START_WAIT_SECONDS + 30))
                        .json(&body))
                })
            })
            .await?;
        let mut command: Command = self.decode(response).await?;
        while command.status == "running" {
            let this = self.clone();
            let path = format!(
                "/{sandbox}/commands/{}?wait_seconds={WAIT_SECONDS}",
                command.id
            );
            let response = self
                .send(true, move || {
                    let (this, path) = (this.clone(), path.clone());
                    Box::pin(async move {
                        Ok(this
                            .request(Method::GET, &path)
                            .await?
                            .timeout(Duration::from_secs(WAIT_SECONDS + 30)))
                    })
                })
                .await?;
            let stdout = command.stdout.take();
            command = self.decode(response).await?;
            command.stdout = command.stdout.or(stdout);
        }
        Ok(command)
    }

    /// Run `script` and fail unless it exits with status zero.
    pub(super) async fn run_checked(
        &self,
        sandbox: &str,
        script: &str,
        what: &str,
    ) -> Result<Command> {
        let command = self.run(sandbox, json!({ "command": script })).await?;
        if command.status == "exited" && command.exit_code == Some(0) {
            Ok(command)
        } else {
            Err(Error::RemoteProviderApi {
                provider: PROVIDER.into(),
                message: format!(
                    "{what} ended with status `{}` and exit code {}",
                    command.status,
                    command
                        .exit_code
                        .map_or_else(|| "none".into(), |code| code.to_string())
                ),
            })
        }
    }

    /// Write a local file to `path` in the sandbox, relative to its
    /// workspace.
    pub(super) async fn put_file(
        &self,
        sandbox: &str,
        local: &Path,
        len: u64,
        path: &str,
    ) -> Result<()> {
        http::check_size(len, self.limits.max_archive_bytes, PROVIDER, "upload bytes")?;
        if len > MAX_DIRECT_UPLOAD {
            return self.put_large_file(sandbox, local, len, path).await;
        }
        let file = tokio::fs::File::open(local).await.map_err(file_error)?;
        let response = self
            .request(Method::PUT, &format!("/{sandbox}/files"))
            .await?
            .timeout(transfer_timeout(len))
            .query(&[("path", path)])
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .header(reqwest::header::CONTENT_LENGTH, len)
            .body(reqwest::Body::wrap_stream(ReaderStream::new(file)))
            .send()
            .await
            .map_err(|source| http::http_error(PROVIDER, source))?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(self.api_error(response).await)
        }
    }

    async fn put_large_file(
        &self,
        sandbox: &str,
        local: &Path,
        len: u64,
        path: &str,
    ) -> Result<()> {
        let response = self
            .request(Method::POST, &format!("/{sandbox}/uploads"))
            .await?
            .json(&json!({}))
            .send()
            .await
            .map_err(|source| http::http_error(PROVIDER, source))?;
        let upload: Upload = self.decode(response).await?;
        let file = tokio::fs::File::open(local).await.map_err(file_error)?;
        let response = reqwest::Client::new()
            .put(&upload.upload_url)
            .timeout(transfer_timeout(len))
            .header(reqwest::header::CONTENT_LENGTH, len)
            .body(reqwest::Body::wrap_stream(ReaderStream::new(file)))
            .send()
            .await
            .map_err(|source| http::http_error(PROVIDER, source))?;
        http::checked(response, PROVIDER)?;
        self.run_checked(
            sandbox,
            &format!(
                "mkdir -p \"$(dirname {path})\" && curl -fsS --retry 3 -o {path} {url}",
                path = shell_word(path),
                url = shell_word(&upload.download_url)
            ),
            "downloading an upload into the sandbox",
        )
        .await
        .map(drop)
    }

    /// Read `path` in the sandbox into `destination`, or return `None` when
    /// it does not exist.
    pub(super) async fn get_file(
        &self,
        sandbox: &str,
        path: &str,
        destination: &Path,
        limit: u64,
        lease: Option<&ExecutionPermit>,
    ) -> Result<Option<PhasePermit>> {
        let response = self
            .request(Method::GET, &format!("/{sandbox}/files"))
            .await?
            .timeout(transfer_timeout(limit))
            .query(&[("path", path)])
            .send()
            .await
            .map_err(|source| http::http_error(PROVIDER, source))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(self.api_error(response).await);
        }
        let expected = response
            .headers()
            .get("x-tuist-file-size")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());
        let mut limits = self.limits;
        limits.max_archive_bytes = limit;
        let phase = http::download(response, destination, PROVIDER, limits, lease, 1).await?;
        if let Some(expected) = expected {
            let received = tokio::fs::metadata(destination)
                .await
                .map_err(file_error)?
                .len();
            if received != expected {
                return Err(Error::RemoteProviderApi {
                    provider: PROVIDER.into(),
                    message: format!(
                        "a file transfer was cut short: received {received} of {expected} bytes"
                    ),
                });
            }
        }
        Ok(Some(phase))
    }
}

/// Generous for slow links, bounded for a stalled one.
fn transfer_timeout(bytes: u64) -> Duration {
    Duration::from_secs(120 + bytes / (1024 * 1024))
}

fn file_error(source: std::io::Error) -> Error {
    Error::FileAction {
        action: "transfer_sandbox_file",
        path: ".struo/tmp".into(),
        source,
    }
}

pub(super) fn shell_word(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
