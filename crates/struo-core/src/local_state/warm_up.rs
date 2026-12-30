//! Fills state in the background, so the first rebuild of a step already has
//! some.
//!
//! A build leaves a request for each step it resolved for the first time. When
//! it ends, one process per workspace works through them. That process owns a
//! marker file and stops as soon as the marker is gone, so a build that needs
//! the machine, or whoever deletes the checkout, stops it by removing the file.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;

use super::lease::{lock_file, try_lock};
use super::records;

const ROOT: &str = ".struo/local-execution-state/warm-up";
const LOCK: &str = ".struo/locks/local-state-warm-up.lock";
const STOP_TIMEOUT: Duration = Duration::from_secs(1);

fn requests(workspace: &Path) -> PathBuf {
    workspace.join(ROOT).join("requests")
}

/// Where a warm-up sends outputs nobody reads.
pub(super) fn outputs(workspace: &Path) -> PathBuf {
    workspace.join(ROOT).join("outputs")
}

fn marker(workspace: &Path) -> PathBuf {
    workspace.join(ROOT).join("active")
}

/// Ask for the state at `state_path` to be filled once this build is over.
/// `request` is whatever the process that fills it needs to know.
pub fn request_warm_up(workspace: &Path, state_path: &str, request: &[u8]) -> Result<()> {
    let name = super::manager::family(state_path)?;
    let directory = requests(workspace);
    records::directory(&workspace.join(ROOT))?;
    records::directory(&directory)?;
    let mut file = tempfile::NamedTempFile::new_in(workspace.join(ROOT))?;
    std::io::Write::write_all(&mut file, request)?;
    file.persist(directory.join(name))?;
    Ok(())
}

/// Whether a build left requests nobody has worked through.
#[must_use]
pub fn warm_up_pending(workspace: &Path) -> bool {
    fs::read_dir(requests(workspace)).is_ok_and(|mut entries| entries.next().is_some())
}

/// Stop a warm-up of this workspace and wait for it to let go of the state.
/// Hold the workspace execution lease first: a warm-up that has not started
/// sees the lease, and one that has loses its marker.
pub async fn interrupt_warm_up(workspace: &Path) {
    if fs::remove_file(marker(workspace)).is_err() {
        return;
    }
    let started = Instant::now();
    while started.elapsed() < STOP_TIMEOUT {
        match lock_file(&workspace.join(LOCK)).map(|file| try_lock(&file, true)) {
            Ok(Err(error)) if error.kind() == ErrorKind::WouldBlock => {}
            _ => break,
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tracing::debug!(
        waited_ms = started.elapsed().as_millis(),
        "stopped the state warm-up"
    );
}

/// The one process that fills this workspace's state.
pub struct WarmUp {
    workspace: PathBuf,
    _lock: File,
}

impl WarmUp {
    /// `None` when another process does this already.
    pub fn start(workspace: &Path) -> Result<Option<Self>> {
        let lock = lock_file(&workspace.join(LOCK))?;
        if let Err(error) = try_lock(&lock, true) {
            return match error.kind() {
                ErrorKind::WouldBlock => Ok(None),
                _ => Err(error.into()),
            };
        }
        fs::write(marker(workspace), [])?;
        Ok(Some(Self {
            workspace: workspace.to_path_buf(),
            _lock: lock,
        }))
    }

    /// Whether a build runs in this workspace. Looks only for an instant, so
    /// a build that starts meanwhile is not held up.
    pub fn build_running(&self) -> Result<bool> {
        let file = lock_file(&self.workspace.join(super::lease::WORKSPACE_GATE))?;
        match try_lock(&file, true) {
            Ok(()) => Ok(false),
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(true),
            Err(error) => Err(error.into()),
        }
    }

    #[must_use]
    pub fn interrupted(&self) -> bool {
        !marker(&self.workspace).exists()
    }

    /// Requests, latest first. A build finishes a step after the ones it
    /// depends on, so the steps that most edits rebuild come first.
    pub fn requests(&self) -> Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(requests(&self.workspace))? {
            let entry = entry?;
            found.push((entry.metadata()?.modified()?, entry.path()));
        }
        found.sort();
        Ok(found.into_iter().rev().map(|(_, path)| path).collect())
    }

    /// An empty directory for outputs nobody reads.
    pub fn scratch(&self) -> Result<PathBuf> {
        let path = outputs(&self.workspace);
        records::remove_data(&path)?;
        records::directory(&path)?;
        Ok(path)
    }
}

impl Drop for WarmUp {
    fn drop(&mut self) {
        let _ = records::remove_data(&outputs(&self.workspace));
        let _ = fs::remove_file(marker(&self.workspace));
    }
}
