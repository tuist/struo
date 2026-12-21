use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::{CacheProviderError, Error, NamedCacheProviderConfig, Result};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct UserConfig {
    pub(super) infrastructure: Option<UserInfrastructureConfig>,
    pub(super) infrastructures: BTreeMap<String, UserCacheProvider>,
    pub(super) cache_provider: Option<UserCacheProviderBinding>,
    pub(super) cache_providers: BTreeMap<String, UserCacheProvider>,
    pub(super) secrets: BTreeMap<String, UserSecretEntry>,
}

/// `[secrets.<name>]`: the source this machine uses for a secret whose
/// declaration lists `secret_from_user_config()`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UserSecretEntry {
    source: UserSecretSource,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct UserSecretSource {
    env: Option<String>,
    command: Option<Vec<String>>,
    timeout_seconds: Option<u64>,
    file: Option<String>,
    json_path: Option<String>,
}

const DEFAULT_SECRET_COMMAND_TIMEOUT_SECONDS: u64 = 30;

impl UserConfig {
    /// The per-machine secret sources, each checked as a declared source is.
    pub(super) fn secret_sources(
        &self,
        path: &Path,
    ) -> Result<BTreeMap<String, struo_core::SecretSource>> {
        self.secrets
            .iter()
            .map(|(name, entry)| {
                let invalid = |message: String| Error::Parse {
                    path: path.display().to_string(),
                    message: format!("[secrets.{name}] {message}"),
                };
                let UserSecretSource {
                    env,
                    command,
                    timeout_seconds,
                    file,
                    json_path,
                } = entry.source.clone();
                let source = match (env, command, file) {
                    (Some(name), None, None) if timeout_seconds.is_none() && json_path.is_none() => {
                        struo_core::SecretSource::Env { name }
                    }
                    (None, Some(argv), None) if json_path.is_none() => {
                        struo_core::SecretSource::Command {
                            argv,
                            timeout_seconds: timeout_seconds
                                .unwrap_or(DEFAULT_SECRET_COMMAND_TIMEOUT_SECONDS),
                            json_path: None,
                            version_json_path: None,
                        }
                    }
                    (None, None, Some(path)) if timeout_seconds.is_none() => {
                        struo_core::SecretSource::File {
                            path,
                            json_path,
                            version_json_path: None,
                        }
                    }
                    _ => {
                        return Err(invalid(
                            "source must set exactly one of `env`, `command` (with optional `timeout_seconds`), or `file` (with optional `json_path`)"
                                .into(),
                        ))
                    }
                };
                source
                    .validate()
                    .map_err(|error| invalid(error.to_string()))?;
                Ok((name.clone(), source))
            })
            .collect()
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct UserInfrastructureConfig {
    pub(super) cache: Option<UserCacheProviderBinding>,
    execution: Option<crate::cache_provider::ExecutionProviderToml>,
}

impl UserInfrastructureConfig {
    /// The user's default execution binding, validated when the file loaded.
    pub(super) fn execution(&self, path: &Path) -> Result<Option<crate::ExecutionProviderConfig>> {
        self.execution
            .clone()
            .map(|binding| {
                binding.into_config(&path.display().to_string(), "infrastructure.execution")
            })
            .transpose()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UserCacheProviderBinding {
    #[serde(alias = "provider")]
    pub(super) name: String,
    account: Option<String>,
    project: Option<String>,
}

impl UserCacheProviderBinding {
    pub(super) fn into_named(self) -> NamedCacheProviderConfig {
        NamedCacheProviderConfig {
            name: self.name,
            account: self.account,
            project: self.project,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum UserCacheProvider {
    Tuist {
        url: Option<String>,
        oauth_client_id: Option<String>,
        account: Option<String>,
        project: Option<String>,
    },
    ObjectStore(crate::ObjectStoreCacheProviderConfig),
    HttpCache(crate::HttpCacheProviderConfig),
    Sprites(crate::SpritesProviderConfig),
    Reapi(crate::ReapiProviderConfig),
}

pub(super) fn take_named_user_provider(
    config: &mut UserConfig,
    name: &str,
) -> Option<UserCacheProvider> {
    config
        .infrastructures
        .remove(name)
        .or_else(|| config.cache_providers.remove(name))
}

pub(super) fn load_user_config(path: &Path) -> Result<UserConfig> {
    maybe_load_user_config(path)?.ok_or_else(|| Error::Read {
        path: path.display().to_string(),
        source: std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "user cache configuration does not exist",
        ),
    })
}

pub(super) fn maybe_load_user_config(path: &Path) -> Result<Option<UserConfig>> {
    let src = match std::fs::read_to_string(path) {
        Ok(src) => src,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(Error::Read {
                path: path.display().to_string(),
                source,
            });
        }
    };
    let mut config: UserConfig = toml::from_str(&src).map_err(|source| Error::Parse {
        path: path.display().to_string(),
        message: source.to_string(),
    })?;
    if let Some(binding) = config.cache_provider.as_mut() {
        normalize_binding(binding, path)?;
    }
    config.secret_sources(path)?;
    if let Some(infrastructure) = config.infrastructure.as_mut() {
        if let Some(binding) = infrastructure.cache.as_mut() {
            normalize_binding(binding, path)?;
        }
        if let Some(binding) = infrastructure.execution.as_ref() {
            binding
                .clone()
                .into_config(&path.display().to_string(), "infrastructure.execution")?;
        }
    }
    Ok(Some(config))
}

fn normalize_binding(binding: &mut UserCacheProviderBinding, path: &Path) -> Result<()> {
    binding.name = binding.name.trim().to_string();
    if binding.name.is_empty() {
        return Err(Error::CacheProvider {
            path: path.display().to_string(),
            kind: CacheProviderError::EmptyInfrastructureName,
        });
    }
    binding.account = non_empty(binding.account.take());
    binding.project = non_empty(binding.project.take());
    Ok(())
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}
