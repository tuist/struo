//! A fake GitHub Actions token service and `OAuth` authorization server.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::response::Response;
use base64::Engine as _;

use super::IdentitySource;

#[derive(Default)]
pub(crate) struct Recorded {
    /// The `audience` of every identity token request.
    pub audiences: Vec<String>,
    /// The form of every token endpoint request.
    pub forms: Vec<BTreeMap<String, String>>,
    /// Status and body the token endpoint answers instead of a token.
    pub refuse: Option<(u16, String)>,
    /// Issuer the metadata names instead of the real one.
    pub metadata_issuer: Option<String>,
    /// Token endpoint the metadata advertises instead of `<url>/token`.
    pub metadata_token_endpoint: Option<String>,
    /// When true, `/.well-known/oauth-authorization-server` returns 404 and
    /// `/.well-known/openid-configuration` serves the metadata instead.
    pub openid_discovery_only: bool,
    /// `grant_types_supported` in the metadata.
    pub grants: Option<Vec<String>>,
    /// Lifetime of minted identity tokens, in seconds; an hour by default.
    pub lifetime: Option<u64>,
}

pub(crate) struct FakeIssuer {
    pub url: String,
    pub recorded: Arc<Mutex<Recorded>>,
}

impl FakeIssuer {
    pub(crate) async fn start() -> Self {
        let recorded = Arc::new(Mutex::new(Recorded::default()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = axum::Router::new()
            .fallback(handle)
            .with_state((Arc::clone(&recorded), url.clone()));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { url, recorded }
    }

    pub(crate) fn source(&self) -> IdentitySource {
        IdentitySource::GitHubActions {
            request_url: format!("{}/github", self.url),
            request_token: "request-token".into(),
        }
    }
}

/// An unsigned JWT that expires in `lifetime` seconds.
pub(crate) fn jwt(n: usize, lifetime: u64) -> String {
    let encode = |json: String| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
    let exp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + lifetime;
    format!(
        "{}.{}.sig",
        encode(r#"{"alg":"none"}"#.into()),
        encode(format!(r#"{{"exp":{exp},"n":{n}}}"#))
    )
}

fn json(status: u16, body: String) -> Response {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap()
}

fn decode_form(body: &str) -> BTreeMap<String, String> {
    let decode = |text: &str| {
        let bytes = text.replace('+', " ").into_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
                out.push(u8::from_str_radix(hex, 16).unwrap());
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    };
    body.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(name), decode(value))
        })
        .collect()
}

async fn handle(
    State((recorded, url)): State<(Arc<Mutex<Recorded>>, String)>,
    request: Request,
) -> Response {
    let path = request.uri().path().to_string();
    let query = request.uri().query().unwrap_or_default().to_string();
    match path.as_str() {
        "/github" => {
            let authorized = request
                .headers()
                .get("authorization")
                .is_some_and(|value| value == "Bearer request-token");
            if !authorized {
                return json(401, "{}".into());
            }
            let audience = decode_form(&query).remove("audience").unwrap_or_default();
            let mut recorded = recorded.lock().unwrap();
            recorded.audiences.push(audience);
            let token = jwt(recorded.audiences.len(), recorded.lifetime.unwrap_or(3600));
            json(200, format!(r#"{{"value":"{token}"}}"#))
        }
        "/.well-known/oauth-authorization-server" | "/.well-known/openid-configuration" => {
            let recorded = recorded.lock().unwrap();
            if path == "/.well-known/oauth-authorization-server" && recorded.openid_discovery_only {
                return json(404, "{}".into());
            }
            let issuer = recorded.metadata_issuer.clone().unwrap_or(url.clone());
            let token_endpoint = recorded
                .metadata_token_endpoint
                .clone()
                .unwrap_or_else(|| format!("{url}/token"));
            let grants = recorded.grants.as_ref().map_or_else(String::new, |grants| {
                format!(r#","grant_types_supported":{grants:?}"#)
            });
            json(
                200,
                format!(r#"{{"issuer":"{issuer}","token_endpoint":"{token_endpoint}"{grants}}}"#),
            )
        }
        "/token" => {
            let body = to_bytes(request.into_body(), usize::MAX).await.unwrap();
            let mut recorded = recorded.lock().unwrap();
            recorded
                .forms
                .push(decode_form(std::str::from_utf8(&body).unwrap()));
            if let Some((status, body)) = recorded.refuse.clone() {
                return json(status, body);
            }
            let n = recorded.forms.len();
            json(
                200,
                format!(
                    r#"{{"access_token":"access-{n}","token_type":"Bearer","expires_in":3600}}"#
                ),
            )
        }
        _ => json(404, "{}".into()),
    }
}
