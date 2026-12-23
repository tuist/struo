//! Typed flags, condition sets, and named platforms declared by the root
//! manifest. Each one lowers to configuration tokens, so `select()`,
//! configuration identity, and output scoping need nothing new.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::analysis::AnalysisFailure;
use crate::error::{Error, Result};
use crate::graph::Diagnostic;

/// `--config` keys that exist in every workspace, before declared flags.
pub const BUILT_IN_CONFIGURATION_KEYS: [&str; 4] = ["os", "arch", "token", "platform"];

/// A token no configuration activates, so `target_compatible_with` can name
/// it to mark a target incompatible everywhere a select branch sends it.
pub const NEVER_ACTIVE_TOKEN: &str = "incompatible";

/// a flag function such as `bool_flag(...)`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FlagToml {
    #[serde(rename = "type")]
    kind: FlagType,
    default: toml::Value,
    #[serde(default)]
    values: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FlagType {
    Bool,
    String,
    Int,
}

impl FlagType {
    fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::String => "string",
            Self::Int => "int",
        }
    }
}

/// `config_setting(...)`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfigSettingToml {
    match_all: Vec<String>,
}

/// `platform(...)`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct PlatformToml {
    parents: Vec<String>,
    os: Option<String>,
    arch: Option<String>,
    tokens: Vec<String>,
    constraints: BTreeMap<String, String>,
    flags: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Flag {
    kind: FlagType,
    default: String,
    values: Vec<String>,
}

/// A named configuration that `--config platform=<name>` applies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Platform {
    parent: Option<String>,
    pub(crate) os: Option<String>,
    pub(crate) arch: Option<String>,
    pub(crate) tokens: Vec<String>,
    pub(crate) constraints: BTreeMap<String, String>,
    /// Flag values, already checked and in canonical form.
    pub(crate) flags: BTreeMap<String, String>,
}

/// The flags, config settings, and platforms the root manifest declares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildSettings {
    flags: BTreeMap<String, Flag>,
    config_settings: BTreeMap<String, Vec<String>>,
    platforms: BTreeMap<String, Platform>,
}

fn failure(diagnostic: Diagnostic) -> Error {
    Error::Analysis {
        source: Box::new(AnalysisFailure { diagnostic }),
    }
}

fn quoted(names: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let names = names
        .into_iter()
        .map(|name| format!("`{}`", name.as_ref()))
        .collect::<Vec<_>>();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}

/// Names of flags, config settings, and platforms: they become tokens or
/// `--config` keys, so they cannot hold `=` or whitespace.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn invalid_name(setting: &str, name: &str) -> Error {
    failure(
        Diagnostic::new(
            "invalid_build_setting_name",
            format!(
                "{setting} `{name}` has an invalid name; use letters, digits, `_`, `-`, or `.`"
            ),
        )
        .with_repair(format!("rename `{name}` to something like `my_setting`")),
    )
}

/// The string form of a manifest value, for values that may be written as
/// their own type or as text.
fn raw_value(value: &toml::Value) -> Option<String> {
    match value {
        toml::Value::String(text) => Some(text.clone()),
        toml::Value::Integer(number) => Some(number.to_string()),
        toml::Value::Boolean(flag) => Some(flag.to_string()),
        _ => None,
    }
}

impl BuildSettings {
    pub(crate) fn from_toml(
        flags: BTreeMap<String, FlagToml>,
        config_settings: BTreeMap<String, ConfigSettingToml>,
        platforms: BTreeMap<String, PlatformToml>,
    ) -> Result<Self> {
        let mut settings = Self::default();
        for (name, flag) in flags {
            settings
                .flags
                .insert(name.clone(), checked_flag(&name, flag)?);
        }
        for (name, setting) in config_settings {
            if !valid_name(&name) {
                return Err(invalid_name("config_setting", &name));
            }
            if setting.match_all.is_empty() {
                return Err(failure(
                    Diagnostic::new(
                        "empty_config_setting",
                        format!("`config_setting(name = \"{name}\")` match_all is empty, so it would always match"),
                    )
                    .with_attribute("match_all")
                    .with_repair(format!(
                        "list the tokens that must all be active, such as `config_setting(name = \"{name}\", match_all = [\"linux\"])`"
                    )),
                ));
            }
            for token in &setting.match_all {
                settings.check_token(
                    &format!("`config_setting(name = \"{name}\")` match_all"),
                    token,
                )?;
            }
            settings.config_settings.insert(name, setting.match_all);
        }
        for (name, platform) in platforms {
            if !valid_name(&name) {
                return Err(invalid_name("platform", &name));
            }
            let context = format!("`platform(name = \"{name}\")`");
            if platform.parents.len() > 1 {
                return Err(failure(
                    Diagnostic::new(
                        "multiple_platform_parents",
                        format!("{context} declares multiple parents; only one is supported"),
                    )
                    .with_attribute("parents")
                    .with_repair("keep one parent or remove `parents`"),
                ));
            }
            if platform
                .constraints
                .iter()
                .any(|(key, value)| key.trim().is_empty() || value.trim().is_empty())
            {
                return Err(failure(
                    Diagnostic::new(
                        "invalid_platform",
                        format!("{context} has an empty constraint setting or value"),
                    )
                    .with_attribute("constraints")
                    .with_repair("give each constraint a non-empty setting and token"),
                ));
            }
            if [&platform.os, &platform.arch]
                .into_iter()
                .flatten()
                .any(|value| value.trim().is_empty())
                || platform.tokens.iter().any(|token| token.trim().is_empty())
            {
                return Err(failure(
                    Diagnostic::new(
                        "invalid_platform",
                        format!("{context} has an empty `os`, `arch`, or token"),
                    )
                    .with_repair("remove the empty value or give it a name"),
                ));
            }
            let mut values = BTreeMap::new();
            for (flag, value) in &platform.flags {
                let raw = raw_value(value).ok_or_else(|| {
                    failure(Diagnostic::new(
                        "invalid_flag_value",
                        format!("{context} sets flag `{flag}` to a value that is not a string, integer, or bool"),
                    ))
                })?;
                let value = settings
                    .flag_value(flag, &raw)
                    .map_err(|diagnostic| failure(diagnostic.in_context(&context)))?;
                values.insert(flag.clone(), value);
            }
            settings.platforms.insert(
                name,
                Platform {
                    parent: platform.parents.into_iter().next(),
                    os: platform.os,
                    arch: platform.arch,
                    tokens: platform.tokens,
                    constraints: platform.constraints,
                    flags: values,
                },
            );
        }
        settings.validate_platform_parents()?;
        Ok(settings)
    }

    fn validate_platform_parents(&self) -> Result<()> {
        let mut checked = BTreeSet::new();
        for start in self.platforms.keys() {
            let mut path = BTreeSet::new();
            let mut name = start;
            while !checked.contains(name) {
                if !path.insert(name) {
                    return Err(failure(
                        Diagnostic::new(
                            "platform_parent_cycle",
                            format!(
                                "`platform(name = \"{name}\")` is part of a platform parent cycle"
                            ),
                        )
                        .with_attribute("parents")
                        .with_repair(format!(
                            "remove `parents` from `platform(name = \"{name}\")` to break the cycle"
                        )),
                    ));
                }
                let Some(parent) = &self.platforms[name].parent else {
                    break;
                };
                if !self.platforms.contains_key(parent) {
                    return Err(failure(
                        Diagnostic::new(
                            "unknown_platform_parent",
                            format!("`platform(name = \"{name}\")` names unknown platform parent `{parent}`"),
                        )
                        .with_attribute("parents")
                        .with_repair(format!("declare `{parent}` at the workspace root or remove `parents` from `platform(name = \"{name}\")`")),
                    ));
                }
                name = parent;
            }
            checked.extend(path);
        }
        Ok(())
    }

    /// Rejects a `match_all` token that looks like `<flag>=<value>` but names
    /// an undeclared flag or a value the flag does not allow. Plain tokens,
    /// such as `linux` or `release`, cannot be checked and are accepted.
    fn check_token(&self, context: &str, token: &str) -> Result<()> {
        if token.trim().is_empty() {
            return Err(failure(
                Diagnostic::new(
                    "invalid_config_setting",
                    format!("{context} has an empty token"),
                )
                .with_attribute("match_all"),
            ));
        }
        let Some((flag, value)) = token.split_once('=') else {
            return Ok(());
        };
        if !self.flags.contains_key(flag) {
            return Err(failure(
                Diagnostic::new(
                    "unknown_flag",
                    format!("{context} names `{token}`, but no flag `{flag}` is declared"),
                )
                .with_attribute("match_all")
                .with_repair(format!(
                    "declare it at the workspace root, for example `string_flag(name = \"{flag}\", build_setting_default = \"{value}\")`"
                ))
                .with_repair(format!(
                    "or use a declared flag: {}",
                    quoted(self.flags.keys())
                )),
            ));
        }
        self.flag_value(flag, value)
            .map(drop)
            .map_err(|diagnostic| failure(diagnostic.in_context(context)))
    }

    /// Every declared flag at its default, in canonical form.
    pub(crate) fn default_flags(&self) -> BTreeMap<String, String> {
        self.flags
            .iter()
            .map(|(name, flag)| (name.clone(), flag.default.clone()))
            .collect()
    }

    /// `raw` checked against flag `name`'s type and allowed values, in the
    /// canonical form its token uses.
    pub(crate) fn flag_value(
        &self,
        name: &str,
        raw: &str,
    ) -> std::result::Result<String, Diagnostic> {
        let Some(flag) = self.flags.get(name) else {
            return Err(self.unknown_key(name));
        };
        checked_value(name, flag.kind, &flag.values, raw)
    }

    pub(crate) fn unknown_key(&self, key: &str) -> Diagnostic {
        let keys = self.configuration_keys();
        Diagnostic::new(
            "unknown_configuration_key",
            format!(
                "unknown --config key `{key}`; valid keys are {}",
                quoted(&keys)
            ),
        )
        .with_repair(format!("use one of {}", quoted(&keys)))
        .with_repair(format!(
            "or declare a flag named `{key}` at the workspace root, such as `string_flag(name = \"{key}\", build_setting_default = \"...\")`"
        ))
    }

    /// The keys `--config` accepts: the built-in ones, then each flag.
    #[must_use]
    pub fn configuration_keys(&self) -> Vec<String> {
        BUILT_IN_CONFIGURATION_KEYS
            .iter()
            .map(|key| (*key).to_owned())
            .chain(self.flags.keys().cloned())
            .collect()
    }

    pub(crate) fn platform(&self, name: &str) -> std::result::Result<Platform, Diagnostic> {
        let selected = self.platforms.get(name).ok_or_else(|| {
            Diagnostic::new(
                "unknown_platform",
                format!(
                    "unknown platform `{name}`; declared platforms are {}",
                    quoted(self.platforms.keys())
                ),
            )
            .with_repair(format!(
                "pass one of {}, or declare it with `platform(name = \"{name}\", ...)` at the workspace root",
                quoted(self.platforms.keys())
            ))
        })?;
        let chain = std::iter::successors(Some(selected), |platform| {
            platform
                .parent
                .as_ref()
                .map(|parent| &self.platforms[parent])
        });
        let mut resolved = Platform::default();
        for layer in chain.collect::<Vec<_>>().into_iter().rev() {
            if layer.os.is_some() {
                resolved.os.clone_from(&layer.os);
            }
            if layer.arch.is_some() {
                resolved.arch.clone_from(&layer.arch);
            }
            resolved.flags.extend(layer.flags.clone());
            resolved.tokens.extend(layer.tokens.iter().cloned());
            resolved.constraints.extend(layer.constraints.clone());
        }
        Ok(resolved)
    }

    pub(crate) fn platform_names(&self) -> impl Iterator<Item = &str> {
        self.platforms.keys().map(String::as_str)
    }

    pub(crate) fn is_flag(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    pub(crate) fn config_setting(&self, name: &str) -> Option<&[String]> {
        self.config_settings.get(name).map(Vec::as_slice)
    }

    /// The config settings whose `match_all` tokens are all active, most
    /// specific first. A setting may name another setting, so matching
    /// repeats until nothing new matches.
    pub(crate) fn matching(&self, active: &[String]) -> Vec<String> {
        let mut active = active.iter().map(String::as_str).collect::<BTreeSet<_>>();
        let mut matched = Vec::new();
        loop {
            let found = self
                .config_settings
                .iter()
                .filter(|(name, _)| !matched.contains(name))
                .filter(|(_, tokens)| {
                    tokens
                        .iter()
                        .all(|token| token != NEVER_ACTIVE_TOKEN && active.contains(token.as_str()))
                })
                .map(|(name, _)| name)
                .collect::<Vec<_>>();
            if found.is_empty() {
                break;
            }
            for name in found {
                active.insert(name);
                matched.push(name);
            }
        }
        matched.sort_by_key(|name| (std::cmp::Reverse(self.config_settings[*name].len()), *name));
        matched.into_iter().cloned().collect()
    }
}

fn checked_flag(name: &str, flag: FlagToml) -> Result<Flag> {
    if !valid_name(name) {
        return Err(invalid_name("flag", name));
    }
    if BUILT_IN_CONFIGURATION_KEYS.contains(&name) {
        return Err(failure(
            Diagnostic::new(
                "reserved_flag_name",
                format!("flag `{name}` uses a name `--config` already gives a meaning to"),
            )
            .with_repair(format!(
                "rename the flag; {} are reserved",
                quoted(BUILT_IN_CONFIGURATION_KEYS)
            )),
        ));
    }
    let values = flag.values.unwrap_or_default();
    if flag.kind != FlagType::String && !values.is_empty() {
        return Err(failure(
            Diagnostic::new(
                "invalid_flag",
                format!("flag `{name}` lists `values`, but only string flags take them"),
            )
            .with_attribute("values")
            .with_repair("remove `values`, or make the flag a `string_flag`"),
        ));
    }
    let typed = matches!(
        (flag.kind, &flag.default),
        (FlagType::Bool, toml::Value::Boolean(_))
            | (FlagType::String, toml::Value::String(_))
            | (FlagType::Int, toml::Value::Integer(_))
    );
    let default = raw_value(&flag.default).filter(|_| typed).ok_or_else(|| {
        failure(
            Diagnostic::new(
                "invalid_flag",
                format!("flag `{name}` default must be a {} value", flag.kind.name()),
            )
            .with_attribute("default"),
        )
    })?;
    let default = checked_value(name, flag.kind, &values, &default)
        .map_err(|diagnostic| failure(diagnostic.in_context(&format!("flag `{name}` default"))))?;
    Ok(Flag {
        kind: flag.kind,
        default,
        values,
    })
}

fn checked_value(
    name: &str,
    kind: FlagType,
    values: &[String],
    raw: &str,
) -> std::result::Result<String, Diagnostic> {
    let invalid = |expected: String| {
        Diagnostic::new(
            "invalid_flag_value",
            format!("flag `{name}` does not accept `{raw}`; {expected}"),
        )
    };
    match kind {
        FlagType::Bool => match raw {
            "true" | "1" => Ok("true".to_owned()),
            "false" | "0" => Ok("false".to_owned()),
            _ => Err(invalid("it is a bool".to_owned())
                .with_repair(format!("use `{name}=true` or `{name}=false`"))),
        },
        FlagType::Int => raw
            .parse::<i64>()
            .map(|value| value.to_string())
            .map_err(|_| {
                invalid("it is an int".to_owned())
                    .with_repair(format!("use a whole number, such as `{name}=1`"))
            }),
        FlagType::String if values.is_empty() || values.iter().any(|value| value == raw) => {
            Ok(raw.to_owned())
        }
        FlagType::String => Err(invalid(format!("allowed values are {}", quoted(values)))
            .with_repair(format!(
                "use one of {}",
                quoted(values.iter().map(|value| format!("{name}={value}")))
            ))),
    }
}

impl Diagnostic {
    fn in_context(mut self, context: &str) -> Self {
        self.message = format!("{context}: {}", self.message);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(source: &str) -> Result<BuildSettings> {
        #[derive(Deserialize)]
        struct Root {
            #[serde(default)]
            flags: BTreeMap<String, FlagToml>,
            #[serde(default)]
            config_settings: BTreeMap<String, ConfigSettingToml>,
            #[serde(default)]
            platforms: BTreeMap<String, PlatformToml>,
        }
        let root: Root = toml::from_str(source).unwrap();
        BuildSettings::from_toml(root.flags, root.config_settings, root.platforms)
    }

    fn code(error: &Error) -> (String, String, Vec<String>) {
        let Error::Analysis { source } = error else {
            panic!("expected a diagnostic, got {error}");
        };
        (
            source.diagnostic.code.clone(),
            source.diagnostic.message.clone(),
            source.diagnostic.repairs.clone(),
        )
    }

    const MODE: &str = "[flags.mode]\ntype = \"string\"\ndefault = \"fastbuild\"\nvalues = [\"fastbuild\", \"dbg\", \"opt\"]\n[flags.lto]\ntype = \"bool\"\ndefault = false\n[flags.jobs]\ntype = \"int\"\ndefault = 2\n";

    #[test]
    fn flags_check_type_and_allowed_values() {
        let settings = settings(MODE).unwrap();
        assert_eq!(
            settings.default_flags(),
            BTreeMap::from([
                ("jobs".to_owned(), "2".to_owned()),
                ("lto".to_owned(), "false".to_owned()),
                ("mode".to_owned(), "fastbuild".to_owned()),
            ])
        );
        assert_eq!(settings.flag_value("mode", "opt").unwrap(), "opt");
        assert_eq!(settings.flag_value("lto", "1").unwrap(), "true");
        assert_eq!(settings.flag_value("jobs", "08").unwrap(), "8");
        let error = settings.flag_value("mode", "fast").unwrap_err();
        assert_eq!(error.code, "invalid_flag_value");
        assert!(
            error.message.contains("`fastbuild`, `dbg`, `opt`"),
            "{error:?}"
        );
        assert!(error.repairs[0].contains("`mode=opt`"), "{error:?}");
        assert_eq!(
            settings.flag_value("lto", "yes").unwrap_err().code,
            "invalid_flag_value"
        );
        assert_eq!(
            settings.flag_value("jobs", "x").unwrap_err().code,
            "invalid_flag_value"
        );
        let unknown = settings.flag_value("modes", "opt").unwrap_err();
        assert_eq!(unknown.code, "unknown_configuration_key");
        assert!(
            unknown
                .message
                .contains("`os`, `arch`, `token`, `platform`, `jobs`, `lto`, `mode`"),
            "{unknown:?}"
        );
    }

    #[test]
    fn invalid_flag_declarations_fail_with_a_repair() {
        for (source, expected) in [
            (
                "[flags.os]\ntype = \"string\"\ndefault = \"x\"\n",
                "reserved_flag_name",
            ),
            (
                "[flags.\"a=b\"]\ntype = \"string\"\ndefault = \"x\"\n",
                "invalid_build_setting_name",
            ),
            (
                "[flags.a]\ntype = \"bool\"\ndefault = \"yes\"\n",
                "invalid_flag",
            ),
            (
                "[flags.a]\ntype = \"int\"\ndefault = 1\nvalues = [\"1\"]\n",
                "invalid_flag",
            ),
            (
                "[flags.a]\ntype = \"string\"\ndefault = \"x\"\nvalues = [\"y\"]\n",
                "invalid_flag_value",
            ),
        ] {
            let error = settings(source).unwrap_err();
            assert_eq!(code(&error).0, expected, "{source}");
        }
    }

    #[test]
    fn config_settings_check_flag_tokens_but_accept_plain_tokens() {
        let base = format!(
            "{MODE}[config_settings.linux_opt]\nmatch_all = [\"linux\", \"mode=opt\"]\n[config_settings.release]\nmatch_all = [\"release\"]\n"
        );
        settings(&base).unwrap();
        let (code_name, message, repairs) = code(
            &settings(&format!(
                "{MODE}[config_settings.x]\nmatch_all = [\"linux\", \"opt_level=3\"]\n"
            ))
            .unwrap_err(),
        );
        assert_eq!(code_name, "unknown_flag");
        assert!(
            message.contains("config_setting(name = \"x\")"),
            "{message}"
        );
        assert!(
            repairs.iter().any(|repair| repair.contains("`mode`")),
            "{repairs:?}"
        );
        let (code_name, message, _) = code(
            &settings(&format!(
                "{MODE}[config_settings.x]\nmatch_all = [\"mode=fast\"]\n"
            ))
            .unwrap_err(),
        );
        assert_eq!(code_name, "invalid_flag_value");
        assert!(message.contains("`fastbuild`, `dbg`, `opt`"), "{message}");
        assert_eq!(
            code(&settings(&format!("{MODE}[config_settings.x]\nmatch_all = []\n")).unwrap_err()).0,
            "empty_config_setting"
        );
    }

    #[test]
    fn settings_match_when_every_token_is_active_most_specific_first() {
        let settings = settings(&format!(
            "{MODE}[config_settings.opt]\nmatch_all = [\"mode=opt\"]\n[config_settings.linux_opt]\nmatch_all = [\"linux\", \"mode=opt\"]\n[config_settings.nested]\nmatch_all = [\"linux_opt\"]\n[config_settings.never]\nmatch_all = [\"incompatible\"]\n"
        ))
        .unwrap();
        let tokens = |list: &[&str]| list.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            settings.matching(&tokens(&["linux", "mode=opt", "incompatible"])),
            ["linux_opt", "nested", "opt"]
        );
        assert_eq!(settings.matching(&tokens(&["macos", "mode=opt"])), ["opt"]);
        assert!(settings
            .matching(&tokens(&["linux", "mode=dbg"]))
            .is_empty());
    }

    #[test]
    fn platform_inheritance_is_live_in_both_manifests() {
        use crate::manifest::{load_workspace_configuration, ConfigurationOverrides};

        for (file, source) in [
            (
                "struo.star",
                r#"config_setting(
    name = "ready",
    match_all = ["musl", "lto=true", "mode=opt"],
)

bool_flag(
    name = "lto",
    build_setting_default = False,
)

string_flag(
    name = "mode",
    build_setting_default = "dbg",
)

platform(
    name = "child",
    arch = "x86_64",
    constraints = {"//base:libc": "musl"},
    flags = {"mode": "opt"},
    parents = ["middle"],
    tokens = ["local"],
)

platform(
    name = "middle",
    os = "linux",
    parents = ["root"],
)

platform(
    name = "root",
    arch = "aarch64",
    constraints = {"//base:libc": "glibc", "//other:libc": "other"},
    flags = {"lto": True, "mode": "dbg"},
    os = "macos",
    tokens = ["shared"],
)
"#,
            ),
            (
                "struo.star",
                r#"
string_flag(name = "mode", build_setting_default = "dbg")
bool_flag(name = "lto", build_setting_default = False)
config_setting(name = "ready", match_all = ["musl", "lto=true", "mode=opt"])
platform(name = "child", parents = ["middle"], arch = "x86_64", tokens = ["local"], flags = {"mode": "opt"}, constraints = {"//base:libc": "musl"})
platform(name = "middle", parents = ["root"], os = "linux")
platform(name = "root", os = "macos", arch = "aarch64", tokens = ["shared"], flags = {"mode": "dbg", "lto": True}, constraints = {"//base:libc": "glibc", "//other:libc": "other"})
"#,
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            for inherited in ["shared", "edited"] {
                std::fs::write(root.path().join(file), source.replace("shared", inherited))
                    .unwrap();
                let config = load_workspace_configuration(root.path()).unwrap();
                let child = config
                    .merged_with(&ConfigurationOverrides {
                        platform: Some("child".into()),
                        ..Default::default()
                    })
                    .unwrap();
                for token in ["linux", "x86_64", "ready", "other", "local", inherited] {
                    assert!(child.is_active(token), "{file}: {token}");
                }
                for token in ["macos", "aarch64", "glibc", "mode=dbg"] {
                    assert!(!child.is_active(token), "{file}: {token}");
                }
            }
        }
    }

    #[test]
    fn invalid_platform_inheritance_has_repairs() {
        for (field, expected) in [
            (r#"parents = ["missing"]"#, "unknown_platform_parent"),
            (r#"parents = ["a"]"#, "platform_parent_cycle"),
            (r#"parents = ["b"]"#, "platform_parent_cycle"),
            (r#"parents = ["a", "b"]"#, "multiple_platform_parents"),
        ] {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(
                root.path().join("struo.star"),
                format!(
                    "platform(name = \"a\", {field})\nplatform(name = \"b\", parents = [\"a\"])"
                ),
            )
            .unwrap();
            let error = crate::manifest::load_workspace_configuration(root.path()).unwrap_err();
            let (actual, _, repairs) = code(&error);
            assert_eq!(actual, expected);
            assert!(!repairs.is_empty());
        }
        for map in [r#"{ " " = "value" }"#, r#"{ setting = "" }"#] {
            let error = settings(&format!("[platforms.a]\nconstraints = {map}")).unwrap_err();
            assert_eq!(code(&error).0, "invalid_platform");
        }
    }

    #[test]
    fn platforms_check_their_flags() {
        let settings = settings(&format!(
            "{MODE}[platforms.arm]\nos = \"linux\"\narch = \"aarch64\"\ntokens = [\"musl\"]\nflags = {{ mode = \"opt\", lto = true }}\n"
        ))
        .unwrap();
        let platform = settings.platform("arm").unwrap();
        assert_eq!(platform.flags["lto"], "true");
        let unknown = settings.platform("x86").unwrap_err();
        assert_eq!(unknown.code, "unknown_platform");
        assert!(unknown.message.contains("`arm`"), "{unknown:?}");
        let error = super::tests::settings(&format!(
            "{MODE}[platforms.arm]\nflags = {{ mode = \"fast\" }}\n"
        ))
        .unwrap_err();
        assert_eq!(code(&error).0, "invalid_flag_value");
    }
}
