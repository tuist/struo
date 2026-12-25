use std::time::Duration;

use crate::WorkspacePathError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("private artifact capture needs at least {required} bytes of admitted memory")]
    PrivateArtifactMemory { required: u64 },
    #[error("private artifact `{path}` exceeds its {limit} byte limit")]
    PrivateArtifactSize { path: String, limit: u32 },
    #[error("action filesystem contract violated: {violations:?}")]
    ContractViolation {
        violations: Vec<crate::ContractViolation>,
    },
    #[error("cas error: {0}")]
    Cas(#[from] struo_cas::Error),
    #[error("failed to spawn {program}: {source}")]
    Spawn {
        program: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to wait for {program}: {source}")]
    Wait {
        program: String,
        #[source]
        source: std::io::Error,
    },
    #[error("toolchain_guard_unavailable: {reason}")]
    ToolchainGuardUnavailable { reason: String },
    #[error("{reason}")]
    SecretsUnavailable { reason: String },
    /// The toolchain guard, not the command, decided the outcome. `code` is
    /// `toolchain_unavailable`, `toolchain_changed`, `toolchain_path_leak`
    /// or `toolchain_guard_error`.
    #[error("{code}: {message}")]
    ToolchainGuard { code: &'static str, message: String },
    #[error("machine `{name}` {message}")]
    Machine { name: String, message: String },
    #[error("remote provider `{provider}` is not supported yet")]
    UnsupportedRemoteProvider { provider: String },
    #[error(
        "executor `{executor}` does not support {requirement}; select an executor that supports this requirement"
    )]
    UnsupportedExecutorRequirement {
        executor: String,
        requirement: &'static str,
    },
    #[error("remote provider `{provider}` is not configured: {message}")]
    RemoteProviderConfig { provider: String, message: String },
    #[error("remote provider `{provider}` returned HTTP {status}")]
    RemoteProviderStatus { provider: String, status: u16 },
    #[error("remote provider `{provider}` request failed: {source}")]
    RemoteProviderHttp {
        provider: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("required {resource} capacity {requested} exceeds available capacity {capacity}")]
    ResourceRequirementUnsatisfied {
        resource: String,
        requested: u64,
        capacity: u64,
    },
    #[error("executor `{executor}` exceeded its {resource} limit of {limit}")]
    ExecutorResourceLimit {
        executor: String,
        resource: &'static str,
        limit: u64,
    },
    #[error("executor `{executor}` made no progress during {phase} for {timeout:?}")]
    ExecutorStalled {
        executor: String,
        phase: &'static str,
        timeout: Duration,
    },
    #[error("remote provider `{provider}` returned an error: {message}")]
    RemoteProviderApi { provider: String, message: String },
    /// The provider answered that it cannot serve the request now, with an
    /// HTTP status such as 429 or 503.
    #[error("remote provider `{provider}` is unavailable (HTTP {status}): {message}")]
    RemoteProviderUnavailable {
        provider: String,
        status: u16,
        message: String,
    },
    /// The executor's circuit breaker stopped placing work on a worker.
    #[error("executor `{executor}` is unavailable: {reason}")]
    ExecutorUnavailable { executor: String, reason: String },
    #[error(
        "command exited with code 0, which is excluded by success_exit_codes {accepted:?}; add 0 to success_exit_codes if this exit should count as success"
    )]
    RejectedZeroExitCode {
        accepted: Vec<i32>,
        stdout: Option<struo_cas::Digest>,
        stderr: Option<struo_cas::Digest>,
    },
    #[error("action requires a non-empty argv")]
    EmptyArgv,
    #[error("action exceeded its timeout of {0:?}")]
    Timeout(Duration),
    #[error("invalid workspace path: {0}")]
    InvalidPath(#[from] WorkspacePathError),
    #[error("invalid copy path action: {reason}")]
    InvalidCopyPath { reason: String },
    #[error("invalid link path action: {reason}")]
    InvalidLinkPath { reason: String },
    #[error("invalid host file materialization: {reason}")]
    InvalidHostFile { reason: String },
    #[error("invalid action contract validation: {reason}")]
    InvalidContractValidation { reason: String },
    #[error("invalid download-and-extract action: {reason}")]
    InvalidDownloadAndExtract { reason: String },
    #[error("fetch response failed: {reason}")]
    FetchResponse { reason: String },
    #[error("fetch response {action} cannot execute in cache-only mode: no complete reusable cached response is available; fetch once with cache_only = false using the same source, trust_identity, and refresh_identity, then retry")]
    FetchResponseCacheOnlyMiss { action: struo_cas::Digest },
    #[error("invalid download-file action: {reason}")]
    InvalidDownloadFile { reason: String },
    #[error("download authorization environment variable `{name}` is not set")]
    DownloadAuthorizationMissing { name: String },
    #[error("download checksum mismatch for `{url}`: expected {expected}, got {actual}")]
    DownloadChecksumMismatch {
        url: String,
        expected: String,
        actual: String,
    },
    #[error("host file `{path}` changed after analysis: expected digest {expected}, got {actual}")]
    HostFileDigestMismatch {
        path: String,
        expected: String,
        actual: String,
    },
    #[error("declared output `{path}` was not produced")]
    MissingOutput {
        path: String,
        /// What the command printed, when one ran.
        stderr: Option<struo_cas::Digest>,
    },
    #[error("file action `{action}` failed for `{path}`: {source}")]
    FileAction {
        action: &'static str,
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to read declared output `{path}`: {source}")]
    ReadOutput {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to restore cached output `{path}`: {source}")]
    RestoreOutput {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid cached directory output `{path}`: {message}")]
    InvalidDirectoryOutput { path: String, message: String },
    #[error("invalid cached file output `{path}`: {message}")]
    InvalidFileOutput { path: String, message: String },
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<struo_foundation::Error> for Error {
    fn from(error: struo_foundation::Error) -> Self {
        match error {
            struo_foundation::Error::Spawn { program, source } => Self::Spawn { program, source },
            struo_foundation::Error::Wait { program, source } => Self::Wait { program, source },
            struo_foundation::Error::UnsupportedRemoteProvider { provider } => {
                Self::UnsupportedRemoteProvider { provider }
            }
            struo_foundation::Error::UnsupportedExecutorRequirement {
                executor,
                requirement,
            } => Self::UnsupportedExecutorRequirement {
                executor,
                requirement,
            },
            struo_foundation::Error::RemoteProviderConfig { provider, message } => {
                Self::RemoteProviderConfig { provider, message }
            }
            struo_foundation::Error::ResourceRequirementUnsatisfied {
                resource,
                requested,
                capacity,
            } => Self::ResourceRequirementUnsatisfied {
                resource,
                requested,
                capacity,
            },
            struo_foundation::Error::ExecutorResourceLimit {
                executor,
                resource,
                limit,
            } => Self::ExecutorResourceLimit {
                executor,
                resource,
                limit,
            },
            struo_foundation::Error::EmptyArgv => Self::EmptyArgv,
            struo_foundation::Error::Timeout(timeout) => Self::Timeout(timeout),
            struo_foundation::Error::InvalidPath(error) => Self::InvalidPath(error),
        }
    }
}

impl Error {
    /// Whether the toolchain guard found no matching installation where the
    /// action was placed. Nothing ran, so the action can be placed elsewhere
    /// with the same key.
    #[must_use]
    pub fn is_toolchain_unavailable(&self) -> bool {
        matches!(self, Self::ToolchainGuard { code, .. } if *code == "toolchain_unavailable")
    }

    /// Classify this error as the cache classifies its own, so a caller can
    /// tell an outage from a request that needs fixing.
    #[must_use]
    pub fn kind(&self) -> struo_cas::ErrorKind {
        use struo_cas::ErrorKind;
        match self {
            Self::Cas(error) => error.kind(),
            Self::ExecutorUnavailable { .. } => ErrorKind::Unavailable,
            Self::RemoteProviderStatus {
                status: 401 | 403, ..
            } => ErrorKind::Refused,
            Self::UnsupportedRemoteProvider { .. }
            | Self::UnsupportedExecutorRequirement { .. }
            | Self::RemoteProviderConfig { .. } => ErrorKind::Misconfigured,
            error if error.is_infrastructure() => ErrorKind::Unavailable,
            _ => ErrorKind::Other,
        }
    }

    /// Whether the executor's machinery failed, not the action: a transport
    /// error, a stalled transfer, or a provider status that means it could
    /// not serve the request.
    #[must_use]
    pub(crate) fn is_infrastructure(&self) -> bool {
        match self {
            Self::RemoteProviderHttp { source, .. } => !source.is_builder(),
            Self::RemoteProviderStatus { status, .. }
            | Self::RemoteProviderUnavailable { status, .. } => {
                matches!(status, 408 | 429 | 500..=599)
            }
            Self::ExecutorStalled { .. } => true,
            _ => false,
        }
    }

    /// Whether the provider refused the request before doing any of its
    /// work, so sending it again cannot duplicate anything.
    #[must_use]
    pub(crate) fn is_refused(&self) -> bool {
        matches!(
            self,
            Self::RemoteProviderStatus {
                status: 429 | 503,
                ..
            } | Self::RemoteProviderUnavailable {
                status: 429 | 503,
                ..
            }
        )
    }
}
