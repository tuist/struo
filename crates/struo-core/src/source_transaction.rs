//! Explicit, opt-in publication of immutable output files into a workspace.
//!
//! This is a recoverable transaction, not a multi-file atomic rename. Cooperating
//! writers serialize on one workspace lock. All inputs are validated and staged
//! before publication; publication rechecks preconditions. Each old file is moved
//! into a durable journal before a new file is linked into its vacant name.
//! Readers can observe intermediate states, including a temporarily absent file.
//!
//! Recovery rolls back an uncommitted journal, but refuses to replace a file
//! whose identity or bytes no longer belong to the transaction. A committed
//! journal is only cleaned up. Files and directories are synced at ordering
//! boundaries, subject to the filesystem's fsync and rename guarantees.
//!
//! Noncooperating writers must be quiescent during apply and recovery: ordinary
//! filesystems offer no compare-and-swap unlink/rename. Checks detect intervening
//! edits, but cannot exclude an edit in the final check-to-mutation window.
//! Directory relocation by another process is similarly outside the contract.
//! Symlinks, hard-linked destinations, special files, missing parent directories,
//! and publication across filesystems are rejected. Linux and Apple hosts are
//! supported; other hosts fail closed. Output permissions are not a contract;
//! replacements retain the old permission bits and creations are private files.
//! Existing destinations must have distinct descriptor identities. Multiple
//! absent leaves in one physical directory require supported native filesystem
//! comparison semantics. Unknown filesystems and unsupported Unicode casefold
//! comparisons fail closed, without creating probes or splitting the update set.
//! Callers must declare every semantic input in `reads`, including observed
//! absence of optional configuration. Destination preimages alone cannot detect
//! stale resolution inputs. Undeclared inputs are not discovered automatically.
//! Directory membership is shallow: declare every traversed directory for
//! recursive discovery. Root guards should explicitly exclude `.struo`, which
//! apply creates for its journal. Exclusions are literal names, not patterns.
//!
//! Direct `Deserialize` limits parsed collections but cannot bound the decoder's
//! scratch buffer. Its callers must cap encoded input at 512 KiB before decoding.
//! Prefer `SourceTransaction::from_json_reader` or `from_json_slice`, which check
//! encoded size before invoking serde. CLI and recovery parsing are admitted.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use struo_cas::Digest;

use crate::{ResourcePool, ResourceRequest, WorkspacePath};

mod parsing;

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
mod destinations;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
mod directories;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
mod filesystem;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
mod guards;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
mod journal;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
mod prepare;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
mod reads;

/// A source preimage over exact raw file bytes, with no metadata, decoding,
/// or newline normalization. The `Digest` value in `Sha256` stores SHA-256
/// bits using the existing lowercase hex codec; do not use `Digest::of_bytes`
/// to construct it, because that function computes BLAKE3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "digest", rename_all = "snake_case")]
pub enum SourceState {
    Absent,
    Sha256(Digest),
}

impl SourceState {
    pub fn of_bytes(bytes: &[u8]) -> Self {
        use sha2::Digest as _;
        Self::Sha256(Digest::from_bytes(sha2::Sha256::digest(bytes).into()))
    }
}

/// Deletion is explicit. A missing declared output is always an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceChange {
    /// The desired output uses the existing raw-file BLAKE3 digest, not SHA-256
    /// and not a cache file-blob envelope digest.
    Output {
        path: WorkspacePath,
        digest: Digest,
    },
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceUpdate {
    pub destination: WorkspacePath,
    pub expected: SourceState,
    /// Paths in this change are relative to the separately supplied output root.
    pub change: SourceChange,
}

/// An observed semantic input, checked before publication but never during
/// rollback. Paths are workspace-relative and cannot traverse symlinks.
/// Capture the expectation from the same input snapshot that produced the
/// desired outputs, not from a fresh observation when applying them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRead {
    pub path: WorkspacePath,
    pub expected: SourceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
}

/// Exact shallow directory membership from the same snapshot as the outputs.
/// Names are sorted, unique UTF-8 bare child names, as returned by `host_read_dir`.
/// Excluded names must not appear in entries. No child symlinks are followed;
/// a guard's directory path itself cannot traverse symlinks or be missing.
/// Direct `Deserialize` requires a caller-enforced 512 KiB encoded-input cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceDirectory {
    /// Empty means workspace root.
    pub path: WorkspacePath,
    pub entries: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
}

/// Read-only host inputs captured with the resolution snapshot. Roots are
/// canonical absolute UTF-8 directories; environment expectations hash raw bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceGuard {
    File {
        root: std::path::PathBuf,
        read: SourceRead,
    },
    Directory {
        root: std::path::PathBuf,
        directory: SourceDirectory,
    },
    Environment {
        name: String,
        expected: SourceState,
    },
}

/// One bounded set of source changes. No build or cache operation invokes it.
/// Direct `Deserialize` requires a caller-enforced 512 KiB encoded-input cap;
/// use [`Self::from_json_reader`] or [`Self::from_json_slice`] for untrusted JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceTransaction {
    pub updates: Vec<SourceUpdate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<SourceGuard>,
    /// Every semantic input that determined the desired outputs. Defaults empty
    /// for legacy records; an empty set provides no input-staleness protection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<SourceRead>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub directories: Vec<SourceDirectory>,
}

/// A validated proposal sorted by destination, independent of declaration order.
/// This is not a reservation: apply always validates again.
/// Direct `Deserialize` requires a caller-enforced 512 KiB encoded-input cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceProposal {
    pub updates: Vec<SourceUpdate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<SourceGuard>,
    /// Sorted and deduplicated semantic input guards.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<SourceRead>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub directories: Vec<SourceDirectory>,
}

#[derive(Debug, thiserror::Error)]
pub enum SourceTransactionError {
    #[error("source transaction I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid source transaction: {0}")]
    Invalid(String),
    #[error("source precondition changed at `{path}`: expected {expected:?}, found {actual:?}")]
    Precondition {
        path: WorkspacePath,
        expected: SourceState,
        actual: SourceState,
    },
    #[error("source transaction recovery requires manual intervention: {0}")]
    Recovery(String),
    #[error("source transaction resource admission: {0}")]
    Admission(String),
}

pub type SourceTransactionResult<T> = Result<T, SourceTransactionError>;

const MEMORY_BYTES: u64 = 2 * 1024 * 1024;
const MAX_UPDATES: usize = 1024;
const MAX_RECORD_BYTES: usize = 512 * 1024;

impl SourceTransaction {
    /// Read-only validation, including output digests. Creates no lock, journal,
    /// staging files, or directories. An existing journal requires recovery first.
    pub fn check<'a>(
        &'a self,
        workspace: &'a Path,
        outputs: &'a Path,
        resources: &'a Arc<ResourcePool>,
    ) -> futures::future::BoxFuture<'a, SourceTransactionResult<SourceProposal>> {
        Box::pin(async move { self.run(workspace, outputs, resources, false).await })
    }

    /// Apply a validated set. Interrupted work must be explicitly recovered;
    /// this method never silently recovers a preceding invocation.
    /// An error after the commit marker is durable can mean publication succeeded
    /// but cleanup failed. Recover before retrying; errors are not a promise that
    /// sources are unchanged when rollback itself fails or commit is ambiguous.
    /// Cancellation of this future does not cancel an admitted blocking commit.
    pub fn apply<'a>(
        &'a self,
        workspace: &'a Path,
        outputs: &'a Path,
        resources: &'a Arc<ResourcePool>,
    ) -> futures::future::BoxFuture<'a, SourceTransactionResult<SourceProposal>> {
        Box::pin(async move { self.run(workspace, outputs, resources, true).await })
    }

    async fn run(
        &self,
        workspace: &Path,
        outputs: &Path,
        resources: &Arc<ResourcePool>,
        apply: bool,
    ) -> SourceTransactionResult<SourceProposal> {
        self.validate_size()?;
        let permit = resources
            .acquire_required(ResourceRequest::new(1, MEMORY_BYTES))
            .await
            .map_err(|error| SourceTransactionError::Admission(error.to_string()))?;
        let transaction = self.clone();
        let workspace = workspace.to_owned();
        let outputs = outputs.to_owned();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            #[cfg(any(target_os = "linux", target_vendor = "apple"))]
            {
                prepare::run(&transaction, &workspace, &outputs, apply)
            }
            #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
            {
                let _ = (transaction, workspace, outputs, apply);
                unsupported()
            }
        })
        .await
        .map_err(|error| SourceTransactionError::Invalid(error.to_string()))?
    }

    pub(super) fn validate_size(&self) -> SourceTransactionResult<()> {
        let mut records = self.updates.len().saturating_add(self.reads.len());
        let mut guard_bytes = 0usize;
        for guard in &self.guards {
            records = records.saturating_add(1);
            let size = match guard {
                SourceGuard::File { root, read } => root
                    .as_os_str()
                    .len()
                    .saturating_add(read.path.as_str().len()),
                SourceGuard::Directory { root, directory } => {
                    records = records
                        .saturating_add(directory.entries.len())
                        .saturating_add(directory.exclude.len());
                    directory.entries.iter().chain(&directory.exclude).fold(
                        root.as_os_str()
                            .len()
                            .saturating_add(directory.path.as_str().len()),
                        |size, name| size.saturating_add(name.len()).saturating_add(32),
                    )
                }
                SourceGuard::Environment { name, .. } => name.len(),
            };
            guard_bytes = guard_bytes
                .saturating_add(size.saturating_mul(6))
                .saturating_add(512);
        }
        for directory in &self.directories {
            records = records
                .saturating_add(1)
                .saturating_add(directory.entries.len())
                .saturating_add(directory.exclude.len());
        }
        if records > MAX_UPDATES {
            return Err(SourceTransactionError::Invalid(
                "too many source transaction records".into(),
            ));
        }
        let bytes: usize = self
            .updates
            .iter()
            .map(|update| {
                6 * (update.destination.as_str().len()
                    + match &update.change {
                        SourceChange::Output { path, .. } => path.as_str().len(),
                        SourceChange::Delete => 0,
                    })
                    + 512
            })
            .sum::<usize>()
            + self
                .reads
                .iter()
                .map(|read| 6 * read.path.as_str().len() + 256)
                .sum::<usize>()
            + self
                .directories
                .iter()
                .map(|directory| {
                    6 * directory.path.as_str().len()
                        + 256
                        + directory
                            .entries
                            .iter()
                            .chain(&directory.exclude)
                            .map(|name| 6 * name.len() + 32)
                            .sum::<usize>()
                })
                .sum::<usize>();
        if bytes.saturating_add(guard_bytes) > MAX_RECORD_BYTES {
            return Err(SourceTransactionError::Invalid(
                "transaction record is too large".into(),
            ));
        }
        Ok(())
    }

    /// Roll back a pending transaction or finish cleaning an acknowledged commit.
    /// Returns false when no journal exists. Conflicts retain the journal and
    /// backups; the caller must resolve them before retrying. Never forces edits.
    /// Semantic read preconditions are not rechecked during recovery.
    pub fn recover<'a>(
        workspace: &'a Path,
        resources: &'a Arc<ResourcePool>,
    ) -> futures::future::BoxFuture<'a, SourceTransactionResult<bool>> {
        Box::pin(async move {
            let permit = resources
                .acquire_required(ResourceRequest::new(1, MEMORY_BYTES))
                .await
                .map_err(|error| SourceTransactionError::Admission(error.to_string()))?;
            let workspace = workspace.to_owned();
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                #[cfg(any(target_os = "linux", target_vendor = "apple"))]
                {
                    journal::recover_workspace(&workspace)
                }
                #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
                {
                    let _ = workspace;
                    unsupported()
                }
            })
            .await
            .map_err(|error| SourceTransactionError::Invalid(error.to_string()))?
        })
    }
}

#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn unsupported<T>() -> SourceTransactionResult<T> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "source transactions require descriptor-relative filesystem operations",
    )
    .into())
}

#[cfg(all(test, any(target_os = "linux", target_vendor = "apple")))]
mod tests;
