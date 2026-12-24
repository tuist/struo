use std::collections::BTreeMap;

use super::failed;
use crate::{Error, Result};

pub(super) struct Response {
    pub found: bool,
    pub headers: BTreeMap<String, Vec<String>>,
    pub http_status: Option<u16>,
    pub error_kind: Option<&'static str>,
}

impl Response {
    pub fn local(found: bool) -> Self {
        Self {
            found,
            headers: BTreeMap::new(),
            http_status: None,
            error_kind: None,
        }
    }

    pub fn error(kind: &'static str, http_status: Option<u16>) -> Self {
        Self {
            error_kind: Some(kind),
            http_status,
            ..Self::local(false)
        }
    }
}

pub(super) fn client() -> Result<reqwest::Client> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .referer(false)
        .build()
        .map_err(|_| failed("creating HTTP client failed"))?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

pub(super) fn authorization(
    environment: Option<&str>,
) -> Result<Option<reqwest::header::HeaderValue>> {
    let Some(name) = environment else {
        return Ok(None);
    };
    let value = crate::execute::download::authorization_value(name).ok_or_else(|| {
        failed(format!(
            "authorization_env `{}` is unset or empty",
            crate::execute::download::authorization_variable(name)
        ))
    })?;
    let mut header = reqwest::header::HeaderValue::from_str(&value)
        .map_err(|_| failed("authorization_env contains an invalid header"))?;
    header.set_sensitive(true);
    Ok(Some(header))
}

pub(super) fn headers(
    response: &reqwest::Response,
    selected: &[String],
) -> Result<BTreeMap<String, Vec<String>>> {
    let mut headers = BTreeMap::new();
    let mut bytes = 0;
    let mut count = 0;
    for name in selected {
        let mut values = Vec::new();
        for value in response.headers().get_all(name) {
            bytes += name.len() + value.as_bytes().len();
            count += 1;
            if bytes > super::transfer::MAX_HEADER_BYTES || count > 128 {
                return Err(failed("retained HTTP headers exceed 64 KiB or 128 values"));
            }
            values.push(
                value
                    .to_str()
                    .map_err(|_| failed("retained HTTP header is not text"))?
                    .to_owned(),
            );
        }
        if !values.is_empty() {
            headers.insert(name.clone(), values);
        }
    }
    Ok(headers)
}

/// Whether the server refused because the caller used up its request
/// allowance. Some servers answer that with 403, which otherwise means the
/// caller has no access.
pub(super) fn request_limited(response: &reqwest::Response) -> bool {
    let headers = response.headers();
    match response.status().as_u16() {
        429 => true,
        403 => {
            headers.contains_key(reqwest::header::RETRY_AFTER)
                || headers
                    .get("x-ratelimit-remaining")
                    .is_some_and(|remaining| remaining == "0")
        }
        _ => false,
    }
}

pub(super) fn refusal(
    response: &reqwest::Response,
    limited: bool,
    authorization_env: Option<&str>,
) -> Error {
    let status = response.status().as_u16();
    let url = crate::execute::download::redacted_url(response.url());
    failed(match authorization_env {
        _ if limited => {
            format!("HTTP status {status} from {url}: the server's request limit is used up")
        }
        Some(reference) if status == 401 => format!(
            "HTTP status {status} from {url}: the server rejected the credential in `{}`",
            crate::execute::download::authorization_variable(reference)
        ),
        _ => format!("HTTP status {status} from {url}"),
    })
}

pub(super) fn redirect(
    response: &reqwest::Response,
    previous: &reqwest::Url,
    count: usize,
) -> Result<Option<reqwest::Url>> {
    if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        return Ok(None);
    }
    let Some(location) = response.headers().get(reqwest::header::LOCATION) else {
        return Ok(None);
    };
    let next = previous
        .join(
            location
                .to_str()
                .map_err(|_| failed("invalid redirect target"))?,
        )
        .map_err(|_| failed("invalid redirect target"))?;
    if count >= 9
        || !matches!(next.scheme(), "http" | "https")
        || !next.username().is_empty()
        || next.password().is_some()
        || next.fragment().is_some()
        || previous.scheme() == "https" && next.scheme() != "https"
    {
        return Err(failed("redirect violates response policy"));
    }
    Ok(Some(next))
}

pub(super) fn transport_error(
    error: &reqwest::Error,
    capture: bool,
    status: Option<u16>,
) -> Result<Response> {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(error) = source {
        if error.is::<rustls::Error>() {
            return Err(failed("HTTP TLS policy failed"));
        }
        // Hyper's CONNECT errors have no exported type and hide the HTTP status.
        if matches!(
            error.to_string().as_str(),
            "tunnel error: proxy authorization required"
                | "tunnel error: proxy response headers too long"
                | "tunnel error: missing destination host"
                | "tunnel error: unsuccessful"
        ) {
            return Err(failed("HTTP proxy authentication or tunnel policy failed"));
        }
        source = error
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
            .map(|inner| inner as &(dyn std::error::Error + 'static))
            .or_else(|| error.source());
    }
    if !capture || error.is_redirect() || error.is_builder() {
        return Err(failed("HTTP transport or redirect policy failed"));
    }
    Ok(Response::error(
        if error.is_timeout() {
            "timeout"
        } else {
            "transport"
        },
        status,
    ))
}
