mod auth;
mod cache;
mod file_body;
mod flights;
#[cfg(test)]
pub(crate) mod log_capture;
mod projects;
mod recovery;
pub(crate) mod redact;
mod retry;
mod retry_hint;
mod stall;
mod status;
#[cfg(test)]
pub(crate) mod test_env;

use reqwest::Url;

pub(crate) use flights::Flights;

use crate::{Error, Result};

pub use auth::{TuistAuth, TuistAuthPrompt, TUIST_APP_OAUTH_CLIENT_ID, TUIST_OAUTH_CLIENT_ID_ENV};
pub use cache::{
    AheadDownload, AheadExecution, Executed, TuistCache, TuistExecution, DEFAULT_EXECUTION_TIMEOUT,
};
pub use projects::{ProjectCreateError, RemoteProject, TuistProjects};

const PROVIDER_NAME: &str = "tuist";
const ENDPOINTS_PATH: &str = "api/cache/endpoints";

/// Static request headers, plus a workload identity credential when configured.
pub type ReapiCredentials = (Vec<(String, String)>, Option<crate::OidcCredential>);

/// How to reach a generic Remote Execution API service, such as a Bazel
/// remote cache or remote execution fleet, without Tuist's discovery or login.
#[derive(Clone)]
pub struct ReapiConfig {
    /// gRPC endpoint, such as `grpcs://remote.example.com`.
    pub url: String,
    /// REAPI instance name sent with every request; empty by default.
    pub instance_name: String,
    /// gRPC metadata sent with every request, such as `authorization`.
    pub headers: Vec<(String, String)>,
    /// Workload identity credential sent as `authorization: Bearer`, minted
    /// again before it expires.
    pub bearer: Option<crate::OidcCredential>,
    /// Absolute directory workers materialize each input root at, when the
    /// service fixes one. Without it, paths resolve relative to the input root.
    pub execution_root: Option<String>,
    /// Actions submitted at once.
    pub max_concurrency: usize,
    /// Name reported in errors and logs for this provider instance.
    pub provider_name: String,
    /// Read the cache without publishing local results to it.
    /// [`STRUO_CACHE_READ_ONLY_ENV`](crate::STRUO_CACHE_READ_ONLY_ENV) also
    /// sets it. Remote execution still uploads its inputs.
    pub read_only: bool,
}

impl ReapiConfig {
    /// Resolve `auth` and `headers_env` into static request headers and an
    /// optional `OpenID Connect` credential. A named variable that is unset or
    /// empty fails instead of sending an anonymous request.
    pub fn credentials_from_env<'a>(
        url: &str,
        auth: Option<crate::RemoteAuth<'_>>,
        headers_env: impl IntoIterator<Item = (&'a String, &'a String)>,
    ) -> Result<ReapiCredentials> {
        Self::credentials_from_lookup(url, auth, headers_env, env_token)
    }

    fn credentials_from_lookup<'a>(
        url: &str,
        auth: Option<crate::RemoteAuth<'_>>,
        headers_env: impl IntoIterator<Item = (&'a String, &'a String)>,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<ReapiCredentials> {
        let invalid = |message: String| Error::InvalidConfig {
            provider: "reapi",
            message,
        };
        let read = |name: &str| {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(invalid(
                    "credential environment variable name must not be empty".into(),
                ));
            }
            lookup(trimmed).ok_or_else(|| {
                Error::remote(
                    "reapi",
                    "read credential",
                    crate::ErrorKind::Unauthenticated,
                    format!("environment variable `{trimmed}` is not set"),
                )
            })
        };
        let mut headers = Vec::new();
        let mut bearer = None;
        let has_auth = auth.is_some();
        match auth {
            None => {}
            Some(crate::RemoteAuth::Bearer { token_env }) => {
                headers.push((
                    "authorization".to_string(),
                    format!("Bearer {}", read(token_env)?),
                ));
            }
            Some(crate::RemoteAuth::Basic {
                username_env,
                password_env,
            }) => {
                use base64::Engine as _;
                let pair = format!("{}:{}", read(username_env)?, read(password_env)?);
                headers.push((
                    "authorization".to_string(),
                    format!(
                        "Basic {}",
                        base64::engine::general_purpose::STANDARD.encode(pair)
                    ),
                ));
            }
            Some(crate::RemoteAuth::Oidc(settings)) => {
                bearer = Some(crate::OidcCredential::new(url, settings, "reapi")?);
            }
        }
        for (header, variable) in headers_env {
            if has_auth && header.eq_ignore_ascii_case("authorization") {
                return Err(invalid(
                    "`headers_env` sets `authorization`, which `auth` already sends".into(),
                ));
            }
            headers.push((header.clone(), read(variable)?));
        }
        Ok((headers, bearer))
    }
}

/// Header values are credentials, so only their names are printed.
impl std::fmt::Debug for ReapiConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReapiConfig")
            .field("url", &redact::endpoint(&self.url))
            .field("instance_name", &self.instance_name)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .field("bearer", &self.bearer)
            .field("execution_root", &self.execution_root)
            .field("max_concurrency", &self.max_concurrency)
            .field("provider_name", &self.provider_name)
            .field("read_only", &self.read_only)
            .finish()
    }
}

/// How to reach a Tuist remote cache tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuistCacheConfig {
    /// Base URL of the Tuist server.
    pub url: String,
    /// Account handle the cache belongs to, when scoped to one.
    pub account: Option<String>,
    /// Project handle the cache belongs to, when scoped to one.
    pub project: Option<String>,
    /// OAuth client id to authenticate with, overriding the built-in one.
    pub oauth_client_id: Option<String>,
    /// Name reported in errors and logs for this provider instance.
    pub provider_name: String,
}

fn join_url(base: &str, path: &str) -> Result<Url> {
    let normalized = format!("{}/", base.trim_end_matches('/'));
    let url = Url::parse(&normalized).map_err(|source| Error::InvalidConfig {
        provider: PROVIDER_NAME,
        message: format!("invalid URL `{base}`: {source}"),
    })?;
    url.join(path.trim_start_matches('/'))
        .map_err(|source| Error::InvalidConfig {
            provider: PROVIDER_NAME,
            message: format!("invalid URL path `{path}`: {source}"),
        })
}

fn env_token(name: &str) -> Option<String> {
    crate::credentials::var(name).ok().and_then(|token| {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

async fn remote_status_message(response: reqwest::Response) -> String {
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if body.trim().is_empty() {
        format!("HTTP {}", status.as_u16())
    } else {
        format!("HTTP {}: {}", status.as_u16(), body.trim())
    }
}

#[cfg(test)]
mod reapi_header_tests {
    use super::{ReapiConfig, ReapiCredentials};
    use crate::{OidcSettings, RemoteAuth};
    use std::collections::BTreeMap;

    fn credentials(
        auth: Option<RemoteAuth<'_>>,
        extra: &[(&str, &str)],
    ) -> crate::Result<ReapiCredentials> {
        let extra: BTreeMap<String, String> = extra
            .iter()
            .map(|(header, variable)| ((*header).to_string(), (*variable).to_string()))
            .collect();
        ReapiConfig::credentials_from_lookup("grpcs://remote.example.com", auth, &extra, |name| {
            match name {
                "USER" => Some("Aladdin".into()),
                "PASS" => Some("open sesame".into()),
                "TOKEN" => Some("t".into()),
                "KEY" => Some("k".into()),
                _ => None,
            }
        })
    }

    #[test]
    fn basic_credentials_become_one_authorization_header() {
        let (headers, bearer) = credentials(
            Some(RemoteAuth::Basic {
                username_env: "USER",
                password_env: "PASS",
            }),
            &[("x-api-key", "KEY")],
        )
        .unwrap();
        assert!(bearer.is_none());
        assert_eq!(
            headers,
            vec![
                (
                    "authorization".to_string(),
                    "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ==".to_string()
                ),
                ("x-api-key".to_string(), "k".to_string()),
            ]
        );
    }

    #[test]
    fn oidc_credentials_pair_with_extra_headers_but_not_authorization() {
        let (headers, bearer) = credentials(
            Some(RemoteAuth::Oidc(OidcSettings::default())),
            &[("x-api-key", "KEY")],
        )
        .unwrap();
        assert!(bearer.is_some());
        assert_eq!(headers, vec![("x-api-key".to_string(), "k".to_string())]);
        assert!(credentials(
            Some(RemoteAuth::Oidc(OidcSettings::default())),
            &[("Authorization", "KEY")],
        )
        .is_err());
    }

    #[test]
    fn conflicting_or_unset_credentials_are_rejected() {
        for (auth, extra) in [
            (
                Some(RemoteAuth::Basic {
                    username_env: "USER",
                    password_env: "PASS",
                }),
                &[("Authorization", "KEY")][..],
            ),
            (
                Some(RemoteAuth::Bearer { token_env: "TOKEN" }),
                &[("authorization", "KEY")][..],
            ),
            (
                Some(RemoteAuth::Basic {
                    username_env: "USER",
                    password_env: "UNSET",
                }),
                &[][..],
            ),
            (Some(RemoteAuth::Bearer { token_env: "  " }), &[][..]),
        ] {
            assert!(
                credentials(auth.clone(), extra).is_err(),
                "{auth:?} {extra:?}"
            );
        }
        let unset = credentials(Some(RemoteAuth::Bearer { token_env: "UNSET" }), &[]).unwrap_err();
        assert_eq!(unset.kind(), crate::ErrorKind::Unauthenticated, "{unset}");
    }
}
