use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use struo_cas::{CacheProvider, TuistCacheConfig, TUIST_OAUTH_CLIENT_ID_ENV};
use struo_core::RemoteExecution;
use struo_core::Xdg;
use struo_frontend::{InfrastructureProviderConfig, NamedCacheProviderConfig, DEFAULT_TUIST_URL};

mod worker_pool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedCacheProviderConfig {
    Local,
    Tuist(TuistCacheConfig),
    ObjectStore(struo_frontend::ResolvedObjectStoreCacheProviderConfig),
    HttpCache(struo_frontend::ResolvedHttpCacheProviderConfig),
    Sprites(struo_frontend::SpritesProviderConfig),
    Reapi(struo_frontend::ResolvedReapiProviderConfig),
}

/// Remote actions a REAPI service runs at once when its infrastructure does
/// not say.
const DEFAULT_REAPI_CONCURRENCY: usize = 64;
const STRUO_CACHE_PROVIDER_ENV: &str = "STRUO_CACHE_PROVIDER";
static TRANSFER_BUDGET: std::sync::OnceLock<struo_cas::TransferBudget> = std::sync::OnceLock::new();

pub(crate) fn configure_transfer_budget(budget: struo_cas::TransferBudget) {
    let _ = TRANSFER_BUDGET.set(budget);
}

pub fn resolve(workspace: &Path, xdg: &Xdg) -> Result<CacheProvider> {
    let provider = match build_provider(xdg, resolve_config(workspace, xdg)?) {
        // A machine without the provider's credential still caches locally.
        Err(error)
            if error
                .downcast_ref::<struo_cas::Error>()
                .is_some_and(|error| error.kind() == struo_cas::ErrorKind::Unauthenticated) =>
        {
            let error = error.downcast::<struo_cas::Error>().expect("checked above");
            CacheProvider::without_credential(xdg.struo_cas(), &error)
        }
        provider => provider?,
    };
    Ok(match TRANSFER_BUDGET.get() {
        Some(budget) => provider.with_transfer_budget(budget.clone()),
        None => provider,
    })
}

pub(crate) fn resolve_execution(
    workspace: &Path,
    xdg: &Xdg,
    explicit_provider: Option<&str>,
) -> Result<RemoteExecution> {
    let binding = resolve_execution_unresolved(workspace, xdg, explicit_provider)?;
    let binding =
        struo_frontend::bind_execution_environment(binding, |name| std::env::var(name).ok());
    worker_pool::bind(workspace, binding)
}

/// Bind Tuist execution to the image its service runs now when the workspace
/// does not pin `execution_image`, so a worker image roll does not break it.
pub(crate) async fn resolve_execution_image(
    workspace: &Path,
    xdg: &Xdg,
    binding: RemoteExecution,
) -> Result<RemoteExecution> {
    if binding.environment.is_some()
        || binding.executor.as_deref().unwrap_or(&binding.provider) != "tuist"
    {
        return Ok(binding);
    }
    struo_core::bind_execution_image(binding, &resolve(workspace, xdg)?)
        .await
        .context("discovering the image Tuist remote execution runs")
}

fn resolve_execution_unresolved(
    workspace: &Path,
    xdg: &Xdg,
    explicit_provider: Option<&str>,
) -> Result<RemoteExecution> {
    struo_frontend::resolve_execution_provider(workspace, &user_config_path(xdg), explicit_provider)
        .context("resolving the execution provider")
}

pub(crate) fn resolve_auth_provider(
    workspace: &Path,
    xdg: &Xdg,
    provider_name: &str,
) -> Result<ResolvedCacheProviderConfig> {
    let provider_name = provider_name.trim();
    if provider_name.is_empty() {
        bail!("auth provider name must not be empty");
    }
    if provider_name == "workspace" {
        return resolve_config(workspace, xdg);
    }

    let workspace_config =
        struo_frontend::load_infrastructure_config(workspace).context("loading infrastructure")?;
    if let Some(provider) = workspace_config.providers.get(provider_name) {
        return resolve_named_workspace_provider(
            NamedCacheProviderConfig {
                name: provider_name.to_string(),
                account: None,
                project: None,
            },
            provider.clone(),
        );
    }

    if let Some(mut config) = maybe_load_user_config(xdg)? {
        if let Some(provider) = take_named_user_provider(&mut config, provider_name) {
            return Ok(resolve_named_provider(
                NamedCacheProviderConfig {
                    name: provider_name.to_string(),
                    account: None,
                    project: None,
                },
                provider,
            ));
        }
    }

    if provider_name == "tuist" {
        return Ok(ResolvedCacheProviderConfig::Tuist(default_tuist_config(
            provider_name.to_string(),
            DEFAULT_TUIST_URL.to_string(),
            None,
            None,
            None,
        )));
    }

    bail!(
        "auth provider `{provider_name}` was not found in {}",
        user_config_path(xdg).display()
    )
}

pub(crate) fn credentials_root(xdg: &Xdg) -> PathBuf {
    xdg.config_home.join("struo").join("credentials")
}

pub(crate) fn resolve_config(workspace: &Path, xdg: &Xdg) -> Result<ResolvedCacheProviderConfig> {
    resolve_config_with_env(workspace, xdg, std::env::var(STRUO_CACHE_PROVIDER_ENV).ok())
}

fn resolve_config_with_env(
    workspace: &Path,
    xdg: &Xdg,
    cache_provider_override: Option<String>,
) -> Result<ResolvedCacheProviderConfig> {
    let config = struo_frontend::resolve_cache_provider(
        workspace,
        &user_config_path(xdg),
        cache_provider_override,
    )
    .context("resolving cache provider")?;
    Ok(match config {
        struo_frontend::ResolvedCacheProviderConfig::Local => ResolvedCacheProviderConfig::Local,
        struo_frontend::ResolvedCacheProviderConfig::Sprites(config) => {
            ResolvedCacheProviderConfig::Sprites(config)
        }
        struo_frontend::ResolvedCacheProviderConfig::Tuist(config) => {
            ResolvedCacheProviderConfig::Tuist(default_tuist_config(
                config.provider_name,
                config.url,
                config.account,
                config.project,
                config.oauth_client_id,
            ))
        }
        struo_frontend::ResolvedCacheProviderConfig::ObjectStore(config) => {
            ResolvedCacheProviderConfig::ObjectStore(config)
        }
        struo_frontend::ResolvedCacheProviderConfig::HttpCache(config) => {
            ResolvedCacheProviderConfig::HttpCache(config)
        }
        struo_frontend::ResolvedCacheProviderConfig::Reapi(config) => {
            ResolvedCacheProviderConfig::Reapi(config)
        }
    })
}

fn build_provider(xdg: &Xdg, config: ResolvedCacheProviderConfig) -> Result<CacheProvider> {
    match config {
        ResolvedCacheProviderConfig::Local => Ok(CacheProvider::open_local(xdg.struo_cas())),
        ResolvedCacheProviderConfig::Sprites(config) => {
            let remote = struo_cas::SpritesCacheRemote::from_env(
                &credentials_root(xdg),
                config.cache_max_size_bytes,
            )
            .context("configuring Sprites cache provider")?;
            Ok(CacheProvider::remote(
                xdg.struo_cas(),
                std::sync::Arc::new(remote),
                struo_cas::RemoteAccess::from_config(config.read_only)?,
            ))
        }
        ResolvedCacheProviderConfig::Tuist(config) => {
            CacheProvider::tuist(xdg.struo_cas(), credentials_root(xdg), config)
                .context("configuring Tuist cache provider")
        }
        ResolvedCacheProviderConfig::Reapi(config) => {
            let context = || {
                format!(
                    "configuring REAPI infrastructure `{}`",
                    config.provider_name
                )
            };
            let service = config.service;
            let (headers, bearer) = struo_cas::ReapiConfig::credentials_from_env(
                &service.url,
                remote_auth(service.auth.as_deref()),
                &service.headers_env,
            )
            .with_context(context)?;
            tracing::debug!(provider = %config.provider_name, "using REAPI cache provider");
            CacheProvider::reapi(
                xdg.struo_cas(),
                struo_cas::ReapiConfig {
                    url: service.url,
                    instance_name: service.instance_name,
                    headers,
                    bearer,
                    execution_root: service.execution_root,
                    max_concurrency: service.max_concurrency.unwrap_or(DEFAULT_REAPI_CONCURRENCY),
                    provider_name: config.provider_name.clone(),
                    read_only: service.read_only,
                },
            )
            .with_context(context)
        }
        ResolvedCacheProviderConfig::ObjectStore(config) => {
            let store =
                struo_cas::ObjectStoreRemote::from_url(&config.store.url, &config.store.options)
                    .with_context(|| {
                        format!(
                            "configuring cache infrastructure `{}`",
                            config.provider_name
                        )
                    })?;
            let access = struo_cas::RemoteAccess::from_config(config.store.read_only)?;
            tracing::debug!(
                provider = %config.provider_name,
                ?access,
                "using object storage cache provider"
            );
            Ok(CacheProvider::remote(
                xdg.struo_cas(),
                std::sync::Arc::new(store),
                access,
            ))
        }
        ResolvedCacheProviderConfig::HttpCache(config) => {
            let store = http_cache_remote(&config.cache).with_context(|| {
                format!(
                    "configuring cache infrastructure `{}`",
                    config.provider_name
                )
            })?;
            let access = struo_cas::RemoteAccess::from_config(config.cache.read_only)?;
            tracing::debug!(
                provider = %config.provider_name,
                ?access,
                "using HTTP cache provider"
            );
            Ok(CacheProvider::remote(xdg.struo_cas(), store, access))
        }
    }
}

fn http_cache_remote(
    config: &struo_frontend::HttpCacheProviderConfig,
) -> struo_cas::Result<std::sync::Arc<dyn struo_cas::RemoteStore>> {
    let http = struo_cas::HttpCacheRemote::from_auth(
        &config.url,
        config.key_prefix.as_deref(),
        remote_auth(config.auth.as_deref()),
    )?;
    Ok(std::sync::Arc::new(http))
}

fn remote_auth(
    config: Option<&struo_frontend::InfrastructureAuthConfig>,
) -> Option<struo_cas::RemoteAuth<'_>> {
    config.map(|config| match config {
        struo_frontend::InfrastructureAuthConfig::Bearer { token_env } => {
            struo_cas::RemoteAuth::Bearer { token_env }
        }
        struo_frontend::InfrastructureAuthConfig::Basic {
            username_env,
            password_env,
        } => struo_cas::RemoteAuth::Basic {
            username_env,
            password_env,
        },
        struo_frontend::InfrastructureAuthConfig::Oidc(oidc) => {
            struo_cas::RemoteAuth::Oidc(struo_cas::OidcSettings {
                audience: oidc.audience.clone(),
                authorization_server: oidc.authorization_server.clone(),
                grant: oidc.grant.map(|grant| match grant {
                    struo_frontend::OidcGrantConfig::JwtBearer => struo_cas::OidcGrant::JwtBearer,
                    struo_frontend::OidcGrantConfig::TokenExchange => {
                        struo_cas::OidcGrant::TokenExchange
                    }
                }),
                resource: oidc.resource.clone(),
                scope: oidc.scope.clone(),
            })
        }
    })
}

fn take_named_user_provider(config: &mut UserConfig, name: &str) -> Option<UserCacheProvider> {
    config
        .infrastructures
        .remove(name)
        .or_else(|| config.cache_providers.remove(name))
}

fn resolve_named_provider(
    binding: NamedCacheProviderConfig,
    provider: UserCacheProvider,
) -> ResolvedCacheProviderConfig {
    let NamedCacheProviderConfig {
        name,
        account: binding_account,
        project: binding_project,
    } = binding;
    match provider {
        UserCacheProvider::Sprites(config) => ResolvedCacheProviderConfig::Sprites(config),
        UserCacheProvider::Tuist {
            url,
            oauth_client_id,
            account,
            project,
        } => ResolvedCacheProviderConfig::Tuist(default_tuist_config(
            name,
            url.unwrap_or_else(|| DEFAULT_TUIST_URL.to_string()),
            binding_account.or(account),
            binding_project.or(project),
            oauth_client_id,
        )),
        UserCacheProvider::ObjectStore(store) => ResolvedCacheProviderConfig::ObjectStore(
            struo_frontend::ResolvedObjectStoreCacheProviderConfig {
                provider_name: name,
                store,
            },
        ),
        UserCacheProvider::HttpCache(cache) => ResolvedCacheProviderConfig::HttpCache(
            struo_frontend::ResolvedHttpCacheProviderConfig {
                provider_name: name,
                cache,
            },
        ),
        UserCacheProvider::Reapi(service) => {
            ResolvedCacheProviderConfig::Reapi(struo_frontend::ResolvedReapiProviderConfig {
                provider_name: name,
                service,
            })
        }
    }
}

fn resolve_named_workspace_provider(
    binding: NamedCacheProviderConfig,
    provider: InfrastructureProviderConfig,
) -> Result<ResolvedCacheProviderConfig> {
    let NamedCacheProviderConfig {
        name,
        account: binding_account,
        project: binding_project,
    } = binding;
    match provider {
        InfrastructureProviderConfig::Local => Ok(ResolvedCacheProviderConfig::Local),
        InfrastructureProviderConfig::Sprites(config) => {
            Ok(ResolvedCacheProviderConfig::Sprites(config))
        }
        InfrastructureProviderConfig::Microsandbox(_)
        | InfrastructureProviderConfig::Tensorlake { .. }
        | InfrastructureProviderConfig::E2b(_)
        | InfrastructureProviderConfig::Daytona(_)
        | InfrastructureProviderConfig::Boat(_)
        | InfrastructureProviderConfig::LangSmith(_)
        | InfrastructureProviderConfig::Together(_)
        | InfrastructureProviderConfig::Northflank(_)
        | InfrastructureProviderConfig::Cloudflare(_)
        | InfrastructureProviderConfig::OpenSandbox(_)
        | InfrastructureProviderConfig::Vercel(_)
        | InfrastructureProviderConfig::Runloop(_)
        | InfrastructureProviderConfig::Blaxel(_)
        | InfrastructureProviderConfig::Docker(_) => {
            bail!("infrastructure `{name}` provides execution but not shared caching")
        }
        InfrastructureProviderConfig::Tuist(config) => {
            Ok(ResolvedCacheProviderConfig::Tuist(default_tuist_config(
                name,
                config.url,
                binding_account.or(config.account),
                binding_project.or(config.project),
                config.oauth_client_id,
            )))
        }
        InfrastructureProviderConfig::ObjectStore(store) => {
            Ok(ResolvedCacheProviderConfig::ObjectStore(
                struo_frontend::ResolvedObjectStoreCacheProviderConfig {
                    provider_name: name,
                    store,
                },
            ))
        }
        InfrastructureProviderConfig::HttpCache(cache) => {
            Ok(ResolvedCacheProviderConfig::HttpCache(
                struo_frontend::ResolvedHttpCacheProviderConfig {
                    provider_name: name,
                    cache,
                },
            ))
        }
        InfrastructureProviderConfig::Reapi(service) => Ok(ResolvedCacheProviderConfig::Reapi(
            struo_frontend::ResolvedReapiProviderConfig {
                provider_name: name,
                service,
            },
        )),
    }
}

fn default_tuist_config(
    provider_name: String,
    url: String,
    account: Option<String>,
    project: Option<String>,
    oauth_client_id: Option<String>,
) -> TuistCacheConfig {
    TuistCacheConfig {
        url,
        account,
        project,
        oauth_client_id: resolve_tuist_oauth_client_id(oauth_client_id),
        provider_name,
    }
}

fn resolve_tuist_oauth_client_id(config_value: Option<String>) -> Option<String> {
    non_empty(std::env::var(TUIST_OAUTH_CLIENT_ID_ENV).ok())
        .or_else(|| config_value.and_then(|value| non_empty(Some(value))))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct UserConfig {
    infrastructure: Option<UserInfrastructureConfig>,
    infrastructures: BTreeMap<String, UserCacheProvider>,
    cache_provider: Option<UserCacheProviderBinding>,
    cache_providers: BTreeMap<String, UserCacheProvider>,
    /// Parsed and validated by `struo_frontend::user_secret_sources`.
    #[allow(dead_code)]
    secrets: toml::Table,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct UserInfrastructureConfig {
    cache: Option<UserCacheProviderBinding>,
    /// Parsed and validated by `struo_frontend::resolve_execution_provider`.
    #[allow(dead_code)]
    execution: Option<serde::de::IgnoredAny>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct UserCacheProviderBinding {
    #[serde(alias = "provider")]
    name: String,
    account: Option<String>,
    project: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum UserCacheProvider {
    Tuist {
        url: Option<String>,
        oauth_client_id: Option<String>,
        account: Option<String>,
        project: Option<String>,
    },
    ObjectStore(struo_frontend::ObjectStoreCacheProviderConfig),
    HttpCache(struo_frontend::HttpCacheProviderConfig),
    Sprites(struo_frontend::SpritesProviderConfig),
    Reapi(struo_frontend::ReapiProviderConfig),
}

fn maybe_load_user_config(xdg: &Xdg) -> Result<Option<UserConfig>> {
    let path = user_config_path(xdg);
    let src = match std::fs::read_to_string(&path) {
        Ok(src) => src,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(source) => {
            return Err(source)
                .with_context(|| format!("reading user cache config {}", path.display()));
        }
    };
    let mut config: UserConfig = toml::from_str(&src)
        .with_context(|| format!("parsing user cache config {}", path.display()))?;
    if let Some(binding) = config.cache_provider.as_mut() {
        normalize_binding(binding, &path)?;
    }
    if let Some(binding) = config
        .infrastructure
        .as_mut()
        .and_then(|infrastructure| infrastructure.cache.as_mut())
    {
        normalize_binding(binding, &path)?;
    }
    Ok(Some(config))
}

fn normalize_binding(binding: &mut UserCacheProviderBinding, path: &Path) -> Result<()> {
    binding.name = binding.name.trim().to_string();
    if binding.name.is_empty() {
        bail!(
            "user cache config {} has an empty infrastructure name",
            path.display()
        );
    }
    binding.account = non_empty(binding.account.take());
    binding.project = non_empty(binding.project.take());
    Ok(())
}

fn user_config_path(xdg: &Xdg) -> PathBuf {
    xdg.config_home.join("struo").join("config.toml")
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

/// The Tuist account this workspace's cache is configured against.
///
/// Read from the resolved cache provider config so the live reporter's
/// gRPC target and the credentials it uses are the same the cache leg
/// of the workspace is already using. Returns `None` when the workspace
/// has no Tuist cache provider configured.
pub fn account(workspace: &std::path::Path) -> Option<String> {
    let xdg = struo_core::Xdg::from_env();
    match resolve_config(workspace, &xdg).ok()? {
        ResolvedCacheProviderConfig::Tuist(config) => config.account,
        ResolvedCacheProviderConfig::Local
        | ResolvedCacheProviderConfig::Sprites(_)
        | ResolvedCacheProviderConfig::ObjectStore(_)
        | ResolvedCacheProviderConfig::HttpCache(_)
        | ResolvedCacheProviderConfig::Reapi(_) => None,
    }
}

/// The Tuist project this workspace's cache is configured against.
///
/// Mirrors [`account`] - same resolution path, same `None` meaning.
pub fn project(workspace: &std::path::Path) -> Option<String> {
    let xdg = struo_core::Xdg::from_env();
    match resolve_config(workspace, &xdg).ok()? {
        ResolvedCacheProviderConfig::Tuist(config) => config.project,
        ResolvedCacheProviderConfig::Local
        | ResolvedCacheProviderConfig::Sprites(_)
        | ResolvedCacheProviderConfig::ObjectStore(_)
        | ResolvedCacheProviderConfig::HttpCache(_)
        | ResolvedCacheProviderConfig::Reapi(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn provider_environment_overrides_are_bound_before_cache_identity() {
        for (adapter, variable) in [
            ("e2b", "STRUO_E2B_TEMPLATE"),
            ("microsandbox", "STRUO_MICROSANDBOX_IMAGE"),
        ] {
            let mut binding = RemoteExecution::provider("named-fleet");
            binding.executor = Some(adapter.into());
            let first = struo_frontend::bind_execution_environment(binding.clone(), |name| {
                assert_eq!(name, variable);
                Some("environment-v1".into())
            });
            let second = struo_frontend::bind_execution_environment(binding, |_| {
                Some("environment-v2".into())
            });
            assert_ne!(first, second);
            assert_eq!(first.environment.as_deref(), Some("environment-v1"));
        }
    }

    #[test]
    fn empty_provider_environment_override_is_unset() {
        for provider in ["e2b", "microsandbox"] {
            let binding = RemoteExecution::provider(provider);
            assert_eq!(
                struo_frontend::bind_execution_environment(
                    binding.clone(),
                    |_| Some(String::new())
                ),
                binding
            );
        }
    }

    #[test]
    fn explicit_environment_and_native_bindings_ignore_provider_defaults() {
        let mut binding = RemoteExecution::provider("e2b");
        binding.environment = Some("explicit-environment".into());
        assert_eq!(
            struo_frontend::bind_execution_environment(binding.clone(), |_| panic!(
                "must not read defaults"
            )),
            binding
        );
        let local = RemoteExecution::provider("local");
        assert_eq!(
            struo_frontend::bind_execution_environment(local.clone(), |_| panic!(
                "native execution has no template"
            )),
            local
        );
    }

    fn xdg_under(root: &Path) -> Xdg {
        Xdg {
            cache_home: root.join("cache"),
            state_home: root.join("state"),
            data_home: root.join("data"),
            config_home: root.join("config"),
            runtime_dir: root.join("runtime"),
        }
    }

    fn write_workspace(root: &Path, body: &str) {
        std::fs::write(root.join("struo.star"), body).unwrap();
    }

    fn write_tuist_swift(root: &Path, body: &str) {
        std::fs::write(root.join("Tuist.swift"), body).unwrap();
    }

    fn write_tuist_toml(root: &Path, body: &str) {
        std::fs::write(root.join("tuist.toml"), body).unwrap();
    }

    fn write_user_config(xdg: &Xdg, body: &str) {
        let dir = xdg.config_home.join("struo");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), body).unwrap();
    }

    fn expect_tuist(config: ResolvedCacheProviderConfig) -> struo_cas::TuistCacheConfig {
        match config {
            ResolvedCacheProviderConfig::Tuist(config) => config,
            other => panic!("expected tuist cache provider, got {other:?}"),
        }
    }

    #[test]
    fn resolve_defaults_to_local_without_workspace_or_user_config() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());

        let provider = resolve_config(tmp.path(), &xdg).unwrap();

        assert_eq!(provider, ResolvedCacheProviderConfig::Local);
    }

    #[test]
    fn resolve_uses_user_default_infrastructure_when_workspace_is_unspecified() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_user_config(
            &xdg,
            r#"
[infrastructure.cache]
name = "tuist"
project = "workspace-app"

[infrastructures.tuist]
kind = "tuist"
url = "https://cache.tuist.dev"
account = "acme"

[secrets.forge-write]
source = { env = "STRUO_FORGE_WRITE" }
"#,
        );

        let config = expect_tuist(resolve_config(tmp.path(), &xdg).unwrap());
        assert_eq!(config.url, "https://cache.tuist.dev");
        assert_eq!(config.account.as_deref(), Some("acme"));
        assert_eq!(config.project.as_deref(), Some("workspace-app"));
        assert_eq!(config.oauth_client_id, None);
        assert_eq!(config.provider_name, "tuist");
    }

    #[test]
    fn explicit_local_workspace_beats_user_default_provider() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
cache_provider(kind = "local")
"#,
        );
        write_user_config(
            &xdg,
            r#"
[cache_provider]
name = "tuist"

[infrastructures.tuist]
kind = "tuist"
account = "acme"
"#,
        );

        let provider = resolve_config(tmp.path(), &xdg).unwrap();
        assert_eq!(provider, ResolvedCacheProviderConfig::Local);
    }

    #[test]
    fn env_cache_provider_override_beats_workspace_config() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
use_infrastructure(cache = {"provider": "tuist"})

infrastructure(
    name = "tuist",
    kind = "tuist",
    account = "acme",
    project = "repo-app",
)
"#,
        );

        let provider =
            resolve_config_with_env(tmp.path(), &xdg, Some("local".to_string())).unwrap();

        assert_eq!(provider, ResolvedCacheProviderConfig::Local);
    }

    #[test]
    fn env_cache_provider_override_resolves_named_workspace_provider() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
use_infrastructure(cache = {"provider": "local"})

infrastructure(
    name = "tuist",
    kind = "tuist",
    url = "https://cache.tuist.dev",
    account = "acme",
    project = "repo-app",
)
"#,
        );

        let config = expect_tuist(
            resolve_config_with_env(tmp.path(), &xdg, Some("tuist".to_string())).unwrap(),
        );

        assert_eq!(config.url, "https://cache.tuist.dev");
        assert_eq!(config.account.as_deref(), Some("acme"));
        assert_eq!(config.project.as_deref(), Some("repo-app"));
        assert_eq!(config.provider_name, "tuist");
    }

    #[test]
    fn explicit_local_workspace_beats_tuist_workspace_config() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
cache_provider(kind = "local")
"#,
        );
        write_tuist_swift(
            tmp.path(),
            r#"
import ProjectDescription

let tuist = Tuist(
    fullHandle: "tuist/app",
    url: "https://canary.tuist.dev",
    project: .xcode()
)
"#,
        );

        let provider = resolve_config(tmp.path(), &xdg).unwrap();
        assert_eq!(provider, ResolvedCacheProviderConfig::Local);
    }

    #[test]
    fn resolve_uses_tuist_swift_when_workspace_is_unspecified() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_tuist_swift(
            tmp.path(),
            r#"
import ProjectDescription

let tuist = Tuist(
    fullHandle: "tuist/app",
    url: "https://canary.tuist.dev",
    project: .xcode()
)
"#,
        );

        let config = expect_tuist(resolve_config(tmp.path(), &xdg).unwrap());
        assert_eq!(config.url, "https://canary.tuist.dev");
        assert_eq!(config.account.as_deref(), Some("tuist"));
        assert_eq!(config.project.as_deref(), Some("app"));
        assert_eq!(config.provider_name, "tuist");
    }

    #[test]
    fn resolve_uses_tuist_swift_default_url() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_tuist_swift(
            tmp.path(),
            r#"
import ProjectDescription

let tuist = Tuist(
    fullHandle: "tuist/app",
    project: .xcode()
)
"#,
        );

        let config = expect_tuist(resolve_config(tmp.path(), &xdg).unwrap());
        assert_eq!(config.url, DEFAULT_TUIST_URL);
        assert_eq!(config.account.as_deref(), Some("tuist"));
        assert_eq!(config.project.as_deref(), Some("app"));
    }

    #[test]
    fn resolve_ignores_commented_tuist_swift_handle() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_tuist_swift(
            tmp.path(),
            r#"
import ProjectDescription

let tuist = Tuist(
    // fullHandle: "{account_handle}/{project_handle}",
    project: .xcode()
)
"#,
        );

        let provider = resolve_config(tmp.path(), &xdg).unwrap();
        assert_eq!(provider, ResolvedCacheProviderConfig::Local);
    }

    #[test]
    fn resolve_reads_tuist_swift_values_from_tuist_constructor_only() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_tuist_swift(
            tmp.path(),
            r#"
import ProjectDescription

let fixture = "fullHandle: \"acme/from-string\""
let unrelated = Workspace(
    fullHandle: "acme/from-workspace",
    url: "https://ignored.example.com"
)
/*
let ignored = Tuist(
    fullHandle: "acme/from-comment",
    url: "https://ignored.example.com"
)
*/
let tuist = Tuist(
    url: "https://canary.tuist.dev",
    project: .xcode(name: "fullHandle: \"acme/from-nested\""),
    fullHandle: "tuist/app"
)
"#,
        );

        let config = expect_tuist(resolve_config(tmp.path(), &xdg).unwrap());
        assert_eq!(config.url, "https://canary.tuist.dev");
        assert_eq!(config.account.as_deref(), Some("tuist"));
        assert_eq!(config.project.as_deref(), Some("app"));
    }

    #[test]
    fn resolve_uses_tuist_toml_when_workspace_is_unspecified() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_tuist_toml(
            tmp.path(),
            r#"
project = "tuist/gradle-plugin"
url = "https://canary.tuist.dev"
"#,
        );

        let config = expect_tuist(resolve_config(tmp.path(), &xdg).unwrap());
        assert_eq!(config.url, "https://canary.tuist.dev");
        assert_eq!(config.account.as_deref(), Some("tuist"));
        assert_eq!(config.project.as_deref(), Some("gradle-plugin"));
        assert_eq!(config.provider_name, "tuist");
    }

    #[test]
    fn tuist_toml_beats_tuist_swift_when_both_exist() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_tuist_toml(
            tmp.path(),
            r#"
project = "tuist/toml-app"
"#,
        );
        write_tuist_swift(
            tmp.path(),
            r#"
import ProjectDescription

let tuist = Tuist(
    fullHandle: "tuist/swift-app",
    project: .xcode()
)
"#,
        );

        let config = expect_tuist(resolve_config(tmp.path(), &xdg).unwrap());
        assert_eq!(config.project.as_deref(), Some("toml-app"));
    }

    #[test]
    fn workspace_named_provider_overrides_user_default_scope() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
cache_provider(name = "tuist", project = "repo-app")
"#,
        );
        write_user_config(
            &xdg,
            r#"
[cache_provider]
name = "tuist"
project = "default-app"

[infrastructures.tuist]
kind = "tuist"
url = "https://cache.tuist.dev"
account = "acme"
"#,
        );

        let config = expect_tuist(resolve_config(tmp.path(), &xdg).unwrap());
        assert_eq!(config.account.as_deref(), Some("acme"));
        assert_eq!(config.project.as_deref(), Some("repo-app"));
    }

    #[test]
    fn workspace_cache_binding_uses_root_provider_defaults() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
use_infrastructure(cache = {"provider": "tuist", "project": "cache-app"})

infrastructure(
    name = "tuist",
    kind = "tuist",
    url = "https://cache.tuist.dev",
    account = "acme",
    project = "default-app",
)
"#,
        );

        let config = expect_tuist(resolve_config(tmp.path(), &xdg).unwrap());

        assert_eq!(config.url, "https://cache.tuist.dev");
        assert_eq!(config.account.as_deref(), Some("acme"));
        assert_eq!(config.project.as_deref(), Some("cache-app"));
        assert_eq!(config.provider_name, "tuist");
    }

    #[test]
    fn resolve_execution_uses_root_provider_with_capability_overrides() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
use_infrastructure(
    execution = {"provider": "tuist", "project": "remote-builds"},
)

infrastructure(
    name = "tuist",
    kind = "tuist",
    url = "https://cache.tuist.dev",
    account = "acme",
    project = "default-app",
)
"#,
        );

        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();

        assert_eq!(
            remote,
            RemoteExecution {
                provider: "tuist".to_string(),
                executor: Some("tuist".to_string()),
                environment: None,
                account: Some("acme".to_string()),
                project: Some("remote-builds".to_string()),
                properties: BTreeMap::new(),
            }
        );
    }

    #[test]
    fn resolve_execution_uses_vercel_runtime_and_team_project_scope() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(name = "remote_tests", kind = "vercel", runtime = "node24")

use_infrastructure(
    execution = {"provider": "remote_tests", "account": "team-a", "project": "prj-a"},
)
"#,
        );
        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.executor.as_deref(), Some("vercel"));
        assert_eq!(remote.environment.as_deref(), Some("node24"));
        assert_eq!(remote.account.as_deref(), Some("team-a"));
        assert_eq!(remote.project.as_deref(), Some("prj-a"));
        assert_eq!(
            struo_core::Executor::from_binding(&remote).unwrap(),
            struo_core::Executor::Vercel
        );
    }

    #[test]
    fn vercel_environment_scopes_partition_action_keys_without_overriding_bindings() {
        let mut keys = std::collections::HashSet::new();
        for (team, project) in [
            ("team-a", "prj-a"),
            ("team-b", "prj-a"),
            ("team-a", "prj-b"),
        ] {
            let binding = struo_frontend::bind_execution_environment(
                RemoteExecution::provider("vercel"),
                |name| match name {
                    "VERCEL_TEAM_ID" => Some(team.into()),
                    "VERCEL_PROJECT_ID" => Some(project.into()),
                    _ => None,
                },
            );
            assert_eq!(binding.account.as_deref(), Some(team));
            assert_eq!(binding.project.as_deref(), Some(project));
            let action: struo_core::Action = serde_json::from_value(serde_json::json!({
                "kind": "run_command", "argv": ["tool"], "remote": binding,
            }))
            .unwrap();
            assert!(keys.insert(action.digest()));
        }
        let mut binding = RemoteExecution::provider("vercel");
        binding.account = Some("explicit-team".into());
        binding.project = Some("explicit-project".into());
        assert_eq!(
            struo_frontend::bind_execution_environment(binding.clone(), |_| Some("other".into())),
            binding
        );
    }

    #[test]
    fn blaxel_environment_workspace_partitions_action_keys_without_overriding_bindings() {
        let mut keys = std::collections::HashSet::new();
        for (primary, fallback, expected) in [
            (Some("development"), Some("production"), "development"),
            (None, Some("production"), "production"),
            (Some(" "), Some("staging"), "staging"),
        ] {
            let binding = struo_frontend::bind_execution_environment(
                RemoteExecution::provider("blaxel"),
                |name| match name {
                    "STRUO_BLAXEL_WORKSPACE" => primary.map(str::to_owned),
                    "BL_WORKSPACE" => fallback.map(str::to_owned),
                    _ => None,
                },
            );
            assert_eq!(
                binding.properties.get("workspace"),
                Some(&serde_json::json!(expected))
            );
            let action: struo_core::Action = serde_json::from_value(serde_json::json!({
                "kind": "run_command", "argv": ["tool"], "remote": binding,
            }))
            .unwrap();
            assert!(keys.insert(action.digest()));
        }
        let mut binding = RemoteExecution::provider("blaxel");
        binding
            .properties
            .insert("workspace".into(), "explicit-workspace".into());
        assert_eq!(
            struo_frontend::bind_execution_environment(binding.clone(), |_| panic!(
                "must retain explicit workspace"
            )),
            binding
        );
    }

    #[test]
    fn resolve_execution_defaults_to_microsandbox_without_config() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());

        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();

        assert_eq!(remote, RemoteExecution::provider("microsandbox"));
    }

    #[test]
    fn reapi_execution_carries_its_platform_in_the_action_binding() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
use_infrastructure(execution = {"provider": "bazel"})

infrastructure(
    name = "bazel",
    kind = "reapi",
    url = "grpc://127.0.0.1:1",
    platform = {"OSFamily": "linux", "container-image": "docker://img@sha256:abc"},
)
"#,
        );
        let remote = resolve_execution_unresolved(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.executor.as_deref(), Some("reapi"));
        assert_eq!(remote.environment, None);
        assert_eq!(
            remote.properties["platform"],
            serde_json::json!({ "OSFamily": "linux", "container-image": "docker://img@sha256:abc" })
        );
        assert_eq!(
            struo_core::Executor::from_binding(&remote).unwrap(),
            struo_core::Executor::Reapi
        );
    }

    #[test]
    fn execution_properties_follow_only_the_selected_workspace_provider() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
use_infrastructure(
    execution = {"provider": "workers", "properties": {"program": "/worker/tool", "version": 1}},
)

infrastructure(name = "workers", kind = "local")

infrastructure(name = "other", kind = "local")
"#,
        );
        let configured = resolve_execution_unresolved(tmp.path(), &xdg, None).unwrap();
        assert_eq!(configured.properties["version"], serde_json::json!(1));
        assert_eq!(
            configured.properties,
            resolve_execution_unresolved(tmp.path(), &xdg, Some("workers"))
                .unwrap()
                .properties
        );
        assert!(
            resolve_execution_unresolved(tmp.path(), &xdg, Some("other"))
                .unwrap()
                .properties
                .is_empty()
        );
    }

    #[test]
    fn execution_binding_follows_only_the_selected_user_provider() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_user_config(
            &xdg,
            r#"
[infrastructure.execution]
provider = "tuist"
account = "team"
project = "tests"
properties = { program = "/worker/tool", version = 1 }

[infrastructures.tuist]
kind = "tuist"
"#,
        );
        let configured = resolve_execution_unresolved(tmp.path(), &xdg, None).unwrap();
        assert_eq!(configured.properties["version"], serde_json::json!(1));
        assert_eq!(configured.account.as_deref(), Some("team"));
        assert_eq!(configured.project.as_deref(), Some("tests"));
        assert_eq!(
            configured,
            resolve_execution_unresolved(tmp.path(), &xdg, Some("tuist")).unwrap()
        );
        assert_eq!(
            resolve_execution_unresolved(tmp.path(), &xdg, Some("daytona")).unwrap(),
            RemoteExecution::provider("daytona")
        );
        assert!(resolve_config(tmp.path(), &xdg).is_ok());
    }

    #[test]
    fn resolve_execution_uses_named_microsandbox_image() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "remote_tests",
    kind = "microsandbox",
    image = "node:22.18.0-alpine",
)
"#,
        );

        let remote = resolve_execution(tmp.path(), &xdg, Some("remote_tests")).unwrap();

        assert_eq!(
            remote,
            RemoteExecution {
                provider: "remote_tests".to_string(),
                executor: Some("microsandbox".to_string()),
                environment: Some("node:22.18.0-alpine".to_string()),
                account: None,
                project: None,
                properties: BTreeMap::new(),
            }
        );
    }

    #[test]
    fn resolve_execution_uses_named_e2b_template() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(name = "remote_tests", kind = "e2b", template = "vitest-v1")
"#,
        );

        let remote = resolve_execution(tmp.path(), &xdg, Some("remote_tests")).unwrap();

        assert_eq!(
            remote,
            RemoteExecution {
                provider: "remote_tests".to_string(),
                executor: Some("e2b".to_string()),
                environment: Some("vitest-v1".to_string()),
                account: None,
                project: None,
                properties: BTreeMap::new(),
            }
        );
    }

    #[test]
    fn resolve_execution_uses_named_runloop_blueprint() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "remote_tests",
    kind = "runloop",
    blueprint = "bpt_node_tests",
)
"#,
        );
        let remote = resolve_execution(tmp.path(), &xdg, Some("remote_tests")).unwrap();
        assert_eq!(remote.executor.as_deref(), Some("runloop"));
        assert_eq!(remote.environment.as_deref(), Some("bpt_node_tests"));
        assert_eq!(
            struo_core::Executor::from_binding(&remote).unwrap(),
            struo_core::Executor::Runloop
        );
    }

    #[test]
    fn resolve_execution_uses_named_daytona_image() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "remote_tests",
    kind = "daytona",
    image = "node:22-bookworm",
)
"#,
        );

        let remote = resolve_execution(tmp.path(), &xdg, Some("remote_tests")).unwrap();

        assert_eq!(
            remote,
            RemoteExecution {
                provider: "remote_tests".to_string(),
                executor: Some("daytona".to_string()),
                environment: Some("node:22-bookworm".to_string()),
                account: None,
                project: None,
                properties: BTreeMap::new(),
            }
        );
    }

    #[test]
    fn resolve_execution_uses_named_blaxel_image() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "remote_tests",
    kind = "blaxel",
    image = "blaxel/base-image:version",
)

use_infrastructure(
    execution = {"provider": "remote_tests", "properties": {"workspace": "tests"}},
)
"#,
        );
        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.provider, "remote_tests");
        assert_eq!(remote.executor.as_deref(), Some("blaxel"));
        assert_eq!(remote.properties["workspace"], "tests");
        assert_eq!(
            remote.environment.as_deref(),
            Some("blaxel/base-image:version")
        );
        assert_eq!(
            struo_core::Executor::from_binding(&remote).unwrap(),
            struo_core::Executor::Blaxel
        );
        assert_eq!(
            resolve_execution(tmp.path(), &xdg, Some("blaxel")).unwrap(),
            RemoteExecution::provider("blaxel")
        );
    }

    #[test]
    fn resolve_execution_uses_named_langsmith_snapshot_and_rejects_cache_use() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "remote_tests",
    kind = "langsmith",
    snapshot = "node-tests:v1",
)

use_infrastructure(execution = {"provider": "remote_tests"})
"#,
        );
        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.executor.as_deref(), Some("langsmith"));
        assert_eq!(remote.environment.as_deref(), Some("node-tests:v1"));
        assert_eq!(remote.provider, "remote_tests");
        assert!(resolve_named_workspace_provider(
            NamedCacheProviderConfig {
                name: "remote_tests".into(),
                account: None,
                project: None
            },
            InfrastructureProviderConfig::LangSmith(
                struo_frontend::LangSmithExecutionProviderConfig {
                    snapshot: "node-tests:v1".into()
                }
            )
        )
        .unwrap_err()
        .to_string()
        .contains("not shared caching"));
    }

    #[test]
    fn resolve_execution_uses_named_boat_snapshot() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "remote_tests",
    kind = "boat",
    snapshot = "node-tests-v1",
)

use_infrastructure(execution = {"provider": "remote_tests"})
"#,
        );
        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.executor.as_deref(), Some("boat"));
        assert_eq!(remote.environment.as_deref(), Some("node-tests-v1"));
        assert_eq!(remote.provider, "remote_tests");
        assert_eq!(
            resolve_execution(tmp.path(), &xdg, Some("boat")).unwrap(),
            RemoteExecution::provider("boat")
        );
        assert!(resolve_named_workspace_provider(
            NamedCacheProviderConfig {
                name: "remote_tests".into(),
                account: None,
                project: None
            },
            InfrastructureProviderConfig::Boat(struo_frontend::BoatExecutionProviderConfig {
                snapshot: "node-tests-v1".into()
            })
        )
        .unwrap_err()
        .to_string()
        .contains("not shared caching"));
    }

    #[test]
    fn resolve_execution_uses_named_together_snapshot() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "remote_tests",
    kind = "together",
    snapshot = "12d5c7bb-dab3-46da-a795-445644447243",
)

use_infrastructure(execution = {"provider": "remote_tests"})
"#,
        );
        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.provider, "remote_tests");
        assert_eq!(remote.executor.as_deref(), Some("together"));
        assert_eq!(
            remote.environment.as_deref(),
            Some("12d5c7bb-dab3-46da-a795-445644447243")
        );
        assert!(struo_core::Executor::from_binding(&remote).is_ok());
        write_workspace(
            tmp.path(),
            "infrastructure(name = 'remote_tests', kind = 'together', snapshot = ' ')\n",
        );
        assert!(resolve_execution(tmp.path(), &xdg, Some("remote_tests")).is_err());
    }

    #[test]
    fn resolve_execution_uses_northflank_project_and_plan() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "remote_tests",
    kind = "northflank",
    image = "node:22",
    deployment_plan = "nf-compute-200",
)

use_infrastructure(
    execution = {"provider": "remote_tests", "account": "team", "project": "tests"},
)
"#,
        );
        for selected in [None, Some("remote_tests")] {
            let remote = resolve_execution(tmp.path(), &xdg, selected).unwrap();
            assert_eq!(remote.executor.as_deref(), Some("northflank"));
            assert_eq!(remote.environment.as_deref(), Some("node:22"));
            assert_eq!(remote.account.as_deref(), Some("team"));
            assert_eq!(remote.project.as_deref(), Some("tests"));
            assert_eq!(remote.properties["deployment_plan"], "nf-compute-200");
            assert_eq!(
                struo_core::Executor::from_binding(&remote).unwrap(),
                struo_core::Executor::Northflank
            );
        }
        assert_eq!(
            resolve_execution(tmp.path(), &xdg, Some("daytona")).unwrap(),
            RemoteExecution::provider("daytona")
        );
    }

    #[test]
    fn resolve_execution_uses_named_cloudflare_image() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "remote_tests",
    kind = "cloudflare",
    image = "node-pinned-v1",
)
"#,
        );
        let remote = resolve_execution(tmp.path(), &xdg, Some("remote_tests")).unwrap();
        assert_eq!(remote.provider, "remote_tests");
        assert_eq!(remote.executor.as_deref(), Some("cloudflare"));
        assert_eq!(remote.environment.as_deref(), Some("node-pinned-v1"));
    }

    #[test]
    fn resolve_execution_uses_named_sprites_environment() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(name = "remote_tests", kind = "sprites")

use_infrastructure(execution = {"provider": "remote_tests"})
"#,
        );
        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.provider, "remote_tests");
        assert_eq!(remote.executor.as_deref(), Some("sprites"));
        assert!(remote.environment.is_none());
        assert_eq!(
            resolve_execution(tmp.path(), &xdg, Some("sprites")).unwrap(),
            RemoteExecution::provider("sprites")
        );
        assert_eq!(
            resolve_config_with_env(tmp.path(), &xdg, None).unwrap(),
            ResolvedCacheProviderConfig::Local
        );
    }

    #[test]
    fn sprites_workspace_provider_resolves_both_capabilities() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "cloud",
    kind = "sprites",
    cache_max_size_bytes = 4096,
    read_only = True,
)

use_infrastructure(execution = {"name": "cloud"}, cache = {"name": "cloud"})
"#,
        );
        assert_eq!(
            resolve_config_with_env(tmp.path(), &xdg, None).unwrap(),
            ResolvedCacheProviderConfig::Sprites(struo_frontend::SpritesProviderConfig {
                cache_max_size_bytes: 4096,
                read_only: true,
            })
        );
        let remote = resolve_execution_unresolved(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.provider, "cloud");
        assert_eq!(remote.executor.as_deref(), Some("sprites"));
        assert!(remote.environment.is_none());
        assert!(remote.properties.is_empty());
    }

    #[test]
    fn sprites_personal_provider_resolves_both_capabilities() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_user_config(
            &xdg,
            r#"
[infrastructures.cloud]
kind = "sprites"
[infrastructure.execution]
name = "cloud"
[infrastructure.cache]
name = "cloud"
"#,
        );
        assert_eq!(
            resolve_config_with_env(tmp.path(), &xdg, None).unwrap(),
            ResolvedCacheProviderConfig::Sprites(struo_frontend::SpritesProviderConfig::default())
        );
        let remote = resolve_execution_unresolved(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.provider, "cloud");
        assert_eq!(remote.executor.as_deref(), Some("sprites"));
        assert!(remote.environment.is_none());
        assert!(remote.properties.is_empty());
    }

    #[test]
    fn sprites_cache_rejects_zero_capacity_without_provisioning() {
        let tmp = TempDir::new().unwrap();
        let Err(error) = build_provider(
            &xdg_under(tmp.path()),
            ResolvedCacheProviderConfig::Sprites(struo_frontend::SpritesProviderConfig {
                cache_max_size_bytes: 0,
                read_only: false,
            }),
        ) else {
            panic!("zero capacity must be rejected");
        };
        assert!(format!("{error:#}").contains("cache_max_size_bytes"));
    }

    #[test]
    fn tensorlake_resolves_prepared_images_and_snapshots() {
        for kind in ["image", "snapshot"] {
            let tmp = TempDir::new().unwrap();
            let xdg = xdg_under(tmp.path());
            write_workspace(
                tmp.path(),
                &format!(
                    r#"
infrastructure(
    name = "remote_tests",
    kind = "tensorlake",
    {kind} = "node-tests-v1",
    namespace = "ns-one",
)

use_infrastructure(execution = {{"provider": "remote_tests"}})
"#
                ),
            );
            let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();
            assert_eq!(remote.executor.as_deref(), Some("tensorlake"));
            assert_eq!(remote.environment.as_deref(), Some("node-tests-v1"));
            assert_eq!(remote.properties["namespace"], "ns-one");
            assert_eq!(remote.properties["environment_kind"], kind);
            assert_eq!(
                struo_core::Executor::from_binding(&remote).unwrap(),
                struo_core::Executor::Tensorlake
            );
            let roundtrip: RemoteExecution =
                serde_json::from_slice(&serde_json::to_vec(&remote).unwrap()).unwrap();
            assert_eq!(roundtrip, remote);
            assert_eq!(
                resolve_execution(tmp.path(), &xdg, Some("remote_tests")).unwrap(),
                remote
            );
        }
        for invalid in [
            "image = 'one', snapshot = 'two', namespace = 'ns'",
            "image = 'one', namespace = ''",
            "namespace = 'ns'",
        ] {
            let tmp = TempDir::new().unwrap();
            write_workspace(
                tmp.path(),
                &format!("infrastructure(name = 'remote_tests', kind = 'tensorlake', {invalid})\n"),
            );
            assert!(
                resolve_execution(tmp.path(), &xdg_under(tmp.path()), Some("remote_tests"))
                    .is_err()
            );
        }
    }

    #[test]
    fn resolve_execution_uses_named_opensandbox_image() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
infrastructure(
    name = "self_hosted",
    kind = "opensandbox",
    image = "node:22-bookworm",
)

use_infrastructure(
    execution = {"provider": "self_hosted", "properties": {"secure_access": False}},
)
"#,
        );
        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();
        assert_eq!(remote.provider, "self_hosted");
        assert_eq!(remote.executor.as_deref(), Some("opensandbox"));
        assert_eq!(remote.environment.as_deref(), Some("node:22-bookworm"));
        assert_eq!(remote.properties["secure_access"], false);
        assert_eq!(
            struo_core::Executor::from_binding(&remote).unwrap(),
            struo_core::Executor::OpenSandbox
        );
    }

    #[test]
    fn resolve_execution_uses_named_docker_image() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
use_infrastructure(
    execution = {"provider": "container_tests", "account": "acme", "project": "tests"},
)

infrastructure(
    name = "container_tests",
    kind = "docker",
    image = "node:22-bookworm",
)
"#,
        );

        let remote = resolve_execution(tmp.path(), &xdg, None).unwrap();
        assert_eq!(
            remote,
            RemoteExecution {
                provider: "container_tests".to_string(),
                executor: Some("docker".to_string()),
                environment: Some("node:22-bookworm".to_string()),
                account: Some("acme".to_string()),
                project: Some("tests".to_string()),
                properties: BTreeMap::new(),
            }
        );
        let explicit = resolve_execution(tmp.path(), &xdg, Some("container_tests")).unwrap();
        assert_eq!(explicit, remote);
    }

    #[test]
    fn docker_provider_rejects_cache_and_auth_roles() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
use_infrastructure(cache = {"provider": "container_tests"})

infrastructure(
    name = "container_tests",
    kind = "docker",
    image = "node:22-bookworm",
)
"#,
        );

        let error = resolve_config_with_env(tmp.path(), &xdg, None).unwrap_err();
        assert!(format!("{error:#}").contains("not a cache"));
        let error = resolve_auth_provider(tmp.path(), &xdg, "container_tests").unwrap_err();
        assert!(error.to_string().contains("not shared caching"));
    }

    #[test]
    fn resolve_execution_supports_builtin_docker() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        assert_eq!(
            resolve_execution(tmp.path(), &xdg, Some("docker")).unwrap(),
            RemoteExecution::provider("docker")
        );
    }

    #[test]
    fn resolve_execution_explicit_provider_beats_workspace_config() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
use_infrastructure(execution = {"provider": "tuist"})

infrastructure(name = "tuist", kind = "tuist", account = "acme")
"#,
        );

        let remote = resolve_execution(tmp.path(), &xdg, Some("daytona")).unwrap();

        assert_eq!(remote, RemoteExecution::provider("daytona"));
    }

    #[test]
    fn resolve_auth_provider_uses_workspace_provider_when_requested() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_workspace(
            tmp.path(),
            r#"
cache_provider(
    kind = "tuist",
    url = "https://self-hosted.example.com",
    account = "acme",
)
"#,
        );

        let config = expect_tuist(resolve_auth_provider(tmp.path(), &xdg, "workspace").unwrap());

        assert_eq!(config.url, "https://self-hosted.example.com");
        assert_eq!(config.provider_name, "tuist");
    }

    #[test]
    fn resolve_auth_provider_falls_back_to_named_user_provider() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());
        write_user_config(
            &xdg,
            r#"
[infrastructures.acme]
kind = "tuist"
url = "https://cache.acme.dev"
account = "acme"
"#,
        );

        let config = expect_tuist(resolve_auth_provider(tmp.path(), &xdg, "acme").unwrap());

        assert_eq!(config.url, "https://cache.acme.dev");
        assert_eq!(config.provider_name, "acme");
    }

    #[test]
    fn resolve_auth_provider_supports_builtin_tuist() {
        let tmp = TempDir::new().unwrap();
        let xdg = xdg_under(tmp.path());

        let config = expect_tuist(resolve_auth_provider(tmp.path(), &xdg, "tuist").unwrap());

        assert_eq!(config.url, DEFAULT_TUIST_URL);
        assert_eq!(config.provider_name, "tuist");
    }
}
