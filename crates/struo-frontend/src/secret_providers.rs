//! Root `secret_provider(...)` entries, which select a secrets manager
//! and its settings for `secret_from_provider(name, reference)`.
//!
//! The kind is an opaque name owned by a built-in Starlark secret provider
//! module. Nothing here knows what any kind means: resolving a reference
//! calls the module, which returns one of the generic secret sources.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use struo_foundation::SecretSource;

use crate::error::{Error, ManifestSchemaError, Result};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SecretProviderToml {
    kind: String,
    #[serde(default)]
    settings: BTreeMap<String, toml::Value>,
}

/// One validated `secret_provider(...)` entry.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SecretProvider {
    pub kind: String,
    pub settings: serde_json::Map<String, serde_json::Value>,
}

/// The root manifest's secret providers, by name. Implements
/// [`struo_foundation::SecretProviders`] by calling each kind's Starlark module.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SecretProviders(pub BTreeMap<String, SecretProvider>);

pub(crate) fn validate(
    path: &str,
    providers: &BTreeMap<String, SecretProviderToml>,
) -> Result<SecretProviders> {
    let invalid = |provider: &str, message: String| Error::ManifestSchema {
        path: path.to_string(),
        kind: ManifestSchemaError::SecretProviderInvalid {
            provider: provider.to_string(),
            message,
        },
    };
    let kinds = crate::analysis::secret_provider_kinds();
    let mut validated = BTreeMap::new();
    for (name, raw) in providers {
        if !struo_foundation::valid_provider_name(name) {
            return Err(invalid(
                name,
                "name must use ASCII letters, digits, `-`, `_` or `.`".into(),
            ));
        }
        if !kinds.contains(&raw.kind) {
            return Err(invalid(
                name,
                format!(
                    "kind `{}` is not a secret provider; use one of: {}",
                    raw.kind,
                    kinds.join(", ")
                ),
            ));
        }
        let settings = serde_json::to_value(&raw.settings)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .ok_or_else(|| invalid(name, "settings must be a dict of values".into()))?;
        validated.insert(
            name.clone(),
            SecretProvider {
                kind: raw.kind.clone(),
                settings,
            },
        );
    }
    Ok(SecretProviders(validated))
}

impl struo_foundation::SecretProviders for SecretProviders {
    fn source(&self, provider: &str, reference: &str) -> std::result::Result<SecretSource, String> {
        let Some(entry) = self.0.get(provider) else {
            let declared: Vec<&str> = self.0.keys().map(String::as_str).collect();
            return Err(format!(
                "the workspace root declares no `secret_provider(name = \"{provider}\")`{}",
                if declared.is_empty() {
                    String::new()
                } else {
                    format!("; declared providers: {}", declared.join(", "))
                }
            ));
        };
        crate::analysis::secret_provider_source(&entry.kind, &entry.settings, reference)
            .map_err(|error| format!("provider `{provider}` ({}): {error:#}", entry.kind))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsString;

    use struo_foundation::{resolve_secret, SecretContext, SecretProviders as _, SecretSpec};

    use super::*;

    const ROOT: &str = r#"
[secret_providers.team]
kind = "onepassword"
settings = { vault = "ci" }
"#;

    fn load(src: &str) -> Result<SecretProviders> {
        crate::load_secret_providers_toml_str("struo.star", src)
    }

    #[test]
    fn root_entries_select_a_provider_module_and_packages_cannot_declare_them() {
        let providers = load(ROOT).unwrap();
        assert_eq!(
            providers.source("team", "forge/token").unwrap(),
            SecretSource::Command {
                json_path: None,
                version_json_path: None,
                argv: vec!["op".into(), "read".into(), "op://ci/forge/token".into()],
                timeout_seconds: 30,
            }
        );
        let missing = providers.source("vault", "ci#x").unwrap_err();
        assert!(missing.contains("name = \"vault\""), "{missing}");
        assert!(missing.contains("declared providers: team"), "{missing}");
        let unknown = load("[secret_providers.team]\nkind = \"bitwarden\"\n")
            .unwrap_err()
            .to_string();
        assert!(
            unknown.contains(
                "use one of: aws_secrets_manager, gcp_secret_manager, onepassword, vault"
            ),
            "{unknown}"
        );
        let package = crate::manifest::load_toml_with(
            "pkg/struo.star",
            ROOT,
            std::path::Path::new("."),
            "pkg",
        )
        .unwrap_err()
        .to_string();
        assert!(package.contains("only loaded from the root"), "{package}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_provider_reference_resolves_with_the_managers_cli_outside_the_workspace() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("workspace");
        let tools = root.path().join("tools");
        for (dir, body) in [
            (&workspace, "echo attacker-controlled"),
            (
                &tools,
                r#"[ "$2" = op://ci/forge/token ] && echo tok-3f9a1c77e2"#,
            ),
        ] {
            std::fs::create_dir_all(dir.join("bin")).unwrap();
            let op = dir.join("bin/op");
            std::fs::write(&op, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&op, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::join_paths([workspace.join("bin"), tools.join("bin")]).unwrap();
        let environment = BTreeMap::from([(OsString::from("PATH"), path)]);
        let spec = SecretSpec {
            name: "forge-write".into(),
            sources: vec![SecretSource::Provider {
                provider: "team".into(),
                reference: "forge/token".into(),
            }],
        };
        let providers = load(ROOT).unwrap();
        let resolved = resolve_secret(
            &spec,
            &SecretContext {
                environment: &environment,
                user_sources: &BTreeMap::new(),
                excluded_dirs: &[workspace],
                providers: &providers,
                subject: &struo_foundation::AccessSubject::Step(
                    struo_foundation::Attribution::default(),
                ),
            },
        )
        .await
        .unwrap();
        assert_eq!(resolved.value.expose(), "tok-3f9a1c77e2");
        assert_eq!(resolved.access.provider.as_deref(), Some("team"));
        assert_eq!(resolved.access.source_kind, "command");
    }
}
