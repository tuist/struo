//! TOML frontend for workspace configuration.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cache_provider::{CacheProviderToml, InfrastructureProviderToml, InfrastructureToml};
use crate::error::{Error, ManifestSchemaError, Result};
use crate::target::{AttrValue, Target};
use crate::target_ref::{normalize_manifest_target, validate_target_name};
use crate::STARLARK_BUILD_FILE_NAME;

type Manifest = ManifestData<Vec<TargetToml>>;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ManifestData<Targets> {
    workspace: WorkspaceToml,
    infrastructure: InfrastructureToml,
    infrastructures: BTreeMap<String, InfrastructureProviderToml>,
    cache_provider: Option<CacheProviderToml>,
    reporting: Option<ReportingToml>,
    local_cache: Option<LocalCacheToml>,
    local_execution_state: Option<LocalExecutionStateToml>,
    toolchains: BTreeMap<String, crate::toolchains::ToolchainToml>,
    secret_providers: BTreeMap<String, crate::secret_providers::SecretProviderToml>,
    secret_fingerprints: Option<SecretFingerprintsToml>,
    coverage: Option<CoverageToml>,
    test_selection: Option<TestSelectionToml>,
    modules: Option<ModulesToml>,
    rules: Option<ModulesToml>,
    trigger: Option<toml::Value>,
    flags: BTreeMap<String, crate::build_settings::FlagToml>,
    config_settings: BTreeMap<String, crate::build_settings::ConfigSettingToml>,
    platforms: BTreeMap<String, crate::build_settings::PlatformToml>,
    package: PackageToml,
    target: Targets,
}

/// `[secret_fingerprints]`: where every machine reads the key that makes
/// their secret fingerprints match.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretFingerprintsToml {
    key_env: String,
}

impl SecretFingerprintsToml {
    fn validate(&self, path: &str) -> Result<()> {
        let name = &self.key_env;
        if name.is_empty()
            || name.starts_with(|c: char| c.is_ascii_digit())
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(Error::ManifestSchema {
                path: path.to_string(),
                kind: ManifestSchemaError::SecretFingerprintKeyEnvInvalid { name: name.clone() },
            });
        }
        Ok(())
    }
}

/// Defaults for every target in the package.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct PackageToml {
    /// The visibility of targets that do not set their own.
    default_visibility: Vec<String>,
}

impl<Targets: Default + serde::de::DeserializeOwned> ManifestData<Targets> {
    fn parse(path: &str, src: &str, package: &str) -> Result<Self> {
        let manifest: Self = toml::from_str(src).map_err(|source| Error::Parse {
            path: path.to_string(),
            message: crate::starlark_manifest::invalid_declaration(src, &source),
        })?;
        if manifest.trigger.is_some() {
            if !package.is_empty() {
                return Err(Error::Triggers {
                    path: path.to_string(),
                    diagnostics: vec![crate::triggers::root_only_diagnostic()],
                });
            }
            crate::load_triggers_toml_str(path, src).map_err(|diagnostics| Error::Triggers {
                path: path.to_string(),
                diagnostics,
            })?;
        }
        if !package.is_empty()
            && (!manifest.flags.is_empty()
                || !manifest.config_settings.is_empty()
                || !manifest.platforms.is_empty())
        {
            return Err(Error::ManifestSchema {
                path: path.to_string(),
                kind: ManifestSchemaError::BuildSettingsInPackage,
            });
        }
        if !manifest.toolchains.is_empty() {
            if !package.is_empty() {
                return Err(Error::ManifestSchema {
                    path: path.to_string(),
                    kind: ManifestSchemaError::ToolchainsInPackage,
                });
            }
            crate::toolchains::validate(path, &manifest.toolchains)?;
        }
        if !manifest.secret_providers.is_empty() {
            if !package.is_empty() {
                return Err(Error::ManifestSchema {
                    path: path.to_string(),
                    kind: ManifestSchemaError::SecretProvidersInPackage,
                });
            }
            crate::secret_providers::validate(path, &manifest.secret_providers)?;
        }
        if let Some(fingerprints) = &manifest.secret_fingerprints {
            if !package.is_empty() {
                return Err(Error::ManifestSchema {
                    path: path.to_string(),
                    kind: ManifestSchemaError::SecretFingerprintsInPackage,
                });
            }
            fingerprints.validate(path)?;
        }
        if (manifest.coverage.is_some() || manifest.test_selection.is_some()) && !package.is_empty()
        {
            return Err(Error::ManifestSchema {
                path: path.to_string(),
                kind: ManifestSchemaError::CoverageSelectionInPackage,
            });
        }
        let coverage_paths = manifest.coverage.iter().flat_map(|c| &c.paths);
        let tracked_files = manifest
            .test_selection
            .iter()
            .flat_map(|t| &t.tracked_files);
        for (field, pattern) in coverage_paths
            .map(|p| ("coverage(paths = ...)", p))
            .chain(tracked_files.map(|p| ("[test_selection] tracked_files", p)))
        {
            if let Err(message) = validate_selection_pattern(pattern) {
                return Err(Error::ManifestSchema {
                    path: path.to_string(),
                    kind: ManifestSchemaError::CoverageSelectionPattern {
                        field: field.to_string(),
                        pattern: pattern.clone(),
                        message,
                    },
                });
            }
        }
        if let Some(config) = &manifest.local_execution_state {
            if !package.is_empty() {
                return Err(Error::ManifestSchema {
                    path: path.to_string(),
                    kind: ManifestSchemaError::LocalExecutionStateInPackage,
                });
            }
            if config.enabled && config.max_size.is_none_or(|size| size.0 == 0) {
                return Err(Error::ManifestSchema {
                    path: path.to_string(),
                    kind: ManifestSchemaError::LocalExecutionStateBudget,
                });
            }
        }
        Ok(manifest)
    }
}

/// Settings for this machine's local cache, which every workspace on it
/// shares.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LocalCacheToml {
    max_size: Option<SizeToml>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LocalExecutionStateToml {
    enabled: bool,
    max_size: Option<SizeToml>,
}

/// The disk budget for state that the manifest says nothing about.
const AUTOMATIC_STATE_SIZE: u64 = 10 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalExecutionStateConfig {
    pub max_size: u64,
    /// Nobody asked for state, so only steps that also build without it keep any.
    pub automatic: bool,
}

/// The state this workspace may keep, or `None` when it turned state off.
pub fn load_local_execution_state(root: &Path) -> Result<Option<LocalExecutionStateConfig>> {
    let config = match crate::starlark_manifest::read_root_unrecorded(root)? {
        Some(source) => {
            let path = root.join(STARLARK_BUILD_FILE_NAME).display().to_string();
            ManifestData::<serde::de::IgnoredAny>::parse(&path, &source, "")?.local_execution_state
        }
        None => None,
    };
    Ok(match config {
        None => Some(LocalExecutionStateConfig {
            max_size: AUTOMATIC_STATE_SIZE,
            automatic: true,
        }),
        Some(config) if config.enabled => Some(LocalExecutionStateConfig {
            max_size: config
                .max_size
                .expect("enabled configuration was validated")
                .0,
            automatic: false,
        }),
        Some(_) => None,
    })
}

/// The root manifest's `coverage(...)` settings.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CoverageToml {
    paths: Vec<String>,
}

/// The root manifest's `test_selection(...)` settings.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TestSelectionToml {
    tracked_files: Vec<String>,
}

/// The coverage paths and tracked-file patterns the root manifest
/// configures, as written: workspace-relative globs where a leading `!`
/// excludes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoverageSelectionConfig {
    pub coverage_paths: Vec<String>,
    pub tracked_files: Vec<String>,
}

/// A pattern Tuist can match: non-empty, workspace-relative, without `..`
/// segments, and at most 256 bytes once a monorepo prefix is added later.
fn validate_selection_pattern(pattern: &str) -> std::result::Result<(), &'static str> {
    let glob = pattern.strip_prefix('!').unwrap_or(pattern);
    if glob.trim().is_empty() {
        return Err("must name files");
    }
    if glob.starts_with('/') {
        return Err("must be relative to the workspace root");
    }
    if glob.split('/').any(|segment| segment == "..") {
        return Err("must stay inside the workspace");
    }
    if pattern.len() > 256 {
        return Err("is longer than 256 bytes");
    }
    Ok(())
}

pub fn load_coverage_selection(root: &Path) -> Result<CoverageSelectionConfig> {
    let Some(source) = crate::starlark_manifest::read_root_unrecorded(root)? else {
        return Ok(CoverageSelectionConfig::default());
    };
    let path = root.join(STARLARK_BUILD_FILE_NAME).display().to_string();
    let manifest = ManifestData::<serde::de::IgnoredAny>::parse(&path, &source, "")?;
    Ok(CoverageSelectionConfig {
        coverage_paths: manifest.coverage.map_or_else(Vec::new, |c| c.paths),
        tracked_files: manifest
            .test_selection
            .map_or_else(Vec::new, |t| t.tracked_files),
    })
}

/// Root `toolchain(...)` instances, in name order.
pub fn load_toolchains_toml_str(
    path: &str,
    src: &str,
) -> Result<Vec<crate::toolchains::ToolchainInstance>> {
    let manifest = ManifestData::<serde::de::IgnoredAny>::parse(path, src, "")?;
    crate::toolchains::validate(path, &manifest.toolchains)
}

/// Root `secret_provider(...)` entries, by name.
pub fn load_secret_providers_toml_str(
    path: &str,
    src: &str,
) -> Result<crate::secret_providers::SecretProviders> {
    let manifest = ManifestData::<serde::de::IgnoredAny>::parse(path, src, "")?;
    crate::secret_providers::validate(path, &manifest.secret_providers)
}

/// Root `[secret_fingerprints] key_env`, the variable holding the shared
/// fingerprint key.
pub fn load_secret_fingerprint_key_env_toml_str(path: &str, src: &str) -> Result<Option<String>> {
    let manifest = ManifestData::<serde::de::IgnoredAny>::parse(path, src, "")?;
    Ok(manifest
        .secret_fingerprints
        .map(|fingerprints| fingerprints.key_env))
}

/// A size written as a byte count or as text such as `"50GB"`, checked
/// against [`parse_size`] when the manifest is parsed.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(try_from = "SizeInput")]
struct SizeToml(u64);

#[derive(Deserialize)]
#[serde(untagged)]
enum SizeInput {
    Bytes(u64),
    Text(String),
}

impl TryFrom<SizeInput> for SizeToml {
    type Error = String;

    fn try_from(input: SizeInput) -> std::result::Result<Self, String> {
        match input {
            SizeInput::Bytes(bytes) => Ok(Self(bytes)),
            SizeInput::Text(text) => parse_size(&text)
                .map(Self)
                .map_err(|error| format!("invalid size `{text}`: {error}")),
        }
    }
}

/// `local_cache(max_size = ...)` from a root manifest, in bytes.
pub fn load_local_cache_max_size_toml_str(path: &str, src: &str) -> Result<Option<u64>> {
    let manifest = Manifest::parse(path, src, "")?;
    Ok(manifest
        .local_cache
        .and_then(|local_cache| local_cache.max_size)
        .map(|size| size.0))
}

/// Parse a byte size with an optional decimal (KB/MB/GB/TB, powers of
/// 1000) or binary (KiB/MiB/GiB/TiB, powers of 1024) suffix. A bare
/// number, or a `B` suffix, is bytes. Case-insensitive; surrounding
/// whitespace and a space before the unit are allowed.
pub fn parse_size(raw: &str) -> std::result::Result<u64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("expected a size such as `500MB`, `2GiB`, or a byte count".into());
    }
    let digits_end = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());
    let (number, unit) = trimmed.split_at(digits_end);
    if number.is_empty() {
        return Err(format!("`{raw}` must start with a number"));
    }
    let value: u64 = number
        .parse()
        .map_err(|_| format!("`{number}` is not a valid whole number of units"))?;
    let multiplier = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1_u64,
        "kb" => 1_000,
        "mb" => 1_000_000,
        "gb" => 1_000_000_000,
        "tb" => 1_000_000_000_000,
        "kib" | "k" => 1_024,
        "mib" | "m" => 1_024 * 1_024,
        "gib" | "g" => 1_024 * 1_024 * 1_024,
        "tib" | "t" => 1_024 * 1_024 * 1_024 * 1_024,
        other => return Err(format!("unknown size unit `{other}`")),
    };
    value
        .checked_mul(multiplier)
        .ok_or_else(|| format!("`{raw}` overflows a 64-bit byte count"))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ReportingToml {
    #[serde(rename = "argv_privacy")]
    _argv_privacy: ArgvPrivacy,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ArgvPrivacy {
    #[default]
    Strict,
    Workspace,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct WorkspaceToml {
    /// Directories to look for native projects in; the root when absent.
    pub projects: Option<Vec<String>>,
    pub include: Option<Vec<String>>,
    pub exclude: Vec<String>,
    pub configuration: ConfigurationToml,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ConfigurationToml {
    os: Option<String>,
    arch: Option<String>,
    tokens: Vec<String>,
}

/// The configuration targets are selected and analyzed in.
///
/// `tokens` is ordered: the names of matching config settings, the
/// platform tokens, one `<flag>=<value>` token per declared flag, the extra
/// tokens, then `default`. `select()` takes the first branch whose key is
/// in that order, so a matching config setting wins over the tokens it
/// combines.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BuildConfiguration {
    pub os: String,
    pub arch: String,
    pub tokens: Vec<String>,
    #[serde(skip)]
    settings: std::sync::Arc<crate::build_settings::BuildSettings>,
    /// Every declared flag's value, in canonical form.
    #[serde(skip)]
    flags: BTreeMap<String, String>,
    /// Tokens from the workspace, a platform, or `--config token=...`.
    #[serde(skip)]
    extra: Vec<String>,
    /// The tokens in `extra` a named platform added, which host tools drop.
    #[serde(skip)]
    platform_tokens: Vec<String>,
}

/// Invocation-time overrides layered on top of the workspace-default
/// [`BuildConfiguration`].
///
/// `platform` applies a declared platform first. `os` and `arch` then
/// replace the platform values, `flags` set declared flags, and `tokens`
/// are appended. The merged configuration drives dependency selection and
/// Starlark analysis, and its canonical encoding participates in
/// configured-target identity so two invocations with different overrides
/// never share outputs or receipts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigurationOverrides {
    pub os: Option<String>,
    pub arch: Option<String>,
    pub tokens: Vec<String>,
    pub platform: Option<String>,
    /// `(flag, value)` pairs in the order given; a later one wins.
    pub flags: Vec<(String, String)>,
}

impl ConfigurationOverrides {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.os.is_none()
            && self.arch.is_none()
            && self.tokens.is_empty()
            && self.platform.is_none()
            && self.flags.is_empty()
    }
}

impl BuildConfiguration {
    fn host() -> Self {
        Self::new(std::env::consts::OS, std::env::consts::ARCH, Vec::new())
    }

    /// The configuration for tools run during the build: the host's
    /// operating system and architecture without the named platform's
    /// tokens, keeping flags and `--config token=` values, as Bazel's exec
    /// configuration keeps `--define`.
    pub(crate) fn for_host(&self) -> Self {
        let extra = self
            .extra
            .iter()
            .filter(|token| !self.platform_tokens.contains(token))
            .cloned()
            .collect();
        Self::assemble(
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.settings.clone(),
            self.flags.clone(),
            extra,
        )
    }

    pub(crate) fn from_toml(
        configuration: ConfigurationToml,
        settings: crate::build_settings::BuildSettings,
    ) -> Result<Self> {
        let os = configuration
            .os
            .unwrap_or_else(|| std::env::consts::OS.to_string());
        let arch = configuration
            .arch
            .unwrap_or_else(|| std::env::consts::ARCH.to_string());
        let configuration = Self::from_explicit(&os, &arch, configuration.tokens)?;
        let flags = settings.default_flags();
        Ok(Self::assemble(
            &configuration.os,
            &configuration.arch,
            std::sync::Arc::new(settings),
            flags,
            configuration.extra,
        ))
    }

    /// Normalize explicit platform values and selection tokens without host defaults.
    pub fn from_explicit(os: &str, arch: &str, tokens: Vec<String>) -> Result<Self> {
        if os.trim().is_empty() || arch.trim().is_empty() {
            return Err(Error::ManifestSchema {
                path: STARLARK_BUILD_FILE_NAME.to_string(),
                kind: ManifestSchemaError::ConfigurationPlatformEmpty,
            });
        }
        if tokens.iter().any(|token| token.trim().is_empty()) {
            return Err(Error::ManifestSchema {
                path: STARLARK_BUILD_FILE_NAME.to_string(),
                kind: ManifestSchemaError::ConfigurationTokenEmpty,
            });
        }
        Ok(Self::new(os, arch, tokens))
    }

    /// The configuration `os`, `arch`, and `tokens` name under this
    /// workspace's flags, config settings, and platforms, with every flag at
    /// its default and without the workspace's own configured values.
    pub(crate) fn explicit_in_workspace(
        &self,
        os: &str,
        arch: &str,
        tokens: Vec<String>,
    ) -> Result<Self> {
        let explicit = Self::from_explicit(os, arch, tokens)?;
        Ok(Self::assemble(
            &explicit.os,
            &explicit.arch,
            self.settings.clone(),
            self.settings.default_flags(),
            explicit.extra,
        ))
    }

    fn new(os: &str, arch: &str, extra_tokens: Vec<String>) -> Self {
        Self::assemble(
            os,
            arch,
            std::sync::Arc::default(),
            BTreeMap::new(),
            extra_tokens,
        )
    }

    fn assemble(
        os: &str,
        arch: &str,
        settings: std::sync::Arc<crate::build_settings::BuildSettings>,
        flags: BTreeMap<String, String>,
        extra: Vec<String>,
    ) -> Self {
        let os = normalize_os(os);
        let arch = normalize_arch(arch);
        let mut tokens = select_tokens_for(&os, &arch);
        let flag_tokens = flags.iter().map(|(name, value)| format!("{name}={value}"));
        for token in flag_tokens.chain(extra.iter().cloned()) {
            if !tokens.contains(&token) {
                tokens.push(token);
            }
        }
        let mut matched = settings.matching(&tokens);
        matched.retain(|name| !tokens.contains(name));
        matched.append(&mut tokens);
        let mut tokens = matched;
        if !tokens.iter().any(|token| token == "default") {
            tokens.push("default".to_string());
        }
        Self {
            os,
            arch,
            tokens,
            settings,
            flags,
            extra,
            platform_tokens: Vec::new(),
        }
    }

    /// Whether `token` is active. [`crate::build_settings::NEVER_ACTIVE_TOKEN`]
    /// never is.
    #[must_use]
    pub fn is_active(&self, token: &str) -> bool {
        token != crate::build_settings::NEVER_ACTIVE_TOKEN
            && self.tokens.iter().any(|active| active == token)
    }

    /// The keys `--config` accepts in this workspace.
    #[must_use]
    pub fn configuration_keys(&self) -> Vec<String> {
        self.settings.configuration_keys()
    }

    /// Whether `key` names a declared flag.
    #[must_use]
    pub fn is_flag(&self, key: &str) -> bool {
        self.settings.is_flag(key)
    }
}

impl BuildConfiguration {
    /// Merge invocation-time overrides over this configuration.
    ///
    /// A named platform applies first, then `os`, `arch`, flag values, and
    /// tokens. Platform-derived tokens are re-derived for the resulting
    /// operating system and architecture, extra tokens are preserved with
    /// the override tokens appended, and config settings are matched again.
    /// Fails when a flag is undeclared or its value does not fit, or when
    /// the platform is undeclared.
    pub fn merged_with(&self, overrides: &ConfigurationOverrides) -> Result<Self> {
        let failure = |diagnostic| Error::Analysis {
            source: Box::new(crate::analysis::AnalysisFailure { diagnostic }),
        };
        let mut os = self.os.clone();
        let mut arch = self.arch.clone();
        let mut flags = self.flags.clone();
        let mut extra = self.extra.clone();
        let mut platform_tokens = self.platform_tokens.clone();
        if let Some(name) = &overrides.platform {
            let platform = self.settings.platform(name).map_err(failure)?;
            os = platform.os.unwrap_or(os);
            arch = platform.arch.unwrap_or(arch);
            flags.extend(platform.flags);
            platform_tokens.extend(platform.tokens);
            platform_tokens.extend(platform.constraints.into_values());
            extra.extend(platform_tokens.iter().cloned());
        }
        if let Some(value) = &overrides.os {
            os.clone_from(value);
        }
        if let Some(value) = &overrides.arch {
            arch.clone_from(value);
        }
        for (name, value) in &overrides.flags {
            let value = self.settings.flag_value(name, value).map_err(failure)?;
            flags.insert(name.clone(), value);
        }
        extra.extend(overrides.tokens.iter().cloned());
        let mut merged = Self::assemble(&os, &arch, self.settings.clone(), flags, extra);
        merged.platform_tokens = platform_tokens;
        Ok(merged)
    }

    /// `--config` values under which every token in `tokens` is active,
    /// when Struo can tell: the operating system, architecture, flag values,
    /// and tokens they name, or one declared platform that activates them
    /// all when that takes fewer values. `None` when no such configuration exists or Struo cannot find
    /// one, for example for [`crate::build_settings::NEVER_ACTIVE_TOKEN`].
    #[must_use]
    pub fn overrides_activating(&self, tokens: &[String]) -> Option<Vec<String>> {
        let activates = |overrides: &ConfigurationOverrides| {
            self.merged_with(overrides)
                .is_ok_and(|merged| tokens.iter().all(|token| merged.is_active(token)))
        };
        let platform = self.settings.platform_names().find(|name| {
            activates(&ConfigurationOverrides {
                platform: Some((*name).to_owned()),
                ..Default::default()
            })
        });
        let platform = platform.map(|name| vec![format!("platform={name}")]);
        let mut overrides = ConfigurationOverrides::default();
        let mut pending = tokens.to_vec();
        let mut visited = std::collections::BTreeSet::new();
        while let Some(token) = pending.pop() {
            if !visited.insert(token.clone()) || self.is_active(&token) {
                continue;
            }
            if let Some(tokens) = self.settings.config_setting(&token) {
                pending.extend(tokens.iter().cloned());
            } else if let Some((name, value)) =
                token.split_once('=').filter(|(name, _)| self.is_flag(name))
            {
                overrides.flags.push((name.to_owned(), value.to_owned()));
            } else if let Some((os, arch)) = platform_of_token(&token) {
                if let Some(os) = os {
                    overrides.os = Some(os);
                }
                if let Some(arch) = arch {
                    overrides.arch = Some(arch);
                }
            } else {
                overrides.tokens.push(token);
            }
        }
        if !activates(&overrides) {
            return platform;
        }
        let mut values = Vec::new();
        values.extend(overrides.os.map(|os| format!("os={os}")));
        values.extend(overrides.arch.map(|arch| format!("arch={arch}")));
        values.extend(
            overrides
                .flags
                .into_iter()
                .map(|(name, value)| format!("{name}={value}")),
        );
        values.extend(
            overrides
                .tokens
                .into_iter()
                .map(|token| format!("token={token}")),
        );
        match platform {
            Some(platform) if values.len() > 1 => Some(platform),
            _ => Some(values),
        }
    }

    /// Canonical, content-addressed encoding of this configuration.
    ///
    /// Callers hash these bytes to form a stable configuration identity.
    /// The domain prefix partitions this encoding from other hashed
    /// payloads so a configuration digest can never collide with an
    /// unrelated one.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(48 + self.os.len() + self.arch.len());
        bytes.extend_from_slice(b"struo.configuration.v1\0");
        bytes.extend_from_slice(self.os.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(self.arch.as_bytes());
        bytes.push(0);
        for token in &self.tokens {
            bytes.extend_from_slice(token.as_bytes());
            bytes.push(0);
        }
        bytes
    }
}

impl Default for BuildConfiguration {
    fn default() -> Self {
        Self::host()
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ModulesToml {
    pub(crate) paths: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TargetToml {
    name: String,
    kind: String,
    deps: Option<toml::Value>,
    dependencies: BTreeMap<String, toml::Value>,
    srcs: Option<toml::Value>,
    visibility: Vec<String>,
    target_compatible_with: Option<toml::Value>,
    exec_properties: BTreeMap<String, String>,
    attrs: BTreeMap<String, toml::Value>,
}

pub fn load_toml_str(path: &str, src: &str) -> Result<Vec<Target>> {
    load_toml_with(path, src, Path::new("."), "")
}

pub(crate) fn load_toml_with(
    display_name: &str,
    src: &str,
    workspace_root: &Path,
    package: &str,
) -> Result<Vec<Target>> {
    load_toml_with_configuration(
        display_name,
        src,
        workspace_root,
        package,
        &BuildConfiguration::host(),
    )
}

pub(crate) fn load_toml_with_configuration(
    display_name: &str,
    src: &str,
    _workspace_root: &Path,
    package: &str,
    configuration: &BuildConfiguration,
) -> Result<Vec<Target>> {
    let manifest = Manifest::parse(display_name, src, package)?;
    if (manifest.modules.is_some() || manifest.rules.is_some()) && !package.is_empty() {
        return Err(Error::ManifestSchema {
            path: display_name.to_string(),
            kind: ManifestSchemaError::ModulePathsInPackage,
        });
    }
    if manifest.reporting.is_some() && !package.is_empty() {
        return Err(Error::ManifestSchema {
            path: display_name.to_string(),
            kind: ManifestSchemaError::ReportingInPackage,
        });
    }
    if manifest.local_cache.is_some() && !package.is_empty() {
        return Err(Error::ManifestSchema {
            path: display_name.to_string(),
            kind: ManifestSchemaError::LocalCacheInPackage,
        });
    }
    let default_visibility = manifest.package.default_visibility;
    if let Some(entry) = default_visibility
        .iter()
        .find(|entry| !crate::workspace_validator::visibility_entry_is_valid(package, entry))
    {
        return Err(Error::Parse {
            path: display_name.to_string(),
            message: format!(
                "`[package] default_visibility` has invalid entry `{entry}`; use `public`, `private`, an exact target such as `tools/Generator`, `package:apps`, or `subtree:apps`"
            ),
        });
    }
    manifest
        .target
        .into_iter()
        .map(|mut target| {
            if target.visibility.is_empty() {
                target.visibility.clone_from(&default_visibility);
            }
            target.into_target(display_name, package, configuration)
        })
        .collect()
}

/// Keep selection failures local to the tool closure: other targets in the
/// same package need not provide a branch for the host.
pub(crate) fn host_targets(
    package: &str,
    source: &str,
    host: &BuildConfiguration,
) -> Result<BTreeMap<String, Result<Target>>> {
    let display = crate::STARLARK_BUILD_FILE_NAME;
    let manifest = Manifest::parse(display, source, package)?;
    Ok(manifest
        .target
        .into_iter()
        .map(|mut target| {
            if target.visibility.is_empty() {
                target
                    .visibility
                    .clone_from(&manifest.package.default_visibility);
            }
            (
                target.name.clone(),
                target.into_target(display, package, host),
            )
        })
        .collect())
}

pub fn load_cache_provider_toml_str(
    path: &str,
    src: &str,
) -> Result<Option<crate::cache_provider::CacheProviderConfig>> {
    Ok(load_infrastructure_toml_str(path, src)?.cache)
}

pub fn load_infrastructure_toml_str(
    path: &str,
    src: &str,
) -> Result<crate::cache_provider::InfrastructureConfig> {
    let manifest = ManifestData::<serde::de::IgnoredAny>::parse(path, src, "")?;
    let cache = if let Some(raw) = manifest.infrastructure.cache {
        Some(raw.into_config(path)?)
    } else {
        manifest
            .cache_provider
            .map(|raw| raw.into_config(path))
            .transpose()?
    };
    let execution = manifest
        .infrastructure
        .execution
        .map(|raw| raw.into_config(path, "infrastructure.execution"))
        .transpose()?;
    let orchestrator = manifest
        .infrastructure
        .orchestrator
        .map(|raw| raw.into_config(path, "infrastructure.orchestrator"))
        .transpose()?;
    let artifacts = manifest
        .infrastructure
        .artifacts
        .map(|raw| raw.into_config(path, "infrastructure.artifacts"))
        .transpose()?;
    let providers = manifest
        .infrastructures
        .into_iter()
        .map(|(name, provider)| {
            provider
                .into_config(path, &name)
                .map(|provider| (name, provider))
        })
        .collect::<Result<_>>()?;
    Ok(crate::cache_provider::InfrastructureConfig {
        cache,
        execution,
        orchestrator,
        artifacts,
        publish_on_build: manifest.infrastructure.publish_on_build,
        providers,
    })
}

pub(crate) fn load_module_paths_toml_str(path: &str, src: &str) -> Result<Vec<String>> {
    let manifest = Manifest::parse(path, src, "")?;
    match (manifest.modules, manifest.rules) {
        (Some(_), Some(_)) => Err(Error::ManifestSchema {
            path: path.to_string(),
            kind: ManifestSchemaError::ModulesAndRulesBothSet,
        }),
        (Some(modules), None) | (None, Some(modules)) => Ok(modules.paths),
        (None, None) => Ok(Vec::new()),
    }
}

pub(crate) fn load_workspace_toml_str(path: &str, src: &str) -> Result<WorkspaceToml> {
    let manifest = ManifestData::<serde::de::IgnoredAny>::parse(path, src, "")?;
    Ok(manifest.workspace)
}

pub fn load_workspace_configuration(root: &Path) -> Result<BuildConfiguration> {
    load_workspace_configuration_recorded(root, &mut crate::LoadingInputs::default())
}

pub fn load_workspace_configuration_recorded(
    root: &Path,
    loading: &mut crate::LoadingInputs,
) -> Result<BuildConfiguration> {
    let Some(source) = crate::starlark_manifest::read_root(root, loading)? else {
        return Ok(BuildConfiguration::host());
    };
    configuration_from_root_source(&source)
}

/// The workspace configuration a root manifest's source declares: its
/// `workspace(configuration = ...)` plus its flags, config settings, and
/// platforms.
pub(crate) fn configuration_from_root_source(source: &str) -> Result<BuildConfiguration> {
    let manifest =
        ManifestData::<serde::de::IgnoredAny>::parse(STARLARK_BUILD_FILE_NAME, source, "")?;
    let settings = crate::build_settings::BuildSettings::from_toml(
        manifest.flags,
        manifest.config_settings,
        manifest.platforms,
    )?;
    BuildConfiguration::from_toml(manifest.workspace.configuration, settings)
}

impl TargetToml {
    fn into_target(
        self,
        display_name: &str,
        package: &str,
        configuration: &BuildConfiguration,
    ) -> Result<Target> {
        if self.name.is_empty() {
            return Err(Error::ManifestSchema {
                path: display_name.to_string(),
                kind: ManifestSchemaError::TargetNameMissing,
            });
        }
        if self.kind.is_empty() {
            return Err(Error::ManifestSchema {
                path: display_name.to_string(),
                kind: ManifestSchemaError::TargetKindMissing {
                    target: self.name.clone(),
                },
            });
        }
        validate_target_name(&self.name).map_err(|source| Error::TargetNameInvalid {
            path: display_name.to_string(),
            target: self.name.clone(),
            source,
        })?;
        let deps = deps_from_toml(
            display_name,
            &self.name,
            package,
            self.deps.as_ref(),
            configuration,
        )?;
        let srcs = srcs_from_toml(display_name, &self.name, self.srcs.as_ref(), configuration)?;
        let unmet_compatibility = unmet_compatibility(
            display_name,
            &self.name,
            self.target_compatible_with.as_ref(),
            configuration,
        )?;
        let dependency_edges = dependency_edges_from_toml(
            display_name,
            &self.name,
            package,
            &self.dependencies,
            configuration,
        )?;
        let mut attrs = BTreeMap::new();
        let mut typed_attrs = BTreeMap::new();
        for (key, value) in self.attrs {
            let string_value = toml_value_to_attr_string(&value);
            let attr_value = toml_value_to_attr_value(value);
            attrs.insert(key.clone(), string_value);
            typed_attrs.insert(key, attr_value);
        }
        Ok(Target {
            package: package.to_string(),
            kind: self.kind,
            name: self.name,
            deps,
            dependency_edges,
            srcs,
            visibility: self.visibility,
            unmet_compatibility,
            exec_properties: self.exec_properties,
            attrs,
            typed_attrs,
            // A target written in a manifest has no native project behind it.
            resolver_input_exclude: Vec::new(),
            generated_by: None,
        })
    }
}

/// The tokens of `target_compatible_with` the configuration leaves inactive.
/// Like `srcs`, the list may be a select, picked when the graph loads.
fn unmet_compatibility(
    display_name: &str,
    target_name: &str,
    value: Option<&toml::Value>,
    configuration: &BuildConfiguration,
) -> Result<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let wrong_shape = || Error::ManifestSchema {
        path: display_name.to_string(),
        kind: ManifestSchemaError::CompatibleWithWrongShape {
            target: target_name.to_string(),
        },
    };
    let selected =
        select_dep_value_for_tokens(display_name, target_name, value, &configuration.tokens)
            .map_err(|_| wrong_shape())?;
    let toml::Value::Array(tokens) = selected else {
        return Err(wrong_shape());
    };
    let mut unmet = Vec::new();
    for token in tokens {
        let toml::Value::String(token) = token else {
            return Err(wrong_shape());
        };
        if !configuration.is_active(&token) && !unmet.contains(&token) {
            unmet.push(token);
        }
    }
    Ok(unmet)
}

fn dependency_edges_from_toml(
    display_name: &str,
    target_name: &str,
    package: &str,
    values: &BTreeMap<String, toml::Value>,
    configuration: &BuildConfiguration,
) -> Result<BTreeMap<String, Vec<String>>> {
    let mut edges = BTreeMap::new();
    for (name, value) in values {
        if name == "deps" {
            return Err(Error::ManifestSchema {
                path: display_name.to_string(),
                kind: ManifestSchemaError::DepsRoleReserved {
                    target: target_name.to_string(),
                },
            });
        }
        let dependencies = deps_from_toml(
            display_name,
            &format!("{target_name}` dependency role `{name}"),
            package,
            Some(value),
            configuration,
        )?;
        edges.insert(name.clone(), dependencies);
    }
    Ok(edges)
}

/// The target's sources for the configuration. Like `deps`, `srcs` may be
/// a select or a concat, picked when the graph loads.
fn srcs_from_toml(
    display_name: &str,
    target_name: &str,
    value: Option<&toml::Value>,
    configuration: &BuildConfiguration,
) -> Result<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let wrong_shape = || Error::ManifestSchema {
        path: display_name.to_string(),
        kind: ManifestSchemaError::SrcsWrongShape {
            target: target_name.to_string(),
        },
    };
    let selected =
        select_dep_value_for_tokens(display_name, target_name, value, &configuration.tokens)
            .map_err(|_| wrong_shape())?;
    let toml::Value::Array(srcs) = selected else {
        return Err(wrong_shape());
    };
    srcs.into_iter()
        .map(|src| match src {
            toml::Value::String(src) => Ok(src),
            _ => Err(wrong_shape()),
        })
        .collect()
}

fn deps_from_toml(
    display_name: &str,
    target_name: &str,
    package: &str,
    value: Option<&toml::Value>,
    configuration: &BuildConfiguration,
) -> Result<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let selected =
        select_dep_value_for_tokens(display_name, target_name, value, &configuration.tokens)?;
    let toml::Value::Array(deps) = &selected else {
        return Err(Error::ManifestSchema {
            path: display_name.to_string(),
            kind: ManifestSchemaError::DepsWrongShape {
                target: target_name.to_string(),
            },
        });
    };
    deps.iter()
        .map(|dep| {
            let Some(dep) = dep.as_str() else {
                return Err(Error::ManifestSchema {
                    path: display_name.to_string(),
                    kind: ManifestSchemaError::DepsEntryNotString {
                        target: target_name.to_string(),
                    },
                });
            };
            normalize_manifest_target(package, dep).map_err(|source| Error::DepReference {
                path: display_name.to_string(),
                target: target_name.to_string(),
                source,
            })
        })
        .collect()
}

/// `value` for the configuration `tokens`: the first matching branch of a
/// `{ select = ... }`, or the lists and selects of a `{ concat = [...] }`
/// joined.
fn select_dep_value_for_tokens(
    display_name: &str,
    target_name: &str,
    value: &toml::Value,
    tokens: &[String],
) -> Result<toml::Value> {
    let wrong_shape = || Error::ManifestSchema {
        path: display_name.to_string(),
        kind: ManifestSchemaError::DepsSelectWrongShape {
            target: target_name.to_string(),
        },
    };
    let toml::Value::Table(table) = value else {
        return Ok(value.clone());
    };
    if let (1, Some(parts)) = (table.len(), table.get("concat")) {
        let mut joined = Vec::new();
        for part in parts.as_array().ok_or_else(wrong_shape)? {
            match select_dep_value_for_tokens(display_name, target_name, part, tokens)? {
                toml::Value::Array(items) => joined.extend(items),
                _ => return Err(wrong_shape()),
            }
        }
        return Ok(toml::Value::Array(joined));
    }
    if table.len() != 1 || !table.contains_key("select") {
        return Ok(value.clone());
    }
    let Some(toml::Value::Table(branches)) = table.get("select") else {
        return Err(wrong_shape());
    };
    for token in tokens {
        if let Some(value) = branches.get(token) {
            return Ok(value.clone());
        }
    }
    branches
        .get("default")
        .cloned()
        .ok_or_else(|| Error::ManifestSchema {
            path: display_name.to_string(),
            kind: ManifestSchemaError::DepsSelectNoMatch {
                target: target_name.to_string(),
            },
        })
}

fn select_tokens_for(os: &str, arch: &str) -> Vec<String> {
    match (os, arch) {
        ("macos", "aarch64") => vec!["macos-arm64", "macos-aarch64", "macos", "arm64", "aarch64"],
        ("macos", "x86_64") => vec!["macos-x86_64", "macos", "x86_64"],
        ("linux", "aarch64") => vec!["linux-arm64", "linux-aarch64", "linux", "arm64", "aarch64"],
        ("linux", "x86_64") => vec!["linux-x86_64", "linux", "x86_64"],
        ("windows", "aarch64") => vec![
            "windows-arm64",
            "windows-aarch64",
            "windows",
            "arm64",
            "aarch64",
        ],
        ("windows", "x86_64") => vec!["windows-x86_64", "windows", "x86_64"],
        ("macos", _) => vec!["macos"],
        ("linux", _) => vec!["linux"],
        ("windows", _) => vec!["windows"],
        _ => Vec::new(),
    }
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// The operating system and architecture a platform token names, when it is
/// one of the tokens [`select_tokens_for`] derives.
fn platform_of_token(token: &str) -> Option<(Option<String>, Option<String>)> {
    const OPERATING_SYSTEMS: [&str; 3] = ["macos", "linux", "windows"];
    const ARCHITECTURES: [&str; 3] = ["arm64", "aarch64", "x86_64"];
    if OPERATING_SYSTEMS.contains(&token) {
        return Some((Some(token.to_owned()), None));
    }
    if ARCHITECTURES.contains(&token) {
        return Some((None, Some(normalize_arch(token))));
    }
    let (os, arch) = token.split_once('-')?;
    (OPERATING_SYSTEMS.contains(&os) && ARCHITECTURES.contains(&arch))
        .then(|| (Some(os.to_owned()), Some(normalize_arch(arch))))
}

fn normalize_os(value: &str) -> String {
    match value {
        "darwin" | "mac" | "macosx" => "macos".to_string(),
        other => other.to_string(),
    }
}

fn normalize_arch(value: &str) -> String {
    match value {
        "arm64" => "aarch64".to_string(),
        "amd64" => "x86_64".to_string(),
        other => other.to_string(),
    }
}

fn toml_value_to_attr_string(value: &toml::Value) -> String {
    match value {
        toml::Value::String(value) => value.clone(),
        other => other.to_string(),
    }
}

fn toml_value_to_attr_value(value: toml::Value) -> AttrValue {
    match value {
        toml::Value::String(value) => AttrValue::String(value),
        toml::Value::Integer(value) => AttrValue::Integer(value),
        toml::Value::Float(value) => AttrValue::Float(value),
        toml::Value::Boolean(value) => AttrValue::Bool(value),
        toml::Value::Array(values) => {
            AttrValue::List(values.into_iter().map(toml_value_to_attr_value).collect())
        }
        toml::Value::Table(values) => AttrValue::Map(
            values
                .into_iter()
                .map(|(key, value)| (key, toml_value_to_attr_value(value)))
                .collect(),
        ),
        toml::Value::Datetime(value) => AttrValue::String(value.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_selection_is_root_only_and_validated() {
        let workspace = tempfile::TempDir::new().unwrap();
        assert_eq!(
            load_coverage_selection(workspace.path()).unwrap(),
            CoverageSelectionConfig::default()
        );
        let source = "[coverage]\npaths = [\"crates/**\", \"!crates/*/fixtures/**\"]\n\
                      [test_selection]\ntracked_files = [\"migrations/**\", \"!.tool-versions\"]\n";
        crate::starlark_manifest::write_declaring(workspace.path(), "", source);
        assert_eq!(
            load_coverage_selection(workspace.path()).unwrap(),
            CoverageSelectionConfig {
                coverage_paths: vec!["crates/**".into(), "!crates/*/fixtures/**".into()],
                tracked_files: vec!["migrations/**".into(), "!.tool-versions".into()],
            }
        );
        assert!(
            load_toml_with("pkg/struo.star", source, Path::new("."), "pkg")
                .unwrap_err()
                .to_string()
                .contains("only loaded from the root")
        );
        for pattern in [
            "",
            "!",
            "/abs/**",
            "../up/**",
            "a/../../b",
            &"x".repeat(257),
        ] {
            let source = format!("[test_selection]\ntracked_files = [{pattern:?}]\n");
            assert!(load_toml_str("struo.star", &source).is_err(), "{pattern}");
        }
        assert!(load_toml_str("struo.star", "[coverage]\nunknown = 1\n").is_err());
    }

    #[test]
    fn infrastructure_lookup_leaves_target_schema_validation_to_graph_loading() {
        let source = r#"
[infrastructure.execution]
provider = "workers"
properties = { capabilities = ["compile", "link"] }
[[target]]
name = "example"
kind = "fixture"
unknown_target_field = { nested = [1, 2, 3] }
"#;
        let config = load_infrastructure_toml_str("struo.star", source).unwrap();
        assert_eq!(config.execution.unwrap().name, "workers");
        assert!(load_toml_str("struo.star", source)
            .unwrap_err()
            .to_string()
            .contains("unknown_target_field"));
        for source in [
            "unknown_root_field = true",
            "[infrastructure]\nunknown_field = true",
            "[infrastructure.execution]\nprovider = 42",
            "[[target]]\nname = [",
            "[[target]]\nname = 'first'\nname = 'duplicate'",
        ] {
            assert!(load_infrastructure_toml_str("struo.star", source).is_err());
        }
    }

    #[test]
    fn execution_properties_are_generic_and_not_cache_configuration() {
        let config = load_infrastructure_toml_str("struo.star", r#"
[infrastructure.execution]
provider = "workers"
properties = { program = "/worker/tool", capabilities = ["compile", "link"], metadata = { version = 1, enabled = true } }
"#).unwrap();
        let execution = config.execution.unwrap();
        assert_eq!(
            execution.properties["metadata"],
            serde_json::json!({"version": 1, "enabled": true})
        );
        assert_eq!(
            execution.properties["capabilities"],
            serde_json::json!(["compile", "link"])
        );
        for section in ["cache", "artifacts"] {
            let source = format!(
                "[infrastructure.{section}]\nprovider = \"workers\"\nproperties = {{ program = \"tool\" }}\n"
            );
            assert!(load_infrastructure_toml_str("struo.star", &source).is_err());
        }
    }

    #[test]
    fn workspace_config_does_not_declare_targets() {
        let src = r#"
[workspace]
projects = [".", "crates/*"]
exclude = ["fixtures/**"]
"#;
        let targets = load_toml_str("struo.star", src).unwrap();
        assert!(targets.is_empty());
    }

    #[test]
    fn loads_named_microsandbox_execution_provider() {
        let config = load_infrastructure_toml_str(
            "struo.star",
            r#"
[infrastructure.execution]
provider = "remote_tests"

[infrastructures.remote_tests]
kind = "microsandbox"
image = "node:22.18.0-alpine"
"#,
        )
        .unwrap();

        assert_eq!(
            config.execution,
            Some(crate::cache_provider::ExecutionProviderConfig {
                name: "remote_tests".to_string(),
                account: None,
                project: None,
                properties: BTreeMap::new(),
            })
        );
        assert_eq!(
            config.providers.get("remote_tests"),
            Some(
                &crate::cache_provider::InfrastructureProviderConfig::Microsandbox(
                    crate::cache_provider::MicrosandboxExecutionProviderConfig {
                        image: "node:22.18.0-alpine".to_string(),
                    }
                )
            )
        );
    }

    #[test]
    fn rejects_empty_microsandbox_image() {
        let error = load_infrastructure_toml_str(
            "struo.star",
            r#"
[infrastructures.remote_tests]
kind = "microsandbox"
image = "   "
"#,
        )
        .unwrap_err();

        assert!(error.to_string().contains("image must not be empty"));
    }

    #[test]
    fn loads_named_docker_execution_provider() {
        let config = load_infrastructure_toml_str(
            "struo.star",
            r#"
[infrastructure.execution]
provider = "container_tests"

[infrastructures.container_tests]
kind = "docker"
image = "node:22-bookworm"
"#,
        )
        .unwrap();

        assert_eq!(config.execution.unwrap().name, "container_tests");
        assert_eq!(
            config.providers.get("container_tests"),
            Some(
                &crate::cache_provider::InfrastructureProviderConfig::Docker(
                    crate::cache_provider::DockerExecutionProviderConfig {
                        image: "node:22-bookworm".to_string(),
                    }
                )
            )
        );
    }

    #[test]
    fn rejects_missing_or_empty_docker_image() {
        for image in ["", "image = \"\"", "image = \"   \""] {
            let manifest = format!("[infrastructures.container_tests]\nkind = \"docker\"\n{image}");
            let error = load_infrastructure_toml_str("struo.star", &manifest).unwrap_err();
            assert!(error.to_string().contains("image"), "{error}");
            if !image.is_empty() {
                assert!(error.to_string().contains("must not be empty"), "{error}");
            }
        }
    }

    #[test]
    fn northflank_requires_image_and_deployment_plan() {
        for fields in [
            "",
            "image = 'node:22'",
            "deployment_plan = 'plan'",
            "image = ''\ndeployment_plan = 'plan'",
            "image = 'node:22'\ndeployment_plan = ' '",
        ] {
            let manifest = format!("[infrastructures.tests]\nkind = 'northflank'\n{fields}");
            assert!(load_infrastructure_toml_str("struo.star", &manifest).is_err());
        }
        let config = load_infrastructure_toml_str("struo.star", "[infrastructures.tests]\nkind = 'northflank'\nimage = 'node:22'\ndeployment_plan = 'plan'").unwrap();
        assert!(matches!(
            config.providers["tests"],
            crate::InfrastructureProviderConfig::Northflank(_)
        ));
    }

    #[test]
    fn loads_hosted_execution_providers() {
        let config = load_infrastructure_toml_str(
            "struo.star",
            r#"
[infrastructures.e2b_tests]
kind = "e2b"
template = "vitest-v1"

[infrastructures.daytona_tests]
kind = "daytona"
image = "node:22-bookworm"

[infrastructures.self_hosted]
kind = "opensandbox"
image = "node:22-bookworm"

[infrastructures.boat_tests]
kind = "boat"
snapshot = "node-tests-v1"

[infrastructures.vercel_tests]
kind = "vercel"
runtime = "node24"

[infrastructures.blaxel_tests]
kind = "blaxel"
image = "blaxel/base-image:version"
"#,
        )
        .unwrap();

        assert_eq!(
            config.providers.get("e2b_tests"),
            Some(&crate::cache_provider::InfrastructureProviderConfig::E2b(
                crate::cache_provider::E2bExecutionProviderConfig {
                    template: "vitest-v1".to_string(),
                }
            ))
        );
        assert_eq!(
            config.providers.get("daytona_tests"),
            Some(
                &crate::cache_provider::InfrastructureProviderConfig::Daytona(
                    crate::cache_provider::DaytonaExecutionProviderConfig {
                        image: "node:22-bookworm".to_string(),
                    }
                )
            )
        );
        assert_eq!(
            config.providers.get("vercel_tests"),
            Some(&crate::InfrastructureProviderConfig::Vercel(
                crate::VercelExecutionProviderConfig {
                    runtime: "node24".into(),
                }
            ))
        );
        assert!(
            matches!(config.providers.get("blaxel_tests"), Some(crate::InfrastructureProviderConfig::Blaxel(config)) if config.image == "blaxel/base-image:version")
        );
    }

    #[test]
    fn rejects_empty_hosted_provider_environments() {
        for manifest in [
            r#"
[infrastructures.remote_tests]
kind = "e2b"
template = ""
"#,
            r#"
[infrastructures.remote_tests]
kind = "daytona"
image = "   "
"#,
            r#"
[infrastructures.remote_tests]
kind = "opensandbox"
image = "   "
"#,
            r#"
[infrastructures.remote_tests]
kind = "boat"
snapshot = "   "
"#,
            r#"
[infrastructures.remote_tests]
kind = "vercel"
runtime = "   "
"#,
            r#"
[infrastructures.remote_tests]
kind = "blaxel"
image = "   "
"#,
        ] {
            let error = load_infrastructure_toml_str("struo.star", manifest).unwrap_err();
            assert!(error.to_string().contains("must not be empty"));
        }
    }

    #[test]
    fn loads_root_module_paths() {
        let paths = load_module_paths_toml_str(
            "struo.star",
            r#"
[modules]
paths = ["modules/*.star"]
"#,
        )
        .unwrap();

        assert_eq!(paths, vec!["modules/*.star"]);
    }

    #[test]
    fn loads_legacy_root_rule_paths() {
        let paths = load_module_paths_toml_str(
            "struo.star",
            r#"
[rules]
paths = ["rules/*.star"]
"#,
        )
        .unwrap();

        assert_eq!(paths, vec!["rules/*.star"]);
    }

    #[test]
    fn rejects_root_module_and_rule_paths_together() {
        let err = load_module_paths_toml_str(
            "struo.star",
            r#"
[modules]
paths = ["modules/*.star"]

[rules]
paths = ["rules/*.star"]
"#,
        )
        .unwrap_err();

        assert!(err.to_string().contains("not both"));
    }

    #[test]
    fn rejects_package_module_paths() {
        let err = load_toml_with(
            "apps/struo.star",
            r#"
[modules]
paths = ["modules/*.star"]
"#,
            Path::new("."),
            "apps",
        )
        .unwrap_err();

        assert!(err.to_string().contains("root struo.star"));
    }

    #[test]
    fn rejects_package_legacy_rule_paths() {
        let err = load_toml_with(
            "apps/struo.star",
            r#"
[rules]
paths = ["rules/*.star"]
"#,
            Path::new("."),
            "apps",
        )
        .unwrap_err();

        assert!(err.to_string().contains("root struo.star"));
    }

    #[test]
    fn reporting_privacy_is_root_only_and_rejects_unknown_modes() {
        let source = "[reporting]\nargv_privacy = 'workspace'\n";
        assert!(load_toml_with("struo.star", source, Path::new("."), "").is_ok());
        let error = load_toml_with("apps/struo.star", source, Path::new("."), "apps").unwrap_err();
        assert!(error
            .to_string()
            .contains("reporting settings are only loaded from the root"));
        let error = load_toml_with(
            "struo.star",
            "[reporting]\nargv_privacy = 'public'\n",
            Path::new("."),
            "",
        )
        .unwrap_err();
        assert!(error.to_string().contains("unknown variant"));
    }

    #[test]
    fn local_cache_size_is_root_only_and_accepts_text_or_bytes() {
        let text = "[local_cache]\nmax_size = '50GB'\n";
        assert_eq!(
            load_local_cache_max_size_toml_str("struo.star", text).unwrap(),
            Some(50_000_000_000)
        );
        assert_eq!(
            load_local_cache_max_size_toml_str("struo.star", "[local_cache]\nmax_size = 0\n")
                .unwrap(),
            Some(0)
        );
        assert!(load_toml_with("struo.star", text, Path::new("."), "").is_ok());
        let error = load_toml_with("apps/struo.star", text, Path::new("."), "apps").unwrap_err();
        assert!(error
            .to_string()
            .contains("local cache settings are only loaded from the root"));
        assert!(
            load_local_cache_max_size_toml_str("struo.star", "[local_cache]\nmax_bytes = 1\n")
                .is_err()
        );
        let error = load_toml_with(
            "struo.star",
            "[local_cache]\nmax_size = 'lots'\n",
            Path::new("."),
            "",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("invalid size `lots`"), "{error}");
    }

    #[test]
    fn loads_workspace_scan_config() {
        let src = r#"
[workspace]
projects = [".", "crates/*"]
exclude = ["fixtures/**"]
"#;
        let workspace = load_workspace_toml_str("struo.star", src).unwrap();
        assert_eq!(workspace.projects.unwrap(), [".", "crates/*"]);
        assert_eq!(workspace.exclude, vec!["fixtures/**"]);
    }

    #[test]
    fn workspace_configuration_leaves_target_schema_validation_to_graph_loading() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("struo.star");
        let source = r#"
[workspace.configuration]
os = "linux"
arch = "aarch64"
tokens = ["optimized"]
[[target]]
name = "example"
kind = "fixture"
unknown_target_field = { nested = [1, 2, 3] }
"#;
        std::fs::write(
            &path,
            "workspace(configuration = {\"os\": \"linux\", \"arch\": \"aarch64\", \"tokens\": [\"optimized\"]})\nfilegroup(name = \"example\", unknown_target_field = {\"nested\": [1, 2, 3]})\n",
        )
        .unwrap();
        let configuration = load_workspace_configuration(root.path()).unwrap();
        assert_eq!(configuration.os, "linux");
        assert_eq!(configuration.arch, "aarch64");
        assert!(configuration
            .tokens
            .iter()
            .any(|token| token == "optimized"));
        assert!(load_toml_str("struo.star", source)
            .unwrap_err()
            .to_string()
            .contains("unknown_target_field"));
        for source in [
            "unknown_setting(name = 'x')",
            "workspace(unknown_field = True)",
            "workspace(configuration = {'os': 42})",
            "workspace(configuration = {'tokens': ['']})",
            "filegroup(name = ",
            "filegroup(name = 'first', name = 'duplicate')",
        ] {
            std::fs::write(&path, source).unwrap();
            assert!(
                load_workspace_configuration(root.path()).is_err(),
                "{source}"
            );
        }
    }

    #[test]
    fn rejects_script_declarations() {
        let src = r#"
[[script]]
name = "hello"
argv = ["sh", "-c", "printf hello"]
"#;
        let err = load_toml_str("struo.star", src).unwrap_err().to_string();
        assert!(err.contains("unknown field `script`"));
    }

    #[test]
    fn loads_apple_target_declarations() {
        let src = r#"
[[target]]
name = "App"
kind = "apple_application"
deps = ["apps/ios/AppKit"]
srcs = ["Sources/**/*.swift"]

[target.attrs]
platform = "ios"
bundle_id = "dev.struo.App"
minimum_os = "17.0"
resources = ["Resources/**"]
"#;
        let targets =
            load_toml_with("apps/ios/struo.star", src, Path::new("."), "apps/ios").unwrap();

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id(), "apps/ios/App");
        assert_eq!(targets[0].deps, vec!["apps/ios/AppKit"]);
        assert_eq!(
            targets[0].attrs.get("bundle_id").map(String::as_str),
            Some("dev.struo.App")
        );
        assert_eq!(
            targets[0].attrs.get("resources").map(String::as_str),
            Some("[\"Resources/**\"]")
        );
        assert_eq!(
            targets[0].typed_attrs.get("resources"),
            Some(&AttrValue::List(vec![AttrValue::String(
                "Resources/**".to_string()
            )]))
        );
    }

    #[test]
    fn dot_deps_are_package_relative() {
        let src = r#"
[[target]]
name = "App"
kind = "apple_application"
deps = ["./AppKit"]
"#;
        let targets =
            load_toml_with("apps/ios/struo.star", src, Path::new("."), "apps/ios").unwrap();
        assert_eq!(targets[0].deps, vec!["apps/ios/AppKit"]);
    }

    #[test]
    fn named_dependency_roles_are_package_relative() {
        let src = r#"
[[target]]
name = "App"
kind = "custom_application"

[target.dependencies]
plugins = ["./CompilerPlugin"]
runtime = ["shared/Runtime"]
"#;
        let targets =
            load_toml_with("apps/ios/struo.star", src, Path::new("."), "apps/ios").unwrap();
        assert_eq!(
            targets[0].dependency_edges.get("plugins"),
            Some(&vec!["apps/ios/CompilerPlugin".to_string()])
        );
        assert_eq!(
            targets[0].dependency_edges.get("runtime"),
            Some(&vec!["shared/Runtime".to_string()])
        );
    }

    #[test]
    fn deps_accept_host_select_tables() {
        let src = r#"
[[target]]
name = "core"
kind = "custom_library"
srcs = ["src/**/*.custom"]

[target.deps.select]
macos = ["./mac_only"]
linux = ["./linux_only"]
default = ["./portable"]

[target.attrs]
module_name = "core"
"#;
        let targets =
            load_toml_with("crates/core/struo.star", src, Path::new("."), "crates/core").unwrap();
        let expected = if std::env::consts::OS == "macos" {
            "crates/core/mac_only"
        } else if std::env::consts::OS == "linux" {
            "crates/core/linux_only"
        } else {
            "crates/core/portable"
        };
        assert_eq!(targets[0].deps, vec![expected]);
    }

    #[test]
    fn deps_concat_joins_each_part_for_the_configuration() {
        let value: toml::Value = toml::from_str(
            r#"
concat = [
    ["./base"],
    { select = { linux = ["./linux"], default = [] } },
    { select = { release = ["./fast"], default = ["./debug"] } },
]
"#,
        )
        .unwrap();
        let resolve = |tokens: &[&str]| {
            let tokens = tokens.iter().map(ToString::to_string).collect::<Vec<_>>();
            select_dep_value_for_tokens("app/struo.star", "app", &value, &tokens).unwrap()
        };
        let linux_release: toml::Value = toml::from_str(r#"v = ["./base", "./linux", "./fast"]"#)
            .map(|table: toml::Table| table["v"].clone())
            .unwrap();
        let macos_debug: toml::Value = toml::from_str(r#"v = ["./base", "./debug"]"#)
            .map(|table: toml::Table| table["v"].clone())
            .unwrap();
        assert_eq!(resolve(&["release", "linux"]), linux_release);
        assert_eq!(resolve(&["macos"]), macos_debug);
    }

    #[test]
    fn deps_select_can_fall_back_for_other_hosts() {
        let value: toml::Value = toml::from_str(
            r#"
[select]
"macos-arm64" = ["./native"]
default = ["./portable"]
"#,
        )
        .unwrap();

        let selected = select_dep_value_for_tokens(
            "crates/core/struo.star",
            "core",
            &value,
            &select_tokens_for("macos", "x86_64"),
        )
        .unwrap();

        assert_eq!(selected.as_array().unwrap()[0].as_str(), Some("./portable"));
    }

    #[test]
    fn explicit_target_configuration_selects_dependencies() {
        let configuration = BuildConfiguration::new("linux", "arm64", vec!["release".to_string()]);
        let source = r#"
[[target]]
name = "App"
kind = "plain"
deps = { select = { release = ["./Optimized"], default = ["./Portable"] } }
"#;

        let targets =
            load_toml_with_configuration("struo.star", source, Path::new("."), "", &configuration)
                .unwrap();

        assert_eq!(targets[0].deps, vec!["Optimized"]);
        assert_eq!(configuration.os, "linux");
        assert_eq!(configuration.arch, "aarch64");
        assert!(configuration.tokens.contains(&"linux-arm64".to_string()));
    }

    #[test]
    fn srcs_select_and_concat_resolve_for_the_configuration() {
        let source = r#"
[[target]]
name = "App"
kind = "plain"
srcs = { concat = [["main.c"], { select = { release = ["fast.c"], default = ["slow.c"] } }] }

[[target]]
name = "Broken"
kind = "plain"
srcs = { select = { release = ["fast.c"] } }
"#;
        let load = |tokens: Vec<String>| {
            let configuration = BuildConfiguration::new("linux", "x86_64", tokens);
            load_toml_with_configuration("struo.star", source, Path::new("."), "", &configuration)
        };
        let release = load(vec!["release".to_string()]).unwrap();
        assert_eq!(release[0].srcs, vec!["main.c", "fast.c"]);
        assert_eq!(release[1].srcs, vec!["fast.c"]);
        let error = load(Vec::new()).unwrap_err().to_string();
        assert!(error.contains("`Broken` srcs must be"), "{error}");
    }

    #[test]
    fn host_select_tokens_include_specific_and_general_tokens() {
        assert_eq!(
            select_tokens_for("macos", "x86_64"),
            vec!["macos-x86_64", "macos", "x86_64"]
        );
        assert_eq!(
            select_tokens_for("windows", "aarch64"),
            vec![
                "windows-arm64",
                "windows-aarch64",
                "windows",
                "arm64",
                "aarch64"
            ]
        );
    }

    #[test]
    fn configuration_canonical_bytes_are_stable() {
        let left = BuildConfiguration::new("macos", "aarch64", Vec::new());
        let right = BuildConfiguration::new("macos", "aarch64", Vec::new());
        assert_eq!(left.canonical_bytes(), right.canonical_bytes());
    }

    #[test]
    fn configuration_canonical_bytes_differ_when_tokens_differ() {
        let debug = BuildConfiguration::new("macos", "aarch64", Vec::new());
        let release = BuildConfiguration::new("macos", "aarch64", vec!["release".to_string()]);
        assert_ne!(debug.canonical_bytes(), release.canonical_bytes());
    }

    #[test]
    fn configuration_merge_appends_tokens_and_preserves_extra_tokens() {
        let baseline =
            BuildConfiguration::new("macos", "aarch64", vec!["distribution".to_string()]);
        let merged = baseline
            .merged_with(&ConfigurationOverrides {
                tokens: vec!["release".to_string()],
                ..ConfigurationOverrides::default()
            })
            .unwrap();
        // Platform tokens are re-derived for the unchanged platform.
        assert!(merged.tokens.contains(&"macos-arm64".to_string()));
        // Workspace extra tokens survive a merge.
        assert!(merged.tokens.contains(&"distribution".to_string()));
        // Override tokens are appended.
        assert!(merged.tokens.contains(&"release".to_string()));
    }

    #[test]
    fn configuration_merge_rederives_platform_tokens_when_architecture_changes() {
        let baseline = BuildConfiguration::new("macos", "aarch64", Vec::new());
        let merged = baseline
            .merged_with(&ConfigurationOverrides {
                arch: Some("x86_64".to_string()),
                ..ConfigurationOverrides::default()
            })
            .unwrap();
        assert_eq!(merged.arch, "x86_64");
        // The old platform token must not survive an architecture change.
        assert!(!merged.tokens.contains(&"macos-arm64".to_string()));
        assert!(merged.tokens.contains(&"macos-x86_64".to_string()));
    }

    const SETTINGS: &str = r#"
[workspace.configuration]
os = "linux"
arch = "x86_64"
tokens = ["ci"]

[flags.mode]
type = "string"
default = "fastbuild"
values = ["fastbuild", "dbg", "opt"]

[flags.lto]
type = "bool"
default = false

[config_settings.linux_opt]
match_all = ["linux", "mode=opt"]

[platforms.arm]
os = "linux"
arch = "aarch64"
tokens = ["musl"]
flags = { mode = "opt" }
"#;

    fn settings_configuration() -> BuildConfiguration {
        configuration_from_root_source(SETTINGS).unwrap()
    }

    fn overrides(entries: &[(&str, &str)]) -> ConfigurationOverrides {
        let mut overrides = ConfigurationOverrides::default();
        for (key, value) in entries {
            match *key {
                "os" => overrides.os = Some((*value).to_owned()),
                "arch" => overrides.arch = Some((*value).to_owned()),
                "token" => overrides.tokens.push((*value).to_owned()),
                "platform" => overrides.platform = Some((*value).to_owned()),
                flag => overrides.flags.push((flag.to_owned(), (*value).to_owned())),
            }
        }
        overrides
    }

    #[test]
    fn flag_tokens_follow_platform_tokens_and_precede_extra_tokens() {
        let configuration = settings_configuration();
        assert_eq!(
            configuration.tokens,
            [
                "linux-x86_64",
                "linux",
                "x86_64",
                "lto=false",
                "mode=fastbuild",
                "ci",
                "default"
            ]
        );
        let opt = configuration
            .merged_with(&overrides(&[("mode", "opt"), ("token", "release")]))
            .unwrap();
        assert_eq!(
            opt.tokens,
            [
                "linux_opt",
                "linux-x86_64",
                "linux",
                "x86_64",
                "lto=false",
                "mode=opt",
                "ci",
                "release",
                "default"
            ]
        );
        let macos_opt = configuration
            .merged_with(&overrides(&[("os", "macos"), ("mode", "opt")]))
            .unwrap();
        assert!(!macos_opt.is_active("linux_opt"), "{:?}", macos_opt.tokens);
        assert!(macos_opt.is_active("mode=opt"));
    }

    #[test]
    fn invalid_overrides_fail_with_structured_diagnostics() {
        let configuration = settings_configuration();
        for (entries, code, needle) in [
            (
                &[("mode", "fast")][..],
                "invalid_flag_value",
                "`fastbuild`, `dbg`, `opt`",
            ),
            (&[("lto", "maybe")][..], "invalid_flag_value", "bool"),
            (
                &[("speed", "1")][..],
                "unknown_configuration_key",
                "`os`, `arch`, `token`, `platform`, `lto`, `mode`",
            ),
            (&[("platform", "x86")][..], "unknown_platform", "`arm`"),
        ] {
            let error = configuration.merged_with(&overrides(entries)).unwrap_err();
            let Error::Analysis { source } = &error else {
                panic!("{error}");
            };
            assert_eq!(source.diagnostic.code, code, "{entries:?}");
            assert!(source.diagnostic.message.contains(needle), "{error}");
            assert!(!source.diagnostic.repairs.is_empty(), "{error}");
        }
    }

    #[test]
    fn platforms_apply_before_overrides_that_refine_them() {
        let configuration = settings_configuration();
        let arm = configuration
            .merged_with(&overrides(&[("platform", "arm")]))
            .unwrap();
        assert_eq!(arm.arch, "aarch64");
        for token in ["linux_opt", "linux-arm64", "mode=opt", "musl", "ci"] {
            assert!(arm.is_active(token), "{token}: {:?}", arm.tokens);
        }
        let refined = configuration
            .merged_with(&overrides(&[("mode", "dbg"), ("platform", "arm")]))
            .unwrap();
        assert!(refined.is_active("mode=dbg"), "{:?}", refined.tokens);
        assert!(!refined.is_active("linux_opt"));
        assert!(refined.is_active("musl"));
    }

    #[test]
    fn configuration_identity_tracks_flag_values_not_how_they_were_set() {
        let configuration = settings_configuration();
        let digest = |entries: &[(&str, &str)]| {
            configuration
                .merged_with(&overrides(entries))
                .unwrap()
                .canonical_bytes()
        };
        let baseline = configuration.canonical_bytes();
        assert_eq!(digest(&[]), baseline);
        assert_eq!(digest(&[("mode", "fastbuild")]), baseline);
        assert_eq!(digest(&[("lto", "0")]), baseline);
        assert_ne!(digest(&[("mode", "opt")]), baseline);
        assert_ne!(digest(&[("mode", "opt")]), digest(&[("mode", "dbg")]));
        assert_eq!(
            digest(&[("platform", "arm")]),
            digest(&[
                ("os", "linux"),
                ("arch", "aarch64"),
                ("mode", "opt"),
                ("token", "musl")
            ])
        );
    }

    #[test]
    fn flags_settings_and_platforms_are_root_only() {
        for table in [
            "[flags.mode]\ntype = \"string\"\ndefault = \"a\"\n",
            "[config_settings.x]\nmatch_all = [\"linux\"]\n",
            "[platforms.x]\nos = \"linux\"\n",
        ] {
            let error = load_toml_with("pkg/struo.star", table, Path::new("."), "pkg").unwrap_err();
            assert!(
                error.to_string().contains("only loaded from the root"),
                "{error}"
            );
        }
    }

    #[test]
    fn target_compatible_with_records_inactive_tokens() {
        let configuration = settings_configuration();
        let source = r#"
[[target]]
name = "any"
kind = "fixture"

[[target]]
name = "linux_only"
kind = "fixture"
target_compatible_with = ["linux", "mode=fastbuild"]

[[target]]
name = "macos_only"
kind = "fixture"
target_compatible_with = ["macos", "linux"]

[[target]]
name = "selected"
kind = "fixture"
target_compatible_with = { select = { linux = [], default = ["incompatible"] } }

[[target]]
name = "never"
kind = "fixture"
target_compatible_with = ["incompatible"]
"#;
        let unmet = |configuration: &BuildConfiguration| {
            load_toml_with_configuration("struo.star", source, Path::new("."), "", configuration)
                .unwrap()
                .into_iter()
                .map(|target| (target.name, target.unmet_compatibility))
                .collect::<BTreeMap<_, _>>()
        };
        let linux = unmet(&configuration);
        assert!(linux["any"].is_empty());
        assert!(linux["linux_only"].is_empty());
        assert_eq!(linux["macos_only"], ["macos"]);
        assert!(linux["selected"].is_empty());
        assert_eq!(linux["never"], ["incompatible"]);
        let macos = unmet(
            &configuration
                .merged_with(&overrides(&[("os", "macos"), ("mode", "opt")]))
                .unwrap(),
        );
        assert_eq!(macos["linux_only"], ["linux", "mode=fastbuild"]);
        assert_eq!(macos["macos_only"], ["linux"]);
        assert_eq!(macos["selected"], ["incompatible"]);
        let wrong =
            "[[target]]\nname = \"a\"\nkind = \"fixture\"\ntarget_compatible_with = \"linux\"\n";
        assert!(load_toml_str("struo.star", wrong)
            .unwrap_err()
            .to_string()
            .contains("target_compatible_with"));
    }

    #[test]
    fn suggests_the_configuration_that_satisfies_unmet_tokens() {
        let configuration = settings_configuration();
        let suggest = |tokens: &[&str]| {
            configuration
                .overrides_activating(&tokens.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(suggest(&["macos"]).unwrap(), ["os=macos"]);
        assert_eq!(
            suggest(&["mode=opt", "lto=true"]).unwrap(),
            ["lto=true", "mode=opt"]
        );
        assert_eq!(suggest(&["musl", "linux-arm64"]).unwrap(), ["platform=arm"]);
        assert_eq!(suggest(&["release"]).unwrap(), ["token=release"]);
        assert_eq!(suggest(&["linux_opt"]).unwrap(), ["mode=opt"]);
        assert!(suggest(&["incompatible"]).is_none());
        assert!(suggest(&["mode=fast"]).is_none());
    }
}
