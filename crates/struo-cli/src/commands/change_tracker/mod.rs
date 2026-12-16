#[cfg(unix)]
mod client;
#[cfg(unix)]
mod journal;
mod protocol;
#[cfg(unix)]
mod server;
#[cfg(unix)]
mod socket;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use struo_cas::Digest;
use struo_core::Xdg;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct ChangePosition {
    pub instance_id: String,
    pub source_generation: u64,
    pub output_generation: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct ChangeSnapshot {
    pub position: ChangePosition,
    pub source_changes: Option<Vec<String>>,
    pub output_changes: Option<Vec<String>>,
}

/// Opt out of the filesystem change tracker for one invocation.
///
/// A tracker earns its keep across a series of builds in one working copy. A
/// one-shot container has no series to amortise it over, so there the daemon is
/// startup cost with no payer. Setting this to `0` or `false` skips it, and the
/// fast path validates from what the receipt recorded instead.
const TRACKER_ENV: &str = "STRUO_CHANGE_TRACKER";

// Older daemons do not take the lifetime lock. Leave their addresses alone
// on upgrade and rollback, even if both versions run in the same workspace.
#[cfg(unix)]
const TRACKER_DIRECTORY: &str = "change-trackv2";

#[cfg(unix)]
pub fn close_inherited_descriptors() -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    let directory = "/proc/self/fd";
    #[cfg(not(target_os = "linux"))]
    let directory = "/dev/fd";
    let mut descriptors = Vec::new();
    // Finish enumeration before closing its descriptor or opening runtime/log files.
    for entry in std::fs::read_dir(directory)? {
        if let Some(fd) = entry?
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<std::os::fd::RawFd>().ok())
            .filter(|fd| *fd > 2)
        {
            descriptors.push(fd);
        }
    }
    for fd in descriptors {
        match nix::unistd::close(fd) {
            Ok(()) | Err(nix::errno::Errno::EBADF) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[must_use]
pub fn tracker_enabled() -> bool {
    // FSEvents can deliver edits in other directories after the fence, so its
    // snapshot cannot authorize skipping filesystem validation.
    !cfg!(target_os = "macos")
        && !matches!(
            std::env::var(TRACKER_ENV).ok().as_deref(),
            Some("0" | "false")
        )
}

#[cfg(unix)]
pub async fn snapshot(
    workspace: &Path,
    xdg: &Xdg,
    outputs: &[String],
    since: Option<&ChangePosition>,
) -> Option<ChangeSnapshot> {
    if !tracker_enabled() {
        return None;
    }
    client::snapshot(workspace, &socket_path(workspace, xdg), outputs, since).await
}

#[cfg(not(unix))]
pub async fn snapshot(
    _workspace: &Path,
    _xdg: &Xdg,
    _outputs: &[String],
    _since: Option<&ChangePosition>,
) -> Option<ChangeSnapshot> {
    None
}

/// Where the journal stands, without waiting for writes this process just made
/// to be reported back to it. See [`client::position`].
#[cfg(unix)]
pub async fn position(
    workspace: &Path,
    xdg: &Xdg,
    outputs: &[String],
    since: Option<&ChangePosition>,
) -> Option<ChangeSnapshot> {
    if !tracker_enabled() {
        return None;
    }
    client::position(workspace, &socket_path(workspace, xdg), outputs, since).await
}

#[cfg(not(unix))]
pub async fn position(
    _workspace: &Path,
    _xdg: &Xdg,
    _outputs: &[String],
    _since: Option<&ChangePosition>,
) -> Option<ChangeSnapshot> {
    None
}

#[cfg(unix)]
pub async fn serve(workspace: &Path, xdg: &Xdg) -> Result<ExitCode> {
    server::serve(workspace, &socket_path(workspace, xdg)).await?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(not(unix))]
pub async fn serve(_workspace: &Path, _xdg: &Xdg) -> Result<ExitCode> {
    anyhow::bail!("the filesystem change tracker is not supported on this platform")
}

/// The executable to launch a detached helper from: a private copy of the
/// running one, so upgrading or rebuilding `struo` in place does not fail
/// while the helper runs. Shares the change tracker's copy.
#[cfg(unix)]
pub(crate) fn helper_launcher(xdg: &Xdg) -> std::io::Result<PathBuf> {
    client::private_launcher(&xdg.struo_runtime().join(TRACKER_DIRECTORY))
}

#[cfg(not(unix))]
pub(crate) fn helper_launcher(_xdg: &Xdg) -> std::io::Result<PathBuf> {
    std::env::current_exe()
}

#[cfg(unix)]
fn socket_path(workspace: &Path, xdg: &Xdg) -> PathBuf {
    let workspace = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let workspace_id = Digest::of_bytes(workspace.to_string_lossy().as_bytes());
    let socket = xdg
        .struo_runtime()
        .join(TRACKER_DIRECTORY)
        .join(format!("{workspace_id}.sock"));
    if socket.as_os_str().len() < 100 {
        return socket;
    }
    let runtime_id = Digest::of_bytes(xdg.struo_runtime().to_string_lossy().as_bytes()).to_string();
    std::env::temp_dir().join(format!(
        "struo-c2-{}-{}.sock",
        &runtime_id[..12],
        &workspace_id.to_string()[..24]
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn macos_does_not_authorize_reuse_from_watcher_positions() {
        let workspace = tempfile::tempdir().unwrap();
        let xdg = Xdg::from_env();
        let previous = ChangePosition {
            instance_id: "previous-tracker".to_string(),
            source_generation: 3,
            output_generation: 5,
        };
        assert!(!tracker_enabled());
        for since in [None, Some(&previous)] {
            assert!(snapshot(workspace.path(), &xdg, &[], since).await.is_none());
            assert!(position(workspace.path(), &xdg, &[], since).await.is_none());
        }
    }

    #[test]
    fn socket_paths_stay_separate_from_legacy_daemons_without_growing() {
        let workspace = Path::new("/workspace");
        let mut xdg = Xdg {
            runtime_dir: PathBuf::from("/r"),
            ..Xdg::from_env()
        };
        let workspace_id = Digest::of_bytes(workspace.to_string_lossy().as_bytes());
        let legacy = xdg
            .struo_runtime()
            .join("change-tracker")
            .join(format!("{workspace_id}.sock"));
        let current = socket_path(workspace, &xdg);
        assert_eq!(
            current.parent().unwrap().parent(),
            legacy.parent().unwrap().parent()
        );
        assert_ne!(current.parent(), legacy.parent());
        assert_eq!(current.as_os_str().len(), legacy.as_os_str().len());

        xdg.runtime_dir.push("r".repeat(100));
        let legacy = "struo-ct-0123456789ab-0123456789abcdef01234567.sock";
        let current = socket_path(workspace, &xdg);
        assert_eq!(current.parent(), Some(std::env::temp_dir().as_path()));
        let current = current.file_name().unwrap().to_str().unwrap();
        assert!(!current.starts_with("struo-ct-"));
        assert_eq!(current.len(), legacy.len());
    }
}
