use std::sync::Arc;

use bytes::Bytes;
use futures::StreamExt;
use http::{Request, Response, StatusCode};
use http_body_util::{BodyExt, StreamBody};
use hyper::body::{Frame, Incoming};
use serde_json::Value;

use super::audit::{ProxyAuditRecord, ProxyRequestKind};
use super::policy::{is_get_only, is_hop_by_hop, BodyPolicy, UpstreamPolicy};
use super::server::{refuse, ProxyBody, Shared};

const METHOD_OVERRIDES: &[&str] = &[
    "x-http-method-override",
    "x-http-method",
    "x-method-override",
];

/// Whether `path` could step outside the prefix it seems to match: a `..`
/// segment, an encoded dot or slash, a backslash, or an empty segment.
pub(super) fn unsafe_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains('\\')
        || path.contains("//")
        || path
            .split('/')
            .any(|segment| segment == ".." || segment == ".")
}

fn prefix_matches(path: &str, prefix: &str) -> bool {
    let prefix = prefix.trim_end_matches('/');
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

type Refusal = (StatusCode, String);

pub(super) async fn handle(request: Request<Incoming>, shared: Arc<Shared>) -> Response<ProxyBody> {
    let path = request.uri().path().to_owned();
    let mut segments = path.strip_prefix('/').unwrap_or(&path).splitn(3, '/');
    let token = segments.next().unwrap_or_default().to_owned();
    let name = segments.next().unwrap_or_default().to_owned();
    let rest = format!("/{}", segments.next().unwrap_or_default());

    let mut record = ProxyAuditRecord::new(ProxyRequestKind::Upstream, name.clone());
    record.method = Some(request.method().to_string());
    record.path = Some(rest.clone());
    if !shared.token_matches(&token) {
        record.target = String::new();
        record.path = None;
        return refuse(
            &shared,
            record,
            StatusCode::PROXY_AUTHENTICATION_REQUIRED,
            "the request does not carry this step's proxy token; use the upstream URL the step was given".into(),
        );
    }
    if let Err(reason) = shared.ledger.admit_request() {
        return refuse(&shared, record, StatusCode::TOO_MANY_REQUESTS, reason);
    }
    let sent = match prepare(request, &shared, &name, &rest, &mut record).await {
        Ok(prepared) => tokio::time::timeout_at(shared.ledger.deadline(), prepared.send()).await,
        Err((status, reason)) => return refuse(&shared, record, status, reason),
    };
    match sent {
        Ok(Ok(response)) => relay(response, shared, record),
        Ok(Err(error)) => {
            let reason = format!("reaching upstream `{name}` failed: {}", without_url(&error));
            refuse(&shared, record, StatusCode::BAD_GATEWAY, reason)
        }
        Err(_) => {
            let reason = shared.ledger.time_up();
            refuse(&shared, record, StatusCode::GATEWAY_TIMEOUT, reason)
        }
    }
}

/// Checks the request against the upstream's policy and the step's budgets,
/// and builds the request to forward, carrying the credential.
async fn prepare(
    request: Request<Incoming>,
    shared: &Shared,
    name: &str,
    rest: &str,
    record: &mut ProxyAuditRecord,
) -> Result<reqwest::RequestBuilder, Refusal> {
    let forbidden = |reason| (StatusCode::FORBIDDEN, reason);
    let over_budget = |reason| (StatusCode::PAYLOAD_TOO_LARGE, reason);
    let Some((upstream, client)) = shared
        .upstreams
        .iter()
        .find(|(upstream, _)| upstream.name == name)
    else {
        let names: Vec<&str> = shared
            .upstreams
            .iter()
            .map(|(upstream, _)| upstream.name.as_str())
            .collect();
        return Err((
            StatusCode::NOT_FOUND,
            format!(
                "no upstream named `{name}`; this step has: {}",
                names.join(", ")
            ),
        ));
    };
    check_request(upstream, &request, rest).map_err(forbidden)?;

    let (parts, mut body) = request.into_parts();
    let head = parts
        .uri
        .path_and_query()
        .map_or(0, |path| path.as_str().len())
        + parts
            .headers
            .iter()
            .map(|(header, value)| header.as_str().len() + value.len())
            .sum::<usize>();
    record.bytes_sent = head as u64;
    shared.ledger.add_sent(head as u64).map_err(over_budget)?;
    // Each frame is charged as it arrives, so concurrent requests together
    // hold at most the step's send budget in memory.
    let mut collected = Vec::new();
    let read = tokio::time::timeout_at(shared.ledger.deadline(), async {
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|error| {
                (
                    StatusCode::BAD_REQUEST,
                    format!("reading the request body failed: {error}"),
                )
            })?;
            if let Ok(data) = frame.into_data() {
                record.bytes_sent += data.len() as u64;
                shared
                    .ledger
                    .add_sent(data.len() as u64)
                    .map_err(over_budget)?;
                collected.extend_from_slice(&data);
            }
        }
        Ok(())
    })
    .await;
    match read {
        Ok(result) => result?,
        Err(_) => return Err((StatusCode::REQUEST_TIMEOUT, shared.ledger.time_up())),
    }
    let body = Bytes::from(collected);
    if is_get_only(&upstream.methods) && !body.is_empty() {
        return Err(forbidden(format!(
            "upstream `{name}` only reads, so requests carry no body"
        )));
    }
    if let Some(policy) = &upstream.body {
        check_body(policy, &body).map_err(forbidden)?;
    }

    let mut url = format!("{}{}", upstream.url.trim_end_matches('/'), rest);
    if let Some(query) = parts.uri.query() {
        url.push('?');
        url.push_str(query);
    }
    let mut headers = http::HeaderMap::new();
    for (header, value) in &parts.headers {
        let lower = header.as_str();
        if !is_hop_by_hop(lower)
            && !METHOD_OVERRIDES.contains(&lower)
            && !lower.eq_ignore_ascii_case(&upstream.header)
        {
            headers.append(header, value.clone());
        }
    }
    let header = http::HeaderName::from_bytes(upstream.header.as_bytes());
    let credential =
        http::HeaderValue::from_str(&upstream.value.replace("{secret}", upstream.secret.expose()));
    let (Ok(header), Ok(mut credential)) = (header, credential) else {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "the upstream credential header is invalid".into(),
        ));
    };
    credential.set_sensitive(true);
    headers.insert(header, credential);
    Ok(client
        .request(parts.method, &url)
        .headers(headers)
        .body(body))
}

/// Streams the upstream's response back, charging its headers and each chunk
/// to the step and ending it at the step's deadline.
fn relay(
    response: reqwest::Response,
    shared: Arc<Shared>,
    mut record: ProxyAuditRecord,
) -> Response<ProxyBody> {
    record.status = Some(response.status().as_u16());
    let head: usize = response
        .headers()
        .iter()
        .map(|(header, value)| header.as_str().len() + value.len())
        .sum();
    record.bytes_received = head as u64;
    let charged = shared.ledger.add_received(head as u64);
    let index = shared.ledger.record(record);
    if let Err(reason) = charged {
        shared
            .ledger
            .update(index, |record| record.refused = Some(reason.clone()));
        let mut refused = Response::new(super::server::text(format!(
            "struo proxy refused this request: {reason}\n"
        )));
        *refused.status_mut() = StatusCode::BAD_GATEWAY;
        return refused;
    }
    let mut builder = Response::builder().status(response.status());
    for (header, value) in response.headers() {
        if !is_hop_by_hop(header.as_str()) {
            builder = builder.header(header, value);
        }
    }
    let deadline = shared.ledger.deadline();
    let stream_shared = shared;
    let chunks = Box::pin(response.bytes_stream());
    let stream = futures::stream::unfold(Some(chunks), move |chunks| {
        let shared = Arc::clone(&stream_shared);
        async move {
            let mut chunks = chunks?;
            let failed = |reason: String| {
                shared
                    .ledger
                    .update(index, |record| record.refused = Some(reason.clone()));
                Some((Err(std::io::Error::other(reason)), None))
            };
            let chunk = match tokio::time::timeout_at(deadline, chunks.next()).await {
                Err(_) => return failed(shared.ledger.time_up()),
                Ok(None) => return None,
                Ok(Some(Err(error))) => {
                    return failed(format!("reading upstream failed: {}", without_url(&error)))
                }
                Ok(Some(Ok(chunk))) => chunk,
            };
            let len = chunk.len() as u64;
            shared
                .ledger
                .update(index, |record| record.bytes_received += len);
            if let Err(reason) = shared.ledger.add_received(len) {
                return failed(reason);
            }
            Some((Ok(Frame::data(chunk)), Some(chunks)))
        }
    });
    builder
        .body(BodyExt::boxed(StreamBody::new(stream)))
        .unwrap_or_else(|_| Response::new(super::server::text(String::new())))
}

fn check_request(
    upstream: &UpstreamPolicy,
    request: &Request<Incoming>,
    rest: &str,
) -> Result<(), String> {
    let name = &upstream.name;
    if !upstream
        .methods
        .iter()
        .any(|method| method == request.method().as_str())
    {
        return Err(format!(
            "upstream `{name}` allows {}, not {}",
            upstream.methods.join(", "),
            request.method()
        ));
    }
    if unsafe_path(rest) {
        return Err(format!(
            "the path `{rest}` contains `..`, an encoded separator, or an empty segment"
        ));
    }
    if !upstream
        .path_prefixes
        .iter()
        .any(|prefix| prefix_matches(rest, prefix))
    {
        return Err(format!(
            "upstream `{name}` allows paths under {}, not `{rest}`",
            upstream.path_prefixes.join(", ")
        ));
    }
    if upstream.body.is_some()
        && request
            .headers()
            .contains_key(http::header::CONTENT_ENCODING)
    {
        return Err(format!(
            "upstream `{name}` checks request bodies, so they can't be compressed"
        ));
    }
    Ok(())
}

/// Checks a JSON body against the upstream's allowlist.
fn check_body(policy: &BodyPolicy, body: &Bytes) -> Result<(), String> {
    if body.is_empty() {
        return Ok(());
    }
    serde_json::from_slice::<UniqueKeys>(body).map_err(|error| {
        if error.is_data() {
            format!("the request body {error}")
        } else {
            "the request body is not JSON".to_string()
        }
    })?;
    let value: Value =
        serde_json::from_slice(body).map_err(|_| "the request body is not JSON".to_string())?;
    let Value::Object(fields) = &value else {
        return Err("the request body is not a JSON object".into());
    };
    if let Some(field) = fields.keys().find(|field| !policy.fields.contains(field)) {
        return Err(format!(
            "the request body field `{field}` is not allowed; allowed fields: {}",
            policy.fields.join(", ")
        ));
    }
    for rule in &policy.values {
        let segments: Vec<&str> = rule.path.split('.').collect();
        check_values(&value, &segments, rule)?;
    }
    Ok(())
}

fn check_values(
    value: &Value,
    segments: &[&str],
    rule: &super::policy::BodyValueRule,
) -> Result<(), String> {
    let Some((segment, rest)) = segments.split_first() else {
        return match value {
            Value::String(found) if rule.allowed.contains(found) => Ok(()),
            Value::String(found) => Err(format!(
                "`{}` may be {}, not `{found}`",
                rule.path,
                rule.allowed.join(", ")
            )),
            _ => Err(format!("`{}` must be a string", rule.path)),
        };
    };
    let (field, each) = match segment.strip_suffix("[]") {
        Some(field) => (field, true),
        None => (*segment, false),
    };
    let Value::Object(object) = value else {
        return Err(format!("`{}` expects an object at `{field}`", rule.path));
    };
    let Some(child) = object.get(field) else {
        return Ok(());
    };
    if !each {
        return check_values(child, rest, rule);
    }
    let Value::Array(items) = child else {
        return Err(format!("`{}` expects `{field}` to be an array", rule.path));
    };
    items
        .iter()
        .try_for_each(|item| check_values(item, rest, rule))
}

/// The error without the request URL, which carries no secret but is noise.
fn without_url(error: &reqwest::Error) -> String {
    let mut error = error.to_string();
    if let Some(start) = error.find(" for url (") {
        error.truncate(start);
    }
    error
}

/// Walks a JSON document and fails on a repeated object key. `Value` keeps
/// the last of two equal keys, while an upstream may act on the first, so
/// the body check would read a different request than the upstream.
struct UniqueKeys;

impl<'de> serde::Deserialize<'de> for UniqueKeys {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueKeys)
    }
}

impl<'de> serde::de::Visitor<'de> for UniqueKeys {
    type Value = Self;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("JSON")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        let mut seen = std::collections::HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                return Err(serde::de::Error::custom(format!(
                    "repeats the field `{key}`"
                )));
            }
            map.next_value::<UniqueKeys>()?;
        }
        Ok(self)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<UniqueKeys>()?.is_some() {}
        Ok(self)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }
}
