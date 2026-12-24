use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::io::AsyncReadExt;

use super::source::{SecretError, SecretProviders, SecretSource, SecretSpec, MIN_SECRET_BYTES};
use crate::AccessSubject;

const MAX_SECRET_SOURCE_BYTES: u64 = 64 * 1024;

/// A resolved value. It has no `Display` or `Serialize`, and `Debug` hides
/// it, so it can't reach a log or record by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn for_test(value: &str) -> Self {
        Self(value.into())
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(<redacted>)")
    }
}

/// What Struo needs from the machine running the loop to resolve secrets.
pub struct SecretContext<'a> {
    /// The environment the Struo process started with. Commands run with it,
    /// and environment sources read it, so nothing that changes the shell
    /// later, such as a workspace `.envrc`, can pick a source.
    pub environment: &'a BTreeMap<OsString, OsString>,
    /// Per-machine sources from the user configuration, by secret name.
    pub user_sources: &'a BTreeMap<String, SecretSource>,
    /// Workspace and worktree roots. Programs on `PATH` under them never run,
    /// and file sources under them are refused.
    pub excluded_dirs: &'a [PathBuf],
    /// The workspace's `secret_provider(...)`, which turn provider
    /// references into generic sources.
    pub providers: &'a (dyn SecretProviders + Sync),
    /// What the secret is resolved for, copied into its access record.
    pub subject: &'a AccessSubject,
}

/// A resolved secret and the record of reading it.
#[derive(Debug, Clone)]
pub struct ResolvedSecret {
    pub value: SecretValue,
    pub access: SecretAccess,
}

/// One secret read, for the run's audit. It holds no value, so the runtime
/// can store and publish it with the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretAccess {
    pub subject: AccessSubject,
    /// The secret's declared name.
    pub secret: String,
    /// Index into the declaration's sources.
    pub source_index: usize,
    /// The kind of generic source that produced the value. When the
    /// declaration's `user_config` source was used, this is the kind the user
    /// configured; for a provider, the kind its module returned.
    pub source_kind: &'static str,
    pub from_user_config: bool,
    /// The `secret_provider(...)` entry the value came through.
    pub provider: Option<String>,
    /// The value's version, when its source reports one, such as a secrets
    /// manager's version number.
    pub version: Option<String>,
    pub at_unix_ms: u64,
}

/// Resolves `spec` with the first source available on this machine.
///
/// A source is available when its variable is set (even to an empty value),
/// its file exists, its program is found, or, for `user_config`, when the
/// user configuration has an entry for the secret. A provider source is
/// available when the generic source its provider turns the reference into
/// is. An available source that fails ends resolution with an error: Struo
/// never falls back to the next source, so a broken session can't be
/// silently replaced by another credential.
pub fn resolve_secret<'a>(
    spec: &'a SecretSpec,
    context: &'a SecretContext<'a>,
) -> futures::future::BoxFuture<'a, Result<ResolvedSecret, SecretError>> {
    Box::pin(async move {
        let mut tried = Vec::new();
        for (index, declared) in spec.sources.iter().enumerate() {
            let (source, from_user_config) = match declared {
                SecretSource::UserConfig => match context.user_sources.get(&spec.name) {
                    Some(SecretSource::UserConfig) => {
                        return Err(SecretError::Invalid(format!(
                    "the user configuration's source for secret `{}` can't itself be user_config",
                    spec.name
                )))
                    }
                    Some(source) => (source, true),
                    None => {
                        tried.push(format!(
                            "no `[secrets.{}]` entry in the user configuration",
                            spec.name
                        ));
                        continue;
                    }
                },
                source => (source, false),
            };
            let failed = |kind: &'static str, reason: String| SecretError::Failed {
                name: spec.name.clone(),
                kind,
                reason,
            };
            let (reader, provider) = lower_provider(source, context, &failed)?;
            let (value, version) = match read_source(&reader, context)
                .await
                .map_err(|reason| failed(reader.kind(), reason))?
            {
                Read::Value(value, version) => (value, version),
                Read::Unavailable(why) => {
                    tried.push(match &provider {
                        Some(provider) => format!("provider `{provider}`: {why}"),
                        None => why,
                    });
                    continue;
                }
            };
            if value.len() < MIN_SECRET_BYTES {
                return Err(failed(
                    reader.kind(),
                    format!("the value is shorter than {MIN_SECRET_BYTES} bytes"),
                ));
            }
            let at_unix_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| {
                    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
                });
            return Ok(ResolvedSecret {
                value: SecretValue(value),
                access: SecretAccess {
                    subject: context.subject.clone(),
                    secret: spec.name.clone(),
                    source_index: index,
                    source_kind: reader.kind(),
                    from_user_config,
                    provider,
                    version,
                    at_unix_ms,
                },
            });
        }
        Err(SecretError::Unavailable {
            name: spec.name.clone(),
            tried: tried.join("; "),
        })
    })
}

/// Turns a provider source into the generic source its provider returns,
/// with the provider's name; any other source passes through unchanged.
fn lower_provider<'a>(
    source: &'a SecretSource,
    context: &SecretContext<'_>,
    failed: &impl Fn(&'static str, String) -> SecretError,
) -> Result<(Cow<'a, SecretSource>, Option<String>), SecretError> {
    let SecretSource::Provider {
        provider,
        reference,
    } = source
    else {
        return Ok((Cow::Borrowed(source), None));
    };
    let lowered = context
        .providers
        .source(provider, reference)
        .map_err(|reason| failed("provider", reason))?;
    if matches!(
        lowered,
        SecretSource::Provider { .. } | SecretSource::UserConfig
    ) {
        return Err(failed(
            "provider",
            format!(
                "provider `{provider}` must return an environment, command, or file source, not a {} source",
                lowered.kind()
            ),
        ));
    }
    lowered.validate().map_err(|error| {
        failed(
            "provider",
            format!("provider `{provider}` returned {error}"),
        )
    })?;
    Ok((Cow::Owned(lowered), Some(provider.clone())))
}

enum Read {
    /// The value, and its version when the source reports one.
    Value(String, Option<String>),
    /// Why the source isn't available on this machine.
    Unavailable(String),
}

/// Reads one generic source. Provider and user configuration sources are
/// replaced by generic ones before this.
async fn read_source(source: &SecretSource, context: &SecretContext<'_>) -> Result<Read, String> {
    match source {
        SecretSource::Env { name } => {
            let Some(value) = context.environment.get(&OsString::from(name)) else {
                return Ok(Read::Unavailable(format!("`{name}` is not set")));
            };
            value
                .to_str()
                .map(|value| Read::Value(value.to_owned(), None))
                .ok_or_else(|| format!("`{name}` is not valid UTF-8"))
        }
        SecretSource::File {
            path,
            json_path,
            version_json_path,
        } => {
            let path = Path::new(path);
            if !path.exists() {
                return Ok(Read::Unavailable(format!(
                    "`{}` does not exist",
                    path.display()
                )));
            }
            if is_excluded(path, context.excluded_dirs) {
                return Err(format!(
                    "`{}` is inside the workspace; file sources must be outside it",
                    path.display()
                ));
            }
            let file = tokio::fs::File::open(path)
                .await
                .map_err(|error| format!("opening `{}` failed: {error}", path.display()))?;
            let text = read_bounded(file).await?;
            select(
                text,
                json_path.as_deref(),
                version_json_path.as_deref(),
                &format!("`{}`", path.display()),
            )
        }
        SecretSource::Command {
            argv,
            timeout_seconds,
            json_path,
            version_json_path,
        } => {
            let Some(program) = find_program(&argv[0], context) else {
                return Ok(Read::Unavailable(format!(
                    "`{}` is not installed outside the workspace",
                    argv[0]
                )));
            };
            run_command(
                &program,
                &argv[1..],
                *timeout_seconds,
                &command_environment(context),
            )
            .await
            .and_then(|text| {
                select(
                    text,
                    json_path.as_deref(),
                    version_json_path.as_deref(),
                    &format!("the output of `{}`", argv[0]),
                )
            })
        }
        SecretSource::UserConfig | SecretSource::Provider { .. } => {
            Err(format!("a {} source can't be read directly", source.kind()))
        }
    }
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_excluded(path: &Path, excluded: &[PathBuf]) -> bool {
    let path = canonical(path);
    excluded.iter().any(|dir| path.starts_with(canonical(dir)))
}

fn find_program(program: &str, context: &SecretContext<'_>) -> Option<PathBuf> {
    let program_path = Path::new(program);
    if program_path.is_absolute() {
        return (program_path.is_file() && !is_excluded(program_path, context.excluded_dirs))
            .then(|| program_path.to_path_buf());
    }
    let path = context.environment.get(&OsString::from("PATH"))?;
    trusted_path_entries(path, context)
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable(candidate))
}

fn trusted_path_entries<'a>(
    path: &'a std::ffi::OsStr,
    context: &'a SecretContext<'_>,
) -> impl Iterator<Item = PathBuf> + 'a {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute() && !is_excluded(dir, context.excluded_dirs))
}

/// The environment a command source runs with. The program is trusted, but
/// whatever it starts in turn, such as the interpreter a `#!/usr/bin/env`
/// line names, is looked up on `PATH` too, so `PATH` keeps only the entries
/// `find_program` trusts. Other variables that name an excluded directory,
/// such as a module search path or interpreter options, are dropped.
fn command_environment(context: &SecretContext<'_>) -> BTreeMap<OsString, OsString> {
    let excluded: Vec<String> = context
        .excluded_dirs
        .iter()
        .flat_map(|dir| [dir.clone(), canonical(dir)])
        .map(|dir| dir.to_string_lossy().into_owned())
        .filter(|dir| !dir.is_empty())
        .collect();
    context
        .environment
        .iter()
        .filter_map(|(key, value)| {
            if key == "PATH" {
                let path = std::env::join_paths(trusted_path_entries(value, context)).ok()?;
                return Some((key.clone(), path));
            }
            let text = value.to_string_lossy();
            (!excluded.iter().any(|dir| text.contains(dir.as_str())))
                .then(|| (key.clone(), value.clone()))
        })
        .collect()
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

fn trim_line_ending(mut value: String) -> String {
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    value
}

async fn read_bounded(reader: impl tokio::io::AsyncRead + Unpin) -> Result<String, String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_SECRET_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_SECRET_SOURCE_BYTES {
        return Err(format!(
            "the output exceeds {} KiB",
            MAX_SECRET_SOURCE_BYTES / 1024
        ));
    }
    String::from_utf8(bytes).map_err(|_| "the output is not valid UTF-8".into())
}

/// The value in `text`, or the string field at `json_path` when `text` is
/// JSON, and the version at `version_json_path`. A version may be a string
/// or a number. Errors name fields, never values.
/// The longest version Struo records.
const MAX_VERSION_BYTES: usize = 128;

fn select(
    text: String,
    json_path: Option<&str>,
    version_json_path: Option<&str>,
    what: &str,
) -> Result<Read, String> {
    let Some(json_path) = json_path else {
        return Ok(Read::Value(trim_line_ending(text), None));
    };
    let document: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| format!("{what} is not JSON"))?;
    let field = |path: &str| {
        path.split('.')
            .try_fold(&document, |field, key| field.get(key))
            .ok_or_else(|| format!("{what} has no field `{path}`"))
    };
    let value = field(json_path)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("field `{json_path}` in {what} is not a string"))?;
    let version = version_json_path
        .map(|path| match field(path)? {
            serde_json::Value::String(version) => Ok(version.clone()),
            serde_json::Value::Number(version) => Ok(version.to_string()),
            _ => Err(format!(
                "field `{path}` in {what} is not a string or a number"
            )),
        })
        .transpose()?;
    // Records carry the version in the clear, so it must look like a
    // version and never like a credential.
    if let Some(version) = &version {
        if version.len() > MAX_VERSION_BYTES
            || !version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
            || (!value.is_empty() && version.contains(value.as_str()))
        {
            return Err(format!(
                "field `{}` in {what} doesn't look like a version: use at most {MAX_VERSION_BYTES} letters, digits, `.`, `_`, `:`, or `-`",
                version_json_path.unwrap_or_default()
            ));
        }
    }
    Ok(Read::Value(value, version))
}

async fn run_command(
    program: &Path,
    args: &[String],
    timeout_seconds: u64,
    environment: &BTreeMap<OsString, OsString>,
) -> Result<String, String> {
    // The filesystem root, so relative paths the program or its children
    // resolve never land in the workspace Struo runs from.
    let root = program.ancestors().last().unwrap_or(program);
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .current_dir(root)
        .env_clear()
        .envs(environment)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("starting `{}` failed: {error}", program.display()))?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let finished = async {
        let output = read_bounded(stdout).await;
        let status = child.wait().await.map_err(|error| error.to_string())?;
        if !status.success() {
            return Err(format!("`{}` exited with {status}", program.display()));
        }
        output.map(trim_line_ending)
    };
    tokio::time::timeout(Duration::from_secs(timeout_seconds), finished)
        .await
        .map_err(|_| {
            format!(
                "`{}` did not finish in {timeout_seconds} seconds",
                program.display()
            )
        })?
}
