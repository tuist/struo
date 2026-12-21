use std::time::Duration;

use crate::{Attribution, SecretValue};

use super::address::{classify, normalize_host, AddressClass};

/// What one step may reach through its proxy.
#[derive(Debug, Clone)]
pub struct ProxyPolicy {
    pub upstreams: Vec<UpstreamPolicy>,
    pub allow: Vec<AllowedHost>,
    pub budgets: ProxyBudgets,
    /// Copied into every audit record.
    pub attribution: Attribution,
}

/// A service the proxy adds a credential for.
#[derive(Debug, Clone)]
pub struct UpstreamPolicy {
    /// The name the sandbox addresses it by, in the upstream's base URL.
    pub name: String,
    /// The service's base URL. Request paths are appended to it.
    pub url: String,
    /// The header that carries the credential.
    pub header: String,
    /// The header value, with `{secret}` where the secret goes, such as
    /// `Bearer {secret}`.
    pub value: String,
    pub secret: SecretValue,
    /// Allowed methods, such as `POST`.
    pub methods: Vec<String>,
    /// Allowed path prefixes after the base URL, matched by whole segments.
    pub path_prefixes: Vec<String>,
    /// Lets the upstream resolve to private or loopback addresses, as an
    /// internal registry needs.
    pub allow_private: bool,
    /// When set, request bodies must be JSON objects that this allows.
    pub body: Option<BodyPolicy>,
}

/// The JSON a request body may carry: top-level fields, and the permitted
/// string values at some paths. Anything else is refused, so a field or tool
/// type a provider adds later is refused until a module lists it.
#[derive(Debug, Clone, Default)]
pub struct BodyPolicy {
    pub fields: Vec<String>,
    pub values: Vec<BodyValueRule>,
}

/// The values allowed at a dot-separated JSON path. `name[]` steps into each
/// item of the array `name`, so `tools[].type` checks every tool's type.
#[derive(Debug, Clone)]
pub struct BodyValueRule {
    pub path: String,
    pub allowed: Vec<String>,
}

/// A host the proxy tunnels to without credentials.
#[derive(Debug, Clone)]
pub struct AllowedHost {
    pub host: String,
    pub port: u16,
    pub allow_private: bool,
}

/// Limits for one step. Exceeding any of them fails the step.
#[derive(Debug, Clone)]
pub struct ProxyBudgets {
    pub max_requests: u64,
    pub max_bytes_sent: u64,
    pub max_bytes_received: u64,
    pub wall_time: Duration,
}

#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    #[error("{0}")]
    Invalid(String),
    #[error("starting the step proxy failed: {0}")]
    Io(#[from] std::io::Error),
}

const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "host",
    "content-length",
];

pub(super) fn is_hop_by_hop(name: &str) -> bool {
    HOP_BY_HOP.contains(&name)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

pub(super) fn is_get_only(methods: &[String]) -> bool {
    methods
        .iter()
        .all(|method| method == "GET" || method == "HEAD")
}

impl UpstreamPolicy {
    fn validate(&self) -> Result<(), ProxyError> {
        let invalid = |message: String| Err(ProxyError::Invalid(message));
        let (upstream, name) = (self, &self.name);
        let url = reqwest::Url::parse(&upstream.url)
            .map_err(|_| ProxyError::Invalid(format!("upstream `{name}` url is not a URL")))?;
        if url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() {
            return invalid(format!(
                "upstream `{name}` url must not carry a query, fragment, or user"
            ));
        }
        let host = url.host_str().unwrap_or_default();
        match url.scheme() {
            "https" => {}
            // Plain HTTP only reaches a service on this machine.
            "http" if upstream.allow_private
                && host
                    .trim_matches(|c| c == '[' || c == ']')
                    .parse()
                    .is_ok_and(|ip| classify(ip) == AddressClass::Loopback) => {}
            _ => {
                return invalid(format!(
                    "upstream `{name}` url must use https; plain http is only for a loopback address with allow_private"
                ))
            }
        }
        if let Ok(ip) = host.trim_matches(|c| c == '[' || c == ']').parse() {
            if !super::address::allowed(classify(ip), upstream.allow_private) {
                return invalid(format!(
                    "upstream `{name}` address {ip} is private, loopback, or link-local"
                ));
            }
        }
        if http::HeaderName::from_bytes(upstream.header.as_bytes()).is_err()
            || is_hop_by_hop(&upstream.header.to_ascii_lowercase())
        {
            return invalid(format!(
                "upstream `{name}` header `{}` can't carry a credential",
                upstream.header
            ));
        }
        if upstream.value.matches("{secret}").count() != 1 {
            return invalid(format!(
                "upstream `{name}` value must contain `{{secret}}` exactly once"
            ));
        }
        if http::HeaderValue::from_str(
            &upstream.value.replace("{secret}", upstream.secret.expose()),
        )
        .is_err()
        {
            return invalid(format!(
                "upstream `{name}` secret can't be sent in a header"
            ));
        }
        if upstream.methods.is_empty()
            || upstream
                .methods
                .iter()
                .any(|method| method.is_empty() || !method.chars().all(|c| c.is_ascii_uppercase()))
        {
            return invalid(format!(
                "upstream `{name}` needs uppercase methods, such as `POST`"
            ));
        }
        if upstream.path_prefixes.is_empty()
            || upstream
                .path_prefixes
                .iter()
                .any(|prefix| !prefix.starts_with('/') || super::upstream::unsafe_path(prefix))
        {
            return invalid(format!(
                "upstream `{name}` needs path prefixes that start with `/`, such as `/v1/messages`"
            ));
        }
        if let Some(body) = &upstream.body {
            if body
                .values
                .iter()
                .any(|rule| rule.path.split('.').any(str::is_empty))
            {
                return invalid(format!(
                    "upstream `{name}` body value paths must be dot-separated fields"
                ));
            }
        }
        Ok(())
    }
}

impl ProxyPolicy {
    pub(super) fn validate(&self) -> Result<(), ProxyError> {
        let invalid = |message: String| Err(ProxyError::Invalid(message));
        for (index, upstream) in self.upstreams.iter().enumerate() {
            let name = &upstream.name;
            if !valid_name(name) {
                return invalid(format!(
                    "upstream name `{name}` must be lowercase letters, digits, `-`, and `_`"
                ));
            }
            if self.upstreams[..index]
                .iter()
                .any(|other| other.name == *name)
            {
                return invalid(format!("upstream `{name}` is declared twice"));
            }
            upstream.validate()?;
        }
        for entry in &self.allow {
            let host = normalize_host(&entry.host);
            if host.is_empty() || host.contains(['/', '@', ' ']) || entry.port == 0 {
                return invalid(format!(
                    "allowlist entry `{}:{}` must be a host and port, such as `index.crates.io:443`",
                    entry.host, entry.port
                ));
            }
        }
        if self.budgets.max_requests == 0 || self.budgets.wall_time.is_zero() {
            return invalid("proxy budgets must allow at least one request and some time".into());
        }
        Ok(())
    }
}
