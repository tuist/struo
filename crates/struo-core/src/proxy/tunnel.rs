use std::sync::Arc;

use base64::Engine as _;
use http::{Request, Response, StatusCode};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use super::address::{normalize_host, resolve_allowed};
use super::audit::{ProxyAuditRecord, ProxyRequestKind};
use super::server::{refuse, text, ProxyBody, Shared};
use super::sni;

const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

pub(super) async fn handle(request: Request<Incoming>, shared: Arc<Shared>) -> Response<ProxyBody> {
    let authority = request.uri().authority().cloned();
    let target = authority.as_ref().map_or_default(ToString::to_string);
    let mut record = ProxyAuditRecord::new(ProxyRequestKind::Tunnel, target);
    record.method = Some("CONNECT".into());
    if !authorized(&request, &shared) {
        return refuse(
            &shared,
            record,
            StatusCode::PROXY_AUTHENTICATION_REQUIRED,
            "the request does not carry this step's proxy token; use the proxy URL the step was given".into(),
        );
    }
    if let Err(reason) = shared.ledger.admit_request() {
        return refuse(&shared, record, StatusCode::TOO_MANY_REQUESTS, reason);
    }
    let Some((host, port)) = authority
        .as_ref()
        .and_then(|authority| Some((normalize_host(authority.host()), authority.port_u16()?)))
    else {
        return refuse(
            &shared,
            record,
            StatusCode::BAD_REQUEST,
            "CONNECT needs a host and port".into(),
        );
    };
    let Some(entry) = shared
        .allow
        .iter()
        .find(|entry| normalize_host(&entry.host) == host && entry.port == port)
    else {
        let allowed: Vec<String> = shared
            .allow
            .iter()
            .map(|entry| format!("{}:{}", entry.host, entry.port))
            .collect();
        return refuse(
            &shared,
            record,
            StatusCode::FORBIDDEN,
            format!(
                "`{host}:{port}` is not on this step's allowlist ({}); a module adds hosts to it",
                if allowed.is_empty() {
                    "empty".into()
                } else {
                    allowed.join(", ")
                }
            ),
        );
    };
    let addresses = match resolve_allowed(&host, port, entry.allow_private).await {
        Ok(addresses) => addresses,
        Err(reason) => return refuse(&shared, record, StatusCode::FORBIDDEN, reason),
    };
    let connected = tokio::time::timeout_at(shared.ledger.deadline(), connect(&addresses)).await;
    let upstream = match connected {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => {
            return refuse(
                &shared,
                record,
                StatusCode::BAD_GATEWAY,
                format!("connecting to `{host}:{port}` failed: {error}"),
            );
        }
        Err(_) => {
            return refuse(
                &shared,
                record,
                StatusCode::GATEWAY_TIMEOUT,
                shared.ledger.time_up(),
            )
        }
    };

    record.status = Some(200);
    let index = shared.ledger.record(record);
    let slot = request
        .extensions()
        .get::<Arc<tokio::sync::OwnedSemaphorePermit>>()
        .cloned();
    tokio::spawn(async move {
        run(request, upstream, host, shared, index).await;
        drop(slot);
    });
    Response::new(text(String::new()))
}

/// Runs an accepted tunnel until either side closes it, the step's time runs
/// out, or the proxy stops.
async fn run(
    request: Request<Incoming>,
    upstream: TcpStream,
    host: String,
    shared: Arc<Shared>,
    index: usize,
) {
    let outcome = async {
        let upgraded = hyper::upgrade::on(request)
            .await
            .map_err(|error| error.to_string())?;
        splice(TokioIo::new(upgraded), upstream, &host, &shared, index).await
    };
    let ended = tokio::select! {
        () = shared.cancel.cancelled() => Err("the step ended".to_string()),
        ended = tokio::time::timeout_at(shared.ledger.deadline(), outcome) => {
            ended.unwrap_or_else(|_| Err(shared.ledger.time_up()))
        }
    };
    if let Err(reason) = ended {
        shared
            .ledger
            .update(index, |record| record.refused = Some(reason));
    }
}

fn authorized(request: &Request<Incoming>, shared: &Shared) -> bool {
    let Some(header) = request.headers().get(http::header::PROXY_AUTHORIZATION) else {
        return false;
    };
    let Some(encoded) = header
        .to_str()
        .ok()
        .and_then(|value| value.strip_prefix("Basic "))
    else {
        return false;
    };
    let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(encoded.trim()) else {
        return false;
    };
    let decoded = String::from_utf8_lossy(&decoded);
    decoded
        .split_once(':')
        .is_some_and(|(_, password)| shared.token_matches(password))
}

/// Tries each checked address in turn, giving each a bounded time so one
/// unreachable address can't hold the tunnel until the step's deadline.
async fn connect(addresses: &[std::net::SocketAddr]) -> std::io::Result<TcpStream> {
    let mut last = None;
    for address in addresses {
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(error)) => last = Some(error),
            Err(_) => last = Some(std::io::Error::other(format!("{address} did not answer"))),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no address to connect to")))
}

/// Checks the `ClientHello`'s server name, then copies bytes both ways while
/// charging them to the step.
async fn splice<C>(
    client: C,
    upstream: TcpStream,
    host: &str,
    shared: &Shared,
    index: usize,
) -> Result<(), String>
where
    C: AsyncRead + AsyncWrite + Unpin,
{
    let (mut client_read, mut client_write) = tokio::io::split(client);
    let (mut upstream_read, mut upstream_write) = upstream.into_split();

    let mut hello = Vec::new();
    let read_hello = async {
        let record_len = loop {
            if let Some(len) = sni::record_len(&hello)? {
                break len;
            }
            read_more(&mut client_read, &mut hello).await?;
        };
        while hello.len() < record_len {
            read_more(&mut client_read, &mut hello).await?;
        }
        Ok::<_, String>(record_len)
    };
    let record_len = tokio::time::timeout(CONNECT_TIMEOUT, read_hello)
        .await
        .map_err(|_| "the TLS ClientHello did not arrive".to_string())??;
    let ip_host = host.parse::<std::net::IpAddr>().is_ok();
    match sni::server_name(&hello[..record_len])? {
        Some(name) if normalize_host(&name) == host => {}
        None if ip_host => {}
        Some(name) => {
            return Err(format!(
                "the TLS server name `{name}` does not match the tunnel's host `{host}`"
            ))
        }
        None => {
            return Err(format!(
                "the TLS ClientHello names no server; it must name `{host}`"
            ))
        }
    }

    charge_sent(shared, index, hello.len())?;
    upstream_write
        .write_all(&hello)
        .await
        .map_err(|error| error.to_string())?;

    let outbound = async {
        let mut buffer = vec![0; 16 * 1024];
        loop {
            let read = client_read
                .read(&mut buffer)
                .await
                .map_err(|error| error.to_string())?;
            if read == 0 {
                let _ = upstream_write.shutdown().await;
                return Ok::<_, String>(());
            }
            charge_sent(shared, index, read)?;
            upstream_write
                .write_all(&buffer[..read])
                .await
                .map_err(|error| error.to_string())?;
        }
    };
    let inbound = async {
        let mut buffer = vec![0; 16 * 1024];
        loop {
            let read = upstream_read
                .read(&mut buffer)
                .await
                .map_err(|error| error.to_string())?;
            if read == 0 {
                let _ = client_write.shutdown().await;
                return Ok::<_, String>(());
            }
            let len = read as u64;
            shared
                .ledger
                .update(index, |record| record.bytes_received += len);
            shared.ledger.add_received(len)?;
            client_write
                .write_all(&buffer[..read])
                .await
                .map_err(|error| error.to_string())?;
        }
    };
    tokio::try_join!(outbound, inbound).map(|_| ())
}

async fn read_more<R: AsyncRead + Unpin>(
    reader: &mut R,
    buffer: &mut Vec<u8>,
) -> Result<(), String> {
    let mut chunk = [0; 4096];
    let want = (sni::MAX_RECORD - buffer.len()).min(chunk.len());
    let read = reader
        .read(&mut chunk[..want])
        .await
        .map_err(|error| error.to_string())?;
    if read == 0 {
        return Err("the tunnel closed before the TLS ClientHello arrived".into());
    }
    buffer.extend_from_slice(&chunk[..read]);
    Ok(())
}

fn charge_sent(shared: &Shared, index: usize, len: usize) -> Result<(), String> {
    let len = len as u64;
    shared
        .ledger
        .update(index, |record| record.bytes_sent += len);
    shared.ledger.add_sent(len)
}
