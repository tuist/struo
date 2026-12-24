use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::sync::Arc;

use futures::StreamExt as _;

use super::http_policy::{self, Response};
use super::{append, check_size, failed, verify, IntegrityHasher, StagedResponse};
use crate::execute::download::redacted_url;
use crate::{Error, ExecutionPermit, Integrity, RemoteIoLimits, Result};

pub(super) const MAX_HEADER_BYTES: usize = 64 * 1024;

pub(super) fn validate_headers(
    request: &BTreeMap<String, String>,
    retained: &[String],
) -> Result<()> {
    if request.len() > 128 || retained.len() > 128 {
        return Err(failed("HTTP header count exceeds 128"));
    }
    let mut bytes = 0;
    for name in request.keys().chain(retained) {
        let parsed = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| failed("invalid HTTP header name"))?;
        if parsed.as_str() != name || name.len() > 256 {
            return Err(failed(
                "HTTP header names must be lowercase and at most 256 bytes",
            ));
        }
        if matches!(
            name.as_str(),
            "authorization"
                | "proxy-authorization"
                | "cookie"
                | "set-cookie"
                | "x-api-key"
                | "api-key"
        ) {
            return Err(failed(
                "credential headers must not be declared or retained",
            ));
        }
        bytes += name.len();
    }
    if retained.windows(2).any(|names| names[0] >= names[1]) {
        return Err(failed(
            "retained HTTP header names must be sorted and unique",
        ));
    }
    for (name, value) in request {
        if matches!(
            name.as_str(),
            "host"
                | "connection"
                | "transfer-encoding"
                | "content-length"
                | "upgrade"
                | "te"
                | "trailer"
                | "keep-alive"
                | "proxy-connection"
        ) {
            return Err(failed(
                "HTTP routing and transport headers cannot be overridden",
            ));
        }
        reqwest::header::HeaderValue::from_str(value)
            .map_err(|_| failed("invalid HTTP request header value"))?;
        bytes += value.len();
    }
    if bytes > MAX_HEADER_BYTES {
        return Err(failed("HTTP header declaration exceeds 64 KiB"));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn http(
    mut url: reqwest::Url,
    staged: Arc<StagedResponse>,
    bound: u64,
    allow_not_found: bool,
    capture_errors: bool,
    follow_redirects: bool,
    integrity: Option<&Integrity>,
    authorization_env: Option<&str>,
    request_headers: &BTreeMap<String, String>,
    response_headers: &[String],
    deadline: tokio::time::Instant,
    limits: RemoteIoLimits,
    lease: Option<&ExecutionPermit>,
) -> Result<Response> {
    let client = http_policy::client()?;
    let mut authorization = http_policy::authorization(authorization_env)?;
    let mut redirects = 0;
    let response = loop {
        let mut request = client.get(url.clone());
        for (name, value) in request_headers {
            request = request.header(name, value);
        }
        if let Some(value) = &authorization {
            request = request.header(reqwest::header::AUTHORIZATION, value);
        }
        let response = match tokio::time::timeout_at(
            deadline.min(tokio::time::Instant::now() + limits.stall_timeout),
            crate::execute::origin_gate::send(&url, request),
        )
        .await
        {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => return http_policy::transport_error(&error, capture_errors, None),
            Err(_) if capture_errors => return Ok(Response::error("timeout", None)),
            Err(_) if tokio::time::Instant::now() >= deadline => {
                return Err(Error::Timeout(limits.artifact_download_timeout))
            }
            Err(_) => return Err(stalled(limits)),
        };
        if follow_redirects {
            if let Some(next) = http_policy::redirect(&response, &url, redirects)? {
                if next.origin() != url.origin() {
                    authorization = None;
                }
                url = next;
                redirects += 1;
                continue;
            }
        }
        break response;
    };
    let status = response.status().as_u16();
    let mut result = Response {
        found: false,
        headers: http_policy::headers(&response, response_headers)?,
        http_status: capture_errors.then_some(status),
        error_kind: None,
    };
    if status == 404 && allow_not_found || capture_errors && matches!(status, 404 | 410) {
        return Ok(result);
    }
    if status != 200 {
        let limited = http_policy::request_limited(&response);
        if capture_errors && (limited || !matches!(status, 401 | 403 | 407)) {
            result.error_kind = Some("http");
            return Ok(result);
        }
        return Err(http_policy::refusal(&response, limited, authorization_env));
    }
    let declared = response.content_length();
    check_size(declared.unwrap_or(0), bound)?;
    let mut stream = response.bytes_stream();
    let mut size = 0_u64;
    let mut hasher = integrity.map(|pin| IntegrityHasher::new(pin.algorithm));
    loop {
        let chunk = match tokio::time::timeout_at(
            deadline.min(tokio::time::Instant::now() + limits.stall_timeout),
            stream.next(),
        )
        .await
        {
            Ok(None) => break,
            Ok(Some(Ok(chunk))) => chunk,
            Ok(Some(Err(error))) => {
                return http_policy::transport_error(&error, capture_errors, Some(status))
            }
            Err(_) if capture_errors => return Ok(Response::error("timeout", Some(status))),
            Err(_) if tokio::time::Instant::now() >= deadline => {
                return Err(Error::Timeout(limits.artifact_download_timeout))
            }
            Err(_) => return Err(stalled(limits)),
        };
        size = size
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| failed("response size overflow"))?;
        check_size(size, bound)?;
        if declared.is_some_and(|length| size > length) {
            return Err(failed("response exceeds its declared length"));
        }
        if let Some(hasher) = &mut hasher {
            hasher.update(&chunk);
        }
        tokio::time::timeout_at(deadline, append(Arc::clone(&staged), chunk, lease))
            .await
            .map_err(|_| Error::Timeout(limits.artifact_download_timeout))??;
    }
    if declared.is_some_and(|length| length != size) {
        return Err(failed("response does not match its declared length"));
    }
    verify(&redacted_url(&url), hasher, integrity)?;
    result.found = true;
    Ok(result)
}

pub(super) async fn file(
    path: PathBuf,
    staged: Arc<StagedResponse>,
    bound: u64,
    allow_not_found: bool,
    integrity: Option<&Integrity>,
    deadline: tokio::time::Instant,
    lease: Option<&ExecutionPermit>,
) -> Result<bool> {
    let integrity = integrity.cloned();
    super::super::spawn_admitted(lease, move || {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let mut source = match options.open(&path) {
            Ok(source) => source,
            // Windows reports a directory opened with a trailing separator as
            // not found.
            Err(error)
                if allow_not_found
                    && error.kind() == std::io::ErrorKind::NotFound
                    && !path.is_dir() =>
            {
                return Ok(false)
            }
            Err(_) => return Err(failed("opening source file failed")),
        };
        let metadata = source
            .metadata()
            .map_err(|_| failed("reading source metadata failed"))?;
        if !metadata.is_file() {
            return Err(failed("source must be a regular file"));
        }
        check_size(metadata.len(), bound)?;
        let mut buffer = vec![0_u8; 64 * 1024];
        let mut size = 0_u64;
        let mut hasher = integrity
            .as_ref()
            .map(|pin| IntegrityHasher::new(pin.algorithm));
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(failed("source file transfer deadline exceeded"));
            }
            let length = source
                .read(&mut buffer)
                .map_err(|_| failed("reading source file failed"))?;
            if length == 0 {
                break;
            }
            size = size
                .checked_add(length as u64)
                .ok_or_else(|| failed("response size overflow"))?;
            check_size(size, bound)?;
            if let Some(hasher) = &mut hasher {
                hasher.update(&buffer[..length]);
            }
            staged
                .with_body(|mut body| body.write_all(&buffer[..length]))
                .map_err(|_| failed("writing response body failed"))?;
        }
        verify("source file", hasher, integrity.as_ref())?;
        Ok(true)
    })
    .await
    .map_err(|_| failed("source file transfer task failed"))?
}

fn stalled(limits: RemoteIoLimits) -> Error {
    Error::ExecutorStalled {
        executor: crate::Executor::Local.name().to_string(),
        phase: "fetch_response",
        timeout: limits.stall_timeout,
    }
}
