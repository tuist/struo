//! Changes to the root `struo.star`, made one at a time.
//!
//! Every command that rewrites the file reads it, works out the new contents,
//! and replaces it. Two commands doing that at once would drop one change, so
//! each holds [`ManifestLock`] from before it reads until it has written.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

pub(crate) struct ManifestLock {
    path: PathBuf,
    _lock: File,
}

impl ManifestLock {
    /// Waits until no other command is changing the workspace's `struo.star`.
    pub(crate) fn acquire(workspace: &Path) -> Result<Self> {
        let locks = workspace.join(".struo/locks");
        let path = locks.join("manifest.lock");
        let lock = std::fs::create_dir_all(&locks)
            .and_then(|()| {
                OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&path)
            })
            .and_then(|lock| lock.lock().map(|()| lock))
            .with_context(|| format!("locking `{}`", path.display()))?;
        Ok(Self {
            path: struo_frontend::root_manifest_path(workspace),
            _lock: lock,
        })
    }

    /// Replaces the file, which held `source` when the change was worked out.
    /// Returns whether anything changed. Fails when an editor or another tool
    /// that takes no lock wrote the file in the meantime.
    pub(crate) fn replace(&self, source: &str, updated: &str) -> Result<bool> {
        if source == updated {
            return Ok(false);
        }
        let current = match std::fs::read_to_string(&self.path) {
            Ok(current) => current,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(error).with_context(|| format!("reading `{}`", self.path.display()))
            }
        };
        if current != source {
            bail!(
                "`{}` changed during the edit, so nothing was written; run the command again",
                self.path.display()
            );
        }
        self.write(updated)
            .with_context(|| format!("writing `{}`", self.path.display()))?;
        Ok(true)
    }

    fn write(&self, contents: &str) -> Result<()> {
        // A linked file is replaced where it lives, so the link survives.
        let path = std::fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let directory = path.parent().context("the file has no directory")?;
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // The umask applies, as for any new file.
            builder.permissions(std::fs::Permissions::from_mode(0o666));
        }
        let mut temporary = builder.tempfile_in(directory)?;
        temporary.write_all(contents.as_bytes())?;
        if let Ok(metadata) = std::fs::metadata(&path) {
            temporary
                .as_file()
                .set_permissions(metadata.permissions())?;
        }
        temporary.as_file().sync_all()?;
        temporary.persist(&path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_changed_without_the_lock_is_not_overwritten() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("struo.star");
        std::fs::write(&path, "# by hand\n").unwrap();
        let lock = ManifestLock::acquire(workspace.path()).unwrap();

        let error = lock.replace("", "workspace()\n").unwrap_err().to_string();

        assert!(error.contains("changed during the edit"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# by hand\n");
    }

    #[cfg(unix)]
    #[test]
    fn replacing_keeps_the_link_and_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let workspace = tempfile::tempdir().unwrap();
        let shared = workspace.path().join("shared.star");
        std::fs::write(&shared, "").unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = workspace.path().join("struo.star");
        std::os::unix::fs::symlink("shared.star", &link).unwrap();

        let lock = ManifestLock::acquire(workspace.path()).unwrap();
        assert!(lock.replace("", "workspace()\n").unwrap());

        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&shared).unwrap(), "workspace()\n");
        let mode = std::fs::metadata(&shared).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
    }
}
