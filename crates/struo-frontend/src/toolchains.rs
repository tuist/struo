//! Root `[toolchains.<name>]` instances, which select one installation of a
//! toolchain family and name the committed facts file that describes it.
//!
//! The family is an opaque name owned by a target kind. Nothing here knows
//! what any family means.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use crate::error::{Error, ManifestSchemaError, Result};

/// Execution platforms a facts record may describe. Rust picks the guard
/// binary and the record variant from these, so families cannot add their own.
pub const TOOLCHAIN_PLATFORMS: &[&str] = &[
    "linux-arm64",
    "linux-x86_64",
    "macos-arm64",
    "macos-x86_64",
    "windows-arm64",
    "windows-x86_64",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolchainToml {
    family: String,
    #[serde(default)]
    select: BTreeMap<String, toml::Value>,
    #[serde(default)]
    platforms: Vec<String>,
    components: Option<Vec<String>>,
    facts: String,
    #[serde(default)]
    default: bool,
}

/// One validated toolchain instance from the root manifest.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolchainInstance {
    pub name: String,
    pub family: String,
    pub select: serde_json::Map<String, serde_json::Value>,
    pub platforms: Vec<String>,
    pub components: Option<Vec<String>>,
    /// Workspace-relative path of the committed facts file.
    pub facts: String,
    pub default: bool,
}

pub(crate) fn validate(
    path: &str,
    toolchains: &BTreeMap<String, ToolchainToml>,
) -> Result<Vec<ToolchainInstance>> {
    let invalid = |instance: &str, message: String| Error::ManifestSchema {
        path: path.to_string(),
        kind: ManifestSchemaError::ToolchainInvalid {
            instance: instance.to_string(),
            message,
        },
    };
    let mut defaults = BTreeSet::new();
    let mut instances = Vec::with_capacity(toolchains.len());
    for (name, raw) in toolchains {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            return Err(invalid(
                name,
                "name must use ASCII letters, digits, `-`, `_` or `.`".into(),
            ));
        }
        if raw.family.trim().is_empty() {
            return Err(invalid(name, "family must not be empty".into()));
        }
        if !is_workspace_relative(&raw.facts) {
            return Err(invalid(
                name,
                format!(
                    "facts = \"{}\" must be a workspace-relative path without `..`, such as \"toolchains/{name}.facts.json\"",
                    raw.facts
                ),
            ));
        }
        let mut seen = BTreeSet::new();
        for platform in &raw.platforms {
            if !TOOLCHAIN_PLATFORMS.contains(&platform.as_str()) {
                return Err(invalid(
                    name,
                    format!(
                        "platform `{platform}` is not one of {}",
                        TOOLCHAIN_PLATFORMS.join(", ")
                    ),
                ));
            }
            if !seen.insert(platform) {
                return Err(invalid(
                    name,
                    format!("platform `{platform}` is listed twice"),
                ));
            }
        }
        if let Some(components) = &raw.components {
            let unique: BTreeSet<_> = components.iter().collect();
            if unique.len() != components.len() || components.iter().any(String::is_empty) {
                return Err(invalid(
                    name,
                    "components must be distinct, non-empty names".into(),
                ));
            }
        }
        if raw.default && !defaults.insert(raw.family.clone()) {
            return Err(invalid(
                name,
                format!(
                    "family `{}` already has a default instance; mark only one with default = true",
                    raw.family
                ),
            ));
        }
        let Ok(serde_json::Value::Object(select)) = serde_json::to_value(&raw.select) else {
            return Err(invalid(name, "select must be a table".into()));
        };
        instances.push(ToolchainInstance {
            name: name.clone(),
            family: raw.family.clone(),
            select,
            platforms: raw.platforms.clone(),
            components: raw.components.clone(),
            facts: raw.facts.clone(),
            default: raw.default,
        });
    }
    Ok(instances)
}

fn is_workspace_relative(path: &str) -> bool {
    let path = Path::new(path);
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

/// Pick the instance of `family` a target uses: the one it names, else the
/// family's only instance, else the one marked `default`.
///
/// Returns `Ok(None)` when the workspace declares no instance of the family.
/// The error text names every candidate and the exact repair.
pub fn select_instance<'a>(
    instances: &'a [ToolchainInstance],
    family: &str,
    requested: Option<&str>,
) -> std::result::Result<Option<&'a ToolchainInstance>, String> {
    let candidates: Vec<_> = instances.iter().filter(|i| i.family == family).collect();
    let names = || {
        candidates
            .iter()
            .map(|i| format!("`{}`", i.name))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(requested) = requested {
        return match instances.iter().find(|i| i.name == requested) {
            Some(instance) if instance.family == family => Ok(Some(instance)),
            Some(instance) => Err(format!(
                "toolchain `{requested}` is a `{}` instance, not `{family}`; choose one of: {}",
                instance.family,
                if candidates.is_empty() {
                    "none declared".to_string()
                } else {
                    names()
                }
            )),
            None => Err(format!(
                "no [toolchains.{requested}] in the root struo.toml; `{family}` instances: {}",
                if candidates.is_empty() {
                    "none declared".to_string()
                } else {
                    names()
                }
            )),
        };
    }
    match candidates.as_slice() {
        [] => Ok(None),
        [only] => Ok(Some(only)),
        many => many.iter().find(|i| i.default).map(|i| Some(*i)).ok_or_else(|| {
            format!(
                "several `{family}` toolchain instances ({}) and none is the default; set `default = true` on one of them in the root struo.toml, or set the target's `toolchain` attribute",
                names()
            )
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Result<Vec<ToolchainInstance>> {
        #[derive(Deserialize)]
        struct Root {
            toolchains: BTreeMap<String, ToolchainToml>,
        }
        let root: Root = toml::from_str(src).unwrap();
        validate("struo.toml", &root.toolchains)
    }

    #[test]
    fn validates_instances() {
        let instances = parse(
            r#"
[toolchains.compiler-12]
family = "fixture"
select = { version = "26.4", build = "12.4.1" }
platforms = ["linux-x86_64"]
components = ["cross-arm64"]
facts = "toolchains/compiler-12.facts.json"
"#,
        )
        .unwrap();
        assert_eq!(instances[0].select["build"], "12.4.1");
        for (body, needle) in [
            ("family = 'x'\nfacts = '../x.json'", "workspace-relative"),
            ("family = 'x'\nfacts = '/x.json'", "workspace-relative"),
            (
                "family = 'x'\nfacts = 'x.json'\nplatforms = ['macos']",
                "not one of",
            ),
            ("family = ''\nfacts = 'x.json'", "family must not be empty"),
            (
                "family = 'x'\nfacts = 'x.json'\ncomponents = ['a', 'a']",
                "distinct",
            ),
        ] {
            let error = parse(&format!("[toolchains.t]\n{body}"))
                .unwrap_err()
                .to_string();
            assert!(error.contains(needle), "{body}: {error}");
        }
    }

    #[test]
    fn selection_prefers_named_then_only_then_default() {
        let instances = parse(
            r#"
[toolchains.a]
family = "fixture"
facts = "a.json"
[toolchains.b]
family = "fixture"
facts = "b.json"
[toolchains.r]
family = "rust"
facts = "r.json"
"#,
        )
        .unwrap();
        assert_eq!(
            select_instance(&instances, "rust", None)
                .unwrap()
                .unwrap()
                .name,
            "r"
        );
        assert_eq!(select_instance(&instances, "go", None).unwrap(), None);
        let error = select_instance(&instances, "fixture", None).unwrap_err();
        assert!(
            error.contains("`a`, `b`") && error.contains("default = true"),
            "{error}"
        );
        assert_eq!(
            select_instance(&instances, "fixture", Some("b"))
                .unwrap()
                .unwrap()
                .name,
            "b"
        );
        assert!(select_instance(&instances, "fixture", Some("r"))
            .unwrap_err()
            .contains("is a `rust` instance"));

        let mut with_default = instances.clone();
        with_default[1].default = true;
        assert_eq!(
            select_instance(&with_default, "fixture", None)
                .unwrap()
                .unwrap()
                .name,
            "b"
        );
    }

    #[test]
    fn rejects_two_defaults_for_one_family() {
        let error = parse(
            "[toolchains.a]\nfamily = 'x'\nfacts = 'a.json'\ndefault = true\n[toolchains.b]\nfamily = 'x'\nfacts = 'b.json'\ndefault = true\n",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("already has a default"), "{error}");
    }
}
