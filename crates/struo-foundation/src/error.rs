use std::time::Duration;

use crate::WorkspacePathError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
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
    #[error("action requires a non-empty argv")]
    EmptyArgv,
    #[error("action exceeded its timeout of {0:?}")]
    Timeout(Duration),
    #[error("invalid workspace path: {0}")]
    InvalidPath(#[from] WorkspacePathError),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    #[must_use]
    pub fn is_misconfigured(&self) -> bool {
        matches!(
            self,
            Self::UnsupportedRemoteProvider { .. }
                | Self::UnsupportedExecutorRequirement { .. }
                | Self::RemoteProviderConfig { .. }
        )
    }
}
