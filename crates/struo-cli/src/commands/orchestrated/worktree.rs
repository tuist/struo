//! What a worktree holds, and the archive that brings a copy up to date.
//!
//! A snapshot lists every file Git does not ignore, tracked or not, with a
//! digest of its content. Two snapshots name the files to send and the paths
//! to remove, so a copy ends up with exactly the sender's files while build
//! products it created itself stay.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read as _, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

/// Archive member that holds the [`Header`], always the first.
const HEADER: &str = ".struo-worktree.json";
/// Archive directory that holds the files, apart from the header.
const FILES: &str = "files";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Entry {
    File {
        digest: String,
        executable: bool,
    },
    Link {
        target: String,
    },
    /// A directory with nothing in it. Git has none, but a build can leave one.
    Directory,
}

/// Every mirrored path, relative to the root and separated by `/`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Snapshot(pub BTreeMap<String, Entry>);

/// What an archive changes, and which copy it applies to.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Header {
    /// Identity of the snapshot the copy must hold. `None` replaces any copy.
    pub base: Option<String>,
    /// Entries that are new or differ from the base.
    pub changed: Snapshot,
    /// Paths of the base that are gone.
    pub removed: Vec<String>,
}

/// Untracked files left out because their names say they hold a credential.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Withheld(pub Vec<String>);

impl Snapshot {
    /// Read the worktree at `root`. `include` names untracked files to send
    /// although they look like credentials.
    pub(super) fn read(root: &Path, include: &BTreeSet<String>) -> Result<(Self, Withheld)> {
        let mut entries = BTreeMap::new();
        let mut withheld = Withheld::default();
        collect(root, "", include, &mut entries, &mut withheld)?;
        Ok((Self(entries), withheld))
    }

    /// Everything below `root`, for a directory of build outputs.
    pub(super) fn walk(root: &Path) -> Result<Self> {
        let mut entries = BTreeMap::new();
        if root.is_dir() {
            walk(root, "", &mut entries)?;
        }
        Ok(Self(entries))
    }

    /// The snapshot `state` records, when `root` still holds exactly its files.
    /// Other files below `root` do not matter.
    pub(super) fn still_held(root: &Path, state: &Path) -> Option<Self> {
        let held: Self = serde_json::from_slice(&fs::read(state).ok()?).ok()?;
        let intact = held.0.iter().all(|(path, entry)| {
            let absolute = root.join(path);
            fs::symlink_metadata(&absolute).is_ok_and(|metadata| match entry {
                Entry::Directory => metadata.is_dir(),
                entry => {
                    read_entry(&absolute, &metadata).is_ok_and(|now| now.as_ref() == Some(entry))
                }
            })
        });
        intact.then_some(held)
    }

    pub(super) fn identity(&self) -> String {
        let bytes = serde_json::to_vec(self).expect("a snapshot serializes");
        blake3::hash(&bytes).to_hex().to_string()
    }

    /// Paths whose entry is new or differs from `base`.
    pub(super) fn changed<'a>(&'a self, base: Option<&Self>) -> Vec<&'a str> {
        self.0
            .iter()
            .filter(|(path, entry)| base.and_then(|base| base.0.get(*path)) != Some(entry))
            .map(|(path, _)| path.as_str())
            .collect()
    }
}

fn collect(
    root: &Path,
    prefix: &str,
    include: &BTreeSet<String>,
    entries: &mut BTreeMap<String, Entry>,
    withheld: &mut Withheld,
) -> Result<()> {
    let directory = root.join(prefix);
    let tracked = git_paths(&directory, &["--cached"])?;
    let untracked = git_paths(&directory, &["--others", "--exclude-standard"])?;
    let listed = tracked
        .into_iter()
        .map(|path| (path, true))
        .chain(untracked.into_iter().map(|path| (path, false)));
    for (path, tracked) in listed {
        let path = format!("{prefix}{path}");
        let absolute = root.join(&path);
        let metadata = match fs::symlink_metadata(&absolute) {
            Ok(metadata) => metadata,
            // Deleted here but still in the index: the copy loses it too.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("reading `{path}`")),
        };
        if metadata.is_dir() {
            // A submodule or a nested repository, which has its own index.
            if absolute.join(".git").exists() {
                let prefix = format!("{}/", path.trim_end_matches('/'));
                collect(root, &prefix, include, entries, withheld)?;
            }
            continue;
        }
        if !tracked && looks_like_credential(&path) && !include.contains(&path) {
            withheld.0.push(path);
            continue;
        }
        if let Some(entry) = read_entry(&absolute, &metadata)? {
            entries.insert(path, entry);
        }
    }
    Ok(())
}

/// The entry of a file or link, or `None` for a socket or a device.
fn read_entry(absolute: &Path, metadata: &fs::Metadata) -> Result<Option<Entry>> {
    Ok(if metadata.is_symlink() {
        let target = fs::read_link(absolute)?;
        Some(Entry::Link {
            target: target
                .to_str()
                .with_context(|| format!("the target of `{}` is not UTF-8", absolute.display()))?
                .to_owned(),
        })
    } else if metadata.is_file() {
        Some(Entry::File {
            digest: digest(absolute)?,
            executable: is_executable(metadata),
        })
    } else {
        None
    })
}

fn walk(root: &Path, prefix: &str, entries: &mut BTreeMap<String, Entry>) -> Result<()> {
    for child in fs::read_dir(root.join(prefix))? {
        let child = child?;
        let name = child.file_name();
        let name = name.to_str().with_context(|| {
            format!("`{}` has a name that is not UTF-8", child.path().display())
        })?;
        let path = format!("{prefix}{name}");
        let metadata = fs::symlink_metadata(child.path())?;
        if metadata.is_dir() {
            let before = entries.len();
            walk(root, &format!("{path}/"), entries)?;
            if entries.len() == before {
                entries.insert(path, Entry::Directory);
            }
        } else if let Some(entry) = read_entry(&child.path(), &metadata)? {
            entries.insert(path, entry);
        }
    }
    Ok(())
}

fn git_paths(directory: &Path, selection: &[&str]) -> Result<Vec<String>> {
    let output = Command::new("git")
        .args(["ls-files", "-z"])
        .args(selection)
        .current_dir(directory)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .output()
        .context("running git to list the worktree")?;
    ensure!(
        output.status.success(),
        "`{}` is not in a Git worktree, which says what may leave this computer: {}",
        directory.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| {
            std::str::from_utf8(path)
                .map(str::to_owned)
                .with_context(|| {
                    format!(
                        "`{}` has a name that is not UTF-8",
                        String::from_utf8_lossy(path)
                    )
                })
        })
        .collect()
}

/// Names that conventionally hold a private key, token or password. Only
/// untracked files are checked: a committed file is already shared.
fn looks_like_credential(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let environment = name == ".env"
        || name.strip_prefix(".env.").is_some_and(|suffix| {
            !matches!(suffix, "example" | "sample" | "template" | "defaults")
        });
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    environment
        || matches!(
            name.as_str(),
            ".netrc" | ".npmrc" | ".pypirc" | "id_rsa" | "id_ed25519" | "id_ecdsa" | "credentials"
        )
        || matches!(
            extension,
            Some("pem" | "key" | "p12" | "pfx" | "p8" | "keystore" | "jks" | "mobileprovision")
        )
}

pub(super) fn digest(path: &Path) -> Result<String> {
    let mut hasher = blake3::Hasher::new();
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hasher.finalize().to_hex().to_string());
        }
        hasher.update(&buffer[..read]);
    }
}

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &fs::Metadata) -> bool {
    false
}

/// Write the compressed archive that turns a copy of `base` into `snapshot`.
/// Returns how many files it carries.
pub(super) fn pack(
    root: &Path,
    snapshot: &Snapshot,
    base: Option<&Snapshot>,
    out: impl Write,
) -> Result<usize> {
    let changed = snapshot.changed(base);
    let header = serde_json::to_vec(&Header {
        base: base.map(Snapshot::identity),
        changed: Snapshot(
            changed
                .iter()
                .map(|path| ((*path).to_owned(), snapshot.0[*path].clone()))
                .collect(),
        ),
        removed: base
            .iter()
            .flat_map(|base| base.0.keys())
            .filter(|path| !snapshot.0.contains_key(*path))
            .cloned()
            .collect(),
    })?;
    let mut archive = tar::Builder::new(zstd::Encoder::new(out, 3)?);
    archive.follow_symlinks(false);
    let mut member = tar::Header::new_gnu();
    member.set_size(header.len() as u64);
    member.set_mode(0o600);
    archive.append_data(&mut member, HEADER, header.as_slice())?;
    for path in &changed {
        archive
            .append_path_with_name(root.join(path), format!("{FILES}/{path}"))
            .with_context(|| format!("packing `{path}`"))?;
    }
    archive.into_inner()?.finish()?.flush()?;
    Ok(changed.len())
}

/// Whether an archive was applied to a copy.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Applied {
    Yes,
    /// The copy is not the one the archive's changes were computed against.
    Stale,
}

/// Bring the copy at `root` up to date. `state` is a file outside the copy
/// that records the snapshot it holds.
pub(super) fn apply(archive: impl std::io::Read, root: &Path, state: &Path) -> Result<Applied> {
    let mut archive = tar::Archive::new(zstd::Decoder::new(archive)?);
    let mut members = archive.entries()?;
    let mut first = members.next().context("the worktree archive is empty")??;
    ensure!(
        first.path()?.as_ref() == Path::new(HEADER),
        "the worktree archive has no header"
    );
    let header: Header = serde_json::from_reader(&mut first)?;
    let held: Option<Snapshot> = fs::read(state)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if let Some(base) = &header.base {
        let intact = held.as_ref().is_some_and(|held| {
            held.identity() == *base
                && held
                    .0
                    .keys()
                    .all(|path| fs::symlink_metadata(root.join(path)).is_ok())
        });
        if !intact {
            return Ok(Applied::Stale);
        }
    }
    let held = held.unwrap_or_default();
    let mut snapshot = if header.base.is_some() {
        let mut entries = held.0.clone();
        for path in &header.removed {
            entries.remove(path);
        }
        entries.extend(header.changed.0);
        Snapshot(entries)
    } else {
        header.changed
    };
    // Until everything is in place the copy matches no snapshot, so an
    // interrupted update is followed by a full one.
    match fs::remove_file(state) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    fs::create_dir_all(root)?;
    for path in held.0.keys() {
        if !snapshot.0.contains_key(path) {
            remove(root, &checked(path)?)?;
        }
    }
    for member in members {
        let mut member = member?;
        let name = member.path()?.into_owned();
        let path = checked(
            name.strip_prefix(FILES)
                .context("unexpected archive member")?
                .to_str()
                .context("an archive member is not UTF-8")?,
        )?;
        let kind = member.header().entry_type();
        ensure!(
            kind.is_file() || kind.is_dir() || kind.is_symlink(),
            "`{}` is not a file, directory or link",
            path.display()
        );
        let destination = root.join(&path);
        make_parent(root, &path)?;
        match fs::symlink_metadata(&destination) {
            Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(&destination)?,
            Ok(_) => fs::remove_file(&destination)?,
            Err(_) => {}
        }
        member
            .unpack(&destination)
            .with_context(|| format!("writing `{}`", path.display()))?;
        // A file edited while it was being packed differs from its entry.
        // Recording what arrived makes the next update send everything, even
        // when the edit was undone and the sender sees no change.
        let entry = path.to_str().and_then(|path| snapshot.0.get_mut(path));
        if let Some(Entry::File { digest: held, .. }) = entry {
            if fs::symlink_metadata(&destination)?.is_file() {
                *held = digest(&destination)?;
            }
        }
    }
    if let Some(parent) = state.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(state, serde_json::to_vec(&snapshot)?)?;
    Ok(Applied::Yes)
}

/// Unpack an archive the orchestrator made, accepting only `wanted` paths and what is
/// below them. The orchestrator ran arbitrary commands, so its archive is not trusted.
pub(super) fn unpack_into(
    archive: impl std::io::Read,
    root: &Path,
    wanted: &[PathBuf],
) -> Result<()> {
    let mut archive = tar::Archive::new(zstd::Decoder::new(archive)?);
    archive.set_overwrite(true);
    for member in archive.entries()? {
        let mut member = member?;
        let name = member.path()?.into_owned();
        let path = checked(name.to_str().context("a copied file's name is not UTF-8")?)?;
        ensure!(
            wanted.iter().any(|wanted| path.starts_with(wanted)),
            "the sandbox returned `{}`, which was not asked for",
            path.display()
        );
        let kind = member.header().entry_type();
        ensure!(
            kind.is_file() || kind.is_dir() || kind.is_symlink(),
            "the sandbox returned `{}`, which is not a file, directory or link",
            path.display()
        );
        // Refuses to write through a link that leaves the workspace.
        ensure!(
            member.unpack_in(root)?,
            "`{}` would be written outside the workspace",
            path.display()
        );
    }
    Ok(())
}

/// `path` as a relative path that cannot leave the directory it is joined to.
fn checked(path: &str) -> Result<PathBuf> {
    let path = PathBuf::from(path);
    if path.as_os_str().is_empty()
        || !path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        bail!("`{}` is not a path inside the worktree", path.display());
    }
    Ok(path)
}

/// Create the directories above `path`, replacing anything that is not one,
/// such as a link that would lead a write out of the copy.
fn make_parent(root: &Path, path: &Path) -> Result<()> {
    let mut directory = root.to_path_buf();
    for component in path.parent().into_iter().flat_map(Path::components) {
        directory.push(component);
        match fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.is_dir() => continue,
            Ok(_) => fs::remove_file(&directory)?,
            Err(_) => {}
        }
        fs::create_dir(&directory)?;
    }
    Ok(())
}

/// Remove a file that left the worktree and the directories that empties.
fn remove(root: &Path, path: &Path) -> Result<()> {
    // Something the copy put above it means the file is already gone.
    let mut above = path.ancestors().skip(1);
    if above.any(|parent| fs::symlink_metadata(root.join(parent)).map_or(true, |it| !it.is_dir())) {
        return Ok(());
    }
    match fs::symlink_metadata(root.join(path)) {
        Ok(metadata) if !metadata.is_dir() => fs::remove_file(root.join(path))?,
        _ => return Ok(()),
    }
    for parent in path.ancestors().skip(1) {
        if parent.as_os_str().is_empty() || fs::remove_dir(root.join(parent)).is_err() {
            break;
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests;
