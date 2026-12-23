//! Data-only root manifest triggers and atomic declaration edits.

mod editor;
mod references;
mod validation;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{BuildConfiguration, ConfigurationOverrides, Diagnostic};

pub use editor::apply_trigger_operations;
pub use references::ref_matches;
pub use validation::validate_triggers;

/// Forge-neutral events a trigger can name. Adapters map a forge's own event
/// names onto these.
pub const TRIGGER_EVENTS: [&str; 4] = [
    "vcs.ref_changed",
    "vcs.change_proposed",
    "schedule",
    "manual",
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TriggerSpec {
    pub id: String,
    pub on: TriggerOn,
    pub invoke: Vec<TriggerInvocation>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TriggerOn {
    pub event: String,
    pub refs: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TriggerInvocation {
    /// An exact target id. Empty when `affected` selects the targets.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    /// Run the tests the observed change affects instead of one target.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub affected: bool,
    #[serde(alias = "capability")]
    pub verb: String,
    pub configuration: TriggerConfiguration,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TriggerConfiguration {
    pub os: String,
    pub arch: String,
    pub tokens: Vec<String>,
    /// A platform the workspace declares, applied as `--config platform=...`.
    /// Its operating system and architecture must match `os` and `arch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    /// Values for flags the workspace declares, applied as `--config <flag>=...`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flags: BTreeMap<String, String>,
}

impl TriggerConfiguration {
    /// Normalize an explicit platform and selection tokens without host
    /// defaults or the workspace's declarations.
    pub fn resolve(&self) -> crate::Result<BuildConfiguration> {
        BuildConfiguration::from_explicit(&self.os, &self.arch, self.tokens.clone())
    }

    /// The configuration this invocation runs in under the flags, config
    /// settings, and platforms of `workspace`, the workspace's loaded
    /// configuration. Like a `struo` command given `--config` values, but
    /// without the workspace's own configured operating system, architecture,
    /// and tokens.
    pub fn resolve_in(&self, workspace: &BuildConfiguration) -> crate::Result<BuildConfiguration> {
        let base = workspace.explicit_in_workspace(&self.os, &self.arch, self.tokens.clone())?;
        let platform = ConfigurationOverrides {
            platform: self.platform.clone(),
            ..ConfigurationOverrides::default()
        };
        let with_platform = base.merged_with(&platform)?;
        let moved = with_platform.os != base.os || with_platform.arch != base.arch;
        if let Some(name) = self.platform.as_ref().filter(|_| moved) {
            return Err(crate::Error::Analysis {
                source: Box::new(crate::analysis::AnalysisFailure {
                    diagnostic: Diagnostic::new(
                        "trigger_platform_mismatch",
                        format!(
                            "platform `{name}` builds for {}/{}, but the trigger configuration sets {}/{}",
                            with_platform.os, with_platform.arch, base.os, base.arch
                        ),
                    )
                    .with_attribute("configuration.platform")
                    .with_repair(format!(
                        "Set configuration os = \"{}\" and arch = \"{}\" to match platform `{name}`",
                        with_platform.os, with_platform.arch
                    )),
                }),
            });
        }
        with_platform.merged_with(&ConfigurationOverrides {
            flags: self
                .flags
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            ..ConfigurationOverrides::default()
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum TriggerEditOperation {
    Create { trigger: TriggerSpec },
    Update { id: String, trigger: TriggerSpec },
    Delete { id: String },
}

#[derive(Deserialize)]
struct TriggerManifest {
    #[serde(default)]
    trigger: Vec<TriggerSpec>,
}

/// Read trigger declarations without loading target kinds or project modules.
/// `path` is used for diagnostics; the caller supplies the root manifest source.
pub fn load_triggers_toml_str(path: &str, src: &str) -> Result<Vec<TriggerSpec>, Vec<Diagnostic>> {
    let manifest = toml::from_str::<TriggerManifest>(src).map_err(|error| {
        let message = crate::starlark_manifest::invalid_declaration(src, &error);
        vec![parse_diagnostic(path, message)]
    })?;
    let diagnostics = validate_triggers(&manifest.trigger);
    if diagnostics.is_empty() {
        Ok(manifest.trigger)
    } else {
        Err(diagnostics)
    }
}

fn parse_diagnostic(path: &str, error: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::new(
        "trigger_parse_error",
        format!("could not parse trigger declarations in `{path}`: {error}"),
    )
    .with_attribute("trigger")
    .with_repair("Use trigger(id = ..., on = {\"event\": ..., \"refs\": [...]}, invoke = [...]), where every invoke entry has target (or affected = True), verb, and configuration with os, arch and tokens")
}

pub(crate) fn root_only_diagnostic() -> Diagnostic {
    Diagnostic::new(
        "trigger_root_only",
        "trigger declarations are only allowed at the top level of struo.star",
    )
    .with_attribute("trigger")
    .with_repair("Move the trigger(...) calls out of directory(...) to the top level of struo.star")
}

#[cfg(test)]
mod tests;
