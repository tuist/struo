//! Frontend error type. Distinguishes I/O, walk, parse, and evaluation
//! failures so callers can react differently (e.g. surface a parse
//! error with a file path while suppressing a transient walk error).
//!
//! Typed sub-variants (`ScriptHeader`, `ManifestSchema`, etc.) carry
//! structured detail so the CLI can render targeted messages with
//! suggestions rather than forcing every rewrite to piggy-back on a
//! stringly-typed `message` field. Their outer Display expression is
//! deliberately just `{path}: {kind}` (or an operation-context phrase
//! for wrappers) so the CLI-edge error frame does not print the same
//! text twice when it collapses the anyhow chain.

use crate::target_ref::TargetIdError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to read {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to walk {root}: {source}")]
    Walk {
        root: String,
        #[source]
        source: walkdir::Error,
    },
    #[error("parse error in {path}:\n{message}")]
    Parse { path: String, message: String },
    #[error("{path}: {}", .diagnostics.iter().map(|diagnostic| diagnostic.message.as_str()).collect::<Vec<_>>().join("; "))]
    Triggers {
        path: String,
        diagnostics: Vec<crate::Diagnostic>,
    },
    #[error("evaluation error in {path}:\n{message}")]
    Eval { path: String, message: String },
    #[error("{source}")]
    Analysis {
        #[source]
        source: Box<crate::analysis::AnalysisFailure>,
    },
    #[error("{path}: {kind}")]
    ScriptHeader {
        path: String,
        kind: ScriptHeaderError,
    },
    #[error("{path}: {kind}")]
    ManifestSchema {
        path: String,
        kind: ManifestSchemaError,
    },
    #[error("{path}: {kind}")]
    CacheProvider {
        path: String,
        kind: CacheProviderError,
    },
    #[error("validating target `{target}` name in {path}")]
    TargetNameInvalid {
        path: String,
        target: String,
        #[source]
        source: TargetIdError,
    },
    #[error("resolving dep of target `{target}` in {path}")]
    DepReference {
        path: String,
        target: String,
        #[source]
        source: TargetIdError,
    },
}

const SCRIPT_DIRECTIVES: [&str; 11] = [
    "input",
    "needs",
    "tool",
    "use",
    "uncached",
    "fingerprint",
    "output",
    "env",
    "cwd",
    "remote",
    "output-symlinks",
];

fn suggested_directive(line: &str) -> String {
    let typed = line.split_whitespace().next().unwrap_or_default();
    SCRIPT_DIRECTIVES
        .iter()
        .map(|name| (crate::edit_distance(name, typed), name))
        .min()
        .filter(|(distance, _)| (1..=2).contains(distance))
        .map_or_default(|(_, name)| format!(" (did you mean `{name}`?)"))
}

/// Structured detail for a `# struo` header failure. Kept as a typed
/// enum (rather than a free-form message) so renderers can attach
/// suggestions like the accepted directive list without re-parsing a
/// string.
#[derive(Debug, thiserror::Error)]
pub enum ScriptHeaderError {
    #[error("script is empty; add a shebang so Struo knows how to run it")]
    Empty,
    #[error("script must start with a shebang so Struo knows how to run it")]
    MissingShebang,
    #[error("shebang is empty; write it as `#!/usr/bin/env <runtime>`")]
    EmptyShebang,
    #[error("shebang must name a runtime after `env`, for example `#!/usr/bin/env python3`")]
    MissingRuntime,
    #[error(
        "unknown struo directive `{directive}`{}; \
         known directives: {}",
        suggested_directive(directive),
        SCRIPT_DIRECTIVES.join(", ")
    )]
    UnknownDirective { directive: String },
    #[error(
        "struo {directive} expects a quoted string, for example `# struo {directive} \"value\"`"
    )]
    DirectiveExpectedQuote { directive: String },
    #[error("struo {directive} is missing a closing quote")]
    DirectiveMissingClosingQuote { directive: String },
    #[error("struo {directive} only accepts one quoted string")]
    DirectiveExtraArgument { directive: String },
    #[error("tool expects a target such as `tools/generator` or an explicit binding such as `GENERATOR_ROOT=tools/generator`")]
    InvalidTool,
    #[error("tool binding cannot replace `{name}`")]
    ToolConflict { name: String },
    #[error("`# struo fingerprint` runs on the host, not in the `use` environment. Remove it and declare files with `# struo input`; Struo already fingerprints the programs.")]
    HostFingerprint,
}

/// Structured detail for a schema failure in a `struo.star`.
/// Each variant is one thing a person could get wrong when writing the
/// file. Named fields carry the offending target/field so a renderer
/// can quote them back or offer a fix.
#[derive(Debug, thiserror::Error)]
pub enum ManifestSchemaError {
    #[error("workspace configuration operating system and architecture must be non-empty")]
    ConfigurationPlatformEmpty,
    #[error("workspace configuration tokens must be non-empty")]
    ConfigurationTokenEmpty,
    #[error("module paths are only loaded from the root struo.star")]
    ModulePathsInPackage,
    #[error("reporting settings are only loaded from the root struo.star")]
    ReportingInPackage,
    #[error("local cache settings are only loaded from the root struo.star")]
    LocalCacheInPackage,
    #[error("local execution state settings are only loaded from the root struo.star")]
    LocalExecutionStateInPackage,
    #[error("[local_execution_state] enabled = true requires an explicit positive max_size, such as \"2GiB\"")]
    LocalExecutionStateBudget,
    #[error("toolchain instances are only loaded from the root struo.star")]
    ToolchainsInPackage,
    #[error("coverage and test selection settings are only loaded from the root struo.star")]
    CoverageSelectionInPackage,
    #[error(
        "flags, config settings, and platforms are only loaded from the root manifest; \
         declare them at the top level of struo.star, outside directory(...)"
    )]
    BuildSettingsInPackage,
    #[error("{field} pattern `{pattern}` {message}")]
    CoverageSelectionPattern {
        field: String,
        pattern: String,
        message: &'static str,
    },
    #[error("`toolchain(name = \"{instance}\")` {message}")]
    ToolchainInvalid { instance: String, message: String },
    #[error("secret providers are only loaded from the root struo.star")]
    SecretProvidersInPackage,
    #[error("`secret_fingerprints` is only loaded from the root struo.star")]
    SecretFingerprintsInPackage,
    #[error("secret_fingerprints key_env `{name}` must be a variable name of letters, digits, and underscores")]
    SecretFingerprintKeyEnvInvalid { name: String },
    #[error("`secret_provider(name = \"{provider}\")` {message}")]
    SecretProviderInvalid { provider: String, message: String },
    #[error("use either `modules` or `rules`, not both")]
    ModulesAndRulesBothSet,
    #[error("target name is required")]
    TargetNameMissing,
    #[error("target `{target}` kind is required")]
    TargetKindMissing { target: String },
    #[error(
        "target `{target}` dependency role `deps` must use the top-level `deps` field \
         instead of `dependencies`"
    )]
    DepsRoleReserved { target: String },
    #[error("target `{target}` deps must be an array of strings or a select")]
    DepsWrongShape { target: String },
    #[error(
        "target `{target}` srcs must be an array of strings, a select whose branches are, or a \
         concat of those; a select needs a branch for the configuration or a `default`"
    )]
    SrcsWrongShape { target: String },
    #[error(
        "target `{target}` target_compatible_with must be a list of tokens or a select whose \
         branches are; a select needs a branch for the configuration or a `default`"
    )]
    CompatibleWithWrongShape { target: String },
    #[error("target `{target}` deps entries must be strings")]
    DepsEntryNotString { target: String },
    #[error(
        "target `{target}` deps select must map conditions to lists, and every part of a deps concat a list \
         or a select of lists"
    )]
    DepsSelectWrongShape { target: String },
    #[error(
        "target `{target}` deps select has no matching branch and no `default`; \
         add a `default = [...]` entry"
    )]
    DepsSelectNoMatch { target: String },
}

/// Structured detail for a cache-provider configuration failure.
/// Fires on the onboarding path (invalid workspace binding, missing
/// user infrastructure, malformed Tuist handle) where clarity matters
/// most because the user is often setting up caching for the first
/// time.
#[derive(Debug, thiserror::Error)]
pub enum CacheProviderError {
    #[error(
        "infrastructure `{name}` was not defined in this config; \
         declare it with `infrastructure(name = \"{name}\")` in struo.star or under \
         `[infrastructures.{name}]` in `~/.config/struo/config.toml`, or run `struo auth login` \
         for the default"
    )]
    InfrastructureNotFound { name: String },
    #[error(
        "infrastructure `{name}` is an execution provider, not a cache; \
         bind it with `use_infrastructure(execution = ...)`, not `cache = ...`"
    )]
    ExecutionProviderNotCacheable { name: String },
    #[error("Tuist project handle `{raw}` must have the form `account/project`")]
    TuistHandleShape { raw: String },
    #[error(
        "cache infrastructure binding has an empty `name`; \
         set it to the name of an `infrastructure(...)`"
    )]
    EmptyInfrastructureName,
    #[error(
        "execution infrastructure `{name}` was not found; \
         declare it with `infrastructure(name = \"{name}\")` or name a built-in execution provider"
    )]
    ExecutionInfrastructureNotFound { name: String },
    #[error("infrastructure `{name}` provides shared caching but not execution")]
    CacheOnlyInfrastructure { name: String },
}

pub type Result<T> = std::result::Result<T, Error>;
