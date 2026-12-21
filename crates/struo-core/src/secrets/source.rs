use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The shortest value Struo accepts. Shorter values can't be found reliably
/// when scanning what a loop publishes.
pub const MIN_SECRET_BYTES: usize = 8;

const MAX_COMMAND_TIMEOUT_SECONDS: u64 = 300;

/// Where a secret's value can come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SecretSource {
    /// A variable in the environment of the process running the loop.
    Env { name: String },
    /// A command run on the loop host; its standard output, or one string
    /// field of it when it prints JSON, is the value. `argv[0]` is an
    /// absolute path or a bare program name looked up on a `PATH` without
    /// workspace directories.
    Command {
        argv: Vec<String>,
        timeout_seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        json_path: Option<String>,
        /// The field of the same JSON that holds the value's version, for
        /// access records.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version_json_path: Option<String>,
    },
    /// A file outside the workspace, or one string field of a JSON file.
    File {
        path: String,
        json_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version_json_path: Option<String>,
    },
    /// The source the user's configuration names for this secret on this
    /// machine.
    UserConfig,
    /// A `reference`, such as an item path, in a secrets manager the
    /// workspace root declares as `[secret_providers.<provider>]`. The
    /// provider's module turns it into one of the generic sources above.
    Provider { provider: String, reference: String },
}

impl SecretSource {
    /// A short name for records and diagnostics. Never includes a value.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Env { .. } => "env",
            Self::Command { .. } => "command",
            Self::File { .. } => "file",
            Self::UserConfig => "user_config",
            Self::Provider { .. } => "provider",
        }
    }

    /// Checks the source's own fields.
    pub fn validate(&self) -> Result<(), SecretError> {
        let invalid = |message: String| Err(SecretError::Invalid(message));
        match self {
            Self::Env { name } => {
                let valid = !name.is_empty()
                    && !name.starts_with(|c: char| c.is_ascii_digit())
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if !valid {
                    return invalid(format!(
                        "environment source `{name}` must be a variable name of letters, digits, and underscores"
                    ));
                }
            }
            Self::Command {
                argv,
                timeout_seconds,
                json_path,
                version_json_path,
            } => {
                validate_json_paths(
                    "command",
                    json_path.as_deref(),
                    version_json_path.as_deref(),
                )?;
                let Some(program) = argv.first() else {
                    return invalid("command source needs a program".into());
                };
                if program.is_empty()
                    || (!Path::new(program).is_absolute() && program.contains('/'))
                {
                    return invalid(format!(
                        "command source program `{program}` must be an absolute path or a bare program name, never a relative path"
                    ));
                }
                if *timeout_seconds == 0 || *timeout_seconds > MAX_COMMAND_TIMEOUT_SECONDS {
                    return invalid(format!(
                        "command source timeout must be between 1 and {MAX_COMMAND_TIMEOUT_SECONDS} seconds"
                    ));
                }
            }
            Self::File {
                path,
                json_path,
                version_json_path,
            } => {
                if !Path::new(path).is_absolute() {
                    return invalid(format!("file source path `{path}` must be absolute"));
                }
                validate_json_paths("file", json_path.as_deref(), version_json_path.as_deref())?;
            }
            Self::Provider {
                provider,
                reference,
            } => {
                if !valid_provider_name(provider) {
                    return invalid(format!(
                        "secret provider `{provider}` must be ASCII letters, digits, `-`, `_`, or `.`"
                    ));
                }
                if reference.is_empty() || reference.chars().any(char::is_control) {
                    return invalid(format!(
                        "provider `{provider}` needs a reference without control characters, such as `ci/forge-token`"
                    ));
                }
            }
            Self::UserConfig => {}
        }
        Ok(())
    }
}

fn validate_json_paths(
    kind: &str,
    json_path: Option<&str>,
    version_json_path: Option<&str>,
) -> Result<(), SecretError> {
    for (argument, path) in [
        ("json_path", json_path),
        ("version_json_path", version_json_path),
    ] {
        if path.is_some_and(|path| path.split('.').any(str::is_empty)) {
            return Err(SecretError::Invalid(format!(
                "{kind} source {argument} must be dot-separated field names, such as `tokens.access`"
            )));
        }
    }
    if version_json_path.is_some() && version_json_path == json_path {
        return Err(SecretError::Invalid(format!(
            "{kind} source version_json_path must name a different field than json_path"
        )));
    }
    if version_json_path.is_some() && json_path.is_none() {
        return Err(SecretError::Invalid(format!(
            "{kind} source version_json_path needs json_path, so the value and its version come from one JSON document"
        )));
    }
    Ok(())
}

/// Whether `name` can name a `[secret_providers.<name>]` entry.
#[must_use]
pub fn valid_provider_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// Turns a provider reference into the generic source that reads it. The
/// frontend implements this with each provider's Starlark module, so the
/// core names no secrets manager.
pub trait SecretProviders {
    /// The source for `reference` in the workspace's `provider` entry. It
    /// must be an environment, command, or file source. An error means the
    /// definition is wrong, such as an undeclared provider, and fails the
    /// secret.
    fn source(&self, provider: &str, reference: &str) -> Result<SecretSource, String>;
}

/// No providers: every provider source fails, naming the missing entry.
impl SecretProviders for () {
    fn source(&self, provider: &str, _reference: &str) -> Result<SecretSource, String> {
        Err(format!(
            "the workspace declares no `[secret_providers.{provider}]`"
        ))
    }
}

/// A declared secret: a name saying what it's for, and the ordered places
/// its value can come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretSpec {
    pub name: String,
    pub sources: Vec<SecretSource>,
}

impl SecretSpec {
    /// Checks the name and every source.
    pub fn validate(&self) -> Result<(), SecretError> {
        let valid_name = self
            .name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && self
                .name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !valid_name {
            return Err(SecretError::Invalid(format!(
                "secret name `{}` must be lowercase letters, digits, `-`, and `_`, such as `forge-write`",
                self.name
            )));
        }
        if self.sources.is_empty() {
            return Err(SecretError::Invalid(format!(
                "secret `{}` needs at least one source",
                self.name
            )));
        }
        let user_config = self
            .sources
            .iter()
            .filter(|source| matches!(source, SecretSource::UserConfig))
            .count();
        if user_config > 1 {
            return Err(SecretError::Invalid(format!(
                "secret `{}` lists secret_from_user_config() more than once",
                self.name
            )));
        }
        self.sources.iter().try_for_each(SecretSource::validate)
    }

    #[must_use]
    pub fn allows_user_config(&self) -> bool {
        self.sources
            .iter()
            .any(|source| matches!(source, SecretSource::UserConfig))
    }
}

/// Checks the user's per-machine sources against the secrets a loop
/// declares. An entry for a declared secret that doesn't list
/// `secret_from_user_config()` is refused, so the user configuration never
/// silently overrides the definition. Entries for secrets this loop doesn't
/// declare belong to other workspaces and are ignored.
pub fn validate_user_secret_sources(
    declared: &[SecretSpec],
    user: &BTreeMap<String, SecretSource>,
) -> Result<(), SecretError> {
    for spec in declared {
        if user.contains_key(&spec.name) && !spec.allows_user_config() {
            return Err(SecretError::Invalid(format!(
                "the user configuration sets a source for secret `{name}`, but its declaration doesn't list secret_from_user_config(); add it to the secret's sources or remove `[secrets.{name}]` from the user configuration",
                name = spec.name
            )));
        }
    }
    Ok(())
}

/// Why a secret could not be declared or resolved. Messages name secrets and
/// sources, never values.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    #[error("{0}")]
    Invalid(String),
    #[error("secret `{name}` has no available source on this machine; {tried}")]
    Unavailable { name: String, tried: String },
    #[error("secret `{name}` could not be read from its {kind} source: {reason}")]
    Failed {
        name: String,
        kind: &'static str,
        reason: String,
    },
}
