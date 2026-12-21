//! Hands resolved secrets to the parts of a run that declared them, and
//! records every hand-over.
//!
//! An action names a secret in its environment with [`secret_marker`], so
//! the action's identity holds the name and never the value. When the
//! executor starts the process, it asks the action's observer for each
//! marked value; the observer asks the run's [`SecretBroker`], which
//! resolves each secret once per run, publishes a
//! [`RunEvent::SecretAccessed`] for every request, and remembers the values
//! so output can be redacted.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::redact::Redactor;
use super::resolve::{resolve_secret, ResolvedSecret, SecretContext, SecretValue};
use super::source::{SecretError, SecretProviders, SecretSource, SecretSpec};
use crate::{AccessSubject, RunEvent, RunEventBus};

/// The server feature that receives secret access events. Clients send them
/// only to servers that advertise it.
pub const SECRET_ACCESS_FEATURE: &str = "secret_access.v1";

const MARKER_PREFIX: &str = "{{struo.secret:";
const MARKER_SUFFIX: &str = "}}";

/// The environment value that stands for secret `name` until the executor
/// starts the process.
#[must_use]
pub fn secret_marker(name: &str) -> String {
    format!("{MARKER_PREFIX}{name}{MARKER_SUFFIX}")
}

/// The secret a whole environment value names, if it is a marker.
#[must_use]
pub fn secret_marker_name(value: &str) -> Option<&str> {
    value
        .strip_prefix(MARKER_PREFIX)?
        .strip_suffix(MARKER_SUFFIX)
        .filter(|name| !name.is_empty() && !name.contains(MARKER_SUFFIX))
}

/// Whether `value` holds a marker anywhere, including one embedded in other
/// text, which Struo never substitutes.
#[must_use]
pub fn contains_secret_marker(value: &str) -> bool {
    value.contains(MARKER_PREFIX)
}

/// How a request for a secret ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessOutcome {
    Granted,
    /// No source was available on this machine.
    Unavailable,
    /// A source was available and failed, or the declaration was invalid.
    Failed,
}

/// One request for a secret, as published on the run's event bus and sent
/// to the infrastructure provider. It holds no value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretAccessEvent {
    pub at_epoch_ms: i64,
    pub subject: AccessSubject,
    pub secret: String,
    pub outcome: AccessOutcome,
    /// The kind of generic source that produced the value, when granted.
    pub source_kind: Option<&'static str>,
    /// The `[secret_providers.<name>]` entry the value came through.
    pub provider: Option<String>,
    pub from_user_config: bool,
    /// Why the request was refused. Names sources, never values.
    pub reason: Option<String>,
}

/// What the machine running a run offers for resolving secrets, owned so
/// the broker can outlive the caller that set it up.
pub struct SecretEnvironment {
    pub environment: BTreeMap<OsString, OsString>,
    pub user_sources: BTreeMap<String, SecretSource>,
    pub excluded_dirs: Vec<PathBuf>,
    pub providers: Arc<dyn SecretProviders + Send + Sync>,
}

type Resolution = tokio::sync::OnceCell<Result<ResolvedSecret, SecretError>>;

/// The run's single authority for secret values.
pub struct SecretBroker {
    machine: SecretEnvironment,
    bus: Option<RunEventBus>,
    /// The first declaration seen for each name, and how resolving it ended.
    /// Each name resolves on its own, so a slow source never holds up a
    /// grant of another secret.
    resolved: std::sync::Mutex<BTreeMap<String, (SecretSpec, Arc<Resolution>)>>,
    redactor: RwLock<Redactor>,
}

impl SecretBroker {
    #[must_use]
    pub fn new(machine: SecretEnvironment, bus: Option<RunEventBus>) -> Self {
        Self {
            machine,
            bus,
            resolved: std::sync::Mutex::default(),
            redactor: RwLock::default(),
        }
    }

    /// Hands `spec`'s value to `subject`, resolving it the first time any
    /// part of the run asks, and publishes the request. Every part of a run
    /// that names a secret must declare it the same way, so one name never
    /// stands for two credentials.
    pub async fn grant(
        &self,
        spec: &SecretSpec,
        subject: AccessSubject,
    ) -> Result<SecretValue, SecretError> {
        let resolution = {
            let mut resolved = self.resolved.lock().expect("secret broker lock");
            match resolved.get(&spec.name) {
                Some((first, _)) if first != spec => None,
                Some((_, resolution)) => Some(resolution.clone()),
                None => {
                    let resolution = Arc::new(Resolution::new());
                    resolved.insert(spec.name.clone(), (spec.clone(), resolution.clone()));
                    Some(resolution)
                }
            }
        };
        let outcome = match resolution {
            None => Err(SecretError::Invalid(format!(
                "secret `{}` is declared with different sources in two places in this run; declare it once and share the value",
                spec.name
            ))),
            Some(resolution) => resolution
                .get_or_init(|| async {
                    let outcome = match spec.validate() {
                        Ok(()) => {
                            resolve_secret(
                                spec,
                                &SecretContext {
                                    environment: &self.machine.environment,
                                    user_sources: &self.machine.user_sources,
                                    excluded_dirs: &self.machine.excluded_dirs,
                                    providers: self.machine.providers.as_ref(),
                                    subject: &subject,
                                },
                            )
                            .await
                        }
                        Err(error) => Err(error),
                    };
                    if let Ok(secret) = &outcome {
                        self.redactor
                            .write()
                            .expect("secret redactor lock")
                            .add(&spec.name, &secret.value);
                    }
                    outcome
                })
                .await
                .clone(),
        };
        let event = SecretAccessEvent {
            at_epoch_ms: now_epoch_ms(),
            subject,
            secret: spec.name.clone(),
            outcome: match &outcome {
                Ok(_) => AccessOutcome::Granted,
                Err(SecretError::Unavailable { .. }) => AccessOutcome::Unavailable,
                Err(_) => AccessOutcome::Failed,
            },
            source_kind: outcome
                .as_ref()
                .ok()
                .map(|secret| secret.access.source_kind),
            provider: outcome
                .as_ref()
                .ok()
                .and_then(|secret| secret.access.provider.clone()),
            from_user_config: outcome
                .as_ref()
                .is_ok_and(|secret| secret.access.from_user_config),
            reason: outcome.as_ref().err().map(ToString::to_string),
        };
        tracing::info!(
            secret = %event.secret,
            outcome = ?event.outcome,
            source_kind = event.source_kind,
            subject = ?event.subject,
            "secret requested"
        );
        if let Some(bus) = &self.bus {
            bus.publish(RunEvent::SecretAccessed(Box::new(event)));
        }
        outcome.map(|secret| secret.value)
    }

    /// `text` with every value this run has granted replaced, in any of
    /// the encodings [`Redactor`] knows.
    #[must_use]
    pub fn redact(&self, text: &str) -> String {
        let redactor = self.redactor.read().expect("secret redactor lock");
        redactor.redact(text).into_owned()
    }

    /// The name of a granted secret `bytes` contain, if any.
    #[must_use]
    pub fn find(&self, bytes: &[u8]) -> Option<String> {
        self.redactor
            .read()
            .expect("secret redactor lock")
            .find(bytes)
            .map(str::to_owned)
    }
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
