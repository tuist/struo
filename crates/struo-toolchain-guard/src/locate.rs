//! Finding each root's candidate installations and measuring them.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::evidence::{checked_relative, invalid, root_digest};
use crate::manifest::Root;

/// The largest file `measure` returns the text of.
pub const MAX_READ_BYTES: u64 = 1024 * 1024;

/// One location where a root might be installed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Candidate {
    /// The spelling the locate rule produced.
    pub path: PathBuf,
    /// The real path, with every symlink resolved.
    pub real: PathBuf,
    /// The evidence digest of the installation there. [`survey`] leaves it
    /// empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub digest: String,
    /// For a root found inside another root, the real path of the
    /// candidate of that root it was found in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<PathBuf>,
    /// The text of each file the root asks `measure` to read, by
    /// root-relative path. A file that is missing, outside the root, larger
    /// than [`MAX_READ_BYTES`] or not UTF-8 is left out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, String>,
}

/// Every candidate the guard found for one root.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeasuredRoot {
    pub instance: String,
    pub root: String,
    pub candidates: Vec<Candidate>,
}

/// Candidate locations of `root` in order: the environment variable, then
/// each glob's matches sorted. Locations that resolve to the same real path
/// appear once, under the first spelling found. A root found `within`
/// another root has no locations of its own; see [`locate_within`].
pub fn locate(root: &Root) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    if root.within.is_some() {
        return Err(invalid(format!(
            "root `{}` lies inside another root, so it is located from that root's installation",
            root.root
        )));
    }
    let mut found: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut push = |path: PathBuf| {
        if let Ok(real) = std::fs::canonicalize(&path) {
            if real.is_dir() && !found.iter().any(|(_, seen)| *seen == real) {
                found.push((path, real));
            }
        }
    };
    if let Some(value) = root.env.as_deref().and_then(std::env::var_os) {
        let path = PathBuf::from(value);
        if path.is_absolute() {
            push(path);
        }
    }
    for pattern in &root.candidates {
        if !Path::new(pattern).is_absolute() {
            return Err(invalid(format!(
                "locate candidate `{pattern}` of root `{}` must be absolute",
                root.root
            )));
        }
        let mut matches = glob::glob(pattern)
            .map_err(|error| invalid(error.to_string()))?
            .filter_map(Result::ok)
            .collect::<Vec<_>>();
        matches.sort();
        for path in matches {
            push(path);
        }
    }
    Ok(found)
}

/// The location of `root` inside the installation of its containing root,
/// which was found at `path` with real path `real`. `None` when nothing is
/// there.
pub fn locate_within(
    root: &Root,
    path: &Path,
    real: &Path,
) -> io::Result<Option<(PathBuf, PathBuf)>> {
    let Some(within) = &root.within else {
        return Err(invalid(format!(
            "root `{}` is not located inside another root",
            root.root
        )));
    };
    let relative = checked_relative(&within.path)?;
    let path = path.join(relative);
    Ok(std::fs::canonicalize(real.join(relative))
        .ok()
        .filter(|found| found.is_dir())
        .map(|found| (path, found)))
}

/// Every candidate of every root in `roots`, with its evidence digest and
/// the files the root asks to read. A root found inside another root has
/// one candidate for each candidate of that root, which must come earlier.
pub fn measure(roots: &[Root]) -> io::Result<Vec<MeasuredRoot>> {
    let mut measured = survey(roots)?;
    for (root, found) in roots.iter().zip(&mut measured) {
        for candidate in &mut found.candidates {
            candidate.digest = root_digest(&candidate.real, &root.entries)?;
        }
    }
    Ok(measured)
}

/// Like [`measure`] without hashing any evidence, so a caller can choose
/// among candidates by the files they hold and hash only the one it picks.
pub fn survey(roots: &[Root]) -> io::Result<Vec<MeasuredRoot>> {
    let mut measured: Vec<MeasuredRoot> = Vec::with_capacity(roots.len());
    for root in roots {
        let located = match &root.within {
            None => locate(root)?
                .into_iter()
                .map(|(path, real)| (path, real, None))
                .collect::<Vec<_>>(),
            Some(within) => {
                let parent = measured
                    .iter()
                    .find(|parent| parent.instance == root.instance && parent.root == within.root)
                    .ok_or_else(|| {
                        invalid(format!(
                            "root `{}` lies inside root `{}`, which must be measured before it",
                            root.root, within.root
                        ))
                    })?;
                let mut located = Vec::new();
                for candidate in &parent.candidates {
                    if let Some((path, real)) =
                        locate_within(root, &candidate.path, &candidate.real)?
                    {
                        located.push((path, real, Some(candidate.real.clone())));
                    }
                }
                located
            }
        };
        let candidates = located
            .into_iter()
            .map(|(path, real, within)| {
                Ok(Candidate {
                    digest: String::new(),
                    files: read_files(&real, &root.read)?,
                    path,
                    real,
                    within,
                })
            })
            .collect::<io::Result<_>>()?;
        measured.push(MeasuredRoot {
            instance: root.instance.clone(),
            root: root.root.clone(),
            candidates,
        });
    }
    Ok(measured)
}

fn read_files(real: &Path, paths: &[String]) -> io::Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    for path in paths {
        let file = real.join(checked_relative(path)?);
        let Ok(resolved) = std::fs::canonicalize(&file) else {
            continue;
        };
        if !resolved.starts_with(real) || !resolved.is_file() {
            continue;
        }
        if std::fs::metadata(&resolved)?.len() > MAX_READ_BYTES {
            continue;
        }
        if let Ok(text) = String::from_utf8(std::fs::read(&resolved)?) {
            files.insert(path.clone(), text);
        }
    }
    Ok(files)
}
