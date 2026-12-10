//! The marker the guard writes when it, not the command, decides the
//! outcome.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::locate::Candidate;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Marker {
    pub protocol: u32,
    pub code: MarkerCode,
    pub message: String,
    /// What the guard observed for each root it could not accept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<RootObservation>,
    /// Outputs that hold a host spelling of a root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MarkerCode {
    /// No candidate matched. Nothing ran, so the action may be placed
    /// elsewhere with the same key.
    ToolchainUnavailable,
    /// The evidence changed while the command ran. The outputs are deleted.
    ToolchainChanged,
    /// A relocatable output names a root by its host path. The outputs are
    /// deleted.
    ToolchainPathLeak,
    /// The manifest or the command line is invalid. Nothing ran.
    ToolchainGuardError,
}

impl MarkerCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ToolchainUnavailable => "toolchain_unavailable",
            Self::ToolchainChanged => "toolchain_changed",
            Self::ToolchainPathLeak => "toolchain_path_leak",
            Self::ToolchainGuardError => "toolchain_guard_error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RootObservation {
    pub instance: String,
    pub root: String,
    pub expected: Option<String>,
    pub candidates: Vec<Candidate>,
}

impl Marker {
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(temporary, path)
    }

    pub fn read(path: &Path) -> std::io::Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(std::io::Error::other),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}
