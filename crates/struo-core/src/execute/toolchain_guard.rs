//! Running a command that names toolchain roots under `struo-toolchain-guard`
//! on the local host.
//!
//! The guard is a separate binary that Struo installs next to its own
//! executable; `STRUO_TOOLCHAIN_GUARD` names another location. It wraps the command, so the process group, timeout and
//! output capture of the local executor apply to it unchanged. When the guard
//! decides the outcome it writes a marker, which takes precedence over
//! whatever the command produced.
//!
//! This process supervises the guard. It hashes each installation once,
//! remembers the digest with the metadata fingerprint the evidence had, and
//! hands that pair to every later guard run as a `verified` hint. The guard
//! then only compares metadata before and after the command, and hashes
//! contents again only when the metadata moved, reporting what it hashed.
//! The hints live in this process's memory, which the commands it runs
//! cannot write. A report is only a request to forget: the command could
//! have written it, so this process hashes the installation itself before
//! the next action, and a forged report costs one hash.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::toolchain_guard::{
    locate, measure_stable, Entry, Manifest, Marker, MarkerCode, Measurement, Root, Verified,
};
use crate::{command_path, Error, Result, WorkspacePath, EXECUTION_ROOT_MARKER};

/// The guard's file name.
fn binary_name() -> String {
    format!("struo-toolchain-guard{}", std::env::consts::EXE_SUFFIX)
}

/// The guard named by `STRUO_TOOLCHAIN_GUARD`, or else the one installed
/// next to the running executable.
fn binary() -> Result<PathBuf> {
    let unavailable = |reason: String| Error::ToolchainGuardUnavailable { reason };
    if let Some(path) = std::env::var_os("STRUO_TOOLCHAIN_GUARD") {
        let path = PathBuf::from(path);
        return if path.is_absolute() && path.is_file() {
            Ok(path)
        } else {
            Err(unavailable(format!(
                "STRUO_TOOLCHAIN_GUARD names `{}`, which is not an absolute path to a file",
                path.display()
            )))
        };
    }
    let exe = struo_host_tree::program::code()
        .map_err(|error| unavailable(format!("cannot find the running executable: {error}")))?;
    exe.parent()
        .map(|dir| dir.join(binary_name()))
        .filter(|candidate| candidate.is_file())
        .ok_or_else(|| {
            unavailable(format!(
                "`{}` is not installed next to `{}`; install it from the same Struo release, or set STRUO_TOOLCHAIN_GUARD to its path",
                binary_name(),
                exe.display()
            ))
        })
}

/// A command wrapped by the guard, with the private directory that holds its
/// manifest and marker.
pub(super) struct Guarded {
    dir: tempfile::TempDir,
    pub(super) argv: Vec<String>,
}

impl Guarded {
    /// Wrap `argv` so the guard checks `manifest`. The action's declared
    /// outputs become the outputs the guard deletes or scans; they resolve
    /// against the execution root, so sandboxed runs work the same way.
    pub(super) async fn prepare(
        manifest: &Manifest,
        argv: &[String],
        outputs: &[WorkspacePath],
    ) -> Result<Self> {
        let program = binary()?;
        let dir = tempfile::Builder::new()
            .prefix("struo-toolchain-guard-")
            .tempdir()
            .map_err(|error| guard_error(&format!("creating its directory: {error}")))?;
        let roots = manifest.roots.clone();
        let roots = tokio::task::spawn_blocking(move || roots.into_iter().map(hinted).collect())
            .await
            .map_err(|error| guard_error(&format!("verifying installations: {error}")))?;
        let manifest = Manifest {
            roots,
            outputs: outputs.iter().map(|path| path.as_str().into()).collect(),
            measurements: Some(dir.path().join("measured.json")),
            ..manifest.clone()
        };
        let manifest_path = dir.path().join("manifest.json");
        let bytes = serde_json::to_vec(&manifest)
            .map_err(|error| guard_error(&format!("encoding its manifest: {error}")))?;
        std::fs::write(&manifest_path, bytes)
            .map_err(|error| guard_error(&format!("writing its manifest: {error}")))?;
        let mut wrapped = vec![
            command_path(&program),
            "run".into(),
            command_path(&manifest_path),
            command_path(&dir.path().join("marker.json")),
            EXECUTION_ROOT_MARKER.into(),
            "--".into(),
        ];
        wrapped.extend(argv.iter().cloned());
        Ok(Self { dir, argv: wrapped })
    }

    /// The guard's verdict, which overrides the command's result.
    pub(super) fn verdict(&self) -> Result<()> {
        if let Ok(bytes) = std::fs::read(self.dir.path().join("measured.json")) {
            if let Ok(measured) = serde_json::from_slice::<Vec<Measurement>>(&bytes) {
                for measurement in measured {
                    let slot = slot(measurement.real, &measurement.entries);
                    let mut known = lock(&slot);
                    if known
                        .as_ref()
                        .is_some_and(|known| known.stat != measurement.stat)
                    {
                        *known = None;
                    }
                }
            }
        }
        match Marker::read(&self.dir.path().join("marker.json")) {
            Ok(None) => Ok(()),
            Ok(Some(marker)) => Err(Error::ToolchainGuard {
                code: marker.code.as_str(),
                message: describe(&marker),
            }),
            Err(error) => Err(guard_error(&format!("reading its marker: {error}"))),
        }
    }
}

/// The marker's message with what the guard observed, so a mismatch can be
/// fixed without rerunning anything.
pub(crate) fn describe(marker: &Marker) -> String {
    let mut message = marker.message.clone();
    for root in &marker.roots {
        let found = if root.candidates.is_empty() {
            "no installation found".to_string()
        } else {
            root.candidates
                .iter()
                .map(|candidate| format!("`{}` has {}", candidate.real.display(), candidate.digest))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let expected = root.expected.as_deref().unwrap_or("nothing");
        let _ = write!(
            message,
            "; root `{}` of `{}` expects {expected}: {found}",
            root.root, root.instance
        );
    }
    if marker.code == MarkerCode::ToolchainPathLeak {
        let outputs: Vec<_> = marker
            .outputs
            .iter()
            .map(|path| format!("`{}`", path.display()))
            .collect();
        let _ = write!(message, "; outputs: {}", outputs.join(", "));
    }
    message
}

fn guard_error(message: &str) -> Error {
    Error::ToolchainGuard {
        code: MarkerCode::ToolchainGuardError.as_str(),
        message: format!("the toolchain guard failed {message}"),
    }
}

/// An installation's content digest and the metadata fingerprint its
/// evidence had while it was hashed.
struct Known {
    stat: String,
    digest: String,
}

type Slot = Arc<Mutex<Option<Known>>>;

/// Slots keyed by an installation's real path and its sorted evidence.
type Slots = Mutex<BTreeMap<(PathBuf, Vec<Entry>), Slot>>;

/// The slot for an installation's evidence, shared by every action in this
/// process. Holding its lock while hashing makes verification single-flight.
fn slot(real: PathBuf, entries: &[Entry]) -> Slot {
    static SLOTS: OnceLock<Slots> = OnceLock::new();
    let mut entries = entries.to_vec();
    entries.sort();
    entries.dedup();
    lock(SLOTS.get_or_init(Mutex::default))
        .entry((real, entries))
        .or_default()
        .clone()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The first located installation of `root` known to hold its expected
/// digest, with the metadata fingerprint its evidence had when that has
/// settled, hashing installations this process has not seen yet. Only
/// settled results are remembered. Errors count as no match; the guard
/// reports them itself.
fn verified(root: &Root) -> Option<(PathBuf, Option<String>)> {
    let expected = root.digest.as_deref()?;
    for (_, real) in locate(root).ok()? {
        let slot = slot(real.clone(), &root.entries);
        let mut known = lock(&slot);
        if known.is_none() {
            match measure_stable(&real, &root.entries) {
                Ok((digest, Some(stat))) => *known = Some(Known { stat, digest }),
                Ok((digest, None)) if digest == expected => return Some((real, None)),
                _ => continue,
            }
        }
        if let Some(known) = known.as_ref().filter(|known| known.digest == expected) {
            return Some((real, Some(known.stat.clone())));
        }
    }
    None
}

/// `root` with a `verified` hint when an installation with a settled
/// fingerprint holds its digest.
fn hinted(mut root: Root) -> Root {
    if let Some((real, Some(stat))) = verified(&root) {
        root.verified = vec![Verified { real, stat }];
    }
    root
}

/// The installation on this host that holds `root`'s expected digest, if
/// any. Blocks while it hashes installations this process has not seen.
pub(crate) fn verified_installation(root: &Root) -> Option<PathBuf> {
    verified(root).map(|(real, _)| real)
}
