//! Evidence digest format `v1`.
//!
//! A root's digest covers its entries, sorted and deduplicated. Every value
//! enters the hash framed by its length, so no two listings share a digest.
//! For each entry the hash gets its kind and path, then the nodes it names:
//!
//! - `file`: the node at the path.
//! - `tree`: the node at the path and, for a directory, every node below
//!   it, depth first, with children sorted by their name bytes.
//! - `glob`: every match, sorted, each as its root-relative path and its
//!   node. A matched directory counts as a node, not as a tree.
//!
//! A node is `missing`, a `symlink` with its target text (never followed),
//! a `dir`, `other`, or a `file` with its executable bit and the SHA-256 of
//! its contents. Ownership, times, other mode bits and extended attributes
//! are left out, and names are compared as bytes.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path};

use sha2::{Digest, Sha256};

use crate::manifest::{Entry, EntryKind};

/// The evidence digest format this guard computes.
pub const EVIDENCE_FORMAT: &str = "v1";

/// The `sha256:<hex>` evidence digest of `entries` inside `root`.
pub fn root_digest(root: &Path, entries: &[Entry]) -> io::Result<String> {
    let mut entries = entries.to_vec();
    entries.sort();
    entries.dedup();
    let mut hasher = Framed(Sha256::new());
    hasher.frame(b"struo.toolchain.evidence.v1");
    for entry in &entries {
        let relative = checked_relative(&entry.path)?;
        hasher.frame(entry.kind.tag());
        hasher.frame(entry.path.as_bytes());
        let path = root.join(relative);
        match entry.kind {
            EntryKind::File => node(&mut hasher, &path)?,
            EntryKind::Tree => tree(&mut hasher, &path)?,
            EntryKind::Glob => {
                for matched in glob_matches(root, &entry.path)? {
                    hasher.frame(matched.as_bytes());
                    node(&mut hasher, &root.join(&matched))?;
                }
            }
        }
    }
    Ok(format!("sha256:{}", hex::encode(hasher.0.finalize())))
}

/// Root-relative paths below `root` that match `pattern`, sorted.
pub(crate) fn glob_matches(root: &Path, pattern: &str) -> io::Result<Vec<String>> {
    checked_relative(pattern)?;
    let base = root.to_str().ok_or_else(|| {
        invalid(format!(
            "root `{}` is not valid UTF-8, so globs cannot match inside it",
            root.display()
        ))
    })?;
    let full = format!("{}/{pattern}", glob::Pattern::escape(base));
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    let mut matches = Vec::new();
    for found in glob::glob_with(&full, options).map_err(|error| invalid(error.to_string()))? {
        let found = found.map_err(io::Error::from)?;
        let relative = found.strip_prefix(root).map_err(|_| {
            invalid(format!(
                "glob match `{}` is outside its root",
                found.display()
            ))
        })?;
        matches.push(relative.to_string_lossy().into_owned());
    }
    matches.sort();
    matches.dedup();
    Ok(matches)
}

/// Reject absolute paths and paths that leave the root. The empty path
/// names the root itself.
pub(crate) fn checked_relative(path: &str) -> io::Result<&Path> {
    let relative = Path::new(path);
    if relative
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        Ok(relative)
    } else {
        Err(invalid(format!(
            "evidence path `{path}` must be relative and stay inside its root"
        )))
    }
}

fn tree(hasher: &mut Framed, path: &Path) -> io::Result<()> {
    node(hasher, path)?;
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        return Ok(());
    }
    let mut children = fs::read_dir(path)?
        .map(|child| child.map(|child| child.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    children.sort_by_key(|name| name_bytes(name));
    for child in children {
        hasher.frame(b"child");
        hasher.frame(&name_bytes(&child));
        tree(hasher, &path.join(&child))?;
        hasher.frame(b"end");
    }
    Ok(())
}

fn node(hasher: &mut Framed, path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            hasher.frame(b"missing");
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        hasher.frame(b"symlink");
        hasher.frame(&name_bytes(fs::read_link(path)?.as_os_str()));
    } else if kind.is_dir() {
        hasher.frame(b"dir");
    } else if kind.is_file() {
        hasher.frame(b"file");
        hasher.frame(if executable(&meta) { b"x" } else { b"-" });
        let mut contents = Sha256::new();
        let mut file = File::open(path)?;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            contents.update(&buffer[..read]);
        }
        hasher.frame(&contents.finalize());
    } else {
        hasher.frame(b"other");
    }
    Ok(())
}

#[cfg(unix)]
fn executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_meta: &fs::Metadata) -> bool {
    false
}

#[cfg(unix)]
fn name_bytes(name: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    name.as_bytes().to_vec()
}

#[cfg(not(unix))]
fn name_bytes(name: &std::ffi::OsStr) -> Vec<u8> {
    name.to_string_lossy().into_owned().into_bytes()
}

pub(crate) fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

struct Framed(Sha256);

impl Framed {
    fn frame(&mut self, bytes: &[u8]) {
        self.0.update((bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: EntryKind, path: &str) -> Entry {
        Entry {
            kind,
            path: path.into(),
        }
    }

    fn install() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("bin")).unwrap();
        fs::create_dir_all(root.path().join("lib/plugins")).unwrap();
        fs::write(root.path().join("bin/cc"), "compiler").unwrap();
        fs::write(root.path().join("lib/plugins/a.so"), "a").unwrap();
        root
    }

    #[test]
    fn digest_ignores_entry_order_and_location_but_not_contents() {
        let first = install();
        let second = install();
        let entries = [
            entry(EntryKind::Tree, "lib"),
            entry(EntryKind::File, "bin/cc"),
        ];
        let reversed = [entries[1].clone(), entries[0].clone()];
        let digest = root_digest(first.path(), &entries).unwrap();
        assert_eq!(digest, root_digest(second.path(), &reversed).unwrap());

        fs::write(second.path().join("lib/plugins/b.so"), "").unwrap();
        assert_ne!(digest, root_digest(second.path(), &entries).unwrap());
        fs::remove_file(second.path().join("lib/plugins/b.so")).unwrap();
        fs::write(second.path().join("bin/cc"), "compilex").unwrap();
        assert_ne!(digest, root_digest(second.path(), &entries).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn digest_covers_the_executable_bit_and_symlink_targets() {
        use std::os::unix::fs::PermissionsExt;
        let root = install();
        let entries = [entry(EntryKind::Glob, "bin/*")];
        let before = root_digest(root.path(), &entries).unwrap();
        fs::set_permissions(
            root.path().join("bin/cc"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let executable = root_digest(root.path(), &entries).unwrap();
        assert_ne!(before, executable);

        std::os::unix::fs::symlink("cc", root.path().join("bin/c++")).unwrap();
        let linked = root_digest(root.path(), &entries).unwrap();
        assert_ne!(executable, linked);
        fs::remove_file(root.path().join("bin/c++")).unwrap();
        std::os::unix::fs::symlink("./cc", root.path().join("bin/c++")).unwrap();
        assert_ne!(linked, root_digest(root.path(), &entries).unwrap());
    }

    #[test]
    fn a_missing_entry_has_a_digest_and_paths_cannot_leave_the_root() {
        let root = install();
        let present = root_digest(root.path(), &[entry(EntryKind::File, "bin/cc")]).unwrap();
        let missing = root_digest(root.path(), &[entry(EntryKind::File, "bin/ld")]).unwrap();
        assert_ne!(present, missing);
        for escaping in ["../bin/cc", "/bin/cc", "bin/../../x"] {
            assert!(root_digest(root.path(), &[entry(EntryKind::File, escaping)]).is_err());
        }
    }
}
