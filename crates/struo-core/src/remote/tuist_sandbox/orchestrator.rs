//! A Tuist Linux sandbox as the machine a whole Struo command runs on.
//!
//! Tuist gives every command it starts an identity token that works only
//! while that command runs, so nothing here sends a credential.

use std::path::Path;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use futures::StreamExt as _;
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;
use struo_cas::CacheProvider;

use super::client::Client;
use super::PROVIDER;
use crate::remote::http;
use crate::remote::orchestrator::{
    Orchestrator, OrchestratorCommand, OrchestratorExit, OrchestratorOutput,
};
use crate::{ActionOutputStream, Error, RemoteIoLimits, Result};

/// Longest a command may run, the most the service accepts.
const COMMAND_TIMEOUT_MS: u64 = 21_600_000;
/// Longest one output request stays open. The service ends it sooner.
const STREAM_TIMEOUT: Duration = Duration::from_hours(1);
/// Silence after which the output request is opened again, in case the
/// connection died without saying so. Resuming loses and repeats nothing.
const QUIET: Duration = Duration::from_mins(1);
/// How long the output may stay unreachable before the command is given up.
const UNREACHABLE: Duration = Duration::from_mins(5);
/// Times a file is sent when the service cannot take it yet, such as while
/// a paused sandbox resumes.
const UPLOAD_ATTEMPTS: u32 = 5;
/// Longest line of the output stream.
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// The sandbox to create.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TuistOrchestratorSpec {
    /// Memory in GB: 4, 8 or 16.
    pub memory_gb: u64,
    /// How long a sandbox may live, which bounds a leaked one's cost.
    pub lifetime_minutes: u64,
}

impl Default for TuistOrchestratorSpec {
    fn default() -> Self {
        Self {
            memory_gb: 4,
            lifetime_minutes: 120,
        }
    }
}

impl TuistOrchestratorSpec {
    fn body(&self) -> Result<serde_json::Value> {
        let vcpus = match self.memory_gb {
            4 => 2,
            8 => 4,
            16 => 8,
            _ => return Err(config("memory_gb must be 4, 8 or 16")),
        };
        if !(5..=1440).contains(&self.lifetime_minutes) {
            return Err(config("lifetime_minutes must be between 5 and 1440"));
        }
        Ok(json!({
            "platform": "linux",
            "vcpus": vcpus,
            "memory_mb": self.memory_gb * 1024,
            "lifetime_seconds": self.lifetime_minutes * 60,
        }))
    }
}

fn config(message: &str) -> Error {
    Error::RemoteProviderConfig {
        provider: PROVIDER.into(),
        message: message.into(),
    }
}

fn protocol(message: impl Into<String>) -> Error {
    Error::RemoteProviderApi {
        provider: PROVIDER.into(),
        message: message.into(),
    }
}

/// One Tuist Linux sandbox.
pub struct TuistOrchestrator {
    client: Client,
    id: String,
}

impl TuistOrchestrator {
    /// Boot a sandbox, signed in with the session of `tuist`.
    pub async fn create(tuist: &CacheProvider, spec: &TuistOrchestratorSpec) -> Result<Self> {
        let body = spec.body()?;
        let client = client(tuist)?;
        let id = client.create_from(&body).await?.id;
        Ok(Self { client, id })
    }

    /// Reach a sandbox created earlier.
    pub fn attach(tuist: &CacheProvider, id: impl Into<String>) -> Result<Self> {
        let id = id.into();
        // The identifier becomes a URL path segment.
        if uuid::Uuid::parse_str(&id).is_err() {
            return Err(config("a sandbox is named by its UUID"));
        }
        Ok(Self {
            client: client(tuist)?,
            id,
        })
    }
}

fn client(tuist: &CacheProvider) -> Result<Client> {
    if let Some(error) = tuist.missing_credential() {
        return Err(Error::Cas(error));
    }
    if !matches!(tuist, CacheProvider::Tuist(_)) {
        return Err(config(
            "Tuist sandboxes sign in with the project's Tuist cache session; set the cache to the same Tuist infrastructure",
        ));
    }
    Ok(Client::new(tuist.clone(), RemoteIoLimits::default()))
}

#[derive(Deserialize)]
struct Started {
    id: String,
}

/// One line of a command's output stream.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line {
    /// `offset` is where the stream stands after `data`.
    Stdout {
        data: String,
        offset: u64,
    },
    Stderr {
        data: String,
        offset: u64,
    },
    Exit {
        status: String,
        #[serde(default)]
        exit_code: Option<i32>,
    },
    Error {
        #[serde(default)]
        message: Option<String>,
    },
}

/// How far each output stream has been passed on.
#[derive(Default)]
struct Offsets {
    stdout: u64,
    stderr: u64,
}

fn exit(status: &str, exit_code: Option<i32>) -> Result<OrchestratorExit> {
    match (status, exit_code) {
        (_, Some(code)) => Ok(OrchestratorExit::Code(code)),
        ("cancelled", None) => Ok(OrchestratorExit::Cancelled),
        ("timed_out", None) => Ok(OrchestratorExit::TimedOut),
        (status, None) => Err(protocol(format!(
            "the command ended with status `{status}` and no exit code"
        ))),
    }
}

/// Pass on one line. Returns how the command ended on its last line.
fn accept(
    line: &[u8],
    offsets: &mut Offsets,
    output: OrchestratorOutput<'_>,
) -> Result<Option<OrchestratorExit>> {
    let line = serde_json::from_slice(line)
        .map_err(|error| protocol(format!("invalid output line: {error}")))?;
    match line {
        Line::Stdout { data, offset } => {
            output(ActionOutputStream::Stdout, data.as_bytes())?;
            offsets.stdout = offset;
        }
        Line::Stderr { data, offset } => {
            output(ActionOutputStream::Stderr, data.as_bytes())?;
            offsets.stderr = offset;
        }
        Line::Exit { status, exit_code } => return exit(&status, exit_code).map(Some),
        // The command may still be running; the caller opens the stream again.
        Line::Error { message } => {
            tracing::debug!(executor = PROVIDER, ?message, "output stream interrupted");
        }
    }
    Ok(None)
}

impl TuistOrchestrator {
    /// Read one output request to its end. `None` means it ended before the
    /// command did.
    async fn read_stream(
        &self,
        command: &str,
        offsets: &mut Offsets,
        output: OrchestratorOutput<'_>,
    ) -> Result<Option<OrchestratorExit>> {
        let response = self
            .client
            .request(
                Method::GET,
                &format!("/{}/commands/{command}/logs", self.id),
            )
            .await?
            .timeout(STREAM_TIMEOUT)
            .query(&[
                ("stdout_offset", offsets.stdout),
                ("stderr_offset", offsets.stderr),
            ])
            .send()
            .await
            .map_err(|source| http::http_error(PROVIDER, source))?;
        if !response.status().is_success() {
            return Err(self.client.api_error(response).await);
        }
        let mut body = response.bytes_stream();
        let mut pending = Vec::new();
        while let Ok(Some(chunk)) = tokio::time::timeout(QUIET, body.next()).await {
            let chunk = chunk.map_err(|source| http::http_error(PROVIDER, source))?;
            pending.extend_from_slice(&chunk);
            while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
                let line = pending.drain(..=end).collect::<Vec<_>>();
                if line.trim_ascii().is_empty() {
                    continue;
                }
                if let Some(exit) = accept(&line, offsets, &mut *output)? {
                    return Ok(Some(exit));
                }
            }
            if pending.len() > MAX_LINE_BYTES {
                return Err(protocol("an output line is too long"));
            }
        }
        Ok(None)
    }
}

impl Orchestrator for TuistOrchestrator {
    fn id(&self) -> &str {
        &self.id
    }

    fn start<'a>(&'a self, command: &'a OrchestratorCommand) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let (program, args) = command.argv.split_first().ok_or(Error::EmptyArgv)?;
            // Chosen here, so a resent request finds the command the first
            // one started.
            let mut body = json!({
                "id": uuid::Uuid::new_v4().to_string(),
                "command": program,
                "args": args,
                "env": command.env,
                "timeout_ms": COMMAND_TIMEOUT_MS,
            });
            if let Some(cwd) = &command.cwd {
                body["cwd"] = cwd.clone().into();
            }
            let path = format!("/{}/commands", self.id);
            let response = self
                .client
                .send(true, || {
                    let (client, path, body) = (self.client.clone(), path.clone(), body.clone());
                    Box::pin(
                        async move { Ok(client.request(Method::POST, &path).await?.json(&body)) },
                    )
                })
                .await?;
            Ok(self.client.decode::<Started>(response).await?.id)
        })
    }

    fn follow<'a>(
        &'a self,
        command: &'a str,
        output: OrchestratorOutput<'a>,
    ) -> BoxFuture<'a, Result<OrchestratorExit>> {
        Box::pin(async move {
            let mut offsets = Offsets::default();
            let mut failing_since: Option<Instant> = None;
            loop {
                match self.read_stream(command, &mut offsets, &mut *output).await {
                    Ok(Some(exit)) => return Ok(exit),
                    Ok(None) => failing_since = None,
                    Err(error) if error.is_infrastructure() => {
                        let since = *failing_since.get_or_insert_with(Instant::now);
                        if since.elapsed() > UNREACHABLE {
                            return Err(error);
                        }
                        tracing::debug!(executor = PROVIDER, %error, "resuming command output");
                    }
                    Err(error) => return Err(error),
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
    }

    fn cancel<'a>(&'a self, command: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let path = format!("/{}/commands/{command}/cancel", self.id);
            let response = self
                .client
                .send(false, || {
                    let (client, path) = (self.client.clone(), path.clone());
                    Box::pin(async move { client.request(Method::POST, &path).await })
                })
                .await?;
            if response.status().is_success() {
                Ok(())
            } else {
                Err(self.client.api_error(response).await)
            }
        })
    }

    fn upload<'a>(&'a self, local: &'a Path, path: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let len = tokio::fs::metadata(local)
                .await
                .map_err(|source| Error::FileAction {
                    action: "upload_to_sandbox",
                    path: local.display().to_string(),
                    source,
                })?
                .len();
            let mut attempt = 0;
            loop {
                attempt += 1;
                // Writing the same bytes to the same path twice is harmless.
                match self.client.put_file(&self.id, local, len, path).await {
                    Err(error) if attempt < UPLOAD_ATTEMPTS && error.is_infrastructure() => {
                        tracing::debug!(executor = PROVIDER, attempt, %error, "sending a file again");
                        tokio::time::sleep(Duration::from_millis(500 * u64::from(attempt))).await;
                    }
                    outcome => return outcome,
                }
            }
        })
    }

    fn download<'a>(&'a self, path: &'a str, local: &'a Path) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let limit = self.client.limits.max_archive_bytes;
            self.client
                .get_file(&self.id, path, local, limit, None)
                .await?
                .map(drop)
                .ok_or_else(|| protocol(format!("`{path}` does not exist in the sandbox")))
        })
    }

    fn is_gone(&self) -> BoxFuture<'_, Result<bool>> {
        #[derive(Deserialize)]
        struct State {
            state: String,
        }
        Box::pin(async move {
            let path = format!("/{}", self.id);
            let response = self
                .client
                .send(false, || {
                    let (client, path) = (self.client.clone(), path.clone());
                    Box::pin(async move { client.request(Method::GET, &path).await })
                })
                .await?;
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                return Ok(true);
            }
            let state = self.client.decode::<State>(response).await?.state;
            Ok(matches!(state.as_str(), "deleted" | "error"))
        })
    }

    fn delete(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(self.client.delete(&self.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_resumes_after_the_last_line_passed_on() {
        let mut offsets = Offsets::default();
        let mut seen = Vec::new();
        let mut output = |stream, bytes: &[u8]| {
            seen.push((stream, bytes.to_vec()));
            Ok(())
        };
        for line in [
            r#"{"type":"stdout","data":"héllo","offset":6}"#,
            r#"{"type":"stderr","data":"no","offset":2}"#,
            r#"{"type":"error","code":"host_busy","message":"later"}"#,
        ] {
            assert_eq!(
                accept(line.as_bytes(), &mut offsets, &mut output).unwrap(),
                None
            );
        }
        let last = br#"{"type":"exit","status":"exited","exit_code":7}"#;
        assert_eq!(
            accept(last, &mut offsets, &mut output).unwrap(),
            Some(OrchestratorExit::Code(7))
        );
        assert_eq!((offsets.stdout, offsets.stderr), (6, 2));
        assert_eq!(
            seen,
            [
                (ActionOutputStream::Stdout, "héllo".as_bytes().to_vec()),
                (ActionOutputStream::Stderr, b"no".to_vec()),
            ]
        );
    }

    #[test]
    fn a_lost_command_is_an_error_and_not_a_success() {
        assert!(exit("lost", None).is_err());
        assert_eq!(
            exit("cancelled", None).unwrap(),
            OrchestratorExit::Cancelled
        );
    }
}
