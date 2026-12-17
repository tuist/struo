//! Hard links identical files of read-only outputs to one copy on disk.
//!
//! An action that declares its outputs read-only promises that nothing writes
//! into them once it finishes. Large outputs that mostly repeat each other,
//! such as successive image layouts, then keep one copy of each repeated file:
//! the first file with given content and mode becomes an entry under
//! `.struo/shared`, and later identical files are replaced by links to it.
//! Contents are compared byte for byte before linking, so a damaged entry is
//! replaced rather than spread. An entry no output links to any more is removed.

use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::{Result, WorkspacePath};

/// Smaller files save too little to be worth hashing and linking.
const MIN_SHARED_BYTES: u64 = 64 * 1024;
const BUFFER_BYTES: usize = 64 * 1024;

/// Link identical files among `outputs` to one copy each. Returns the bytes
/// the workspace no longer stores twice. Files that cannot be linked, such as
/// on a filesystem without hard links, keep their own copies.
pub async fn share_read_only_outputs(
    workspace_root: &Path,
    outputs: Vec<WorkspacePath>,
) -> Result<u64> {
    let root = workspace_root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        super::with_output_lock(&root, || {
            let store = root.join(".struo/shared");
            let mut saved = 0;
            for output in &outputs {
                saved += share_path(&store, &output.resolve(&root));
            }
            prune(&store);
            Ok(saved)
        })
    })
    .await
    .map_err(|source| crate::Error::RestoreOutput {
        path: workspace_root.display().to_string(),
        source: io::Error::other(source.to_string()),
    })?
}

fn share_path(store: &Path, path: &Path) -> u64 {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.is_dir() {
        let Ok(entries) = std::fs::read_dir(path) else {
            return 0;
        };
        return entries
            .filter_map(io::Result::ok)
            .map(|entry| share_path(store, &entry.path()))
            .sum();
    }
    if !metadata.is_file() || metadata.len() < MIN_SHARED_BYTES || metadata.nlink() != 1 {
        return 0;
    }
    match share_file(store, path, &metadata) {
        Ok(saved) => saved,
        Err(error) => {
            tracing::debug!(path = %path.display(), %error, "kept a read-only output file unshared");
            0
        }
    }
}

fn share_file(store: &Path, path: &Path, metadata: &Metadata) -> io::Result<u64> {
    let digest = hash(path)?;
    let mode = metadata.mode() & 0o7777;
    let entry = store.join(&digest[..2]).join(format!("{digest}-{mode:o}"));
    match std::fs::symlink_metadata(&entry) {
        Ok(existing)
            if existing.is_file()
                && existing.len() == metadata.len()
                && existing.mode() & 0o7777 == mode
                && same_content(&entry, path)? =>
        {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let staged = path.with_file_name(format!(".{name}.struo-shared"));
            let _ = std::fs::remove_file(&staged);
            std::fs::hard_link(&entry, &staged)?;
            if let Err(error) = std::fs::rename(&staged, path) {
                let _ = std::fs::remove_file(&staged);
                return Err(error);
            }
            Ok(metadata.len())
        }
        Ok(_) => {
            std::fs::remove_file(&entry)?;
            std::fs::hard_link(path, &entry).map(|()| 0)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir_all(entry.parent().expect("entry has a shard"))?;
            std::fs::hard_link(path, &entry).map(|()| 0)
        }
        Err(error) => Err(error),
    }
}

fn hash(path: &Path) -> io::Result<String> {
    let mut hasher = blake3::Hasher::new();
    let mut file = File::open(path)?;
    let mut buffer = vec![0; BUFFER_BYTES];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hasher.finalize().to_hex().to_string());
        }
        hasher.update(&buffer[..read]);
    }
}

fn same_content(left: &Path, right: &Path) -> io::Result<bool> {
    let (mut left, mut right) = (File::open(left)?, File::open(right)?);
    let (mut a, mut b) = (vec![0; BUFFER_BYTES], vec![0; BUFFER_BYTES]);
    loop {
        let read = fill(&mut left, &mut a)?;
        if read != fill(&mut right, &mut b)? || a[..read] != b[..read] {
            return Ok(false);
        }
        if read == 0 {
            return Ok(true);
        }
    }
}

fn fill(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..])? {
            0 => break,
            read => filled += read,
        }
    }
    Ok(filled)
}

/// Remove entries that no output links to.
fn prune(store: &Path) {
    let shards = std::fs::read_dir(store).into_iter().flatten().flatten();
    for shard in shards {
        let entries: Vec<PathBuf> = std::fs::read_dir(shard.path())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        for entry in entries {
            if std::fs::symlink_metadata(&entry).is_ok_and(|metadata| metadata.nlink() == 1) {
                let _ = std::fs::remove_file(&entry);
            }
        }
    }
}

#[cfg(test)]
#[path = "shared_tests.rs"]
mod tests;
