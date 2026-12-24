//! Infrastructure a program passes while it runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};
use serde_json::Value;
use struo_cas::{CacheProvider, Credentials};
use struo_frontend::{InfrastructureConfig, InfrastructureSnapshot, RuntimeInfrastructure};

use crate::{Cache, Error, Result};

/// Cache and execution providers that override the ones a workspace and the
/// user's configuration declare.
///
/// The fields are those of `infrastructure(...)` and `use_infrastructure(...)`
/// in `struo.star`. Pass it to [`CacheOptions::infrastructure`].
///
/// ```no_run
/// # fn example(token: &str) -> struo::Result<()> {
/// let infrastructure = struo::Infrastructure::new()
///     .provider(
///         "farm",
///         serde_json::json!({
///             "kind": "reapi",
///             "url": "grpcs://build.example.com",
///             "auth": {"kind": "bearer", "token_env": "FARM_TOKEN"},
///         }),
///     )
///     .cache("farm")
///     .execution("farm")
///     .credential("FARM_TOKEN", token);
/// let cache = struo::CacheOptions::new()
///     .infrastructure(infrastructure)
///     .open()?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default)]
pub struct Infrastructure {
    configuration: RuntimeInfrastructure,
    credentials: BTreeMap<String, Secret>,
}

/// Never printed, by itself or in an error about it.
#[derive(Clone)]
struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

impl Infrastructure {
    /// Infrastructure that overrides nothing yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Declare a provider with the arguments `infrastructure(...)` takes, as an
    /// object. It replaces a declared one of the same name.
    #[must_use]
    pub fn provider(mut self, name: impl Into<String>, settings: impl Into<Value>) -> Self {
        self.configuration
            .providers
            .insert(name.into(), settings.into());
        self
    }

    /// Choose the cache: a provider's name, `local` for no shared cache, or an
    /// object as in `use_infrastructure(cache = ...)`.
    #[must_use]
    pub fn cache(mut self, provider: impl Into<Value>) -> Self {
        self.configuration.cache = Some(provider.into());
        self
    }

    /// Choose where commands run: a provider's name, or an object as in
    /// `use_infrastructure(execution = ...)`.
    #[must_use]
    pub fn execution(mut self, provider: impl Into<Value>) -> Self {
        self.configuration.execution = Some(provider.into());
        self
    }

    /// Supply the value of an environment variable a provider reads, such as
    /// the one its `token_env` names or `E2B_API_KEY`. It takes precedence over
    /// this process's variable and is only used for this infrastructure.
    #[must_use]
    pub fn credential(mut self, variable: impl Into<String>, value: impl Into<String>) -> Self {
        self.credentials
            .insert(variable.into(), Secret(value.into()));
        self
    }
}

impl<'de> Deserialize<'de> for Infrastructure {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error as _;
        let mut fields = serde_json::Map::deserialize(deserializer)?;
        let credentials = match fields.remove("credentials") {
            None | Some(Value::Null) => BTreeMap::new(),
            Some(Value::Object(values)) => values
                .into_iter()
                .map(|(name, value)| match value {
                    Value::String(value) => Ok((name, Secret(value))),
                    _ => Err(D::Error::custom(format!(
                        "credential `{name}` must be a string"
                    ))),
                })
                .collect::<std::result::Result<_, _>>()?,
            Some(_) => return Err(D::Error::custom("credentials must be a map of strings")),
        };
        if fields.get("providers").is_some_and(Value::is_null) {
            fields.remove("providers");
        }
        Ok(Self {
            configuration: serde_json::from_value(Value::Object(fields))
                .map_err(|error| D::Error::custom(format!("invalid infrastructure: {error}")))?,
            credentials,
        })
    }
}

/// Where a cache was opened, which also decides where its commands can run.
#[derive(Debug, Clone, Default)]
pub(crate) struct Origin {
    workspace: Option<PathBuf>,
    infrastructure: InfrastructureConfig,
    credentials: Credentials,
}

impl Origin {
    /// Whether anything here can choose an execution provider.
    pub(crate) fn configures(&self) -> bool {
        self.workspace.is_some() || self.infrastructure != InfrastructureConfig::default()
    }

    pub(crate) fn workspace(&self) -> Option<&Path> {
        self.workspace.as_deref()
    }

    /// Run `work` with this infrastructure in place of what `workspace`
    /// declares, for lookups at the path `work` gets.
    pub(crate) fn within<T>(
        &self,
        workspace: Option<&Path>,
        work: impl FnOnce(&Path) -> T,
    ) -> Result<T> {
        let scope = InfrastructureSnapshot::overridden(workspace, &self.infrastructure)?;
        Ok(self
            .credentials
            .clone()
            .sync_scope(|| scope.sync_scope(|| work(workspace.unwrap_or(Path::new(""))))))
    }
}

/// How to open a [`Cache`].
#[derive(Debug, Clone, Default)]
#[must_use = "options do nothing until the cache is opened"]
pub struct CacheOptions {
    workspace: Option<PathBuf>,
    root: Option<PathBuf>,
    infrastructure: Option<Infrastructure>,
}

impl CacheOptions {
    /// The local cache the command line uses by default.
    pub fn new() -> Self {
        Self::default()
    }

    /// Use the cache the command line uses in this directory.
    pub fn workspace(mut self, workspace: impl Into<PathBuf>) -> Self {
        self.workspace = Some(workspace.into());
        self
    }

    /// Keep local entries in this directory. It cannot be combined with
    /// [`workspace`](Self::workspace).
    pub fn root(mut self, root: impl Into<PathBuf>) -> Self {
        self.root = Some(root.into());
        self
    }

    /// Override the infrastructure the workspace, `STRUO_CACHE_PROVIDER`, and
    /// the user's configuration choose. Builds and commands that use this cache
    /// find these providers too.
    pub fn infrastructure(mut self, infrastructure: Infrastructure) -> Self {
        self.infrastructure = Some(infrastructure);
        self
    }

    /// Open the cache.
    pub fn open(self) -> Result<Cache> {
        struo_host_tree::program::embed();
        if self.workspace.is_some() && self.root.is_some() {
            return Err(Error::InvalidArgument(
                "a local cache root and a workspace cannot be used together".into(),
            ));
        }
        let xdg = struo_core::Xdg::from_env();
        let store = self.root.unwrap_or_else(|| xdg.struo_cas());
        let Infrastructure {
            configuration,
            credentials,
        } = self.infrastructure.unwrap_or_default();
        let origin = Origin {
            workspace: self.workspace,
            infrastructure: configuration.into_config()?,
            credentials: Credentials::new(
                credentials
                    .into_iter()
                    .map(|(name, Secret(value))| (name, value))
                    .collect(),
            ),
        };
        let chosen = origin.infrastructure.cache.is_some();
        let provider = CacheProvider::with_credentials(origin.credentials.clone(), || {
            if origin.workspace.is_none() && !chosen {
                return Ok(CacheProvider::open_local(store));
            }
            let config = origin
                .within(origin.workspace(), |workspace| {
                    struo_frontend::resolve_cache_provider(
                        workspace,
                        &xdg.config_home.join("struo").join("config.toml"),
                        std::env::var("STRUO_CACHE_PROVIDER")
                            .ok()
                            .filter(|_| !chosen),
                    )
                })?
                .map_err(|error| struo_cas::Error::InvalidConfig {
                    provider: "workspace",
                    message: error.to_string(),
                })?;
            match crate::cache::build_provider(&xdg, &store, config) {
                // A machine without the credential of the cache its workspace
                // chooses still caches locally. A program that chooses one
                // itself needs to know.
                Err(error) if !chosen && error.kind() == struo_cas::ErrorKind::Unauthenticated => {
                    Ok(CacheProvider::without_credential(store, &error))
                }
                provider => Ok::<_, Error>(provider?),
            }
        })?;
        Ok(Cache::opened(provider, origin))
    }
}

#[cfg(test)]
mod tests;
