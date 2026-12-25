use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use tokio::fs;

use crate::{Error, Result};

pub(crate) static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// How stale an entry's modification time may be before a use refreshes it.
/// Garbage collection reads the time as last use, so this only has to be
/// much finer than its grace period; skipping fresher entries keeps a build
/// that reuses thousands of entries from writing each one every time.
const USE_RESOLUTION: Duration = Duration::from_mins(1);

/// Record a use of the entry at `path` for garbage collection. Returns `false`
/// when `path` does not exist so callers can skip a redundant open on a miss.
/// Best effort: a store this process cannot write is left alone.
pub(crate) fn mark_used_if_exists_blocking(path: &Path) -> bool {
    let now = SystemTime::now();
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    let stale = metadata.modified().is_ok_and(|modified| {
        now.duration_since(modified)
            .is_ok_and(|age| age >= USE_RESOLUTION)
    });
    if stale {
        // Windows sets file times only through a handle opened for writing.
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
            let _ = file.set_modified(now);
        }
    }
    true
}

/// Record a use of the entry at `path` for garbage collection. Best effort:
/// a missing entry or a store this process cannot write is left alone.
pub(crate) fn mark_used_blocking(path: &Path) {
    let _ = mark_used_if_exists_blocking(path);
}

/// Whether a blob write that failed lost a race to a writer that placed the
/// same blob first. Windows refuses to replace a file that another writer just
/// renamed into place or that is open while its use is recorded. A blob is
/// named by its content and only arrives by atomic rename, so the one present
/// holds exactly the bytes the failed write would have placed.
pub(crate) fn already_placed(path: &Path) -> bool {
    path.try_exists().unwrap_or(false)
}

pub(crate) async fn mark_used(paths: Vec<PathBuf>) {
    let _ = tokio::task::spawn_blocking(move || {
        for path in &paths {
            mark_used_blocking(path);
        }
    })
    .await;
}

#[derive(Clone, Copy)]
enum Durability {
    Atomic,
    Contents,
    ContentsAndDirectory,
}

pub(crate) async fn write_durably(path: &Path, bytes: Vec<u8>) -> Result<()> {
    write(path, bytes, Durability::ContentsAndDirectory).await
}

pub(crate) async fn write_atomically(path: &Path, bytes: Vec<u8>) -> Result<()> {
    write(path, bytes, Durability::Atomic).await
}

pub(crate) async fn write_with_durable_contents(path: &Path, bytes: Vec<u8>) -> Result<()> {
    write(path, bytes, Durability::Contents).await
}

pub(crate) async fn establish_durably(path: &Path, bytes: Vec<u8>) -> Result<()> {
    let path = path.to_path_buf();
    let error_path = path.clone();
    tokio::task::spawn_blocking(move || establish_durably_blocking(&path, &bytes))
        .await
        .map_err(|source| Error::Io {
            path: error_path,
            source: std::io::Error::other(source.to_string()),
        })?
}

fn establish_durably_blocking(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().expect("store entry has a parent");
    let temporary = match tempfile::NamedTempFile::new_in(parent) {
        Ok(temporary) => temporary,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(parent).map_err(|source| Error::Io {
                path: parent.to_path_buf(),
                source,
            })?;
            tempfile::NamedTempFile::new_in(parent).map_err(|source| Error::Io {
                path: parent.to_path_buf(),
                source,
            })?
        }
        Err(source) => {
            return Err(Error::Io {
                path: parent.to_path_buf(),
                source,
            })
        }
    };
    let mut file = temporary.as_file();
    file.write_all(bytes).map_err(|source| Error::Io {
        path: temporary.path().to_path_buf(),
        source,
    })?;
    file.sync_all().map_err(|source| Error::Io {
        path: temporary.path().to_path_buf(),
        source,
    })?;
    match std::fs::hard_link(temporary.path(), path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(source) => {
            return Err(Error::Io {
                path: path.to_path_buf(),
                source,
            })
        }
    }
    fsync_dir_blocking(parent)
}

async fn write(path: &Path, bytes: Vec<u8>, durability: Durability) -> Result<()> {
    let path = path.to_path_buf();
    let error_path = path.clone();
    tokio::task::spawn_blocking(move || write_blocking(&path, &bytes, durability))
        .await
        .map_err(|source| Error::Io {
            path: error_path,
            source: std::io::Error::other(source.to_string()),
        })?
}

fn write_blocking(path: &Path, bytes: &[u8], durability: Durability) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let pid = process::id();
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let basename = path.file_name().map_or_else(
        || std::borrow::Cow::Borrowed(""),
        |name| name.to_string_lossy(),
    );
    let tmp = parent.join(format!(".tmp-{basename}-{pid}-{seq}"));

    let result = (|| {
        let mut file = match std::fs::File::create(&tmp) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(parent).map_err(|source| Error::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
                std::fs::File::create(&tmp).map_err(|source| Error::Io {
                    path: tmp.clone(),
                    source,
                })?
            }
            Err(source) => {
                return Err(Error::Io {
                    path: tmp.clone(),
                    source,
                })
            }
        };
        file.write_all(bytes).map_err(|source| Error::Io {
            path: tmp.clone(),
            source,
        })?;
        file.flush().map_err(|source| Error::Io {
            path: tmp.clone(),
            source,
        })?;
        if !matches!(durability, Durability::Atomic) {
            file.sync_all().map_err(|source| Error::Io {
                path: tmp.clone(),
                source,
            })?;
        }
        drop(file);
        std::fs::rename(&tmp, path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if matches!(durability, Durability::ContentsAndDirectory) {
            fsync_dir_blocking(parent)?;
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(unix)]
fn fsync_dir_blocking(dir: &Path) -> Result<()> {
    let file = std::fs::File::open(dir).map_err(|source| Error::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    file.sync_all().map_err(|source| Error::Io {
        path: dir.to_path_buf(),
        source,
    })
}

#[cfg(not(unix))]
fn fsync_dir_blocking(_: &Path) -> Result<()> {
    Ok(())
}

fn rename_into_place_blocking(tmp: &Path, final_path: &Path) -> Result<()> {
    let parent = final_path.parent().expect("shard path has parent");
    if let Err(error) = std::fs::rename(tmp, final_path) {
        if error.kind() == std::io::ErrorKind::NotFound {
            std::fs::create_dir_all(parent).map_err(|source| Error::Io {
                path: parent.to_path_buf(),
                source,
            })?;
            std::fs::rename(tmp, final_path).map_err(|source| Error::Io {
                path: final_path.to_path_buf(),
                source,
            })?;
        } else {
            return Err(Error::Io {
                path: final_path.to_path_buf(),
                source: error,
            });
        }
    }
    fsync_dir_blocking(parent)
}

pub(crate) async fn rename_into_place(tmp: &Path, final_path: &Path) -> Result<()> {
    let tmp = tmp.to_path_buf();
    let final_path = final_path.to_path_buf();
    let error_path = final_path.clone();
    tokio::task::spawn_blocking(move || rename_into_place_blocking(&tmp, &final_path))
        .await
        .map_err(|source| Error::Io {
            path: error_path,
            source: std::io::Error::other(source.to_string()),
        })?
}

pub(crate) async fn sync_and_rename_into_place(
    file: std::fs::File,
    tmp: &Path,
    final_path: &Path,
) -> Result<()> {
    let tmp = tmp.to_path_buf();
    let final_path = final_path.to_path_buf();
    let error_path = final_path.clone();
    tokio::task::spawn_blocking(move || {
        file.sync_all().map_err(|source| Error::Io {
            path: tmp.clone(),
            source,
        })?;
        drop(file);
        rename_into_place_blocking(&tmp, &final_path)
    })
    .await
    .map_err(|source| Error::Io {
        path: error_path,
        source: std::io::Error::other(source.to_string()),
    })?
}

pub(crate) async fn exists_and_mark_used(path: PathBuf) -> bool {
    tokio::task::spawn_blocking(move || {
        if path.try_exists().unwrap_or(false) {
            mark_used_blocking(&path);
            true
        } else {
            false
        }
    })
    .await
    .unwrap_or(false)
}

pub(crate) async fn ensure_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).await.map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_durability_policy_replaces_complete_contents() {
        let tmp = tempfile::TempDir::new().unwrap();
        let path = tmp.path().join("entry");
        for durability in [
            Durability::Atomic,
            Durability::Contents,
            Durability::ContentsAndDirectory,
        ] {
            fs::write(&path, b"old content").await.unwrap();
            write(&path, b"new".to_vec(), durability).await.unwrap();
            assert_eq!(fs::read(&path).await.unwrap(), b"new");
            assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
        }
    }

    #[tokio::test]
    async fn atomic_writes_are_complete_when_they_return() {
        let tmp = tempfile::TempDir::new().unwrap();
        let path = tmp.path().join("entry");
        let bytes = vec![0x5a; 4 * 1024 * 1024];
        for _ in 0..4 {
            write_atomically(&path, bytes.clone()).await.unwrap();
            assert_eq!(fs::read(&path).await.unwrap(), bytes);
        }
    }

    #[tokio::test]
    async fn failed_rename_cleans_up_the_temporary_file_for_every_policy() {
        let tmp = tempfile::TempDir::new().unwrap();
        let path = tmp.path().join("entry");
        fs::create_dir(&path).await.unwrap();
        fs::write(path.join("keep"), b"existing").await.unwrap();
        for durability in [
            Durability::Atomic,
            Durability::Contents,
            Durability::ContentsAndDirectory,
        ] {
            assert!(write(&path, b"replacement".to_vec(), durability)
                .await
                .is_err());
            assert_eq!(fs::read(path.join("keep")).await.unwrap(), b"existing");
            assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
        }
    }
}
