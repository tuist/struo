//! Fills state in the background, so the first rebuild of a step already has
//! some.
//!
//! A build leaves a request for each step it resolved for the first time, and
//! for each large output it only hashed. When it ends, one process per
//! workspace stores those outputs and then fills the state. That process owns a
//! marker file and stops as soon as the marker is gone, so a build that needs
//! the machine, or whoever deletes the checkout, stops it by removing the file.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use struo_cas::Digest;

use super::lease::{lock_file, try_lock};
use super::records;

const ROOT: &str = ".struo/local-execution-state/warm-up";
const LOCK: &str = ".struo/locks/local-state-warm-up.lock";
const STOP_TIMEOUT: Duration = Duration::from_secs(1);

static FOLLOWS: AtomicBool = AtomicBool::new(false);

/// Promise that a warm-up starts after each build of this process, so builds
/// can leave work to it.
pub fn expect_warm_up() {
    FOLLOWS.store(true, Ordering::Relaxed);
}

pub(crate) fn warm_up_follows() -> bool {
    FOLLOWS.load(Ordering::Relaxed)
}

/// An output whose contents the cache does not hold yet.
#[derive(Debug, Serialize, Deserialize)]
pub struct StoreRequest {
    pub output: String,
    bytes: u64,
    modified: SystemTime,
}

impl StoreRequest {
    /// Whether the file is still the one the build hashed.
    #[must_use]
    pub fn is_current(&self, workspace: &Path) -> bool {
        fs::symlink_metadata(workspace.join(&self.output)).is_ok_and(|metadata| {
            metadata.is_file()
                && metadata.len() == self.bytes
                && metadata.modified().ok() == Some(self.modified)
        })
    }
}

fn stores(workspace: &Path) -> PathBuf {
    workspace.join(ROOT).join("stores")
}

/// Ask for `output` to be stored once this build is over. A later version of
/// the same output takes the place of this one.
pub(crate) fn request_store(workspace: &Path, output: &str, metadata: &fs::Metadata) -> Result<()> {
    let request = serde_json::to_vec(&StoreRequest {
        output: output.to_owned(),
        bytes: metadata.len(),
        modified: metadata.modified()?,
    })?;
    let directory = stores(workspace);
    write_request(
        workspace,
        &directory,
        &Digest::of_bytes(output.as_bytes()).to_hex(),
        &request,
    )
}

fn write_request(workspace: &Path, directory: &Path, name: &str, request: &[u8]) -> Result<()> {
    records::directory(&workspace.join(ROOT))?;
    records::directory(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(workspace.join(ROOT))?;
    std::io::Write::write_all(&mut file, request)?;
    file.persist(directory.join(name))?;
    Ok(())
}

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
    write_request(workspace, &requests(workspace), name, request)
}

/// Whether a build left requests nobody has worked through.
#[must_use]
pub fn warm_up_pending(workspace: &Path) -> bool {
    [requests(workspace), stores(workspace)]
        .iter()
        .any(|directory| fs::read_dir(directory).is_ok_and(|mut found| found.next().is_some()))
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

    /// The right to fill state, which one of the checkouts that share `cache`
    /// has until it drops the file. `None` while another one has it.
    pub fn take_turn(&self, cache: &Path) -> Result<Option<File>> {
        fs::create_dir_all(cache)?;
        let file = lock_file(&cache.join("warm-up.lock"))?;
        match try_lock(&file, true) {
            Ok(()) => Ok(Some(file)),
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    #[must_use]
    pub fn interrupted(&self) -> bool {
        !self.marker().exists()
    }

    /// The file whose absence tells this process to stop.
    #[must_use]
    pub fn marker(&self) -> PathBuf {
        marker(&self.workspace)
    }

    /// Requests, latest first. A build finishes a step after the ones it
    /// depends on, so the steps that most edits rebuild come first.
    pub fn requests(&self) -> Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        let entries = match fs::read_dir(requests(&self.workspace)) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            found.push((entry.metadata()?.modified()?, entry.path()));
        }
        found.sort();
        Ok(found.into_iter().rev().map(|(_, path)| path).collect())
    }

    /// Outputs to store, and the file each request is in. One that can't be
    /// read is dropped.
    pub fn stores(&self) -> Result<Vec<(PathBuf, StoreRequest)>> {
        let entries = match fs::read_dir(stores(&self.workspace)) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        let mut found = Vec::new();
        for entry in entries {
            let path = entry?.path();
            match serde_json::from_slice(&fs::read(&path)?) {
                Ok(request) => found.push((path, request)),
                Err(_) => fs::remove_file(path)?,
            }
        }
        Ok(found)
    }

    /// Delete the outputs that new ones replaced. The next build would have to do
    /// it otherwise.
    pub fn remove_replaced_outputs(&self) -> Result<()> {
        super::LocalExecutionState::set_replaced_aside(&self.workspace, &self.scratch()?)?;
        self.scratch()?;
        Ok(())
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
