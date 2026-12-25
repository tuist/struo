//! Resolving the execution provider an action runs on.
//!
//! The command line and the SDK share this resolution, so a named
//! infrastructure selects the same adapter and environment from either.

use std::collections::BTreeMap;
use std::path::Path;

use struo_foundation::RemoteExecution;

use super::user::{
    maybe_load_user_config, take_named_user_provider, UserCacheProvider, UserConfig,
};
use crate::{
    load_infrastructure_config, CacheProviderError, Error, ExecutionProviderConfig,
    InfrastructureConfig, InfrastructureProviderConfig, Result,
};

const DEFAULT_EXECUTION_PROVIDER: &str = "microsandbox";

/// Resolve the execution binding for `workspace`. An explicit provider wins
/// over the workspace's `use_infrastructure(execution = ...)`, which wins over the
/// user default. Environment overrides are not applied; see
/// [`bind_execution_environment`].
pub fn resolve_execution_provider(
    workspace: &Path,
    user_config_path: &Path,
    explicit_provider: Option<&str>,
) -> Result<RemoteExecution> {
    Ok(
        configured_execution_provider(workspace, user_config_path, explicit_provider)?
            .unwrap_or_else(|| RemoteExecution::provider(DEFAULT_EXECUTION_PROVIDER)),
    )
}

/// Like [`resolve_execution_provider`], but `None` when nothing chooses a
/// provider, for callers that cannot run the default one.
pub fn configured_execution_provider(
    workspace: &Path,
    user_config_path: &Path,
    explicit_provider: Option<&str>,
) -> Result<Option<RemoteExecution>> {
    let workspace_config = load_infrastructure_config(workspace)?;
    if let Some(provider) = explicit_provider
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        let configured = match workspace_config.execution.clone() {
            Some(binding) => Some(binding),
            None => user_execution(user_config_path)?,
        };
        let binding = configured
            .filter(|binding| binding.name == provider)
            .unwrap_or_else(|| ExecutionProviderConfig {
                name: provider.to_string(),
                account: None,
                project: None,
                properties: BTreeMap::new(),
            });
        return resolve_binding(user_config_path, &workspace_config, binding).map(Some);
    }
    if let Some(binding) = workspace_config.execution.clone() {
        return resolve_binding(user_config_path, &workspace_config, binding).map(Some);
    }
    if let Some(config) = maybe_load_user_config(user_config_path)? {
        if let Some(binding) = config
            .infrastructure
            .as_ref()
            .map(|infrastructure| infrastructure.execution(user_config_path))
            .transpose()?
            .flatten()
        {
            return resolve_user_binding(user_config_path, binding, config).map(Some);
        }
    }
    Ok(None)
}

/// Fill execution fields that adapters read from the environment when the
/// configuration leaves them unset, using `lookup` to read each variable.
pub fn bind_execution_environment(
    mut binding: RemoteExecution,
    lookup: impl Fn(&str) -> Option<String>,
) -> RemoteExecution {
    let adapter = binding
        .executor
        .clone()
        .unwrap_or_else(|| binding.provider.clone());
    let present = |value: Option<String>| value.filter(|value| !value.trim().is_empty());
    if adapter == "vercel" {
        for (field, variable) in [
            (&mut binding.account, "VERCEL_TEAM_ID"),
            (&mut binding.project, "VERCEL_PROJECT_ID"),
        ] {
            if field.is_none() {
                *field = present(lookup(variable));
            }
        }
    }
    if adapter == "blaxel" && !binding.properties.contains_key("workspace") {
        if let Some(workspace) =
            present(lookup("STRUO_BLAXEL_WORKSPACE")).or_else(|| present(lookup("BL_WORKSPACE")))
        {
            binding
                .properties
                .insert("workspace".into(), workspace.into());
        }
    }
    if binding.environment.is_none() {
        let variable = match adapter.as_str() {
            "e2b" => Some("STRUO_E2B_TEMPLATE"),
            "microsandbox" => Some("STRUO_MICROSANDBOX_IMAGE"),
            _ => None,
        };
        binding.environment = variable.and_then(&lookup).filter(|value| !value.is_empty());
    }
    binding
}

fn user_execution(user_config_path: &Path) -> Result<Option<ExecutionProviderConfig>> {
    let Some(config) = maybe_load_user_config(user_config_path)? else {
        return Ok(None);
    };
    Ok(config
        .infrastructure
        .as_ref()
        .map(|infrastructure| infrastructure.execution(user_config_path))
        .transpose()?
        .flatten())
}

fn resolve_binding(
    user_config_path: &Path,
    workspace_config: &InfrastructureConfig,
    binding: ExecutionProviderConfig,
) -> Result<RemoteExecution> {
    if let Some(provider) = workspace_config.providers.get(&binding.name) {
        return from_workspace_provider(user_config_path, binding, provider.clone());
    }
    if let Some(config) = maybe_load_user_config(user_config_path)? {
        return resolve_user_binding(user_config_path, binding, config);
    }
    builtin(user_config_path, binding)
}

fn resolve_user_binding(
    user_config_path: &Path,
    binding: ExecutionProviderConfig,
    mut config: UserConfig,
) -> Result<RemoteExecution> {
    match take_named_user_provider(&mut config, &binding.name) {
        Some(provider) => from_user_provider(user_config_path, binding, provider),
        None => builtin(user_config_path, binding),
    }
}

fn builtin(user_config_path: &Path, binding: ExecutionProviderConfig) -> Result<RemoteExecution> {
    if is_builtin_execution_provider(&binding.name) {
        return Ok(from_binding(binding));
    }
    Err(error(
        user_config_path,
        CacheProviderError::ExecutionInfrastructureNotFound { name: binding.name },
    ))
}

fn from_workspace_provider(
    user_config_path: &Path,
    binding: ExecutionProviderConfig,
    provider: InfrastructureProviderConfig,
) -> Result<RemoteExecution> {
    let mut remote = from_binding(binding);
    let (executor, environment) = match provider {
        InfrastructureProviderConfig::Local => ("local", None),
        InfrastructureProviderConfig::Microsandbox(config) => ("microsandbox", Some(config.image)),
        InfrastructureProviderConfig::E2b(config) => ("e2b", Some(config.template)),
        InfrastructureProviderConfig::Sprites(_) => ("sprites", None),
        InfrastructureProviderConfig::Tensorlake {
            environment,
            environment_kind,
            namespace,
        } => {
            remote
                .properties
                .insert("environment_kind".into(), environment_kind.into());
            remote
                .properties
                .insert("namespace".into(), namespace.into());
            ("tensorlake", Some(environment))
        }
        InfrastructureProviderConfig::Daytona(config) => ("daytona", Some(config.image)),
        InfrastructureProviderConfig::Boat(config) => ("boat", Some(config.snapshot)),
        InfrastructureProviderConfig::LangSmith(config) => ("langsmith", Some(config.snapshot)),
        InfrastructureProviderConfig::Vercel(config) => ("vercel", Some(config.runtime)),
        InfrastructureProviderConfig::Together(config) => ("together", Some(config.snapshot)),
        InfrastructureProviderConfig::Northflank(config) => {
            remote
                .properties
                .entry("deployment_plan".into())
                .or_insert(config.deployment_plan.into());
            ("northflank", Some(config.image))
        }
        InfrastructureProviderConfig::Cloudflare(config) => ("cloudflare", Some(config.image)),
        InfrastructureProviderConfig::Docker(config) => ("docker", Some(config.image)),
        InfrastructureProviderConfig::OpenSandbox(config) => ("opensandbox", Some(config.image)),
        InfrastructureProviderConfig::Tuist(config) => {
            remote.account = remote.account.or(config.account);
            remote.project = remote.project.or(config.project);
            if remote.properties.contains_key("sandbox") {
                ("tuist-sandbox", None)
            } else {
                ("tuist", config.execution_image)
            }
        }
        InfrastructureProviderConfig::Runloop(config) => ("runloop", Some(config.blueprint)),
        InfrastructureProviderConfig::Blaxel(config) => ("blaxel", Some(config.image)),
        InfrastructureProviderConfig::Reapi(config) => {
            if !config.platform.is_empty() {
                remote
                    .properties
                    .insert("platform".into(), serde_json::json!(config.platform));
            }
            ("reapi", None)
        }
        InfrastructureProviderConfig::ObjectStore(_)
        | InfrastructureProviderConfig::HttpCache(_) => {
            return Err(error(
                user_config_path,
                CacheProviderError::CacheOnlyInfrastructure {
                    name: remote.provider,
                },
            ));
        }
    };
    remote.executor = Some(executor.into());
    remote.environment = environment;
    Ok(remote)
}

fn from_user_provider(
    user_config_path: &Path,
    binding: ExecutionProviderConfig,
    provider: UserCacheProvider,
) -> Result<RemoteExecution> {
    let ExecutionProviderConfig {
        name,
        account: binding_account,
        project: binding_project,
        properties,
    } = binding;
    Ok(match provider {
        UserCacheProvider::Sprites(_) => RemoteExecution {
            provider: name,
            properties,
            executor: Some("sprites".to_string()),
            environment: None,
            account: binding_account,
            project: binding_project,
        },
        UserCacheProvider::Tuist {
            account, project, ..
        } => RemoteExecution {
            provider: name,
            executor: Some(
                if properties.contains_key("sandbox") {
                    "tuist-sandbox"
                } else {
                    "tuist"
                }
                .to_string(),
            ),
            properties,
            environment: None,
            account: binding_account.or(account),
            project: binding_project.or(project),
        },
        UserCacheProvider::Reapi(config) => {
            let mut properties = properties;
            if !config.platform.is_empty() {
                properties.insert("platform".into(), serde_json::json!(config.platform));
            }
            RemoteExecution {
                provider: name,
                properties,
                executor: Some("reapi".to_string()),
                environment: None,
                account: binding_account,
                project: binding_project,
            }
        }
        UserCacheProvider::ObjectStore(_) | UserCacheProvider::HttpCache(_) => {
            return Err(error(
                user_config_path,
                CacheProviderError::CacheOnlyInfrastructure { name },
            ));
        }
    })
}

fn from_binding(binding: ExecutionProviderConfig) -> RemoteExecution {
    RemoteExecution {
        provider: binding.name,
        properties: binding.properties,
        executor: None,
        environment: None,
        account: binding.account,
        project: binding.project,
    }
}

fn is_builtin_execution_provider(name: &str) -> bool {
    matches!(
        name,
        "microsandbox"
            | "e2b"
            | "daytona"
            | "boat"
            | "langsmith"
            | "together"
            | "northflank"
            | "cloudflare"
            | "sprites"
            | "tensorlake"
            | "opensandbox"
            | "vercel"
            | "runloop"
            | "blaxel"
            | "docker"
    )
}

fn error(path: &Path, kind: CacheProviderError) -> Error {
    Error::CacheProvider {
        path: path.display().to_string(),
        kind,
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn user_config(root: &Path, body: &str) -> std::path::PathBuf {
        let path = root.join("config.toml");
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn explicit_beats_workspace_beats_user_beats_default() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let user = user_config(
            tmp.path(),
            "[infrastructure.execution]\nprovider = \"e2b\"\n",
        );
        let missing_user = tmp.path().join("missing.toml");

        assert_eq!(
            resolve_execution_provider(&workspace, &missing_user, None).unwrap(),
            RemoteExecution::provider(DEFAULT_EXECUTION_PROVIDER)
        );
        assert_eq!(
            resolve_execution_provider(&workspace, &user, None)
                .unwrap()
                .provider,
            "e2b"
        );
        std::fs::write(
            workspace.join("struo.star"),
            r#"use_infrastructure(
    execution = {"provider": "docker"},
)
"#,
        )
        .unwrap();
        assert_eq!(
            resolve_execution_provider(&workspace, &user, None)
                .unwrap()
                .provider,
            "docker"
        );
        assert_eq!(
            resolve_execution_provider(&workspace, &user, Some(" daytona "))
                .unwrap()
                .provider,
            "daytona"
        );
    }

    #[test]
    fn environment_fills_only_unset_fields() {
        let mut binding = RemoteExecution::provider("vercel");
        binding.project = Some("configured".into());
        let bound = bind_execution_environment(binding, |name| match name {
            "VERCEL_TEAM_ID" => Some("team".into()),
            "VERCEL_PROJECT_ID" => Some("from-env".into()),
            _ => None,
        });
        assert_eq!(bound.account.as_deref(), Some("team"));
        assert_eq!(bound.project.as_deref(), Some("configured"));
    }
}
