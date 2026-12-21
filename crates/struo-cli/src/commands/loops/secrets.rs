//! Resolves a loop's declared secrets on the loop machine, leaving an
//! access record for each read.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use struo_core::{Attribution, SecretContext, SecretSpec, SecretValue};

use super::state::AccessRecord;

/// What resolving secrets needs, loaded once per run.
pub(super) struct Secrets {
    environment: BTreeMap<OsString, OsString>,
    user_sources: BTreeMap<String, struo_core::SecretSource>,
    providers: struo_frontend::SecretProviders,
    excluded_dirs: Vec<PathBuf>,
    /// Where each read is reported, when the run reports to a server.
    pub(super) bus: Option<struo_core::RunEventBus>,
}

impl Secrets {
    /// `workspace` is the definition's checkout, whose root declares the
    /// secret providers; `excluded_dirs` holds every directory an agent or
    /// candidate can write, whose programs and files no source may use.
    pub(super) fn load(
        workspace: &Path,
        user_config: &Path,
        excluded_dirs: Vec<PathBuf>,
    ) -> Result<Self> {
        Ok(Self {
            environment: std::env::vars_os().collect(),
            user_sources: struo_frontend::user_secret_sources(user_config)
                .context("reading the secrets in the user configuration")?,
            providers: struo_frontend::load_secret_providers(workspace)
                .context("reading the workspace's secret providers")?,
            excluded_dirs,
            bus: None,
        })
    }

    pub(super) async fn resolve(
        &self,
        spec: &SecretSpec,
        attribution: &Attribution,
    ) -> Result<(SecretValue, AccessRecord)> {
        let subject = struo_core::AccessSubject::Step(attribution.clone());
        let context = SecretContext {
            environment: &self.environment,
            user_sources: &self.user_sources,
            excluded_dirs: &self.excluded_dirs,
            providers: &self.providers,
            subject: &subject,
        };
        let resolved = struo_core::resolve_secret(spec, &context).await;
        if let Some(bus) = &self.bus {
            let granted = resolved.as_ref().ok();
            bus.publish(struo_core::RunEvent::SecretAccessed(Box::new(
                struo_core::SecretAccessEvent {
                    at_epoch_ms: i64::try_from(super::state::now_ms()).unwrap_or_default(),
                    subject: subject.clone(),
                    secret: spec.name.clone(),
                    outcome: if granted.is_some() {
                        struo_core::AccessOutcome::Granted
                    } else {
                        struo_core::AccessOutcome::Failed
                    },
                    source_kind: granted.map(|secret| secret.access.source_kind),
                    provider: granted.and_then(|secret| secret.access.provider.clone()),
                    from_user_config: granted.is_some_and(|secret| secret.access.from_user_config),
                    fingerprint: None,
                    fingerprint_scope: None,
                    version: granted.and_then(|secret| secret.access.version.clone()),
                    reason: resolved.as_ref().err().map(ToString::to_string),
                },
            )));
        }
        let resolved = resolved.with_context(|| format!("resolving secret `{}`", spec.name))?;
        let record = AccessRecord {
            kind: "secret".to_string(),
            record: serde_json::to_value(&resolved.access)?,
        };
        Ok((resolved.value, record))
    }
}

/// The user configuration file Struo reads secrets from on this machine.
pub(super) fn user_config_path(xdg: &struo_core::Xdg) -> PathBuf {
    xdg.config_home.join("struo").join("config.toml")
}
