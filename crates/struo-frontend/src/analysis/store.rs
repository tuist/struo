use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{anyhow, Context, Result};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

pub(super) const HOST_COMMAND_OUTPUT_LIMIT: u64 = 16 * 1024 * 1024;

/// A portable filesystem operation declared by a target kind impl.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeclaredActionOperation {
    ExpandActions {
        implementation: String,
        args: serde_json::Value,
        build_dir: String,
        #[serde(
            default,
            skip_serializing_if = "BTreeMap::is_empty",
            deserialize_with = "deserialize_artifact_limits"
        )]
        read_artifacts: BTreeMap<String, u32>,
    },
    WriteFile {
        path: String,
        bytes: Vec<u8>,
    },
    CopyPath {
        sources: Vec<String>,
        destination: String,
        mode: DeclaredCopyPathMode,
    },
    LinkPath {
        source: String,
        destination: String,
    },
    MaterializeHostFile {
        source: String,
        source_sha256: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_mode: Option<u32>,
        destination: String,
    },
    MaterializeHostTree {
        source: String,
        source_sha256: String,
        destination: String,
    },
    PreparePath {
        path: String,
        mode: DeclaredPreparePathMode,
    },
    WriteTreeDigest {
        root: String,
        output: String,
        include_suffixes: Vec<String>,
    },
    MergeTestCoverage {
        target: String,
        inventory: String,
        results: Vec<String>,
        output: String,
        partial: bool,
    },
    WriteArchive {
        entries: Vec<DeclaredArchiveEntry>,
        output: String,
        sha256_output: Option<String>,
        uncompressed_sha256_output: Option<String>,
        format: DeclaredArchiveFormat,
    },
    DownloadFile {
        url: String,
        sha256: String,
        destination: String,
        authorization_env: Option<String>,
    },
    ExtractArchive {
        source: String,
        destination: String,
        format: struo_foundation::ExtractFormat,
        #[serde(default)]
        strip_components: u32,
    },
    GitAcquire {
        url: String,
        revision: String,
        destination: String,
        submodules: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        omit_absolute_links: bool,
        #[serde(default)]
        cache_only: bool,
    },
    FetchResponse {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git_revision: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        git_object_prefix: bool,
        destination: String,
        trust_identity: String,
        refresh_identity: String,
        max_bytes: u64,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        request_headers: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        response_headers: Vec<String>,
        #[serde(default)]
        allow_not_found: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture_errors: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        follow_redirects: bool,
        integrity: Option<struo_foundation::Integrity>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        record_sha256: bool,
        authorization_env: Option<String>,
        #[serde(default)]
        cache_only: bool,
    },
    /// A content-pinned fetch. `urls`, `request_headers` and
    /// `authorization_env` choose where the bytes come from, not what they
    /// are, so they stay out of the action's cache key.
    Download {
        urls: Vec<String>,
        integrity: struo_foundation::Integrity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extract: Option<struo_foundation::ExtractFormat>,
        #[serde(default)]
        strip_components: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        executables: Vec<String>,
        destination: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        request_headers: BTreeMap<String, String>,
        authorization_env: Option<String>,
    },
    ExtractZip {
        source: String,
        destination: String,
    },
}

fn deserialize_artifact_limits<'de, D>(
    deserializer: D,
) -> std::result::Result<BTreeMap<String, u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let limits = BTreeMap::deserialize(deserializer)?;
    validate_artifact_limits(&limits).map_err(serde::de::Error::custom)?;
    Ok(limits)
}

pub(super) fn validate_artifact_limits(limits: &BTreeMap<String, u32>) -> Result<()> {
    anyhow::ensure!(
        limits.len() <= 64,
        "read_artifacts accepts at most 64 paths"
    );
    anyhow::ensure!(
        limits.values().all(|limit| *limit > 0),
        "read_artifacts limits must be positive integers"
    );
    anyhow::ensure!(
        limits.values().map(|&limit| u64::from(limit)).sum::<u64>() <= 8 * 1024 * 1024,
        "read_artifacts total limit exceeds 8 MiB"
    );
    for path in limits.keys() {
        let normalized = struo_foundation::WorkspacePath::try_from(path.as_str())?;
        anyhow::ensure!(
            !path.is_empty() && normalized.as_str() == path,
            "read_artifacts requires canonical workspace path `{path}`"
        );
    }
    Ok(())
}

impl DeclaredActionOperation {
    /// Whether the operation is Struo's own file plumbing (writing a
    /// generated file; copying, linking, or preparing a path; bringing a host
    /// file or tree in; digesting a tree) rather than work the build
    /// declares. Run insights leave these out, so they don't count as
    /// actions or cache hits.
    #[must_use]
    pub fn is_bookkeeping(&self) -> bool {
        matches!(
            self,
            Self::WriteFile { .. }
                | Self::CopyPath { .. }
                | Self::LinkPath { .. }
                | Self::PreparePath { .. }
                | Self::MaterializeHostFile { .. }
                | Self::MaterializeHostTree { .. }
                | Self::WriteTreeDigest { .. }
        )
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct DeclaredArchiveEntry {
    pub kind: DeclaredArchiveEntryKind,
    pub source: Option<String>,
    pub path: String,
    #[serde(default)]
    pub target: Option<String>,
    pub mode: u32,
    pub directory_mode: u32,
    pub owner_id: u64,
    pub group_id: u64,
    pub mtime: u64,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredArchiveEntryKind {
    File,
    Directory,
    Tree,
    Symlink,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredArchiveFormat {
    Tar,
    TarGz,
    Zip,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredCopyPathMode {
    File,
    ExecutableFile,
    Tree,
    TreeExcept { exclude_names: Vec<String> },
    Files { strip_prefix: String },
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredPreparePathMode {
    Remove,
    Directory,
    Unlink,
}

/// The secrets a command receives.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct ActionSecrets {
    /// Declarations by environment variable.
    pub by_variable: BTreeMap<String, struo_foundation::SecretSpec>,
    pub caching: SecretCaching,
}

impl ActionSecrets {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_variable.is_empty()
    }
}

/// How an action's secrets affect reusing its result.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SecretCaching {
    /// The action always runs. For steps whose effect is the point, such as
    /// publishing.
    #[default]
    Never,
    /// The secret is left out of the cache key and results stay in this
    /// machine's cache, so nobody without the credential can reuse them.
    Local,
    /// The value's fingerprint is part of the cache key, so a result is
    /// reused only with the same credential.
    Identity,
}

/// A single action declared by a target kind impl.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent field of the declaration run_action records"
)]
pub struct DeclaredAction {
    /// Run the command on a machine that other commands of the run share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<struo_foundation::MachineUse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_state: Option<DeclaredLocalState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<struo_presentation::ActionPresentation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<struo_presentation::ActionHistoryKey>,
    #[serde(
        default,
        skip_serializing_if = "struo_foundation::ResourceRequest::is_default"
    )]
    pub resources: struo_foundation::ResourceRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<DeclaredActionOperation>,
    #[serde(default, skip_serializing_if = "super::DeclaredArgs::is_empty")]
    pub argv: super::DeclaredArgs,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arg_files: Vec<DeclaredArgFile>,
    #[serde(default, skip_serializing_if = "super::DeclaredInputs::is_empty")]
    pub inputs: super::DeclaredInputs,
    pub outputs: Vec<String>,
    /// Workspace-relative file the command's stdout is redirected into,
    /// captured as an ordinary output. `None` keeps stream capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout: Option<String>,
    /// Workspace-relative file the command's stderr is redirected into.
    /// Equal to `stdout` merges both streams into one file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clean_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub create_dirs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Secrets the command receives, by environment variable, and how they
    /// affect caching. Holds the declarations, never values; `env` holds a
    /// marker for each.
    #[serde(default, skip_serializing_if = "ActionSecrets::is_empty")]
    pub secrets: ActionSecrets,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    /// Network policy the action declares. `None` keeps the default
    /// (unrestricted). Mirrors `sandbox`: a string parsed at lowering time
    /// so the graph record stays a plain declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(
        default = "default_success_exit_codes",
        skip_serializing_if = "is_default_success_exit_codes"
    )]
    pub success_exit_codes: Vec<i32>,
    #[serde(default = "default_cacheable", skip_serializing_if = "is_true")]
    pub cacheable: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub inherit_parent_env: bool,
    #[serde(
        default = "default_depends_on_prior_actions",
        skip_serializing_if = "is_true"
    )]
    pub depends_on_prior_actions: bool,
    /// The outputs are read only by later actions of the same target. A cache
    /// hit then leaves them in the cache until one of those actions runs and
    /// needs them, instead of restoring them when the target finishes.
    #[serde(default, skip_serializing_if = "is_false")]
    pub intermediate: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub private_artifact_outputs: bool,
    /// Nothing writes into the outputs once the action finishes, so Struo
    /// may hard link identical files among such outputs to one copy.
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only_outputs: bool,
    /// Record every path a read-only-workspace command reads, probes, lists,
    /// or executes, so its result can serve as replay evidence on hosts that
    /// trace such commands completely.
    #[serde(default, skip_serializing_if = "is_false")]
    pub track_reads: bool,
    /// Directory entry names a tracked command declares its answer ignores,
    /// such as build output it never reads. They are left out of every
    /// directory listing its record keeps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub untracked_entries: Vec<String>,
    /// Sources in `inputs` that the command itself changes. A change to one
    /// while the command runs is taken for the command's own, so it does not
    /// keep the result out of the cache.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rewritten_inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolchain_identity: Option<String>,
    /// Toolchain installations the command runs against, which only the
    /// toolchain guard may resolve on the executing host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolchain: Option<DeclaredToolchainUse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_discovery: Option<DeclaredInputDiscovery>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ready_outputs: Vec<DeclaredReadyOutput>,
}

/// The toolchain requirements of one command action.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeclaredToolchainUse {
    pub requirements: Vec<DeclaredToolchainRequirement>,
    /// The outputs must not embed any toolchain root, so the key leaves out
    /// where the toolchain is installed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub relocatable: bool,
    /// Outputs whose root spellings the guard rewrites to placeholders
    /// instead of failing the action.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub normalize_roots: Vec<String>,
}

/// One checked toolchain instance, resolved against its committed facts.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeclaredToolchainRequirement {
    pub instance: String,
    pub platform: String,
    pub components: Vec<String>,
    /// `evidence`, or `values` to also key on checked selector values.
    pub identity: String,
    /// Digest of the evidence, environment and dependencies the guard checks.
    pub execution_identity: String,
    /// Variables the guard sets (`Some`) or removes (`None`), spelled with
    /// toolchain placeholders.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub action_env: BTreeMap<String, Option<String>>,
    /// Every root the action may use, across components and `depends_on`
    /// instances, with how the guard locates it and the evidence digest it
    /// must find there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guard_roots: Vec<struo_foundation::toolchain_guard::Root>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeclaredLocalState {
    pub path: String,
    pub compatibility: String,
    pub estimated_growth_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compatibility_inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timestamp_inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outputs: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub portable: bool,
    /// Exit codes after which the state still works although the run gave no
    /// usable result: the command failed, or for 0, an input changed while it
    /// ran. After any other such run the next one starts from none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intact_exit_codes: Vec<i32>,
    /// Directory that holds the command's outputs, when `args` write them
    /// through `output_link` instead. Struo can then fill the state ahead of
    /// time without touching the outputs, by leading the link elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_link: Option<String>,
    /// Arguments that make the command use the state. Without any, it always
    /// needs the state. With them, the command as declared builds equivalent
    /// outputs that can be shared, and Struo adds these only to compile here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeclaredReadyOutput {
    pub path: String,
    pub stream: String,
    pub event: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered_field: Option<String>,
}

/// Inputs a command reports reading, so the cache can leave the ones it did
/// not read out of its key.
///
/// The command writes `depfile` in Make dependency syntax, as compilers do.
/// When Struo runs the command locally without a sandbox, `candidates` leave
/// the action's cache key, and Struo writes `record`, which it caches as an
/// extra output of the action, with the digest of every
/// workspace file the depfile names, or of every candidate when the command
/// wrote no depfile. A cached result is reused only while those files still
/// have those digests.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct DeclaredInputDiscovery {
    pub depfile: String,
    pub record: String,
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct DeclaredArgFile {
    pub path: String,
    pub format: DeclaredArgFileFormat,
    pub args: super::DeclaredArgs,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum DeclaredArgFileFormat {
    LineDelimited,
}

impl DeclaredAction {
    #[must_use]
    pub fn is_workspace_capture(&self) -> bool {
        self.cacheable && self.sandbox.as_deref() == Some("read-only-workspace")
    }
}

fn default_cacheable() -> bool {
    true
}

fn default_success_exit_codes() -> Vec<i32> {
    vec![0]
}

fn is_default_success_exit_codes(codes: &[i32]) -> bool {
    codes == [0]
}

fn default_depends_on_prior_actions() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_true(value: &bool) -> bool {
    *value
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// One answer a target kind impl received from outside itself.
///
/// Analysis is a function of the target definition, its dependencies'
/// providers, and the answers recorded here. Replaying it therefore means
/// asking each of these questions again and comparing: same questions, same
/// answers, same analysis. Every global that can return something the caller
/// did not already know has a variant, because a channel with no variant is a
/// way for the world to change without the record noticing.
///
/// Answers that could be large are held as content digests rather than
/// content, so a record stays small enough to be worth reading.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Observation {
    Platform {
        arch: String,
        os: String,
    },
    Env {
        name: String,
        value: Option<String>,
    },
    EnvState {
        name: String,
        state: struo_foundation::SourceState,
    },
    EnvironmentDigest {
        sha256: String,
    },
    Which {
        name: String,
        resolved: Option<String>,
    },
    PathExecutable {
        name: String,
        cwd: String,
        resolved: Option<String>,
    },
    Command {
        argv: Vec<String>,
        env: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        files: BTreeMap<String, String>,
        cwd: Option<String>,
        merge_stderr: bool,
        /// False when a non-zero exit status was an acceptable answer.
        #[serde(default = "default_check", skip_serializing_if = "is_true")]
        check: bool,
        output_sha256: String,
        /// Description of the program that answered, so a caller that cannot
        /// afford to ask again has something to compare. Absent in records
        /// written before this was captured, which such a caller must treat as
        /// unanswerable.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        program: Option<String>,
        /// Per-stream output bound the caller asked for. Absent means the
        /// default analysis limit, so records written before this was
        /// captured replay under the default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_output_bytes: Option<u64>,
    },
    /// A host command answered from its declared inputs.
    ///
    /// The inherited environment is an input no declaration can enumerate, so
    /// the record keeps a digest of the one the answer was given under. While
    /// that matches, the answer holds with the inputs recorded beside it. Under
    /// another environment the command is asked again, and the record holds
    /// when it gives the same output.
    CachedCommand {
        /// Command line as the caller wrote it.
        argv: Vec<String>,
        /// Executable the first argument resolved to.
        program: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inputs: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        files: BTreeMap<String, String>,
        cwd: String,
        #[serde(default, skip_serializing_if = "is_false")]
        merge_stderr: bool,
        #[serde(default = "default_check", skip_serializing_if = "is_true")]
        check: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        identity: Option<String>,
        output_sha256: String,
        environment_sha256: String,
    },
    FileDigest {
        path: String,
        sha256: String,
    },
    FileMode {
        path: String,
        mode: u32,
    },
    ExecutableAccess {
        path: String,
        allowed: bool,
    },
    /// The size in bytes of one host file.
    FileSize {
        path: String,
        bytes: i64,
    },
    PathMode {
        path: String,
        mode: u32,
        directory: bool,
    },
    /// Where one host path links to, or empty when it is not a link.
    SymlinkTarget {
        path: String,
        target: String,
    },
    TreeDigest {
        path: String,
        sha256: String,
    },
    FileExists {
        path: String,
        exists: bool,
        #[serde(default)]
        no_follow: bool,
    },
    DirectoryExists {
        path: String,
        exists: bool,
        no_follow: bool,
    },
    /// Whether anything is at the path, of any kind. Distinct from
    /// `FileExists`, which asks whether a regular file is.
    PathExists {
        path: String,
        exists: bool,
    },
    CanonicalPath {
        path: String,
        resolved: String,
    },
    /// Whether one path resolves to somewhere inside another. Both sides are
    /// resolved through their symlinks, so this is a question about the
    /// filesystem and not only about the two strings.
    PathWithin {
        path: String,
        root: String,
        within: bool,
    },
    FileText {
        path: String,
        sha256: String,
    },
    FileContains {
        path: String,
        needle: String,
        found: bool,
    },
    ReadDir {
        path: String,
        names: Vec<String>,
        /// Entry names left out of `names` and of any later listing, for a
        /// command that declared its answer does not depend on them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        excluded: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_entries: Option<usize>,
    },
    Paths {
        expansion: String,
        package: String,
        patterns: Vec<String>,
        excludes: Vec<String>,
        matches: Vec<String>,
    },
}

/// How much a replay is willing to spend to check a recorded host command.
///
/// A version probe is cheap to ask again, and asking leaves no gap between what
/// was recorded and what is true. A package manager's dependency resolution is
/// not: asking again costs the entire saving. For those, the caller settles for
/// the program being the same program, and takes on the assumption that the
/// command's answer follows from the inputs it declared and the host state
/// recorded beside it.
impl Observation {
    /// The host path an answer about one file, directory, or link describes.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::FileDigest { path, .. }
            | Self::FileMode { path, .. }
            | Self::ExecutableAccess { path, .. }
            | Self::FileSize { path, .. }
            | Self::PathMode { path, .. }
            | Self::SymlinkTarget { path, .. }
            | Self::TreeDigest { path, .. }
            | Self::FileExists { path, .. }
            | Self::DirectoryExists { path, .. }
            | Self::PathExists { path, .. }
            | Self::CanonicalPath { path, .. }
            | Self::PathWithin { path, .. }
            | Self::FileText { path, .. }
            | Self::FileContains { path, .. }
            | Self::ReadDir { path, .. } => Some(path),
            Self::Platform { .. }
            | Self::Env { .. }
            | Self::EnvState { .. }
            | Self::EnvironmentDigest { .. }
            | Self::Which { .. }
            | Self::PathExecutable { .. }
            | Self::Command { .. }
            | Self::CachedCommand { .. }
            | Self::Paths { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandPolicy {
    /// Run the command again and compare its output.
    Rerun,
    /// Compare the program that would answer, and trust the declared inputs for
    /// the rest.
    TrustDeclaredInputs,
}

const OBSERVATION_INDEX_THRESHOLD: usize = 16;

/// Everything one analysis learned from outside itself, in the order it asked.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct AnalysisObservations {
    entries: Vec<Observation>,
    /// Set when analysis read something this ledger cannot describe. Such an
    /// analysis is never stored, because there would be no way to find out
    /// later whether the answer still holds.
    #[serde(default, skip_serializing_if = "is_false")]
    incomplete: bool,
    /// Lazy membership index for large ledgers so repeated recordings stay O(1)
    /// without paying hash-set overhead on small or read-only ledgers.
    #[serde(skip)]
    index: Option<FxHashSet<Observation>>,
}

impl Clone for AnalysisObservations {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            incomplete: self.incomplete,
            index: None,
        }
    }
}

impl PartialEq for AnalysisObservations {
    fn eq(&self, other: &Self) -> bool {
        self.incomplete == other.incomplete && self.entries == other.entries
    }
}

impl Eq for AnalysisObservations {}

impl AnalysisObservations {
    #[must_use]
    pub fn is_complete(&self) -> bool {
        !self.incomplete
    }

    #[must_use]
    pub fn entries(&self) -> &[Observation] {
        &self.entries
    }

    /// This ledger with only the answers `keep` accepts, in the same order.
    #[must_use]
    pub fn retaining(&self, keep: impl Fn(&Observation) -> bool) -> Self {
        Self {
            entries: self
                .entries
                .iter()
                .filter(|entry| keep(entry))
                .cloned()
                .collect(),
            incomplete: self.incomplete,
            index: None,
        }
    }

    pub(super) fn record(&mut self, observation: Observation) {
        // A target that asks the same question twice records it once. Order is
        // otherwise preserved, which keeps a record readable next to the impl
        // that produced it.
        if let Some(index) = &mut self.index {
            if !index.insert(observation.clone()) {
                return;
            }
            self.entries.push(observation);
            return;
        }
        if self.entries.len() >= OBSERVATION_INDEX_THRESHOLD {
            let mut index = FxHashSet::with_capacity_and_hasher(
                self.entries.len() + 1,
                rustc_hash::FxBuildHasher,
            );
            for existing in &self.entries {
                index.insert(existing.clone());
            }
            let inserted = index.insert(observation.clone());
            self.index = Some(index);
            if inserted {
                self.entries.push(observation);
            }
            return;
        }
        if self.entries.contains(&observation) {
            return;
        }
        self.entries.push(observation);
    }

    /// Fold another ledger into this one, keeping it free of duplicates and
    /// incomplete if either was.
    pub fn absorb(&mut self, other: Self) {
        self.incomplete |= other.incomplete;
        for entry in other.entries {
            self.record(entry);
        }
    }

    /// Copy of this ledger containing only observations not yet in `seen`,
    /// recording each kept entry in `seen`. Returns `None` when nothing remains
    /// and the ledger is complete.
    #[must_use]
    pub fn filter_unique<S: std::hash::BuildHasher>(
        &self,
        seen: &mut std::collections::HashSet<Observation, S>,
    ) -> Option<Self> {
        let entries: Vec<Observation> = self
            .entries
            .iter()
            .filter(|entry| seen.insert((*entry).clone()))
            .cloned()
            .collect();
        (!entries.is_empty() || self.incomplete).then_some(Self {
            entries,
            incomplete: self.incomplete,
            index: None,
        })
    }

    /// Add one answer directly, for tests that need a ledger without running an
    /// implementation to produce it.
    pub fn push_for_test(&mut self, observation: Observation) {
        self.record(observation);
    }

    /// Mark this ledger as one that cannot be checked, for tests covering what
    /// happens to such an analysis.
    pub fn mark_incomplete_for_test(&mut self) {
        self.incomplete = true;
    }
}

/// Which commands may keep state between runs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalStateUse {
    #[default]
    Never,
    /// Those that also build without it.
    Optional,
    Always,
}

impl LocalStateUse {
    #[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
    pub(super) fn is_never(&self) -> bool {
        *self == Self::Never
    }
}

impl From<Option<crate::LocalExecutionStateConfig>> for LocalStateUse {
    fn from(config: Option<crate::LocalExecutionStateConfig>) -> Self {
        match config {
            None => Self::Never,
            Some(config) if config.automatic => Self::Optional,
            Some(_) => Self::Always,
        }
    }
}

/// Per-target collection of declared outputs, actions, and the host
/// context the target kind impl needs (workspace root + package for globbing,
/// build dir for output declaration).
#[derive(Debug, Default)]
pub struct AnalysisStore {
    pub workspace_root: PathBuf,
    pub package: String,
    pub build_dir: String,
    pub resolving_graph: bool,
    pub execution: Option<struo_foundation::RemoteExecution>,
    pub event: Option<serde_json::Value>,
    pub local_execution_state: LocalStateUse,
    pub declared_outputs: Vec<String>,
    pub actions: Vec<DeclaredAction>,
    /// Files that `srcs` dependencies provide. `glob()` returns them as
    /// written, since they may not exist until those dependencies build.
    pub generated_sources: std::collections::BTreeSet<String>,
    /// This target's own observations. The host cache below is shared with
    /// every sibling target so one expensive lookup serves all of them; the
    /// ledger is not, because "what did this target read" has to be answerable
    /// per target or a replay would revalidate the whole workspace.
    pub observations: AnalysisObservations,
    pub(super) host_cache: HostCache,
    pub(super) graph_expansion: bool,
    /// Arguments `defer_graph` converted during a graph expansion, keyed by
    /// request key, so the callback's return does not re-compress them when
    /// unchanged.
    pub(super) captured_arguments:
        std::collections::HashMap<String, Vec<crate::deferred_graph::DeferredArgs>>,
}

impl AnalysisStore {
    #[must_use]
    pub fn new(workspace_root: PathBuf, package: String, build_dir: String) -> Self {
        Self::with_host_cache(workspace_root, package, build_dir, HostCache::default())
    }

    #[must_use]
    pub(super) fn with_host_cache(
        workspace_root: PathBuf,
        package: String,
        build_dir: String,
        host_cache: HostCache,
    ) -> Self {
        Self {
            workspace_root,
            package,
            build_dir,
            resolving_graph: false,
            execution: None,
            event: None,
            local_execution_state: LocalStateUse::Never,
            declared_outputs: Vec::new(),
            actions: Vec::new(),
            generated_sources: std::collections::BTreeSet::new(),
            observations: AnalysisObservations::default(),
            host_cache,
            graph_expansion: false,
            captured_arguments: std::collections::HashMap::new(),
        }
    }
}

/// Record one answer against the target currently being analysed.
pub(super) fn observe(observation: Observation) {
    with_store_mut(|store| {
        if let Some(store) = store {
            let policy = if store.resolving_graph {
                CommandPolicy::TrustDeclaredInputs
            } else {
                CommandPolicy::Rerun
            };
            store
                .host_cache
                .record_receipt_observation(&observation, policy);
            store.observations.record(observation);
        }
    });
}

/// Mark the analysis in progress as one that cannot be replayed, for a global
/// whose answer cannot be settled from its declared inputs, such as a temporary
/// discovery failure.
pub(super) fn observe_unrecordable() {
    with_store_mut(|store| {
        if let Some(store) = store {
            store.host_cache.mark_receipt_incomplete();
            store.observations.incomplete = true;
        }
    });
}

/// Key for cached command results.
///
/// Environment values and the working directory are included so commands with
/// different host discovery contexts get distinct cache slots.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CommandKey {
    argv: Vec<String>,
    env: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    cwd: Option<PathBuf>,
    merge_stderr: bool,
    check: bool,
    max_output_bytes: u64,
}

fn default_check() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct CachedToolCommand {
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: Option<PathBuf>,
    pub merge_stderr: bool,
    pub output: String,
}

/// Key for a cached glob expansion.
///
/// The package anchors the patterns, and the exclude set changes which
/// subtrees the walk prunes, so both belong in the key alongside the
/// patterns themselves.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct GlobKey {
    /// Which global produced this expansion. Two globals can read the same
    /// tree with different rules, so their answers must not be interchangeable.
    kind: &'static str,
    /// One engine can analyse targets from more than one workspace, where the
    /// same package name and patterns describe different files.
    workspace_root: PathBuf,
    package: String,
    patterns: Vec<String>,
    excludes: Vec<String>,
}

type HostEnvLookup = dyn Fn(&str) -> Result<Option<std::ffi::OsString>> + Send + Sync;

/// A lookup that is computed at most once for its key, however many callers ask
/// at once.
///
/// A plain map of answers is not enough when the callers run in parallel: they
/// all miss together, all compute, and all store the same answer. For a
/// `PATH` lookup that is waste; for spawning a discovery process or hashing a
/// compiler it is the difference between one and one-per-thread. The outer lock
/// only guards handing out the slot, so callers with different keys never wait
/// on each other, and callers with the same key wait for the first one's answer
/// instead of repeating its work.
struct SingleFlight<K, V> {
    slots: Mutex<BTreeMap<K, Arc<Mutex<Option<V>>>>>,
}

impl<K: Ord + Clone, V: Clone> SingleFlight<K, V> {
    fn new() -> Self {
        Self {
            slots: Mutex::new(BTreeMap::new()),
        }
    }

    fn get_or_compute<F>(&self, key: K, compute: F) -> Result<V>
    where
        F: FnOnce() -> Result<V>,
    {
        let slot = {
            let mut slots = self
                .slots
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            Arc::clone(
                slots
                    .entry(key)
                    .or_insert_with(|| Arc::new(Mutex::new(None))),
            )
        };
        let mut answer = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(value) = answer.as_ref() {
            return Ok(value.clone());
        }
        // A failure is deliberately not remembered: it may be a transient
        // condition, and the next caller should find out for itself.
        let value = compute()?;
        *answer = Some(value.clone());
        Ok(value)
    }

    /// Selected answers given so far, for callers that persist what was learned.
    fn answers(&self, include: impl Fn(&K) -> bool) -> Vec<(K, V)> {
        self.slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(key, _)| include(key))
            .filter_map(|(key, slot)| {
                let answer = slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                answer.as_ref().map(|value| (key.clone(), value.clone()))
            })
            .collect()
    }

    fn insert(&self, key: K, value: V) {
        self.slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, Arc::new(Mutex::new(Some(value))));
    }
}

/// What a host tool did when it refused to run.
///
/// A resolver's toolchain probe reaches the host through Starlark, and a
/// Starlark error flattens to a traceback string on the way back out. Keeping
/// the parts here lets the analysis boundary say which executable failed and
/// why, instead of leaving the reason buried at the bottom of a traceback.
#[derive(Debug, Clone)]
pub(super) struct HostToolFailure {
    /// Executable that ran, as resolved (usually an absolute path).
    pub(super) program: String,
    /// How the process ended, rendered.
    pub(super) status: String,
    /// What it wrote to stderr, trimmed.
    pub(super) stderr: String,
}

impl HostToolFailure {
    /// The name a person would call this tool: the file name of the
    /// executable that actually ran.
    pub(super) fn name(&self) -> &str {
        Path::new(&self.program)
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or(&self.program)
    }
}

/// What a build learned about files and from commands that can read them.
struct DiskAnswers {
    commands: Arc<SingleFlight<CommandKey, String>>,
    /// Cached commands already asked again under this invocation's
    /// environment, by the digest of their record.
    cached_command_checks: SingleFlight<String, bool>,
    globs: SingleFlight<GlobKey, Arc<Vec<String>>>,
    host_file_digests: SingleFlight<PathBuf, String>,
    file_digest_cache: LazyLock<struo_host_tree::TreeDigestCache>,
    host_tree_digests: SingleFlight<PathBuf, String>,
}

impl DiskAnswers {
    fn new(commands: Arc<SingleFlight<CommandKey, String>>) -> Self {
        Self {
            commands,
            cached_command_checks: SingleFlight::new(),
            globs: SingleFlight::new(),
            host_file_digests: SingleFlight::new(),
            file_digest_cache: LazyLock::new(|| {
                struo_host_tree::TreeDigestCache::open(
                    struo_foundation::Xdg::from_env()
                        .cache_home
                        .join("struo/host-file-digests"),
                )
            }),
            host_tree_digests: SingleFlight::new(),
        }
    }
}

pub(super) struct HostCache {
    pub(super) source_files: Arc<super::presentation::SourceFileCache>,
    pub(super) resources: Arc<struo_foundation::ResourcePool>,
    which: Arc<SingleFlight<String, Option<String>>>,
    /// The most recent command that exited non-zero. Read only on the error
    /// path, to describe a failure the traceback would otherwise obscure.
    last_tool_failure: Arc<Mutex<Option<HostToolFailure>>>,
    /// Shared by every clone, so that all of them see it replaced.
    disk: Arc<Mutex<Arc<DiskAnswers>>>,
    environment: Arc<Mutex<BTreeMap<String, Option<String>>>>,
    // Filesystem probes distinguish spellings that `Path` equality folds, such as `file/.` and `file`.
    paths: Arc<Mutex<BTreeSet<OsString>>>,
    pub(super) receipt_observations: Arc<Mutex<ReceiptHostObservations>>,
    host_env: Arc<HostEnvLookup>,
    tool_paths: Arc<BTreeMap<String, String>>,
    /// Transitive sets the session's targets exported, so a dependent
    /// receives the node its dependency built rather than a copy.
    pub(super) transitive_sets: super::transitive_set::TransitiveSets,
}

impl std::fmt::Debug for HostCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostCache").finish_non_exhaustive()
    }
}

impl Clone for HostCache {
    fn clone(&self) -> Self {
        Self {
            source_files: Arc::clone(&self.source_files),
            resources: Arc::clone(&self.resources),
            which: Arc::clone(&self.which),
            last_tool_failure: Arc::clone(&self.last_tool_failure),
            disk: Arc::clone(&self.disk),
            environment: Arc::clone(&self.environment),
            paths: Arc::clone(&self.paths),
            receipt_observations: Arc::clone(&self.receipt_observations),
            host_env: Arc::clone(&self.host_env),
            tool_paths: Arc::clone(&self.tool_paths),
            transitive_sets: self.transitive_sets.clone(),
        }
    }
}

impl Default for HostCache {
    fn default() -> Self {
        Self::with_env_lookup(|name| Ok(std::env::var_os(name)))
    }
}

impl HostCache {
    pub(super) fn with_env_lookup(
        host_env: impl Fn(&str) -> Result<Option<std::ffi::OsString>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            source_files: Arc::new(super::presentation::SourceFileCache::default()),
            resources: super::resources::analysis_resource_pool(),
            which: Arc::new(SingleFlight::new()),
            last_tool_failure: Arc::new(Mutex::new(None)),
            disk: Arc::new(Mutex::new(Arc::new(DiskAnswers::new(Arc::new(
                SingleFlight::new(),
            ))))),
            environment: Arc::new(Mutex::new(BTreeMap::new())),
            paths: Arc::new(Mutex::new(BTreeSet::new())),
            receipt_observations: Arc::default(),
            host_env: Arc::new(host_env),
            tool_paths: Arc::new(BTreeMap::new()),
            transitive_sets: super::transitive_set::TransitiveSets::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn with_tool_paths(tool_paths: BTreeMap<String, String>) -> Self {
        Self::with_tool_cache(tool_paths, Vec::new())
    }

    pub(super) fn with_tool_cache(
        tool_paths: BTreeMap<String, String>,
        commands: Vec<CachedToolCommand>,
    ) -> Self {
        let cache = Self {
            tool_paths: Arc::new(tool_paths),
            ..Self::default()
        };
        for command in commands {
            cache.disk().commands.insert(
                CommandKey {
                    argv: command.argv,
                    env: command.env,
                    files: BTreeMap::new(),
                    cwd: command.cwd,
                    merge_stderr: command.merge_stderr,
                    check: true,
                    max_output_bytes: HOST_COMMAND_OUTPUT_LIMIT,
                },
                command.output,
            );
        }
        cache
    }

    #[cfg(test)]
    pub(super) fn with_env(vars: BTreeMap<String, String>) -> Self {
        let vars = Arc::new(vars);
        Self::with_env_lookup(move |name| Ok(vars.get(name).map(std::ffi::OsString::from)))
    }

    pub(super) fn raw_env(&self, name: &str) -> Result<Option<std::ffi::OsString>> {
        (self.host_env)(name)
    }

    fn disk(&self) -> Arc<DiskAnswers> {
        Arc::clone(
            &self
                .disk
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// The same cache, which keeps the answers it has now when
    /// [`Self::forget_disk`] replaces them for everyone else.
    pub(super) fn pinned(&self) -> Self {
        Self {
            disk: Arc::new(Mutex::new(self.disk())),
            ..self.clone()
        }
    }

    /// Ask the disk again. An analysis that is still running keeps the answers
    /// it was pinned to, so it can't add what it read before this call.
    pub(super) fn forget_disk(&self) {
        *self
            .disk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Arc::new(DiskAnswers::new(Arc::new(SingleFlight::new())));
        super::globals::forget_host_tree_digests();
    }

    pub(super) fn for_resolution(&self) -> Self {
        let mut cache = Self {
            resources: Arc::clone(&self.resources),
            disk: Arc::new(Mutex::new(Arc::new(DiskAnswers::new(Arc::clone(
                &self.disk().commands,
            ))))),
            host_env: Arc::clone(&self.host_env),
            tool_paths: Arc::clone(&self.tool_paths),
            ..Self::default()
        };
        cache.retain_host_observations(self);
        cache
    }

    pub(super) fn env(&self, name: &str) -> Result<Option<String>> {
        let value = self
            .raw_env(name)?
            .map(|value| {
                value
                    .into_string()
                    .map_err(|_| anyhow!("host environment variable `{name}` is not UTF-8"))
            })
            .transpose()?;
        self.environment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(name.to_string(), value.clone());
        Ok(value)
    }

    pub(super) fn observed_environment(&self) -> BTreeMap<String, Option<String>> {
        self.environment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(super) fn retain_host_observations(&mut self, previous: &Self) {
        self.environment = Arc::clone(&previous.environment);
        self.paths = Arc::clone(&previous.paths);
        self.receipt_observations = Arc::clone(&previous.receipt_observations);
    }

    pub(super) fn retain_command_results(&self, previous: &Self) {
        let answers = previous.disk().commands.answers(|key| {
            key.argv.first().is_none_or(|program| {
                self.tool_paths.get(program).unwrap_or(program)
                    == previous.tool_paths.get(program).unwrap_or(program)
            })
        });
        let disk = self.disk();
        let mut slots = disk
            .commands
            .slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (key, output) in answers {
            // Explicit seeds are authoritative over answers from resolver loading.
            slots
                .entry(key)
                .or_insert_with(|| Arc::new(Mutex::new(Some(output))));
        }
    }

    pub(super) fn require_full_environment(&self) {
        self.receipt_observations
            .lock()
            .expect("receipt observations lock")
            .full_environment = true;
    }

    pub(super) fn mark_receipt_incomplete(&self) {
        self.receipt_observations
            .lock()
            .expect("receipt observations lock")
            .answers
            .incomplete = true;
    }

    /// Keep what a build receipt needs to trust `observation` without
    /// analysing again. `policy` is how a replay of the analysis that made
    /// the observation checks its commands, which the receipt must not
    /// undercut.
    pub(super) fn record_receipt_observation(
        &self,
        observation: &Observation,
        policy: CommandPolicy,
    ) {
        match observation {
            Observation::Command { .. } => {
                let mut evidence = self
                    .receipt_observations
                    .lock()
                    .expect("receipt observations lock");
                evidence.opaque_command = true;
                match policy {
                    // Cheap to ask again, so the receipt asks when the
                    // inherited environment differs.
                    CommandPolicy::Rerun => evidence.answers.record(observation.clone()),
                    CommandPolicy::TrustDeclaredInputs => evidence.full_environment = true,
                }
            }
            Observation::EnvironmentDigest { .. } => {
                self.require_full_environment();
            }
            Observation::Env { name, value } => {
                self.environment
                    .lock()
                    .expect("observed environment lock")
                    .insert(name.clone(), value.clone());
            }
            Observation::Which { name, .. } if self.tool_paths.contains_key(name) => {}
            Observation::ReadDir { .. }
            | Observation::Which { .. }
            | Observation::PathExecutable { .. }
            | Observation::EnvState { .. }
            | Observation::CachedCommand { .. } => {
                self.receipt_observations
                    .lock()
                    .expect("receipt observations lock")
                    .answers
                    .record(observation.clone());
            }
            _ => {}
        }
    }

    pub(super) fn observe_path(&self, path: &Path) {
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
        };
        self.paths
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(path.into_os_string());
    }

    /// Expand a glob through a per-run memo.
    ///
    /// Every target in a package globs the same source patterns, often
    /// several times across its compile, build-script, and data inputs, and
    /// one expansion walks the whole package tree. Repeating that walk is
    /// pure cost: a target's outputs land under its build directory inside
    /// `.struo`, which the walk prunes, so nothing a build produces can enter
    /// a glob's answer partway through the run. Sibling targets are analysed
    /// concurrently, so an expansion that did observe a tree moving under it
    /// was already timing-dependent; memoising makes it settle on one answer
    /// instead. A tree that genuinely changes mid-build is caught where it
    /// should be, by the input digests and the action verification.
    pub(super) fn globs<F>(
        &self,
        kind: &'static str,
        workspace_root: &Path,
        package: &str,
        patterns: &[String],
        excludes: &[String],
        expand: F,
    ) -> Result<Arc<Vec<String>>>
    where
        F: FnOnce() -> Result<Vec<String>>,
    {
        let key = GlobKey {
            kind,
            workspace_root: workspace_root.to_path_buf(),
            package: package.to_string(),
            patterns: patterns.to_vec(),
            excludes: excludes.to_vec(),
        };
        // Sibling targets globbing different packages do not wait on each
        // other; siblings globbing the same one wait for a single walk.
        self.disk()
            .globs
            .get_or_compute(key, || Ok(Arc::new(expand()?)))
    }

    /// Hash a host file through a per-run memo.
    ///
    /// A toolchain binary named by several targets is the same file for all of
    /// them, and hashing something the size of a compiler once per target
    /// dominates graph loading.
    pub(super) fn host_file_digest<F>(&self, path: &Path, hash: F) -> Result<String>
    where
        F: FnOnce() -> Result<String>,
    {
        self.observe_path(path);
        let disk = self.disk();
        disk.host_file_digests
            .get_or_compute(path.to_path_buf(), || {
                Ok(disk
                    .file_digest_cache
                    .digest("host-file-sha256", path, || {
                        hash().map_err(std::io::Error::other)
                    })?)
            })
    }

    pub(super) fn host_tree_digest<F>(&self, path: &Path, hash: F) -> Result<String>
    where
        F: FnOnce() -> Result<String>,
    {
        self.observe_path(path);
        self.disk()
            .host_tree_digests
            .get_or_compute(path.to_path_buf(), hash)
    }

    pub(super) fn observed_paths(&self) -> BTreeSet<OsString> {
        self.paths
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Resolve `name` on `PATH`, caching the result.
    ///
    /// The lock is released before the filesystem walk so concurrent
    /// `host_which` calls for different binaries don't serialise on
    /// each other.
    pub(super) fn which(&self, name: &str) -> Result<Option<String>> {
        if let Some(path) = self.tool_paths.get(name) {
            self.observe_path(Path::new(path));
            return Ok(Some(path.clone()));
        }
        let resolved = self.which.get_or_compute(name.to_string(), || {
            Ok(which_on_path(name, None).map(|path| path.display().to_string()))
        })?;
        // Recorded on every call, not only the first: the resolved path is part
        // of what each target observed, and a memoised answer must still leave
        // that trace.
        if let Some(path) = &resolved {
            self.observe_path(Path::new(path));
        }
        Ok(resolved)
    }

    /// Remember the most recent non-zero exit so the analysis boundary can
    /// describe it. Only the last one is kept: a resolver stops at its first
    /// failure, so that is the one being reported.
    fn record_tool_failure(&self, failure: HostToolFailure) {
        *self
            .last_tool_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(failure);
    }

    /// The most recent host tool failure, if one has been recorded.
    pub(super) fn last_tool_failure(&self) -> Option<HostToolFailure> {
        self.last_tool_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Run `argv` (optionally with extra env vars) and cache its
    /// stdout.
    ///
    /// The lock is released before `Command::output` so other analyses
    /// running on sibling targets aren't blocked by a slow external
    /// process spawn (toolchain discovery, version probes, etc).
    #[cfg(test)]
    pub(super) fn command(
        &self,
        argv: &[String],
        env: &BTreeMap<String, String>,
        cwd: Option<&Path>,
        merge_stderr: bool,
    ) -> Result<String> {
        self.command_checked(
            argv,
            env,
            cwd,
            merge_stderr,
            true,
            HOST_COMMAND_OUTPUT_LIMIT,
        )
    }

    /// Like [`Self::command`], but with `check` false a non-zero exit status
    /// still returns the captured output. Callers that tolerate failure use
    /// it for idempotent setup whose success they verify with a later probe.
    ///
    /// `max_output_bytes` bounds the captured output. The default keeps
    /// discovery commands small; a command whose answer is inherently large
    /// (a build-system action graph, for example) raises it deliberately. The
    /// bound applies to each stream while capturing and to the merged result.
    #[cfg(test)]
    pub(super) fn command_checked(
        &self,
        argv: &[String],
        env: &BTreeMap<String, String>,
        cwd: Option<&Path>,
        merge_stderr: bool,
        check: bool,
        max_output_bytes: u64,
    ) -> Result<String> {
        self.command_with_files(
            argv,
            env,
            cwd,
            merge_stderr,
            check,
            max_output_bytes,
            &BTreeMap::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn command_with_files(
        &self,
        argv: &[String],
        env: &BTreeMap<String, String>,
        cwd: Option<&Path>,
        merge_stderr: bool,
        check: bool,
        max_output_bytes: u64,
        files: &BTreeMap<String, String>,
    ) -> Result<String> {
        super::globals::command_files::validate(files)?;
        let key = CommandKey {
            argv: argv.to_vec(),
            env: env.clone(),
            files: files.clone(),
            cwd: cwd.map(Path::to_path_buf),
            merge_stderr,
            check,
            max_output_bytes,
        };
        let output = self.disk().commands.get_or_compute(key, || {
            if files.is_empty() {
                self.run_command(argv, env, cwd, merge_stderr, check, max_output_bytes)
            } else {
                super::globals::command_files::with_files(files, argv, env, |argv, env| {
                    self.run_command(argv, env, cwd, merge_stderr, check, max_output_bytes)
                })
            }
            .map(|(output, _)| output)
        })?;
        // Merging can exceed the bound even when each stream fits separately.
        if output.len() as u64 > max_output_bytes {
            return Err(output_limit_error(max_output_bytes));
        }
        Ok(output)
    }

    /// Whether a recorded command was neither run nor started by this invocation.
    pub(super) fn is_unasked_command(&self, observation: &Observation) -> bool {
        let Observation::Command {
            argv,
            env,
            files,
            cwd,
            merge_stderr,
            check,
            max_output_bytes,
            ..
        } = observation
        else {
            return false;
        };
        let key = CommandKey {
            argv: argv.clone(),
            env: env.clone(),
            files: files.clone(),
            cwd: cwd.as_deref().map(PathBuf::from),
            merge_stderr: *merge_stderr,
            check: *check,
            max_output_bytes: max_output_bytes.unwrap_or(HOST_COMMAND_OUTPUT_LIMIT),
        };
        !self
            .disk()
            .commands
            .slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(&key)
    }

    /// Ask a recorded cached command again at most once for the invocation,
    /// however many targets recorded it.
    pub(super) fn cached_command_holds(
        &self,
        record: String,
        check: impl FnOnce() -> bool,
    ) -> bool {
        self.disk()
            .cached_command_checks
            .get_or_compute(record, || Ok(check()))
            .unwrap_or(false)
    }

    /// Spawn one host command and return its captured output.
    pub(super) fn run_command(
        &self,
        argv: &[String],
        env: &BTreeMap<String, String>,
        cwd: Option<&Path>,
        merge_stderr: bool,
        check: bool,
        max_output_bytes: u64,
    ) -> Result<(String, bool)> {
        let mut iter = argv.iter();
        let program = iter
            .next()
            .ok_or_else(|| anyhow!("host_command requires a non-empty argv"))?;
        let command_args: Vec<&String> = iter.collect();
        let resolved_program = self.tool_paths.get(program).unwrap_or(program).clone();
        if Path::new(&resolved_program).components().count() > 1 {
            self.observe_path(Path::new(&resolved_program));
        }
        let mut command = Command::new(&resolved_program);
        command.args(&command_args);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        for (key, value) in env {
            command.env(key, value);
        }
        let started = std::time::Instant::now();
        let (status, stdout, stderr) = capture_host_command_output(&mut command, max_output_bytes)
            .map_err(|error| anyhow!("running `{program}`: {error:#}"))?;
        tracing::trace!(
            elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
            success = status.success(),
            "analysis host command"
        );
        if check && !status.success() {
            let rendered_args = command_args
                .iter()
                .map(|arg| arg.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let stderr = String::from_utf8_lossy(&stderr).trim().to_string();
            self.record_tool_failure(HostToolFailure {
                program: resolved_program.clone(),
                status: status.to_string(),
                stderr: stderr.clone(),
            });
            return Err(anyhow!(
                "`{program} {rendered_args}` exited with {status}: {stderr}"
            ));
        }
        // Some tools (kotlinc, older javac) print their version banner to
        // stderr. `merge_stderr` folds it in so version probes need no
        // host shell `2>&1`.
        let mut combined =
            String::from_utf8(stdout).map_err(|error| anyhow!("non-utf8 stdout: {error}"))?;
        if merge_stderr {
            let stderr =
                String::from_utf8(stderr).map_err(|error| anyhow!("non-utf8 stderr: {error}"))?;
            combined.push_str(&stderr);
        }
        Ok((combined, status.success()))
    }

    /// A cheap description of the program a command name resolves to.
    ///
    /// Enough to tell one build of a compiler from another without reading it:
    /// size with the inode change time, which the operating system stamps on
    /// every write and no process can set.
    pub(super) fn program_identity(&self, program: &str) -> Option<String> {
        let resolved = self.tool_paths.get(program).cloned().or_else(|| {
            if Path::new(program).components().count() > 1 {
                Some(program.to_string())
            } else {
                self.which(program).ok().flatten()
            }
        })?;
        #[cfg(unix)]
        let metadata = std::fs::metadata(&resolved).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            Some(format!(
                "{resolved}:{}:{}.{}:{:?}",
                metadata.len(),
                metadata.ctime(),
                metadata.ctime_nsec(),
                struo_host_tree::unsettled_stamp(&metadata)
            ))
        }
        #[cfg(not(unix))]
        {
            let path = Path::new(&resolved);
            let digest = self
                .host_file_digest(path, || super::globals::file_sha256_hex(path))
                .ok()?;
            Some(format!("{resolved}:sha256:{digest}"))
        }
    }

    pub(super) fn cacheable_tool_commands(&self) -> Vec<CachedToolCommand> {
        self.disk()
            .commands
            .answers(|key| {
                key.check
                    && key.max_output_bytes == HOST_COMMAND_OUTPUT_LIMIT
                    && self.is_cacheable_tool_command(key)
            })
            .into_iter()
            .map(|(key, output)| CachedToolCommand {
                argv: key.argv,
                env: key.env,
                cwd: key.cwd,
                merge_stderr: key.merge_stderr,
                output,
            })
            .collect()
    }

    fn is_cacheable_tool_command(&self, key: &CommandKey) -> bool {
        if !key.env.is_empty() || !key.files.is_empty() || key.cwd.is_some() {
            return false;
        }
        let Some(program) = key.argv.first() else {
            return false;
        };
        if !self.tool_paths.contains_key(program)
            && !self.tool_paths.values().any(|path| path == program)
        {
            return false;
        }
        let args = key
            .argv
            .iter()
            .skip(1)
            .map(String::as_str)
            .collect::<Vec<_>>();
        matches!(
            args.as_slice(),
            ["--version" | "-version" | "version"] | ["--version", "--verbose"]
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReceiptHostObservations {
    /// Something read the inherited environment in a way that cannot be asked
    /// again, so any change to it invalidates the receipt.
    pub full_environment: bool,
    pub opaque_command: bool,
    /// Answers the receipt checks itself. Commands among them are asked again
    /// when the inherited environment is not one they were answered under.
    pub answers: AnalysisObservations,
}

pub(super) fn capture_host_command_output(
    command: &mut Command,
    max_output_bytes: u64,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    let stdout = tempfile::tempfile().context("creating host command stdout staging file")?;
    let stderr = tempfile::tempfile().context("creating host command stderr staging file")?;
    command.stdin(Stdio::null());
    command.stdout(Stdio::from(stdout.try_clone()?));
    command.stderr(Stdio::from(stderr.try_clone()?));
    let status =
        struo_foundation::wait_bounded_command(command, std::time::Duration::from_secs(300))?;
    let stdout = read_host_command_output(stdout, max_output_bytes)?;
    let stderr = read_host_command_output(stderr, max_output_bytes)?;
    Ok((status, stdout, stderr))
}

fn output_limit_error(max_output_bytes: u64) -> anyhow::Error {
    anyhow!(
        "host command output exceeds the {} mebibyte analysis limit",
        max_output_bytes / (1024 * 1024)
    )
}

fn read_host_command_output(mut file: std::fs::File, max_output_bytes: u64) -> Result<Vec<u8>> {
    let len = file.metadata()?.len();
    if len > max_output_bytes {
        return Err(output_limit_error(max_output_bytes));
    }
    file.rewind()?;
    let mut bytes = Vec::with_capacity(
        usize::try_from(len).context("host command output exceeds addressable memory")?,
    );
    file.take(max_output_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_output_bytes {
        return Err(output_limit_error(max_output_bytes));
    }
    Ok(bytes)
}

thread_local! {
    static ACTIVE_STORE: RefCell<Option<AnalysisStore>> = const { RefCell::new(None) };
}

/// Install `store` as the active analysis target for the duration of
/// `f`, then return it back to the caller along with the closure's
/// result.
pub fn with_active_store<R>(store: AnalysisStore, f: impl FnOnce() -> R) -> (AnalysisStore, R) {
    ACTIVE_STORE.with(|cell| {
        *cell.borrow_mut() = Some(store);
    });
    let result = f();
    let store = ACTIVE_STORE.with(|cell| cell.borrow_mut().take().unwrap_or_default());
    (store, result)
}

pub(super) fn with_store_mut<R>(f: impl FnOnce(Option<&mut AnalysisStore>) -> R) -> R {
    ACTIVE_STORE.with(|cell| f(cell.borrow_mut().as_mut()))
}

pub(super) fn with_store<R>(f: impl FnOnce(Option<&AnalysisStore>) -> R) -> R {
    ACTIVE_STORE.with(|cell| f(cell.borrow().as_ref()))
}

pub(crate) fn analysis_active() -> bool {
    ACTIVE_STORE.with(|cell| cell.borrow().is_some())
}

pub(super) fn which_on_path(name: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let candidates = which_candidate_names(name);
    for entry in std::env::split_paths(&paths) {
        for candidate_name in &candidates {
            let candidate = entry.join(candidate_name);
            let checked = cwd.map_or_else(|| candidate.clone(), |cwd| cwd.join(&candidate));
            if executable_access(&checked) {
                return Some(candidate);
            }
        }
    }
    None
}

pub(super) fn executable_access(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        rustix::fs::accessat(
            rustix::fs::CWD,
            path,
            rustix::fs::Access::EXEC_OK,
            rustix::fs::AtFlags::EACCESS,
        )
        .is_ok()
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub(super) fn which_candidate_names(name: &str) -> Vec<String> {
    let path_ext = std::env::var_os("PATHEXT").map(|value| value.to_string_lossy().into_owned());
    which_candidate_names_for(name, cfg!(windows), path_ext.as_deref())
}

pub(super) fn which_candidate_names_for(
    name: &str,
    windows: bool,
    path_ext: Option<&str>,
) -> Vec<String> {
    if !windows || Path::new(name).extension().is_some() {
        return vec![name.to_string()];
    }

    let mut candidates = Vec::new();
    let mut seen = BTreeSet::new();
    let path_ext = path_ext.unwrap_or(".COM;.EXE;.BAT;.CMD");
    for ext in path_ext.split(';').map(str::trim) {
        if ext.is_empty() {
            continue;
        }
        for candidate in [
            format!("{name}{ext}"),
            format!("{name}{}", ext.to_ascii_lowercase()),
        ] {
            if seen.insert(candidate.clone()) {
                candidates.push(candidate);
            }
        }
    }
    candidates
}

#[cfg(all(test, unix))]
mod command_io_tests {
    use std::io::{Seek, Write};
    use std::process::{Command, Stdio};

    use super::{capture_host_command_output, HOST_COMMAND_OUTPUT_LIMIT};

    #[test]
    fn host_commands_cannot_consume_the_callers_input() {
        let mut input = tempfile::tempfile().unwrap();
        input.write_all(b"caller input").unwrap();
        input.rewind().unwrap();
        let mut command = Command::new("cat");
        command.stdin(Stdio::from(input));

        let (status, stdout, stderr) =
            capture_host_command_output(&mut command, HOST_COMMAND_OUTPUT_LIMIT).unwrap();

        assert!(status.success());
        assert!(stdout.is_empty());
        assert!(stderr.is_empty());
    }

    #[test]
    fn host_commands_stop_background_writers_before_returning() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "(while :; do printf x >&2; sleep 0.01; done) & echo $!",
        ]);
        let (_, stdout, _) =
            capture_host_command_output(&mut command, HOST_COMMAND_OUTPUT_LIMIT).unwrap();
        let pid = String::from_utf8(stdout).unwrap();
        let pid = pid.trim();
        for _ in 0..100 {
            let status = Command::new("ps")
                .args(["-o", "stat=", "-p", pid])
                .output()
                .unwrap();
            let status = String::from_utf8_lossy(&status.stdout);
            if status.trim().is_empty() || status.trim().starts_with('Z') {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Command::new("kill").args(["-9", pid]).status().unwrap();
        panic!("host command left a background writer alive");
    }
}

#[cfg(test)]
mod single_flight_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use anyhow::anyhow;

    use super::SingleFlight;

    /// The property the whole thing exists for: many callers asking the same
    /// question at the same time produce one answer and one computation, not one
    /// each. Without it a graph analysed across eighteen threads spawns a
    /// discovery process eighteen times before any of them records the result.
    #[test]
    fn concurrent_callers_asking_the_same_thing_compute_it_once() {
        let flight = std::sync::Arc::new(SingleFlight::<String, usize>::new());
        let computations = std::sync::Arc::new(AtomicUsize::new(0));
        let start = std::sync::Arc::new(std::sync::Barrier::new(16));

        let threads = (0..16)
            .map(|_| {
                let flight = std::sync::Arc::clone(&flight);
                let computations = std::sync::Arc::clone(&computations);
                let start = std::sync::Arc::clone(&start);
                std::thread::spawn(move || {
                    start.wait();
                    flight
                        .get_or_compute("same".to_string(), || {
                            computations.fetch_add(1, Ordering::SeqCst);
                            Ok(7)
                        })
                        .unwrap()
                })
            })
            .collect::<Vec<_>>();
        let answers = threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect::<Vec<_>>();

        assert_eq!(answers, vec![7; 16]);
        assert_eq!(computations.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn different_keys_do_not_wait_on_each_other() {
        let flight = SingleFlight::<String, usize>::new();

        let first = flight.get_or_compute("a".to_string(), || {
            // Asking a different question from inside one computation would
            // deadlock if the outer map were held across the computation.
            flight.get_or_compute("b".to_string(), || Ok(2))
        });

        assert_eq!(first.unwrap(), 2);
        assert_eq!(
            flight.get_or_compute("b".to_string(), || Ok(99)).unwrap(),
            2
        );
    }

    /// A failure leaves no answer behind, so the next caller finds out for
    /// itself rather than inheriting a transient condition forever.
    #[test]
    fn a_failed_computation_is_not_remembered() {
        let flight = SingleFlight::<String, usize>::new();

        assert!(flight
            .get_or_compute("k".to_string(), || Err(anyhow!("no")))
            .is_err());

        assert_eq!(flight.get_or_compute("k".to_string(), || Ok(5)).unwrap(), 5);
    }
}

#[cfg(test)]
mod observations_tests {
    use super::*;

    fn file_obs(i: usize) -> Observation {
        Observation::FileText {
            path: format!("dir/file_{i}.rs"),
            sha256: format!("{i:064x}"),
        }
    }

    #[test]
    fn large_ledger_deduplicates_preserves_order_and_survives_serde() {
        let mut ledger = AnalysisObservations::default();
        for i in 0..40 {
            ledger.record(file_obs(i));
        }
        // Re-inserting entries from before and after the index threshold must be no-ops.
        for i in [0, 5, 15, 16, 25, 39] {
            ledger.record(file_obs(i));
        }
        let mut extra = AnalysisObservations::default();
        extra.record(file_obs(10));
        extra.record(file_obs(40));
        extra.record(file_obs(20));
        extra.record(file_obs(41));
        ledger.absorb(extra);

        let expected: Vec<Observation> = (0..42).map(file_obs).collect();
        assert_eq!(ledger.entries(), expected.as_slice());

        // Clone and serde round-trip drop the lazy index, yet compare equal and
        // still deduplicate subsequent recordings in order.
        let cloned = ledger.clone();
        assert_eq!(ledger, cloned);

        let json = serde_json::to_string(&ledger).expect("serialize");
        let mut restored: AnalysisObservations = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(ledger, restored);

        restored.record(file_obs(0));
        restored.record(file_obs(41));
        restored.record(file_obs(42));
        assert_eq!(restored.entries().len(), 43);
        assert_eq!(restored.entries().last(), Some(&file_obs(42)));
    }
}
