//! Running one command under the guard: locate, check, run, recheck and
//! normalize.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::evidence::root_digest;
use crate::locate::{locate, locate_within, Candidate};
use crate::manifest::{Manifest, Measurement, Root};
use crate::marker::{Marker, MarkerCode, RootObservation};
use crate::normalize::Spellings;
use crate::stat::{measure_stable, stat_fingerprint};
use crate::{placeholder, PLACEHOLDER_PREFIX, PROTOCOL};

/// Why the guard, not the command, decided the outcome.
pub type RunError = Marker;

/// A root the check accepted.
struct Accepted<'a> {
    root: &'a Root,
    candidate: Candidate,
    /// The settled metadata fingerprint the evidence had when it was
    /// accepted, so the recheck can skip hashing when it is unchanged.
    stat: Option<String>,
}

/// Run `argv` under `manifest` and return the command's exit status, or the
/// marker that decides the outcome instead. Relative `outputs` and
/// `normalize` paths resolve against `output_root`.
pub fn run(manifest: &Manifest, output_root: &Path, argv: &[String]) -> Result<i32, RunError> {
    let resolve = |paths: &[PathBuf]| -> Vec<PathBuf> {
        paths.iter().map(|path| output_root.join(path)).collect()
    };
    let manifest = &Manifest {
        outputs: resolve(&manifest.outputs),
        normalize: resolve(&manifest.normalize),
        ..manifest.clone()
    };
    if manifest.protocol != PROTOCOL {
        return Err(guard_error(format!(
            "the manifest uses guard protocol {}, and this guard implements {PROTOCOL}",
            manifest.protocol
        )));
    }
    let mut measured = Vec::new();
    let accepted = check(manifest, &mut measured);
    if let Some(path) = &manifest.measurements {
        if !measured.is_empty() {
            let _ = serde_json::to_vec(&measured).map(|bytes| std::fs::write(path, bytes));
        }
    }
    let accepted = accepted?;
    let paths: BTreeMap<String, PathBuf> = accepted
        .iter()
        .map(|accepted| {
            (
                placeholder(&accepted.root.instance, &accepted.root.root),
                accepted.candidate.real.clone(),
            )
        })
        .collect();
    let expanded = argv
        .iter()
        .map(|value| expand(value, &paths))
        .collect::<Result<Vec<_>, _>>()?;
    let (program, arguments) = expanded
        .split_first()
        .ok_or_else(|| guard_error("the guard needs a command to run".into()))?;
    let mut command = Command::new(program);
    command.args(arguments);
    for (name, value) in std::env::vars_os() {
        if let Some(value) = value.to_str().filter(|v| v.contains(PLACEHOLDER_PREFIX)) {
            command.env(name, expand(value, &paths)?);
        }
    }
    for (name, value) in &manifest.action_env {
        match value {
            Some(value) => command.env(name, expand(value, &paths)?),
            None => command.env_remove(name),
        };
    }
    let scratch = if manifest.scratch_tmpdir || manifest.scratch_home {
        let scratch =
            scratch_dir().map_err(|error| io_error("creating a scratch directory", &error))?;
        for (wanted, name) in [
            (manifest.scratch_tmpdir, "TMPDIR"),
            (manifest.scratch_home, "HOME"),
        ] {
            if wanted {
                let dir = scratch.join(name.to_ascii_lowercase());
                std::fs::create_dir(&dir)
                    .map_err(|error| io_error(&format!("creating {name}"), &error))?;
                command.env(name, dir);
            }
        }
        Some(scratch)
    } else {
        None
    };
    let status = command.status();
    if let Some(scratch) = scratch {
        let _ = std::fs::remove_dir_all(scratch);
    }
    let status = status.map_err(|error| io_error(&format!("starting `{program}`"), &error))?;

    let changed = recheck(&accepted);
    if !changed.is_empty() {
        delete_outputs(manifest);
        return Err(Marker {
            protocol: PROTOCOL,
            code: MarkerCode::ToolchainChanged,
            message: "the toolchain installation changed while the command ran, so its outputs were deleted".into(),
            roots: changed,
            outputs: Vec::new(),
        });
    }
    if manifest.relocatable && status.success() {
        normalize(manifest, &accepted, argv)?;
    }
    Ok(exit_code(status))
}

/// Pick, for every root, an installation whose evidence matches: first a
/// verified one whose metadata is unchanged, without hashing, and otherwise
/// the first candidate whose contents hash to the expected digest. Every
/// installation hashed with a stable fingerprint lands in `measured`.
fn check<'a>(
    manifest: &'a Manifest,
    measured: &mut Vec<Measurement>,
) -> Result<Vec<Accepted<'a>>, RunError> {
    let mut accepted: Vec<Accepted<'a>> = Vec::new();
    let mut unmatched = Vec::new();
    for root in located_first(&manifest.roots)? {
        let Some(expected) = root.digest.as_deref() else {
            return Err(guard_error(format!(
                "root `{}` of `{}` has no expected digest",
                root.root, root.instance
            )));
        };
        let located = match &root.within {
            None => locate(root).map_err(|error| io_error("locating roots", &error))?,
            Some(within) => match accepted.iter().find(|parent| {
                parent.root.instance == root.instance && parent.root.root == within.root
            }) {
                Some(parent) => locate_within(root, &parent.candidate.path, &parent.candidate.real)
                    .map_err(|error| io_error("locating roots", &error))?
                    .into_iter()
                    .collect(),
                None => Vec::new(),
            },
        };
        if let Some(found) = verified_candidate(root, expected, &located) {
            accepted.push(found);
            continue;
        }
        let mut candidates = Vec::new();
        let mut matched = None;
        for (path, real) in located {
            let (digest, stat) = measure_stable(&real, &root.entries)
                .map_err(|error| io_error(&format!("digesting `{}`", real.display()), &error))?;
            if let Some(stat) = &stat {
                measured.push(Measurement {
                    real: real.clone(),
                    entries: root.entries.clone(),
                    stat: stat.clone(),
                    digest: digest.clone(),
                });
            }
            let candidate = Candidate {
                path,
                real,
                digest,
                within: None,
                files: BTreeMap::new(),
            };
            if candidate.digest == expected {
                matched = Some((candidate, stat));
                break;
            }
            candidates.push(candidate);
        }
        match matched {
            Some((candidate, stat)) => accepted.push(Accepted {
                root,
                candidate,
                stat,
            }),
            None => unmatched.push(RootObservation {
                instance: root.instance.clone(),
                root: root.root.clone(),
                expected: Some(expected.to_string()),
                candidates,
            }),
        }
    }
    if unmatched.is_empty() {
        Ok(accepted)
    } else {
        Err(Marker {
            protocol: PROTOCOL,
            code: MarkerCode::ToolchainUnavailable,
            message: "no installation on this host matches the toolchain evidence the facts record expects".into(),
            roots: unmatched,
            outputs: Vec::new(),
        })
    }
}

/// `roots` ordered so every root comes after the root it lies inside.
fn located_first(roots: &[Root]) -> Result<Vec<&Root>, RunError> {
    let mut ordered: Vec<&Root> = Vec::with_capacity(roots.len());
    let mut pending: Vec<&Root> = roots.iter().collect();
    while !pending.is_empty() {
        let before = pending.len();
        pending.retain(|root| {
            let ready = root.within.as_ref().is_none_or(|within| {
                ordered
                    .iter()
                    .any(|parent| parent.instance == root.instance && parent.root == within.root)
            });
            if ready {
                ordered.push(root);
            }
            !ready
        });
        if pending.len() == before {
            return Err(guard_error(format!(
                "root `{}` of `{}` lies inside a root the manifest does not list, or inside itself",
                pending[0].root, pending[0].instance
            )));
        }
    }
    Ok(ordered)
}

/// A located installation the manifest vouches for whose metadata has not
/// changed since it was hashed.
fn verified_candidate<'a>(
    root: &'a Root,
    expected: &str,
    located: &[(PathBuf, PathBuf)],
) -> Option<Accepted<'a>> {
    located.iter().find_map(|(path, real)| {
        let verified = root
            .verified
            .iter()
            .find(|verified| verified.real == *real)?;
        let stat = stat_fingerprint(real, &root.entries).ok().flatten()?;
        (stat == verified.stat).then(|| Accepted {
            root,
            candidate: Candidate {
                path: path.clone(),
                real: real.clone(),
                digest: expected.to_string(),
                within: None,
                files: BTreeMap::new(),
            },
            stat: Some(stat),
        })
    })
}

/// Roots whose evidence no longer matches what the check accepted. An
/// unchanged settled fingerprint proves that without reading contents.
fn recheck(accepted: &[Accepted<'_>]) -> Vec<RootObservation> {
    accepted
        .iter()
        .filter_map(|accepted| {
            let real = &accepted.candidate.real;
            if accepted.stat.is_some()
                && stat_fingerprint(real, &accepted.root.entries)
                    .ok()
                    .flatten()
                    == accepted.stat
            {
                return None;
            }
            let digest = root_digest(real, &accepted.root.entries)
                .unwrap_or_else(|error| format!("unreadable: {error}"));
            (digest != accepted.candidate.digest).then(|| RootObservation {
                instance: accepted.root.instance.clone(),
                root: accepted.root.root.clone(),
                expected: Some(accepted.candidate.digest.clone()),
                candidates: vec![Candidate {
                    digest,
                    ..accepted.candidate.clone()
                }],
            })
        })
        .collect()
}

/// Fail when an output holds a host spelling of a root the command
/// referenced, after rewriting the outputs the manifest lets it rewrite.
fn normalize(
    manifest: &Manifest,
    accepted: &[Accepted<'_>],
    argv: &[String],
) -> Result<(), RunError> {
    let referenced = |marker: &str| {
        argv.iter().any(|value| value.contains(marker))
            || manifest
                .action_env
                .values()
                .flatten()
                .any(|value| value.contains(marker))
            || std::env::vars_os()
                .any(|(_, value)| value.to_str().is_some_and(|value| value.contains(marker)))
    };
    let mut spellings = Vec::new();
    for accepted in accepted {
        let root = accepted.root;
        let marker = placeholder(&root.instance, &root.root);
        if !referenced(&marker) {
            continue;
        }
        let candidate = &accepted.candidate;
        let mut root_spellings = vec![candidate.path.clone(), candidate.real.clone()];
        if let Some(value) = root.env.as_deref().and_then(std::env::var_os) {
            root_spellings.push(PathBuf::from(value));
        }
        for spelling in root_spellings {
            for ancestor in ancestors(root, &spelling) {
                spellings.push((path_bytes(&ancestor), None));
            }
            spellings.push((path_bytes(&spelling), Some(marker.clone())));
        }
    }
    spellings.sort();
    spellings.dedup();
    let Some(spellings) =
        Spellings::new(spellings).map_err(|error| io_error("scanning outputs", &error))?
    else {
        return Ok(());
    };
    let mut leaked = Vec::new();
    for output in &manifest.outputs {
        let rewrite = manifest.normalize.contains(output);
        leaked.extend(
            spellings
                .leaks(output, rewrite)
                .map_err(|error| io_error(&format!("scanning `{}`", output.display()), &error))?,
        );
    }
    if leaked.is_empty() {
        return Ok(());
    }
    delete_outputs(manifest);
    Err(Marker {
        protocol: PROTOCOL,
        code: MarkerCode::ToolchainPathLeak,
        message: "a relocatable action wrote the host path of a toolchain root into its outputs, so they were deleted; leave the path out or list the output in normalize_roots".into(),
        roots: Vec::new(),
        outputs: leaked,
    })
}

/// Directories between the fixed base of the root's locate globs and
/// `spelling`, excluding both. They have no placeholder.
fn ancestors(root: &Root, spelling: &Path) -> Vec<PathBuf> {
    let base = root
        .candidates
        .iter()
        .map(|pattern| {
            Path::new(pattern)
                .components()
                .take_while(|part| !part.as_os_str().to_string_lossy().contains(['*', '?', '[']))
                .collect::<PathBuf>()
        })
        .filter(|base| spelling.starts_with(base) && spelling != base)
        .max_by_key(|base| base.components().count());
    let Some(base) = base else {
        return Vec::new();
    };
    spelling
        .ancestors()
        .skip(1)
        .take_while(|ancestor| *ancestor != base && ancestor.starts_with(&base))
        .map(Path::to_path_buf)
        .collect()
}

fn expand(value: &str, paths: &BTreeMap<String, PathBuf>) -> Result<String, RunError> {
    let mut expanded = value.to_string();
    for (marker, path) in paths {
        if expanded.contains(marker.as_str()) {
            let path = path.to_str().ok_or_else(|| {
                guard_error(format!(
                    "toolchain root `{}` is not valid UTF-8",
                    path.display()
                ))
            })?;
            expanded = expanded.replace(marker.as_str(), path);
        }
    }
    if let Some(start) = expanded.find(PLACEHOLDER_PREFIX) {
        let rest = &expanded[start..];
        let end = rest.find("}}").map_or(rest.len(), |end| end + 2);
        return Err(guard_error(format!(
            "the command names `{}`, which is not a root in the guard's manifest",
            &rest[..end]
        )));
    }
    Ok(expanded)
}

fn delete_outputs(manifest: &Manifest) {
    for output in &manifest.outputs {
        let _ = match std::fs::symlink_metadata(output) {
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(output),
            Ok(_) => std::fs::remove_file(output),
            Err(_) => Ok(()),
        };
    }
}

fn scratch_dir() -> io::Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "struo-toolchain-guard-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

fn path_bytes(path: &Path) -> Vec<u8> {
    path.as_os_str().as_encoded_bytes().to_vec()
}

#[cfg(unix)]
fn exit_code(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}

#[cfg(not(unix))]
fn exit_code(status: std::process::ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}

fn guard_error(message: String) -> RunError {
    Marker {
        protocol: PROTOCOL,
        code: MarkerCode::ToolchainGuardError,
        message,
        roots: Vec::new(),
        outputs: Vec::new(),
    }
}

fn io_error(what: &str, error: &io::Error) -> RunError {
    guard_error(format!("{what}: {error}"))
}
