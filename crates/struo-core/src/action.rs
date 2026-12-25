use std::collections::BTreeMap;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use struo_cas::Digest;

use crate::{ResourceRequest, WorkspacePath};

/// Domain-separation prefix for action digests. Bump the version when
/// the canonical encoding (or the [`Action`] schema) changes in a way
/// that should invalidate the cache. Older action result JSON still
/// deserializes through serde defaults; the domain only partitions new
/// action lookups.
pub(crate) const ACTION_DIGEST_DOMAIN: &[u8] = b"struo.action.v12\0";

static DEFAULT_RESOURCE_REQUEST: LazyLock<ResourceRequest> =
    LazyLock::new(ResourceRequest::default);

/// Writing a file, linking a path, or preparing a directory does almost no
/// computation, and most of the time such an action holds its reservation is
/// spent on action cache round trips. Reserving a CPU slot for that idles a
/// slot other local work could use, so these reserve buffer memory only.
static FILESYSTEM_RESOURCE_REQUEST: LazyLock<ResourceRequest> = LazyLock::new(|| ResourceRequest {
    cpu_slots: 0,
    memory_bytes: 16 * 1024 * 1024,
    slots: BTreeMap::new(),
});

/// Fetching a response or a pinned download spends its reservation waiting on
/// the network; hashing and extraction run as bytes arrive. Holding a CPU slot
/// for that caps concurrent fetches at the CPU count, so these reserve the
/// default memory estimate, which also bounds their response buffers, and no
/// CPU slot.
/// A target kind that knows its responses are small, such as one registry
/// archive, can declare a smaller estimate so more fetches run at once.
static NETWORK_RESOURCE_REQUEST: LazyLock<ResourceRequest> = LazyLock::new(network_resources);

fn network_resources() -> ResourceRequest {
    ResourceRequest::network(0)
}

fn is_network_resources(request: &ResourceRequest) -> bool {
    *request == *NETWORK_RESOURCE_REQUEST
}

fn default_success_exit_codes() -> Vec<i32> {
    vec![0]
}

fn is_default_success_exit_codes(codes: &[i32]) -> bool {
    codes == [0]
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
/// What happens to a symbolic link found among an action's outputs.
pub enum OutputSymlinkMode {
    Preserve,
    #[default]
    MaterializeExternal,
}

impl OutputSymlinkMode {
    /// True when unchanged from the default, so serialization can skip it
    /// and leave existing action digests stable.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl FromStr for OutputSymlinkMode {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "preserve" => Ok(Self::Preserve),
            "materialize-external" => Ok(Self::MaterializeExternal),
            _ => Err(format!(
                "expected `preserve` or `materialize-external`, got `{raw}`"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
/// How strongly an action is isolated from the workspace while it runs.
pub enum SandboxMode {
    #[default]
    Off,
    Inputs,
    CopiedInputs,
    ReadOnlyWorkspace,
}

impl SandboxMode {
    /// True when unchanged from the default, so serialization can skip it
    /// and leave existing action digests stable.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The stricter of two modes. Combining requirements must never
    /// weaken isolation, so this takes the maximum rather than the last
    /// value set.
    #[must_use]
    pub fn stronger(self, other: Self) -> Self {
        std::cmp::max(self, other)
    }
}

impl FromStr for SandboxMode {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "off" => Ok(Self::Off),
            "inputs" => Ok(Self::Inputs),
            "copied-inputs" => Ok(Self::CopiedInputs),
            "read-only-workspace" => Ok(Self::ReadOnlyWorkspace),
            _ => Err(format!(
                "expected `off`, `inputs`, `copied-inputs`, or `read-only-workspace`, got `{raw}`"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
/// Whether an action may reach the network while it runs.
///
/// The default leaves the host network available, matching the behavior
/// scripts have always had, so adding the field never breaks an existing
/// action. `Deny` declares that the action must not use the network, and the
/// executor refuses execution when enforcement is unavailable. Internet
/// sockets, including loopback, are denied; local Unix-domain IPC remains
/// available. The default stays unrestricted for compatibility.
pub enum NetworkPolicy {
    #[default]
    Unrestricted,
    Deny,
    BindOnly,
}

impl NetworkPolicy {
    /// True when unchanged from the default, so serialization can skip it
    /// and leave existing action digests stable.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// True when the action declares it must not use the network.
    #[must_use]
    pub fn is_denied(&self) -> bool {
        matches!(self, Self::Deny | Self::BindOnly)
    }
}

impl FromStr for NetworkPolicy {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "unrestricted" => Ok(Self::Unrestricted),
            "deny" => Ok(Self::Deny),
            "bind-only" => Ok(Self::BindOnly),
            _ => Err(format!(
                "expected `unrestricted`, `deny`, or `bind-only`, got `{raw}`"
            )),
        }
    }
}

/// All actions Struo can execute.
///
/// The wire format of this enum is part of the action digest (see
/// `ACTION_DIGEST_DOMAIN`). Field additions, renames, or reorderings
/// that affect the JSON encoding require a digest version bump. Host
/// snapshots hash with their `source` path blanked.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    RunCommand {
        argv: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<WorkspacePath>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inputs: Vec<WorkspacePath>,
        /// Workspace-relative paths the action promises to produce. The
        /// runner stores each one in the CAS after a fresh execution
        /// and restores it from the CAS on a cache hit. An empty list
        /// means the action has no declared outputs (only stdout/stderr
        /// are cached); cache hits then provide nothing on disk.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        outputs: Vec<WorkspacePath>,
        /// Redirect the child's stdout into this workspace-relative file
        /// instead of capturing it into the CAS as a stream. The file is
        /// an ordinary declared output (list it in `outputs` to cache and
        /// restore it). None keeps the default stream capture. Boxed to
        /// keep the common (unset) case from enlarging the enum.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stdout_path: Option<Box<WorkspacePath>>,
        /// Redirect the child's stderr into this workspace-relative file.
        /// When it equals `stdout_path` the two streams share one file
        /// handle, reproducing shell `2>&1`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stderr_path: Option<Box<WorkspacePath>>,
        #[serde(default, skip_serializing_if = "OutputSymlinkMode::is_default")]
        output_symlink_mode: OutputSymlinkMode,
        #[serde(default, skip_serializing_if = "ResourceRequest::is_default")]
        resources: ResourceRequest,
        #[serde(default, skip_serializing_if = "SandboxMode::is_default")]
        sandbox: SandboxMode,
        /// Whether the action may reach the network. Defaults to
        /// unrestricted to stay non-breaking; `Deny` asks the executor to
        /// isolate the child from the network. Part of the action digest so
        /// two runs that differ only in network policy never share a cache
        /// slot.
        #[serde(default, skip_serializing_if = "NetworkPolicy::is_default")]
        network: NetworkPolicy,
        /// Per-action timeout in milliseconds. None = no timeout.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
        /// Exit codes that mean the command completed successfully. Linters
        /// commonly use a nonzero code to report findings while still
        /// producing a valid machine-readable result.
        #[serde(
            default = "default_success_exit_codes",
            skip_serializing_if = "is_default_success_exit_codes"
        )]
        success_exit_codes: Vec<i32>,
        /// Optional compute provider for remote execution. This is
        /// part of the action key so local and remote runs never share
        /// a cache slot by accident.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote: Option<Box<RemoteExecution>>,
        /// What the toolchain guard checks around the command when `argv`
        /// or `env` names paths inside a toolchain root. Only executors whose
        /// commands Struo supervises run guarded commands. Root paths pinned
        /// before lookup are part of the key; the executor adds the outputs
        /// and the installations it verified, which stay out of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toolchain_guard: Option<Box<struo_toolchain_guard::Manifest>>,
    },
    WriteFile {
        path: WorkspacePath,
        /// Serializes as the same JSON byte array as `Vec<u8>`, so the
        /// action digest is unchanged, while clones of the action share it.
        bytes: bytes::Bytes,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    CopyPath {
        sources: Vec<WorkspacePath>,
        destination: WorkspacePath,
        mode: CopyPathMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    LinkPath {
        source: WorkspacePath,
        destination: WorkspacePath,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    MaterializeHostFile {
        source: PathBuf,
        source_sha256: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_mode: Option<u32>,
        destination: WorkspacePath,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    MaterializeHostTree {
        source: PathBuf,
        source_sha256: String,
        destination: WorkspacePath,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    PreparePath {
        path: WorkspacePath,
        mode: PreparePathMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    WriteTreeDigest {
        root: WorkspacePath,
        output: WorkspacePath,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        include_suffixes: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    MergeTestCoverage {
        target: String,
        inventory: WorkspacePath,
        results: Vec<WorkspacePath>,
        output: WorkspacePath,
        partial: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    WriteArchive {
        entries: Vec<ArchiveEntry>,
        output: WorkspacePath,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256_output: Option<WorkspacePath>,
        /// Digest of the archive before compression, for formats that
        /// compress. Absent for an uncompressed archive.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uncompressed_sha256_output: Option<WorkspacePath>,
        format: ArchiveFormat,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    ExtractArchive {
        source: WorkspacePath,
        destination: WorkspacePath,
        format: ExtractFormat,
        #[serde(default, skip_serializing_if = "is_zero")]
        strip_components: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    GitAcquire {
        url: String,
        revision: String,
        destination: WorkspacePath,
        submodules: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        omit_absolute_links: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cache_only: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    /// Observe one source as bounded raw bytes or explicitly accepted HTTP404
    /// absence. The source, trust, and refresh identities are keyed; the
    /// authorization reference and cache-only execution policy are excluded.
    FetchResponse {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git_revision: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        git_object_prefix: bool,
        destination: WorkspacePath,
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
        #[serde(default)]
        cache_only: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        integrity: Option<Integrity>,
        /// Record the body's SHA-256 beside the response status. The body may
        /// then be as large as an archive, because no graph callback has to
        /// read it to learn its digest.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        record_sha256: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        authorization_env: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
        /// Admission only; excluded from the cache key.
        #[serde(
            default = "network_resources",
            skip_serializing_if = "is_network_resources"
        )]
        resources: ResourceRequest,
    },
    /// Downloads a checksum-pinned file from the first of `urls` that serves
    /// it, and keeps it as a file or expands it as an archive into a
    /// directory.
    ///
    /// The cache key leaves out `urls` and `authorization_env`: `integrity`
    /// pins the content, so mirrors can be added, reordered, or be host-local
    /// `file://` paths without losing cache hits across machines.
    /// Authentication is an environment variable name, never a header value,
    /// so action declarations, cache keys, logs, and evidence do not contain
    /// credentials.
    Download {
        urls: Vec<String>,
        integrity: Integrity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extract: Option<ExtractFormat>,
        /// Leading path components removed from every archive entry, like
        /// `tar --strip-components`. Entries with no more components than
        /// this are skipped.
        #[serde(default, skip_serializing_if = "is_zero")]
        strip_components: u32,
        /// Files below the destination to mark executable, for archives that
        /// carry no permissions. Without `extract`, the one name the file
        /// gets inside the destination, which is then a directory.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        executables: Vec<String>,
        destination: WorkspacePath,
        /// Not part of the cache key, like the URLs.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        request_headers: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        authorization_env: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
        /// Admission only; excluded from the cache key.
        #[serde(
            default = "network_resources",
            skip_serializing_if = "is_network_resources"
        )]
        resources: ResourceRequest,
    },
    ExtractZip {
        source: WorkspacePath,
        destination: WorkspacePath,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
    /// Downloads checksum-pinned bytes and atomically publishes them as a file.
    /// Authentication names an environment variable, never a header value.
    DownloadFile {
        url: String,
        sha256: String,
        destination: WorkspacePath,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        authorization_env: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<Digest>,
    },
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip predicates take a reference"
)]
fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// Hash algorithm of a download's [`Integrity`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IntegrityAlgorithm {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
    Blake3,
}

impl IntegrityAlgorithm {
    fn hex_len(self) -> usize {
        match self {
            Self::Sha1 => 40,
            Self::Sha256 | Self::Blake3 => 64,
            Self::Sha384 => 96,
            Self::Sha512 => 128,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
            Self::Sha384 => "sha384",
            Self::Sha512 => "sha512",
            Self::Blake3 => "blake3",
        }
    }
}

/// The digest a downloaded file must have, as lowercase hex.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Integrity {
    pub algorithm: IntegrityAlgorithm,
    pub hex: String,
}

impl Integrity {
    /// An integrity from an algorithm name and a hexadecimal digest.
    pub fn new(algorithm: &str, hex: &str) -> std::result::Result<Self, String> {
        let algorithm = match algorithm {
            "sha1" => IntegrityAlgorithm::Sha1,
            "sha256" => IntegrityAlgorithm::Sha256,
            "sha384" => IntegrityAlgorithm::Sha384,
            "sha512" => IntegrityAlgorithm::Sha512,
            "blake3" => IntegrityAlgorithm::Blake3,
            other => {
                return Err(format!(
                    "unsupported integrity algorithm `{other}`; expected sha1, sha256, sha384, sha512, or blake3"
                ));
            }
        };
        if hex.len() != algorithm.hex_len() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!(
                "{} integrity must be exactly {} hexadecimal characters",
                algorithm.name(),
                algorithm.hex_len()
            ));
        }
        Ok(Self {
            algorithm,
            hex: hex.to_ascii_lowercase(),
        })
    }

    /// An integrity from a Subresource Integrity string such as
    /// `sha512-<base64>`. When it lists several hashes, the strongest one
    /// Struo supports is used. Distinct alternatives for that algorithm
    /// are rejected until the action can represent them.
    pub fn from_sri(sri: &str) -> std::result::Result<Self, String> {
        use base64::Engine as _;
        let mut strongest: Option<Self> = None;
        let mut candidates = Vec::new();
        for token in sri.split_whitespace() {
            let (algorithm, encoded) = token
                .split_once('-')
                .ok_or_else(|| format!("integrity `{sri}` is not `<algorithm>-<base64>`"))?;
            if !matches!(algorithm, "sha1" | "sha256" | "sha384" | "sha512") {
                continue;
            }
            let encoded = encoded.split('?').next().unwrap_or_default();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|error| format!("integrity `{sri}` is not valid base64: {error}"))?;
            let candidate = Self::new(algorithm, &hex::encode(bytes))?;
            candidates.push(candidate.clone());
            if strongest
                .as_ref()
                .is_none_or(|current| candidate.algorithm.hex_len() > current.algorithm.hex_len())
            {
                strongest = Some(candidate);
            }
        }
        let strongest = strongest.ok_or_else(|| {
            format!("integrity `{sri}` names no sha1, sha256, sha384, or sha512 hash")
        })?;
        if candidates.iter().any(|candidate| {
            candidate.algorithm == strongest.algorithm && candidate.hex != strongest.hex
        }) {
            return Err("integrity alternatives for the strongest algorithm are not supported; use one content pin".into());
        }
        Ok(strongest)
    }
}

/// Archive format a download expands.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExtractFormat {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
    NarXz,
    /// A NAR in any supported compression, or none. A download's integrity
    /// pins the uncompressed NAR, so recompressing it changes nothing.
    Nar,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
/// Container format an archive action writes.
pub enum ArchiveFormat {
    /// Uncompressed tar.
    Tar,
    /// Tar compressed as a gzip stream with a fixed header, so identical
    /// entries compress to identical bytes on every machine.
    TarGz,
    Zip,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
/// One member of an archive.
///
/// Ownership, modes, and mtime are declared rather than copied from disk
/// so the same inputs archive identically on any machine.
pub struct ArchiveEntry {
    /// Whether this entry is a file, a directory, or a whole subtree.
    pub kind: ArchiveEntryKind,
    /// Workspace path the contents come from. Absent for an entry the
    /// archive synthesises, such as a bare directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<WorkspacePath>,
    /// Path recorded inside the archive.
    pub path: String,
    /// Link destination recorded for a symbolic-link entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Permission bits for a file entry.
    pub mode: u32,
    /// Permission bits for a directory entry.
    pub directory_mode: u32,
    /// Owner id recorded in the archive.
    pub owner_id: u64,
    /// Group id recorded in the archive.
    pub group_id: u64,
    /// Modification time recorded in the archive, in seconds.
    pub mtime: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
/// Shape of an [`ArchiveEntry`].
pub enum ArchiveEntryKind {
    /// A single file.
    File,
    /// A directory entry with no contents of its own.
    Directory,
    /// A directory and everything beneath it.
    Tree,
    /// A symbolic link whose destination is recorded as written.
    Symlink,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
/// Whether a copy action moves one file, a whole subtree, or a list of files.
pub enum CopyPathMode {
    /// Copy a single file.
    File,
    /// Copy a single file and mark the copy executable.
    ExecutableFile,
    /// Copy a directory and everything beneath it.
    Tree,
    /// Copy a tree, skipping each entry below a source root, with its
    /// subtree, whose name matches a pattern at any depth. A pattern is an
    /// entry name or `*suffix`.
    TreeExcept { exclude_names: Vec<String> },
    /// Copy each source to the destination directory, at its path relative
    /// to `strip_prefix`. Outputs are the copied files, so several such
    /// copies can share one destination directory.
    Files { strip_prefix: WorkspacePath },
}

/// Where a `files` copy puts each source: the destination directory joined
/// with the source's path below `strip_prefix`.
pub fn copy_files_destinations(
    sources: &[WorkspacePath],
    destination: &WorkspacePath,
    strip_prefix: &WorkspacePath,
) -> std::result::Result<Vec<WorkspacePath>, String> {
    sources
        .iter()
        .map(|source| {
            let relative = source.strip_prefix(strip_prefix).ok_or_else(|| {
                format!(
                    "source `{}` is not inside strip_prefix `{}`",
                    source.as_str(),
                    strip_prefix.as_str()
                )
            })?;
            destination
                .join(relative)
                .map_err(|error| error.to_string())
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
/// What preparing a path does to it before an action runs.
pub enum PreparePathMode {
    /// Delete whatever is there.
    Remove,
    /// Ensure a directory exists there.
    Directory,
    /// Unlink a non-directory entry without following symbolic links.
    Unlink,
}

impl Action {
    /// Whether this exit code counts as success. Actions declare their
    /// own accepted codes, since tools like linters use a nonzero exit to
    /// report findings rather than failure.
    #[must_use]
    pub fn accepts_exit_code(&self, exit_code: i32) -> bool {
        match self {
            Self::RunCommand {
                success_exit_codes, ..
            } => success_exit_codes.contains(&exit_code),
            _ => exit_code == 0,
        }
    }

    /// Normalize an accepted process code to success without mistaking an
    /// excluded zero for the zero used to represent normalized success.
    pub fn normalize_exit_code(&self, exit_code: i32) -> crate::Result<i32> {
        if self.accepts_exit_code(exit_code) {
            Ok(0)
        } else if exit_code == 0 {
            let accepted = match self {
                Self::RunCommand {
                    success_exit_codes, ..
                } => success_exit_codes.clone(),
                _ => vec![0],
            };
            Err(crate::Error::RejectedZeroExitCode {
                accepted,
                stdout: None,
                stderr: None,
            })
        } else {
            Ok(exit_code)
        }
    }

    /// Normalize process success while retaining captured streams in policy errors.
    pub fn normalize_result(&self, result: &mut struo_cas::ActionResult) -> crate::Result<()> {
        result.exit_code = self
            .normalize_exit_code(result.exit_code)
            .map_err(|mut error| {
                if let crate::Error::RejectedZeroExitCode { stdout, stderr, .. } = &mut error {
                    *stdout = result.stdout;
                    *stderr = result.stderr;
                }
                error
            })?;
        Ok(())
    }

    /// Canonical, content-addressed key for this action.
    ///
    /// The key is `BLAKE3(domain || canonical_json(self))`. Bumping the
    /// domain partitions old and new cache entries cleanly instead of
    /// silently colliding.
    pub fn digest(&self) -> Digest {
        if let Action::GitAcquire { submodules, .. } = self {
            let mut keyed = self.clone();
            if let Action::GitAcquire { cache_only, .. } = &mut keyed {
                *cache_only = false;
            }
            let domain: &[u8] = match submodules.as_str() {
                "recursive" => b"struo.action.git_acquire.recursive.v3\0",
                "omit" => b"struo.action.git_acquire.omit.v1\0",
                _ => b"struo.action.git_acquire.v2\0",
            };
            // Trees acquired on Windows hold link targets as plain files and no
            // executable bits, so other hosts must not reuse them.
            #[cfg(windows)]
            let domain = &[domain, b"windows\0"].concat();
            return keyed.digest_in(domain);
        }
        if let Action::FetchResponse { .. } = self {
            let mut keyed = self.clone();
            if let Action::FetchResponse {
                authorization_env,
                cache_only,
                resources,
                ..
            } = &mut keyed
            {
                *authorization_env = None;
                *cache_only = false;
                *resources = network_resources();
            }
            return keyed.digest_in(b"struo.action.fetch_response.v1\0");
        }
        if let Action::Download { .. } = self {
            let mut keyed = self.clone();
            if let Action::Download {
                urls,
                request_headers,
                authorization_env,
                resources,
                ..
            } = &mut keyed
            {
                urls.clear();
                request_headers.clear();
                *authorization_env = None;
                *resources = network_resources();
            }
            return keyed.digest_in(b"struo.action.download.v1\0");
        }
        let domain = match self {
            Action::GitAcquire { .. } => b"struo.action.git_acquire.v2\0".as_slice(),
            Action::CopyPath { .. } => b"struo.action.copy_path.v2\0".as_slice(),
            // Zip entries below 4 GiB no longer carry ZIP64 extras.
            Action::WriteArchive {
                format: ArchiveFormat::Zip,
                ..
            } => b"struo.action.write_archive.zip.v2\0".as_slice(),
            Action::RunCommand {
                remote: Some(remote),
                ..
            } if remote.provider == "tuist" => {
                b"struo.action.run_command.tuist_snapshots.v2\0".as_slice()
            }
            // Old normalized results cannot distinguish accepted exits from rejected zero.
            Action::RunCommand {
                success_exit_codes, ..
            } if !success_exit_codes.contains(&0) => {
                b"struo.action.run_command.exit_policy.v2\0".as_slice()
            }
            _ => ACTION_DIGEST_DOMAIN,
        };
        match self.implicit_platform() {
            Some(platform) => {
                self.digest_in(&[domain, platform.to_string().as_bytes(), b"\0"].concat())
            }
            None => self.digest_in(domain),
        }
    }

    /// The platform a command runs on because of the machine Struo is on,
    /// when nothing else in the action says so. A cached result must not
    /// reach a machine of another kind: `uname -m`, or a compiler at the same
    /// path, answers differently there.
    fn implicit_platform(&self) -> Option<crate::Platform> {
        let Action::RunCommand { remote, .. } = self else {
            return None;
        };
        let Some(remote) = remote else {
            return Some(crate::Platform::host());
        };
        match crate::Executor::from_binding(remote).ok()? {
            crate::Executor::Local => Some(crate::Platform::host()),
            // Its Linux guest uses this machine's architecture unless the
            // binding, which is part of the key, names another.
            crate::Executor::Microsandbox
                if crate::static_executor_limits(remote)
                    .ok()?
                    .platforms
                    .is_none() =>
            {
                Some(crate::Platform::new("linux", std::env::consts::ARCH))
            }
            _ => None,
        }
    }

    fn digest_in(&self, domain: &[u8]) -> Digest {
        // A host snapshot's output is fixed by its verified content digest
        // and mode, so where the host keeps the file does not change the
        // result. Leaving the location out lets checkouts whose toolchains or
        // external repositories live at different paths share entries.
        let keyed = match self {
            Action::MaterializeHostFile { .. } | Action::MaterializeHostTree { .. } => {
                let mut action = self.clone();
                if let Action::MaterializeHostFile { source, .. }
                | Action::MaterializeHostTree { source, .. } = &mut action
                {
                    *source = PathBuf::new();
                }
                std::borrow::Cow::Owned(action)
            }
            _ => std::borrow::Cow::Borrowed(self),
        };
        let mut hasher = blake3::Hasher::new();
        hasher.update(domain);
        {
            let mut writer = std::io::BufWriter::with_capacity(16 * 1024, &mut hasher);
            serde_json::to_writer(&mut writer, keyed.as_ref()).expect("Action is serializable");
            std::io::Write::flush(&mut writer).expect("hash writes cannot fail");
        }
        Digest::from_bytes(*hasher.finalize().as_bytes())
    }

    /// Enforce execution-only policy after cache lookup and before miss setup.
    pub fn validate_execution_policy(&self) -> crate::Result<()> {
        if let Action::RunCommand {
            argv,
            env,
            cwd,
            sandbox,
            ..
        } = self
        {
            if *sandbox != SandboxMode::ReadOnlyWorkspace
                && argv
                    .iter()
                    .chain(env.keys())
                    .chain(env.values())
                    .map(String::as_str)
                    .chain(cwd.iter().map(WorkspacePath::as_str))
                    .any(|value| value.contains("{{struo.private_root}}"))
            {
                return Err(
                    crate::Executor::Local.unsupported("private paths require read-only-workspace")
                );
            }
        }
        if let Action::RunCommand {
            network: NetworkPolicy::BindOnly,
            sandbox,
            ..
        } = self
        {
            if *sandbox != SandboxMode::ReadOnlyWorkspace {
                return Err(
                    crate::Executor::Local.unsupported("bind-only requires read-only-workspace")
                );
            }
        }
        if let Action::RunCommand {
            sandbox: SandboxMode::ReadOnlyWorkspace,
            network,
            remote,
            outputs,
            stdout_path,
            stderr_path,
            ..
        } = self
        {
            if !network.is_denied()
                || remote.is_some()
                || outputs
                    .iter()
                    .any(|path| !path.as_str().starts_with(".struo/out/"))
                || stdout_path
                    .iter()
                    .chain(stderr_path.iter())
                    .any(|path| !outputs.contains(path.as_ref()))
                || stdout_path.is_some() && stdout_path == stderr_path
                || stdout_path.iter().chain(stderr_path.iter()).any(|pipe| {
                    outputs.iter().any(|output| {
                        output != pipe.as_ref()
                            && (std::path::Path::new(output.as_str()).starts_with(pipe.as_str())
                                || std::path::Path::new(pipe.as_str()).starts_with(output.as_str()))
                    })
                })
            {
                return Err(crate::Executor::Local.unsupported(
                    "read-only-workspace requires local network-denied execution with outputs under .struo/out/ and non-overlapping pipe destinations",
                ));
            }
        }
        if matches!(
            self,
            Action::GitAcquire {
                cache_only: true,
                ..
            }
        ) {
            return Err(crate::Error::FileAction {
                action: "git_acquire",
                path: self.digest().to_string(),
                source: std::io::Error::other("cache_only source is unavailable; restore cached content or set cache_only = false to permit acquisition"),
            });
        }
        if matches!(
            self,
            Action::FetchResponse {
                cache_only: true,
                ..
            }
        ) {
            return Err(crate::Error::FetchResponseCacheOnlyMiss {
                action: self.digest(),
            });
        }
        Ok(())
    }

    /// Reserve `memory_bytes` for a network fetch instead of the default
    /// estimate. The reservation also bounds the fetch's response and archive
    /// metadata buffers. Other actions are unchanged.
    pub fn reserve_network_memory(&mut self, memory_bytes: u64) {
        if let Action::FetchResponse { resources, .. } | Action::Download { resources, .. } = self {
            *resources = ResourceRequest::network(memory_bytes);
        }
    }

    pub fn resource_request(&self) -> &ResourceRequest {
        match self {
            Action::RunCommand { resources, .. } => resources,
            Action::WriteFile { .. } | Action::LinkPath { .. } | Action::PreparePath { .. } => {
                &FILESYSTEM_RESOURCE_REQUEST
            }
            Action::CopyPath { .. }
            | Action::MaterializeHostFile { .. }
            | Action::MaterializeHostTree { .. }
            | Action::WriteTreeDigest { .. }
            | Action::MergeTestCoverage { .. }
            | Action::WriteArchive { .. }
            | Action::ExtractArchive { .. }
            | Action::ExtractZip { .. }
            | Action::GitAcquire { .. } => &DEFAULT_RESOURCE_REQUEST,
            Action::FetchResponse { resources, .. } | Action::Download { resources, .. } => {
                resources
            }
            Action::DownloadFile { .. } => &NETWORK_RESOURCE_REQUEST,
        }
    }

    pub fn input_digest(&self) -> Option<Digest> {
        match self {
            Action::RunCommand { input_digest, .. }
            | Action::WriteFile { input_digest, .. }
            | Action::CopyPath { input_digest, .. }
            | Action::LinkPath { input_digest, .. }
            | Action::MaterializeHostFile { input_digest, .. }
            | Action::MaterializeHostTree { input_digest, .. }
            | Action::PreparePath { input_digest, .. }
            | Action::WriteTreeDigest { input_digest, .. }
            | Action::MergeTestCoverage { input_digest, .. }
            | Action::WriteArchive { input_digest, .. }
            | Action::ExtractArchive { input_digest, .. }
            | Action::ExtractZip { input_digest, .. }
            | Action::GitAcquire { input_digest, .. }
            | Action::FetchResponse { input_digest, .. }
            | Action::Download { input_digest, .. }
            | Action::DownloadFile { input_digest, .. } => *input_digest,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
/// Where an action runs when it is not run locally.
pub struct RemoteExecution {
    /// Named infrastructure configuration used for placement and logs.
    pub provider: String,
    /// Executor adapter. When absent, the provider name identifies the adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor: Option<String>,
    /// Provider environment reference requested for this action. A mutable
    /// image name or template label does not establish immutable identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// Account the remote work is billed and scoped to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Project the remote work is scoped to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Selected execution capabilities interpreted by target kinds.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, serde_json::Value>,
}

impl RemoteExecution {
    /// Target `provider` with every other field left at its default.
    pub fn provider(provider: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            executor: None,
            environment: None,
            account: None,
            project: None,
            properties: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download(urls: &[&str], authorization_env: Option<&str>, strip_components: u32) -> Action {
        Action::Download {
            urls: urls.iter().map(ToString::to_string).collect(),
            integrity: Integrity::new("sha256", &"ab".repeat(32)).unwrap(),
            extract: Some(ExtractFormat::TarGz),
            strip_components,
            executables: Vec::new(),
            destination: WorkspacePath::try_from("out").unwrap(),
            request_headers: BTreeMap::new(),
            authorization_env: authorization_env.map(ToString::to_string),
            input_digest: None,
            resources: crate::ResourceRequest::network(0),
        }
    }

    #[test]
    fn download_cache_key_follows_the_pin_not_the_mirrors() {
        let base = download(&["https://a.example/x.tgz"], None, 1);
        let mirrored = download(
            &["file:///home/me/cache/x.tgz", "https://b.example/x.tgz"],
            Some("TOKEN"),
            1,
        );
        assert_eq!(base.digest(), mirrored.digest());
        assert_ne!(
            base.digest(),
            download(&["https://a.example/x.tgz"], None, 0).digest()
        );
    }

    #[test]
    fn a_network_reservation_gates_admission_without_keying_the_action() {
        let base = download(&["https://a.example/x.tgz"], None, 1);
        let mut reserved = base.clone();
        reserved.reserve_network_memory(64 * 1024 * 1024);
        assert_eq!(base.digest(), reserved.digest());
        assert_eq!(base.resource_request(), &ResourceRequest::network(0));
        assert_eq!(
            reserved.resource_request(),
            &ResourceRequest::network(64 * 1024 * 1024)
        );
        let stored = serde_json::to_value(&base).unwrap();
        assert!(stored.get("resources").is_none(), "{stored}");
        let restored: Action =
            serde_json::from_value(serde_json::to_value(&reserved).unwrap()).unwrap();
        assert_eq!(restored.resource_request(), reserved.resource_request());
    }

    #[test]
    fn integrity_accepts_hex_and_sri_and_rejects_wrong_lengths() {
        use base64::Engine as _;

        let sri = Integrity::from_sri("sha1-qUqP5cyxm6YcTAhz05Hph5gvu9M=").unwrap();
        assert_eq!(sri.algorithm, IntegrityAlgorithm::Sha1);
        assert_eq!(sri.hex, "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3");
        assert_eq!(
            Integrity::new("sha256", &"AB".repeat(32)).unwrap().hex,
            "ab".repeat(32)
        );
        assert!(Integrity::new("sha256", &"ab".repeat(20)).is_err());
        assert!(Integrity::new("md5", &"ab".repeat(16)).is_err());
        assert!(Integrity::from_sri("sha512").is_err());
        let strongest = Integrity::from_sri(&format!(
            "sha1-qUqP5cyxm6YcTAhz05Hph5gvu9M= sha512-{}",
            "A".repeat(86) + "=="
        ))
        .unwrap();
        assert_eq!(strongest.algorithm, IntegrityAlgorithm::Sha512);
        let encode = |byte| base64::engine::general_purpose::STANDARD.encode([byte; 32]);
        let a = encode(1);
        let b = encode(2);
        for sri in [
            format!("sha256-{a} sha256-{b}"),
            format!("sha256-{b} sha256-{a}"),
        ] {
            assert!(Integrity::from_sri(&sri)
                .unwrap_err()
                .contains("alternatives"));
        }
        assert!(Integrity::from_sri(&format!("sha256-{a} sha256-{a}")).is_ok());
        let stronger = format!(
            "sha512-{}",
            base64::engine::general_purpose::STANDARD.encode([3; 64])
        );
        for sri in [
            format!("sha256-{a} sha256-{b} {stronger}"),
            format!("{stronger} sha256-{a} sha256-{b}"),
        ] {
            assert_eq!(
                Integrity::from_sri(&sri).unwrap(),
                Integrity::new("sha512", &"03".repeat(64)).unwrap()
            );
        }
    }

    fn action(output_symlink_mode: OutputSymlinkMode) -> Action {
        Action::RunCommand {
            argv: vec!["true".to_string()],
            env: BTreeMap::new(),
            cwd: None,
            input_digest: None,
            inputs: vec![],
            outputs: vec![WorkspacePath::try_from("out").unwrap()],
            stdout_path: None,
            stderr_path: None,
            output_symlink_mode,
            resources: ResourceRequest::default(),
            sandbox: SandboxMode::default(),
            network: NetworkPolicy::default(),
            timeout_ms: None,
            success_exit_codes: vec![0],
            remote: None,
            toolchain_guard: None,
        }
    }

    #[test]
    fn exit_policy_preserves_failures_and_normalizes_only_accepted_codes() {
        let mut action = action(OutputSymlinkMode::default());
        if let Action::RunCommand {
            success_exit_codes, ..
        } = &mut action
        {
            *success_exit_codes = vec![7];
        }
        assert_eq!(action.normalize_exit_code(7).unwrap(), 0);
        assert_eq!(action.normalize_exit_code(3).unwrap(), 3);
        assert!(matches!(
            action.normalize_exit_code(0),
            Err(crate::Error::RejectedZeroExitCode { .. })
        ));
    }

    #[test]
    fn only_exit_policies_excluding_zero_partition_legacy_action_keys() {
        for codes in [vec![0], vec![0, 7], vec![7], vec![]] {
            let mut action = action(OutputSymlinkMode::default());
            if let Action::RunCommand {
                success_exit_codes,
                remote,
                ..
            } = &mut action
            {
                *success_exit_codes = codes.clone();
                *remote = Some(Box::new(crate::RemoteExecution::provider("reapi")));
            }
            let mut encoded = ACTION_DIGEST_DOMAIN.to_vec();
            serde_json::to_writer(&mut encoded, &action).unwrap();
            let legacy = Digest::of_bytes(&encoded);
            assert_eq!(action.digest() == legacy, codes.contains(&0));
        }
    }

    #[test]
    fn a_command_is_keyed_by_the_machine_that_runs_it() {
        let host = crate::Platform::host().to_string();
        let guest = format!("linux/{}", std::env::consts::ARCH);
        let sandbox = crate::RemoteExecution::provider("microsandbox");
        let mut declared = sandbox.clone();
        declared.properties.insert(
            "platform".into(),
            serde_json::json!({"OSFamily": "linux", "Arch": "arm64"}),
        );
        for (binding, platform) in [
            (None, Some(&host)),
            (Some(crate::RemoteExecution::provider("local")), Some(&host)),
            (Some(sandbox), Some(&guest)),
            (Some(declared), None),
            (Some(crate::RemoteExecution::provider("reapi")), None),
        ] {
            let mut action = action(OutputSymlinkMode::default());
            if let Action::RunCommand { remote, .. } = &mut action {
                *remote = binding.map(Box::new);
            }
            let mut encoded = ACTION_DIGEST_DOMAIN.to_vec();
            if let Some(platform) = platform {
                encoded.extend_from_slice(platform.as_bytes());
                encoded.push(0);
            }
            serde_json::to_writer(&mut encoded, &action).unwrap();
            assert_eq!(action.digest(), Digest::of_bytes(&encoded), "{action:?}");
        }
    }

    #[test]
    fn only_zip_archives_partition_legacy_action_keys() {
        for format in [ArchiveFormat::Tar, ArchiveFormat::TarGz, ArchiveFormat::Zip] {
            let action = Action::WriteArchive {
                entries: Vec::new(),
                output: WorkspacePath::try_from("out/archive").unwrap(),
                sha256_output: None,
                uncompressed_sha256_output: None,
                format,
                input_digest: None,
            };
            let mut encoded = ACTION_DIGEST_DOMAIN.to_vec();
            serde_json::to_writer(&mut encoded, &action).unwrap();
            let legacy = Digest::of_bytes(&encoded);
            assert_eq!(action.digest() == legacy, format != ArchiveFormat::Zip);
        }
    }

    #[test]
    fn write_file_bytes_keep_the_legacy_action_key_encoding() {
        let action = Action::WriteFile {
            path: WorkspacePath::try_from("out/file").unwrap(),
            bytes: bytes::Bytes::from_static(&[0, 7, 255]),
            input_digest: None,
        };
        let encoded = serde_json::to_string(&action).unwrap();
        assert!(encoded.contains(r#""bytes":[0,7,255]"#), "{encoded}");
        assert_eq!(serde_json::from_str::<Action>(&encoded).unwrap(), action);
    }

    #[test]
    fn output_symlink_mode_changes_action_digest() {
        assert_ne!(
            action(OutputSymlinkMode::MaterializeExternal).digest(),
            action(OutputSymlinkMode::Preserve).digest()
        );
    }

    #[test]
    fn sandbox_modes_parse_from_their_public_names() {
        assert_eq!("off".parse(), Ok(SandboxMode::Off));
        assert_eq!("inputs".parse(), Ok(SandboxMode::Inputs));
        assert_eq!("copied-inputs".parse(), Ok(SandboxMode::CopiedInputs));
    }

    #[test]
    fn network_policies_parse_from_their_public_names() {
        assert_eq!("unrestricted".parse(), Ok(NetworkPolicy::Unrestricted));
        assert_eq!("deny".parse(), Ok(NetworkPolicy::Deny));
        assert_eq!("bind-only".parse(), Ok(NetworkPolicy::BindOnly));
        assert!("open".parse::<NetworkPolicy>().is_err());
    }

    #[test]
    fn default_network_policy_is_left_out_of_the_action_key() {
        // A RunCommand whose network policy is the default must serialize
        // identically to before the field existed, so old cache entries
        // stay valid.
        let base = Action::RunCommand {
            argv: vec!["true".to_string()],
            env: BTreeMap::new(),
            cwd: None,
            input_digest: None,
            inputs: vec![],
            outputs: vec![],
            stdout_path: None,
            stderr_path: None,
            output_symlink_mode: OutputSymlinkMode::default(),
            resources: ResourceRequest::default(),
            sandbox: SandboxMode::default(),
            network: NetworkPolicy::default(),
            timeout_ms: None,
            success_exit_codes: vec![0],
            remote: None,
            toolchain_guard: None,
        };
        assert!(!serde_json::to_string(&base).unwrap().contains("network"));
    }

    #[test]
    fn deny_network_policy_changes_action_digest() {
        let base = action(OutputSymlinkMode::default());
        let mut denied = base.clone();
        if let Action::RunCommand { network, .. } = &mut denied {
            *network = NetworkPolicy::Deny;
        }
        assert_ne!(base.digest(), denied.digest());
    }

    #[test]
    fn bind_only_requires_original_path_confinement_and_owned_outputs() {
        for sandbox in [
            SandboxMode::Off,
            SandboxMode::Inputs,
            SandboxMode::CopiedInputs,
            SandboxMode::ReadOnlyWorkspace,
        ] {
            for piped in [false, true] {
                let mut requested = action(OutputSymlinkMode::default());
                if let Action::RunCommand {
                    network,
                    sandbox: mode,
                    stdout_path,
                    outputs,
                    ..
                } = &mut requested
                {
                    *network = NetworkPolicy::BindOnly;
                    *mode = sandbox;
                    *outputs = vec![WorkspacePath::try_from(".struo/out/metadata").unwrap()];
                    if piped {
                        *stdout_path = Some(Box::new(
                            WorkspacePath::try_from(".struo/out/metadata").unwrap(),
                        ));
                    }
                }
                assert_eq!(
                    requested.validate_execution_policy().is_ok(),
                    sandbox == SandboxMode::ReadOnlyWorkspace
                );
            }
        }
    }

    #[test]
    fn confined_outputs_cannot_overlap_pipe_destinations() {
        for (file, pipe) in [
            (".struo/out/tree", ".struo/out/tree/log"),
            (".struo/out/tree/log", ".struo/out/tree"),
        ] {
            let mut requested = action(OutputSymlinkMode::default());
            if let Action::RunCommand {
                network,
                sandbox,
                outputs,
                stdout_path,
                ..
            } = &mut requested
            {
                *network = NetworkPolicy::Deny;
                *sandbox = SandboxMode::ReadOnlyWorkspace;
                *outputs = vec![
                    WorkspacePath::try_from(file).unwrap(),
                    WorkspacePath::try_from(pipe).unwrap(),
                ];
                *stdout_path = Some(Box::new(WorkspacePath::try_from(pipe).unwrap()));
            }
            assert!(
                requested.validate_execution_policy().is_err(),
                "accepted {file} and {pipe}"
            );
        }
    }

    #[test]
    fn private_paths_require_confinement() {
        for field in ["argv", "env", "cwd"] {
            let mut requested = action(OutputSymlinkMode::default());
            if let Action::RunCommand { argv, env, cwd, .. } = &mut requested {
                let private = crate::private_path("work").unwrap();
                match field {
                    "argv" => argv.push(private),
                    "env" => {
                        env.insert("OUTPUT".into(), private);
                    }
                    _ => *cwd = Some(WorkspacePath::try_from(private.as_str()).unwrap()),
                }
            }
            assert!(
                requested.validate_execution_policy().is_err(),
                "accepted private {field}"
            );
        }
    }

    #[test]
    fn stream_redirection_changes_action_digest() {
        let base = action(OutputSymlinkMode::default());
        let mut with_stdout = base.clone();
        if let Action::RunCommand { stdout_path, .. } = &mut with_stdout {
            *stdout_path = Some(Box::new(WorkspacePath::try_from("out.log").unwrap()));
        }
        let mut with_stderr = base.clone();
        if let Action::RunCommand { stderr_path, .. } = &mut with_stderr {
            *stderr_path = Some(Box::new(WorkspacePath::try_from("out.log").unwrap()));
        }
        assert_ne!(base.digest(), with_stdout.digest());
        assert_ne!(base.digest(), with_stderr.digest());
        assert_ne!(with_stdout.digest(), with_stderr.digest());
    }

    #[test]
    fn accepted_exit_codes_change_action_digest() {
        let base = action(OutputSymlinkMode::default());
        let mut accepts_findings = base.clone();
        if let Action::RunCommand {
            success_exit_codes, ..
        } = &mut accepts_findings
        {
            *success_exit_codes = vec![0, 1];
        }
        assert_ne!(base.digest(), accepts_findings.digest());
    }

    #[test]
    fn declared_environment_value_changes_action_digest() {
        let mut first = action(OutputSymlinkMode::default());
        let Action::RunCommand { env, .. } = &mut first else {
            unreachable!();
        };
        env.insert("TOOL_LIBRARY_PATH".into(), "/tools/v1/lib".into());
        let mut second = first.clone();
        let Action::RunCommand { env, .. } = &mut second else {
            unreachable!();
        };
        env.insert("TOOL_LIBRARY_PATH".into(), "/tools/v2/lib".into());
        assert_ne!(first.digest(), second.digest());
    }

    #[test]
    fn remote_environment_changes_action_digest() {
        let mut first = action(OutputSymlinkMode::default());
        let mut second = first.clone();
        if let Action::RunCommand { remote, .. } = &mut first {
            *remote = Some(Box::new(RemoteExecution {
                provider: "remote_tests".to_string(),
                executor: Some("microsandbox".to_string()),
                environment: Some("node:22.18.0-alpine".to_string()),
                account: None,
                project: None,
                properties: BTreeMap::new(),
            }));
        }
        if let Action::RunCommand { remote, .. } = &mut second {
            *remote = Some(Box::new(RemoteExecution {
                provider: "remote_tests".to_string(),
                executor: Some("microsandbox".to_string()),
                environment: Some("node:24.4.1-alpine".to_string()),
                account: None,
                project: None,
                properties: BTreeMap::new(),
            }));
        }

        assert_ne!(first.digest(), second.digest());
    }

    #[test]
    fn remote_properties_are_legacy_defaulted_and_partition_command_identity() {
        let binding: RemoteExecution = serde_json::from_str(r#"{"provider":"workers"}"#).unwrap();
        assert!(binding.properties.is_empty());
        assert_eq!(
            serde_json::to_value(&binding).unwrap(),
            serde_json::json!({"provider": "workers"})
        );
        let mut first = action(OutputSymlinkMode::default());
        if let Action::RunCommand { remote, .. } = &mut first {
            *remote = Some(Box::new(binding));
        }
        let mut second = first.clone();
        if let Action::RunCommand {
            remote: Some(binding),
            ..
        } = &mut second
        {
            binding.properties.insert(
                "tools".into(),
                serde_json::json!({"compiler": "/worker/tool", "version": 2}),
            );
        }
        assert_ne!(first.digest(), second.digest());
        let decoded: Action =
            serde_json::from_value(serde_json::to_value(&second).unwrap()).unwrap();
        assert_eq!(decoded.digest(), second.digest());
    }

    #[test]
    fn host_snapshot_keys_ignore_source_location_but_not_content_or_mode() {
        let file = |source: &str, sha: &str, mode: Option<u32>| Action::MaterializeHostFile {
            source: PathBuf::from(source),
            source_sha256: sha.to_string(),
            source_mode: mode,
            destination: WorkspacePath::try_from("out/tool").unwrap(),
            input_digest: None,
        };
        let tree = |source: &str, sha: &str| Action::MaterializeHostTree {
            source: PathBuf::from(source),
            source_sha256: sha.to_string(),
            destination: WorkspacePath::try_from("out/repo").unwrap(),
            input_digest: None,
        };
        let base = file("/one/external/tool", "aa", Some(0o100_755)).digest();
        assert_eq!(
            base,
            file("/two/deeper/external/tool", "aa", Some(0o100_755)).digest()
        );
        assert_ne!(
            base,
            file("/one/external/tool", "aa", Some(0o100_644)).digest()
        );
        assert_ne!(
            base,
            file("/one/external/tool", "bb", Some(0o100_755)).digest()
        );
        assert_eq!(
            tree("/one/repo", "aa").digest(),
            tree("/two/repo", "aa").digest()
        );
        assert_ne!(
            tree("/one/repo", "aa").digest(),
            tree("/one/repo", "bb").digest()
        );
    }
}
