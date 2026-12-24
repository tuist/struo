//! Streams the internal run event bus to the discovered event service.
//!
//! Subscription happens before the first run event. A bounded preflight
//! resolves the endpoint and authenticates before graph work starts, while
//! a dedicated runtime keeps synchronous graph preparation from blocking
//! network progress. Finishing the reporter drains queued action completions
//! and the terminal run event before the process exits.
//!
//! While a run streams, SIGINT and SIGTERM complete it as cancelled: the
//! first signal stops the event stream, publishes a cancelled `RunCompleted`,
//! drains for a short bounded time, and then ends the process as the signal
//! would have. A second signal ends it immediately. Runs that never reach the
//! event service keep the default signal behavior.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use struo_cas::{TuistAuth, TuistCacheConfig, TUIST_OAUTH_CLIENT_ID_ENV};
use struo_core::{RunEventBus, Xdg};
use struo_events_client::{
    CredentialsError, EventClient, ReconnectPolicy, RunCancellation, SessionLimits,
    TransportConfig, TransportError,
};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};

use crate::argv_normalize::SafeContext;
use crate::cache_provider::{credentials_root, resolve_config, ResolvedCacheProviderConfig};
use crate::discovery;
use crate::termination::{self, SignalWatcher};

mod source_files;

/// The caller's commit and branch, for the live report. The copy on the
/// orchestrator has the files but no Git history.
pub const ORCHESTRATED_REVISION: &str = "STRUO_ORCHESTRATED_REVISION";
pub const ORCHESTRATED_BRANCH: &str = "STRUO_ORCHESTRATED_BRANCH";

/// How long a cancelled run may spend delivering its terminal event. Well
/// inside the grace period CI runners give between the first signal and a kill.
const CANCEL_DRAIN: Duration = Duration::from_secs(2);

/// Hard ceiling on the signal path, covering transport work outside the
/// cancel drain such as a reconnect in progress.
const CANCEL_DEADLINE: Duration = Duration::from_secs(3);

/// Handle to a spawned live reporter. Await [`Self::finish`] before the
/// process exits so the terminal `RunCompleted` batch has time to drain.
pub struct LiveRunReporter {
    handle: JoinHandle<Result<u64, TransportError>>,
    system_sampler: Option<crate::bus_events::SystemSamplerHandle>,
    shutdown: Option<oneshot::Sender<()>>,
    supported_features: Vec<String>,
}

impl LiveRunReporter {
    /// Only a successful preflight can enable optional build metadata.
    pub fn supports(&self, feature: &str) -> bool {
        self.supported_features
            .iter()
            .any(|supported| supported == feature)
    }

    /// Signal the reporter that the run is done and wait for it to
    /// flush. Idempotent; safe to call once per spawn.
    pub fn finish(mut self) -> futures::future::BoxFuture<'static, ()> {
        Box::pin(async move {
            if let Some(sampler) = self.system_sampler.take() {
                sampler.stop().await;
            }
            if let Some(tx) = self.shutdown.take() {
                let _ = tx.send(());
            }
            match self.handle.await {
                Ok(Ok(seq)) => {
                    tracing::debug!(final_seq = seq, "live run reporter drained");
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "live run reporter finished with error");
                    crate::terminal::output().line(&delivery_failure(&error));
                }
                Err(error) => {
                    tracing::warn!(%error, "live run reporter task ended abnormally");
                    crate::terminal::output()
                        .line("Struo insights reporter stopped unexpectedly\n");
                }
            }
        })
    }
}

/// The event service refuses an expired credential, an unknown project, and a
/// credential that may use the cache but not create runs alike, so a refusal
/// names every fix instead of the status's standard description.
fn delivery_failure(error: &TransportError) -> String {
    match error {
        TransportError::Grpc(status)
            if matches!(
                status.code(),
                tonic::Code::Unauthenticated | tonic::Code::PermissionDenied
            ) =>
        {
            format!(
                "Struo insights could not be fully delivered: the server refused this \
                 credential ({}). The run is unaffected. If the session expired, sign in \
                 again with `struo auth login`; otherwise check the configured project and \
                 that the credential can create runs in it (account tokens need \
                 `project:runs:write`).\n",
                status.message()
            )
        }
        _ => format!("Struo insights could not be fully delivered: {error}\n"),
    }
}

/// Establish reporting with a bounded preflight, then stream in the background.
/// Missing configuration or a connection failure is logged without failing
/// the build.
pub fn spawn<'a>(
    bus: &'a RunEventBus,
    workspace: &'a Path,
    xdg: Xdg,
    account: Option<String>,
    project: Option<String>,
    output: crate::cli::Output,
) -> futures::future::BoxFuture<'a, LiveRunReporter> {
    Box::pin(async move {
        spawn_with_test_context(bus, workspace, xdg, account, project, output, None).await
    })
}

#[allow(clippy::too_many_lines)]
pub fn spawn_with_test_context<'a>(
    bus: &'a RunEventBus,
    workspace: &'a Path,
    xdg: Xdg,
    account: Option<String>,
    project: Option<String>,
    output: crate::cli::Output,
    test_context: Option<struo_events_client::proto::TestRunContext>,
) -> futures::future::BoxFuture<'a, LiveRunReporter> {
    Box::pin(async move {
        let terminal = crate::terminal::Policy::new(output);
        let workspace = workspace.to_path_buf();
        let bus_rx = bus.subscribe();
        let config = resolve_config(&workspace, &xdg).ok();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (ready_tx, ready_rx) = oneshot::channel();
        let system_sampler = crate::bus_events::spawn_system_sampler(bus);

        // Remote actions name the run by the same ID its events carry, so the
        // service can join them to it, even when no event stream connects.
        let run_id = new_run_id();
        struo_cas::request_metadata::set_invocation(run_id.clone(), crate::cli::CLI_VERSION);

        let handle = tokio::task::spawn_blocking(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                tracing::debug!("Struo live reporter: could not start event runtime");
                return Ok(0);
            };
            runtime.block_on(async move {
                let account = account.unwrap_or_default();
                let project = project.unwrap_or_default();

                let Some(ResolvedCacheProviderConfig::Tuist(config)) = config else {
                    tracing::debug!("Struo live reporter: no events provider configured");
                    return Ok(0);
                };
                let provider_config = Arc::new(config);
                let Some(endpoint_url) = resolve_events(&provider_config).await else {
                    tracing::debug!("Struo live reporter: no events endpoint configured");
                    return Ok(0);
                };

                // Resolving a token can run a blocking `OpenID Connect` exchange,
                // which must not run on this runtime.
                let token_config = Arc::clone(&provider_config);
                let token_xdg = xdg.clone();
                let token =
                    tokio::task::spawn_blocking(move || read_token(&token_config, &token_xdg))
                        .await
                        .ok()
                        .flatten();
                let Some(token) = token else {
                    tracing::debug!("Struo live reporter: no credentials configured");
                    return Ok(0);
                };

                let channel = match build_channel(&endpoint_url).await {
                    Ok(channel) => channel,
                    Err(error) => {
                        tracing::debug!(
                            error = %error_chain(&error),
                            "Struo live reporter: gRPC connect failed"
                        );
                        return Ok(0);
                    }
                };

                let config = TransportConfig {
                    run_id: run_id.clone(),
                    batch_flush: Duration::from_millis(150),
                    cancel_drain: CANCEL_DRAIN,
                    limits: SessionLimits::default(),
                    ..TransportConfig::default()
                };
                let project_id = tuist_project_id(&account, &project);
                let client = match project_id.as_deref() {
                    Some(project_id) => EventClient::authenticated_with_project_id(
                        channel, config, &token, project_id,
                    ),
                    None => EventClient::authenticated(channel, config, &token)
                        .map_err(CredentialsError::from),
                };
                let mut client = match client {
                    Ok(client) => client,
                    Err(CredentialsError::Token(_)) => {
                        tracing::debug!("Struo live reporter: invalid authorization metadata");
                        return Ok(0);
                    }
                    Err(CredentialsError::ProjectId) => {
                        tracing::debug!("Struo live reporter: project id is not valid metadata");
                        return Ok(0);
                    }
                };
                let git_rev = source_files::revision(&workspace).await;
                let git_branch = source_files::branch(&workspace).await;
                let mut source_file_tasks = tokio::task::JoinSet::new();
                let source_workspace = workspace.clone();
                let source_revision = git_rev.clone();
                source_file_tasks.spawn(async move {
                    source_files::collect(&source_workspace, &source_revision).await
                });
                let caps = tokio::time::timeout(Duration::from_secs(5), client.capabilities())
                    .await
                    .map_err(|_| TransportError::PreflightTimeout)??;
                let allowlist_version = match caps.safe_literal_allowlist_version.as_str() {
                    crate::argv_normalize::SAFE_LITERAL_ALLOWLIST_VERSION => {
                        crate::argv_normalize::SAFE_LITERAL_ALLOWLIST_VERSION
                    }
                    crate::argv_normalize::BASE_SAFE_LITERAL_ALLOWLIST_VERSION => {
                        crate::argv_normalize::BASE_SAFE_LITERAL_ALLOWLIST_VERSION
                    }
                    _ => return Err(TransportError::UnsupportedCapabilities),
                };
                let key = tokio::time::timeout(
                    Duration::from_secs(5),
                    client.argv_hash_key(project_id.clone().unwrap_or_default()),
                )
                .await
                .map_err(|_| TransportError::PreflightTimeout)??;
                let mut argv: Vec<String> = std::env::args().collect();
                if let Some(command) = argv.first_mut() {
                    *command = "struo".to_string();
                }
                let source_snapshot = source_file_tasks
                    .join_next()
                    .await
                    .and_then(Result::ok)
                    .unwrap_or_default();
                let safe_context =
                    if allowlist_version == crate::argv_normalize::SAFE_LITERAL_ALLOWLIST_VERSION {
                        build_safe_context(&workspace)
                    } else {
                        SafeContext::empty()
                    };
                let metadata = struo_events_client::proto::RunStarted {
                    // `STRUO_VERSION` is stamped by `crates/struo-session/build.rs`
                    // from `STRUO_RELEASE_VERSION` at release time and
                    // falls back to the crate version for local builds,
                    // so this always reads the version the operator
                    // shipped rather than the workspace placeholder.
                    once_version: env!("STRUO_VERSION").to_string(),
                    protocol_version: "1.0".to_string(),
                    host_class: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
                    git_rev,
                    argv_normalized: crate::argv_normalize::normalize_argv_with_context(
                        &argv,
                        &key.key_bytes,
                        &safe_context,
                    ),
                    argv_hash_key_id: key.key_id,
                    cwd_relative: crate::argv_normalize::cwd_relative(&workspace, &workspace),
                    safe_literal_allowlist_version: allowlist_version.to_string(),
                    project_id: project_id.unwrap_or_default(),
                    is_ci: struo_events_client::environment::is_ci(),
                    git_branch,
                    test_context,
                    ..Default::default()
                };

                let signals = SignalWatcher::install();
                let cancellation = RunCancellation::new();
                let _ = ready_tx.send(caps.supported_features.clone());
                let renewal_xdg = xdg.clone();
                let transport = client
                    .with_metadata(metadata)
                    .with_source_files(source_snapshot)
                    .with_cancellation(cancellation.clone())
                    .with_token_provider(move || {
                        let config = Arc::clone(&provider_config);
                        let xdg = renewal_xdg.clone();
                        async move {
                            tokio::task::spawn_blocking(move || read_token(&config, &xdg))
                                .await
                                .ok()
                                .flatten()
                        }
                    })
                    .with_dashboard_link(move |link| {
                        if !output.quiet {
                            let link = terminal.dashboard(link);
                            crate::terminal::output()
                                .line(&format!("\n  ↗ Struo live: {link}\n\n"));
                        }
                    })
                    .run_with_reconnect(bus_rx, shutdown_rx, ReconnectPolicy::default());
                match signals {
                    Some(signals) => stream_until_signal(transport, signals, &cancellation).await,
                    None => transport.await,
                }
            })
        });

        let supported_features = tokio::time::timeout(Duration::from_secs(12), ready_rx)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        LiveRunReporter {
            handle,
            shutdown: Some(shutdown_tx),
            system_sampler: Some(system_sampler),
            supported_features,
        }
    })
}

/// Drive the transport while watching for termination signals. On the first
/// signal the run is cancelled and given [`CANCEL_DEADLINE`] to deliver its
/// terminal event before the process ends by that signal. A second signal
/// ends the process from the signal handler without waiting. When the
/// transport finishes first, signals go back to their default behavior.
async fn stream_until_signal(
    transport: impl std::future::Future<Output = Result<u64, TransportError>>,
    mut signals: SignalWatcher,
    cancellation: &RunCancellation,
) -> Result<u64, TransportError> {
    tokio::pin!(transport);
    let signal = tokio::select! {
        result = &mut transport => {
            if let Some(signal) = signals.restore() {
                crate::terminal::report_cancellation(|| {}).await;
                termination::terminate(signal);
            }
            return result;
        }
        signal = signals.recv() => signal,
    };
    cancellation.cancel(signal.name());
    let name = signal.name();
    let notice = crate::terminal::report_cancellation(move || {
        tracing::info!(
            signal = name,
            "run cancelled by signal; reporting it before exiting"
        );
        crate::terminal::output().line(&format!(
            "\nStruo received {name}; reporting the cancelled run before exiting.\n"
        ));
    });
    // The transport logs its own delivery outcome; the process ends either way.
    let _ = tokio::join!(
        tokio::time::timeout(CANCEL_DEADLINE, &mut transport),
        notice,
    );
    termination::terminate(signal)
}

/// The event service's channel, bearer token, and project id, for calls
/// other than the event stream, such as starting and advancing loop runs.
/// Fails with the step that is missing, so the person can fix it.
pub fn service_endpoint<'a>(
    workspace: &'a Path,
    xdg: &'a Xdg,
    token: Option<String>,
) -> futures::future::BoxFuture<'a, anyhow::Result<(Channel, String, Option<String>)>> {
    Box::pin(async move {
        use anyhow::Context as _;
        let ResolvedCacheProviderConfig::Tuist(config) = resolve_config(workspace, xdg)? else {
            anyhow::bail!(
            "no server is configured; add an `[infrastructure.cache]` provider to the root `struo.star`"
        );
        };
        let url = resolve_events(&config)
            .await
            .with_context(|| format!("{} does not advertise an events endpoint", config.url))?;
        let token_xdg = xdg.clone();
        let token_config = config.clone();
        let token = match token {
            Some(token) => token,
            None => tokio::task::spawn_blocking(move || read_token(&token_config, &token_xdg))
                .await?
                .context("no credentials for the server; sign in with `struo auth login`")?,
        };
        let channel = build_channel(&url)
            .await
            .map_err(|error| anyhow::anyhow!("connecting to {url}: {}", error_chain(&error)))?;
        let project_id = tuist_project_id(
            &crate::cache_provider::account(workspace).unwrap_or_default(),
            &crate::cache_provider::project(workspace).unwrap_or_default(),
        );
        Ok((channel, token, project_id))
    })
}

/// The project id this provider's server expects. It is the only place the
/// `account/project` shape lives; the transport and the protocol treat the id
/// as opaque.
fn tuist_project_id(account: &str, project: &str) -> Option<String> {
    if account.is_empty() || project.is_empty() {
        return None;
    }
    Some(format!("{account}/{project}"))
}

async fn resolve_events(config: &TuistCacheConfig) -> Option<String> {
    let base = config.url.trim_end_matches('/').to_string();
    match discovery::fetch(&base).await {
        Ok(Some(doc)) => {
            let url = doc.events.first()?.clone();
            Some(url)
        }
        _ => None,
    }
}

pub fn build_channel<'a>(
    url: &'a str,
) -> futures::future::BoxFuture<'a, Result<Channel, tonic::transport::Error>> {
    Box::pin(async move {
        let mut endpoint =
            Endpoint::from_shared(normalize_grpc_url(url))?.connect_timeout(Duration::from_secs(5));
        // The parsed URI lowercases the scheme, so `HTTPS://` is matched too.
        if endpoint.uri().scheme_str() == Some("https") {
            endpoint = endpoint.tls_config(ClientTlsConfig::new().with_enabled_roots())?;
        }
        endpoint.connect().await
    })
}

// tonic reports a failed connect as a bare "transport error" and keeps the
// reason in the source chain, so log every cause instead of only the outermost.
fn error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

// gRPC targets in `/.well-known/struo` are advertised as
// `grpcs://build.tuist.dev` / `grpc://localhost:4001`. tonic accepts
// `https://` / `http://` in the URL, so translate the scheme here rather
// than at the discovery layer (keeping discovery honest to the RFC).
fn normalize_grpc_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("grpcs://") {
        format!("https://{rest}")
    } else if let Some(rest) = url.strip_prefix("grpc://") {
        format!("http://{rest}")
    } else {
        url.to_string()
    }
}

/// The only credential this process uses for the event service, when set.
/// A loop worker sets its per-run worker token here, so its event stream
/// never uses a general credential.
static TOKEN_OVERRIDE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn use_token(token: String) {
    let _ = TOKEN_OVERRIDE.set(token);
}

fn read_token(config: &TuistCacheConfig, xdg: &Xdg) -> Option<String> {
    if let Some(token) = TOKEN_OVERRIDE.get() {
        return Some(token.clone());
    }
    let auth = TuistAuth::new(credentials_root(xdg), config);
    let _ = std::env::var(TUIST_OAUTH_CLIENT_ID_ENV);
    auth.token().ok()
}

/// Build the workspace safe context for RFC 0009 argv classification.
///
/// Reads target labels only when the workspace explicitly opts in with
/// `[reporting] argv_privacy = "workspace"` in root `struo.star`.
/// Unknown or unreadable configuration retains strict redaction.
fn build_safe_context(workspace: &Path) -> SafeContext {
    if !workspace_disclosure_enabled(workspace) {
        return SafeContext::empty();
    }
    let mut context = SafeContext::empty();
    if let Ok(targets) = struo_frontend::load_graph_workspace(workspace) {
        for target in targets {
            context.extend([target.label.id.clone(), target.label.name.clone()]);
        }
    }
    context
}

fn workspace_disclosure_enabled(workspace: &Path) -> bool {
    let Ok(Some(source)) = struo_frontend::read_root_manifest(workspace) else {
        return false;
    };
    let Ok(value) = toml::from_str::<toml::Value>(&source) else {
        return false;
    };
    value
        .get("reporting")
        .and_then(|table| table.get("argv_privacy"))
        .and_then(|v| v.as_str())
        .is_some_and(|mode| mode.eq_ignore_ascii_case("workspace"))
}

fn new_run_id() -> String {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_default(|d| d.as_millis());
    let non_negative = u64::try_from(now_ms).unwrap_or(u64::MAX);
    let uuid = uuid::Uuid::new_v7(uuid::Timestamp::from_unix(
        uuid::NoContext,
        non_negative / 1000,
        u32::try_from((non_negative % 1000) * 1_000_000).unwrap_or(0),
    ));
    format!("run-{uuid}")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::AsyncReadExt;

    use super::{
        build_channel, delivery_failure, error_chain, tuist_project_id,
        workspace_disclosure_enabled,
    };
    use struo_events_client::TransportError;

    #[test]
    fn a_refused_report_names_each_fix() {
        for (code, reason) in [
            (
                tonic::Code::Unauthenticated,
                "no access to the requested project",
            ),
            (tonic::Code::Unauthenticated, "missing or invalid bearer"),
            (tonic::Code::PermissionDenied, "forbidden"),
        ] {
            let message = delivery_failure(&TransportError::Grpc(tonic::Status::new(code, reason)));
            assert!(message.contains("project:runs:write"), "{message}");
            assert!(message.contains("struo auth login"), "{message}");
            assert!(message.contains(reason), "{message}");
            assert!(
                !message.contains("does not have valid authentication credentials"),
                "{message}"
            );
        }

        let outage = delivery_failure(&TransportError::Grpc(tonic::Status::unavailable("down")));
        assert!(!outage.contains("project:runs:write"), "{outage}");
        assert!(!outage.contains("struo auth login"), "{outage}");
    }

    #[test]
    fn the_project_id_needs_both_halves() {
        assert_eq!(
            tuist_project_id("tuist", "struo").as_deref(),
            Some("tuist/struo")
        );
        assert_eq!(tuist_project_id("tuist", ""), None);
        assert_eq!(tuist_project_id("", "struo"), None);
        assert_eq!(tuist_project_id("", ""), None);
    }

    // Dials a plain TCP listener through `build_channel` and returns the first
    // byte the client sent. Both waits are bounded so a client that never dials
    // fails the test instead of hanging it.
    async fn first_byte_sent_by(url: impl FnOnce(u16) -> String) -> Option<u8> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let first_byte = tokio::spawn(async move {
            let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
                .await
                .ok()?
                .ok()?;
            let mut byte = [0_u8; 1];
            tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut byte))
                .await
                .ok()?
                .ok()?;
            Some(byte[0])
        });

        let _ = build_channel(&url(port)).await;

        first_byte.await.unwrap()
    }

    // 0x16 is the TLS handshake record type, the first byte of a ClientHello.
    const TLS_HANDSHAKE: u8 = 0x16;

    // Without a TLS config the channel gave up right after the TCP connect and
    // never sent a byte, so `struo` could not stream to any `grpcs://` server.
    #[tokio::test]
    async fn grpcs_endpoints_open_with_a_tls_handshake() {
        let first = first_byte_sent_by(|port| format!("grpcs://127.0.0.1:{port}")).await;
        assert_eq!(first, Some(TLS_HANDSHAKE));
    }

    #[tokio::test]
    async fn the_https_scheme_is_matched_case_insensitively() {
        let first = first_byte_sent_by(|port| format!("HTTPS://127.0.0.1:{port}")).await;
        assert_eq!(first, Some(TLS_HANDSHAKE));
    }

    // A plaintext HTTP/2 client opens with the connection preface, which starts
    // with `P`, so local `grpc://` servers keep working without TLS.
    #[tokio::test]
    async fn grpc_endpoints_stay_plaintext() {
        let first = first_byte_sent_by(|port| format!("grpc://127.0.0.1:{port}")).await;
        assert_eq!(first, Some(b'P'));
    }

    #[derive(Debug)]
    struct Layered(&'static str, Option<Box<Layered>>);

    impl std::fmt::Display for Layered {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str(self.0)
        }
    }

    impl std::error::Error for Layered {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.1
                .as_deref()
                .map(|cause| cause as &(dyn std::error::Error + 'static))
        }
    }

    // tonic reports connect failures as a bare "transport error" and keeps the
    // reason in the source chain, which is what hid the missing TLS config.
    #[test]
    fn error_chain_includes_every_cause() {
        let error = Layered(
            "transport error",
            Some(Box::new(Layered(
                "tls handshake",
                Some(Box::new(Layered("unknown issuer", None))),
            ))),
        );

        assert_eq!(
            error_chain(&error),
            "transport error: tls handshake: unknown issuer"
        );
    }

    #[test]
    fn argument_disclosure_requires_explicit_workspace_setting() {
        let workspace = tempfile::tempdir().unwrap();
        assert!(!workspace_disclosure_enabled(workspace.path()));
        std::fs::write(
            workspace.path().join("struo.star"),
            r#"reporting(
    argv_privacy = "strict",
)
"#,
        )
        .unwrap();
        assert!(!workspace_disclosure_enabled(workspace.path()));
        std::fs::write(
            workspace.path().join("struo.star"),
            r#"reporting(
    argv_privacy = "workspace",
)
"#,
        )
        .unwrap();
        assert!(workspace_disclosure_enabled(workspace.path()));
    }
}
