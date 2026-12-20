use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;

use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_util::rt::{TokioIo, TokioTimer};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::audit::{Ledger, ProxyAuditRecord};
use super::policy::{AllowedHost, ProxyError, ProxyPolicy, UpstreamPolicy};
use super::{tunnel, upstream};

pub(super) type ProxyBody = BoxBody<Bytes, std::io::Error>;

/// Open connections one step may hold, so a sandbox can't exhaust the loop
/// host's file descriptors.
const MAX_CONNECTIONS: usize = 256;

pub(super) struct Shared {
    pub(super) address: SocketAddr,
    pub(super) token: String,
    pub(super) upstreams: Vec<(UpstreamPolicy, reqwest::Client)>,
    pub(super) allow: Vec<AllowedHost>,
    pub(super) ledger: Ledger,
    pub(super) cancel: CancellationToken,
}

impl Shared {
    pub(super) fn token_matches(&self, candidate: &str) -> bool {
        bool::from(self.token.as_bytes().ct_eq(candidate.as_bytes()))
    }
}

/// A running proxy for one step. Dropping it closes the listener and every
/// open request and tunnel.
pub struct StepProxy {
    address: SocketAddr,
    shared: Arc<Shared>,
}

impl StepProxy {
    /// Starts a proxy on a loopback port with a fresh token.
    pub async fn start(policy: ProxyPolicy) -> Result<Self, ProxyError> {
        policy.validate()?;
        let upstreams = policy
            .upstreams
            .into_iter()
            .map(|upstream| {
                let client = reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .dns_resolver(super::address::PolicyResolver {
                        allow_private: upstream.allow_private,
                    })
                    .build()
                    .map_err(|error| {
                        ProxyError::Invalid(format!("building the upstream client failed: {error}"))
                    })?;
                Ok((upstream, client))
            })
            .collect::<Result<_, ProxyError>>()?;
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let shared = Arc::new(Shared {
            address,
            token,
            upstreams,
            allow: policy.allow,
            ledger: Ledger::new(policy.budgets),
            cancel: CancellationToken::new(),
        });
        tokio::spawn(accept(listener, Arc::clone(&shared)));
        Ok(Self { address, shared })
    }

    /// The base URL a harness uses for upstream `name`, in place of the
    /// service's own URL.
    #[must_use]
    pub fn upstream_url(&self, name: &str) -> Option<String> {
        self.shared
            .upstreams
            .iter()
            .any(|(upstream, _)| upstream.name == name)
            .then(|| format!("http://{}/{}/{name}", self.address, self.shared.token))
    }

    /// The value for `HTTPS_PROXY` and similar variables in the sandbox.
    #[must_use]
    pub fn proxy_url(&self) -> String {
        format!("http://struo:{}@{}", self.shared.token, self.address)
    }

    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Every request so far, refused ones included.
    #[must_use]
    pub fn audit(&self) -> Vec<ProxyAuditRecord> {
        self.shared.ledger.records()
    }

    /// Why the step went over a budget, if it did. The step then fails.
    #[must_use]
    pub fn budget_exceeded(&self) -> Option<String> {
        self.shared.ledger.exceeded()
    }
}

impl Drop for StepProxy {
    fn drop(&mut self) {
        self.shared.cancel.cancel();
    }
}

async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    loop {
        let slot = tokio::select! {
            () = shared.cancel.cancelled() => return,
            slot = Arc::clone(&slots).acquire_owned() => match slot {
                Ok(slot) => slot,
                Err(_) => return,
            },
        };
        let stream = tokio::select! {
            () = shared.cancel.cancelled() => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(_) => continue,
            },
        };
        let shared = Arc::clone(&shared);
        // A tunnel outlives its HTTP connection, so each request carries the
        // connection's slot and a tunnel keeps it until the tunnel closes.
        let slot = Arc::new(slot);
        tokio::spawn(async move {
            let service = hyper::service::service_fn(|mut request: Request<Incoming>| {
                request.extensions_mut().insert(Arc::clone(&slot));
                let shared = Arc::clone(&shared);
                async move { Ok::<_, Infallible>(handle(request, shared).await) }
            });
            let connection = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades();
            tokio::select! {
                () = shared.cancel.cancelled() => {}
                _ = connection => {}
            }
        });
    }
}

async fn handle(request: Request<Incoming>, shared: Arc<Shared>) -> Response<ProxyBody> {
    if request.method() == http::Method::CONNECT {
        tunnel::handle(request, shared).await
    } else if request.uri().scheme().is_some()
        && request.uri().authority().map(http::uri::Authority::as_str)
            != Some(shared.address.to_string().as_str())
    {
        let mut record = ProxyAuditRecord::new(
            super::audit::ProxyRequestKind::Tunnel,
            request
                .uri()
                .authority()
                .map_or_default(ToString::to_string),
        );
        record.method = Some(request.method().to_string());
        refuse(
            &shared,
            record,
            StatusCode::FORBIDDEN,
            "the proxy forwards only HTTPS through CONNECT; use an https URL".into(),
        )
    } else {
        // Clients that honor `HTTP_PROXY` send upstream URLs, which name
        // this proxy, in absolute form.
        upstream::handle(request, shared).await
    }
}

/// Records the refusal and answers with its reason.
pub(super) fn refuse(
    shared: &Shared,
    mut record: ProxyAuditRecord,
    status: StatusCode,
    reason: String,
) -> Response<ProxyBody> {
    let message = format!("struo proxy refused this request: {reason}\n");
    record.status = Some(status.as_u16());
    record.refused = Some(reason);
    shared.ledger.record(record);
    let mut response = Response::new(text(message));
    *response.status_mut() = status;
    if status == StatusCode::PROXY_AUTHENTICATION_REQUIRED {
        response.headers_mut().insert(
            http::header::PROXY_AUTHENTICATE,
            http::HeaderValue::from_static("Basic realm=\"struo\""),
        );
    }
    response
}

pub(super) fn text(body: String) -> ProxyBody {
    Full::new(Bytes::from(body))
        .map_err(|never| match never {})
        .boxed()
}
