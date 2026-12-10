//! The per-action manifest an executor writes for the guard.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What the guard checks and applies around one command.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub protocol: u32,
    /// Every root the action may use, across instances, components and
    /// dependencies.
    pub roots: Vec<Root>,
    /// Environment the guard sets after expanding placeholders. `None`
    /// removes the variable. It overrides the environment the guard got.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub action_env: BTreeMap<String, Option<String>>,
    /// Give the command a fresh scratch `TMPDIR`, removed afterwards.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scratch_tmpdir: bool,
    /// Give the command a fresh scratch `HOME`, removed afterwards.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scratch_home: bool,
    /// Files and directories the command produces. The guard deletes them
    /// when the toolchain changed during the run or a root path leaked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<PathBuf>,
    /// Fail when an output contains a host spelling of a root the command
    /// used, so the result can be shared between hosts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relocatable: bool,
    /// Outputs, among `outputs`, whose root spellings are rewritten to
    /// placeholders instead of failing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub normalize: Vec<PathBuf>,
    /// Where the guard writes a [`Measurement`] for each installation whose
    /// contents it hashed, so the caller can pass them back as `verified`
    /// hints next time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurements: Option<PathBuf>,
}

/// One root of a toolchain instance and how to find and check it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Root {
    pub instance: String,
    pub root: String,
    /// Environment variable that names the root, checked first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// Find this root at a fixed path inside another root of the same
    /// instance instead of through `env` and `candidates`, so both always
    /// come from one installation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Within>,
    /// Absolute globs of candidate locations, checked in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<String>,
    /// Root-relative evidence entries.
    pub entries: Vec<Entry>,
    /// The expected digest in [`crate::EVIDENCE_FORMAT`]. Measuring leaves
    /// it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// Installations already known to hold `digest`, each with the metadata
    /// fingerprint it had then. A candidate whose fingerprint still matches
    /// is accepted without hashing its contents. The caller vouches for
    /// these, so only a supervising process may set them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified: Vec<Verified>,
    /// Root-relative files whose text `measure` returns with each candidate,
    /// such as a version file. Each must lie inside the evidence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<String>,
}

/// The root that contains another root, and the root-relative path to it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Within {
    pub root: String,
    pub path: String,
}

/// An installation whose contents were hashed while its metadata had the
/// fingerprint `stat`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Verified {
    pub real: PathBuf,
    pub stat: String,
}

/// One installation `digest` hashes: its real path and the evidence
/// entries to hash there.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DigestRequest {
    pub real: PathBuf,
    pub entries: Vec<Entry>,
}

/// What the guard measured at one installation: the content digest of the
/// evidence entries and the stable metadata fingerprint around it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Measurement {
    pub real: PathBuf,
    pub entries: Vec<Entry>,
    pub stat: String,
    pub digest: String,
}

/// A root-relative file, glob or tree whose contents identify the
/// installation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub kind: EntryKind,
    pub path: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Glob,
    Tree,
}

impl EntryKind {
    pub(crate) fn tag(self) -> &'static [u8] {
        match self {
            Self::File => b"file",
            Self::Glob => b"glob",
            Self::Tree => b"tree",
        }
    }
}
