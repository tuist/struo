use std::path::Path;

use crate::{Error, Result};

pub(crate) fn publish_atomic_directory(
    logical_path: &str,
    source: &Path,
    destination: &Path,
) -> Result<()> {
    publish_with(source, destination, rename_or_replace).map_err(|source| Error::RestoreOutput {
        path: logical_path.to_string(),
        source,
    })
}

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn rename_or_replace(source: &Path, destination: &Path, exchange: bool) -> std::io::Result<()> {
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        source,
        rustix::fs::CWD,
        destination,
        if exchange {
            rustix::fs::RenameFlags::EXCHANGE
        } else {
            rustix::fs::RenameFlags::NOREPLACE
        },
    )
    .map_err(std::io::Error::from)
}

/// Hosts such as Windows cannot exchange two directories in one step. The old
/// tree moves aside first, so readers can briefly find no directory, but never
/// a partly written one. A failed publication puts the old tree back.
#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn rename_or_replace(source: &Path, destination: &Path, exchange: bool) -> std::io::Result<()> {
    if !exchange {
        return rename_when_released(source, destination);
    }
    let aside = tempfile::Builder::new()
        .prefix(".struo-replaced-")
        .tempdir_in(destination.parent().unwrap_or_else(|| Path::new(".")))?;
    let previous = aside.path().join("tree");
    rename_when_released(destination, &previous)?;
    let Err(error) = rename_when_released(source, destination) else {
        return Ok(());
    };
    if let Err(restore) = rename_when_released(&previous, destination) {
        let kept = aside.keep().join("tree");
        return Err(std::io::Error::new(
            error.kind(),
            format!(
                "{error}; restoring the previous directory also failed ({restore}), it is kept at {}",
                kept.display()
            ),
        ));
    }
    Err(error)
}

/// Windows refuses to rename a directory while any file in it is open, which
/// virus scanners and indexers do for a moment after a file is written.
#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn rename_when_released(source: &Path, destination: &Path) -> std::io::Result<()> {
    let mut delay = std::time::Duration::from_millis(10);
    loop {
        match std::fs::rename(source, destination) {
            Err(error)
                if error.kind() == std::io::ErrorKind::PermissionDenied
                    && delay < std::time::Duration::from_secs(2) =>
            {
                std::thread::sleep(delay);
                delay *= 2;
            }
            result => return result,
        }
    }
}

fn publish_with(
    source: &Path,
    destination: &Path,
    rename: impl FnOnce(&Path, &Path, bool) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let source_metadata = std::fs::symlink_metadata(source)?;
    if !source_metadata.is_dir() || source_metadata.file_type().is_symlink() {
        return Err(std::io::Error::other(
            "atomic publication requires a private directory",
        ));
    }
    let exchange = match std::fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => true,
        Ok(_) => {
            return Err(std::io::Error::other(
                "atomic directory destination is not a directory",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    rename(source, destination, exchange)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_exchange_leaves_both_trees_unchanged() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("private");
        let destination = temp.path().join("public");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(source.join("new"), b"new bytes").unwrap();
        std::fs::write(destination.join("old"), b"old bytes").unwrap();
        let error = publish_with(&source, &destination, |_, _, exchange| {
            assert!(exchange);
            assert!(destination.join("old").exists());
            Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
        })
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(
            std::fs::read(destination.join("old")).unwrap(),
            b"old bytes"
        );
        assert_eq!(std::fs::read(source.join("new")).unwrap(), b"new bytes");
    }

    #[test]
    fn existing_directory_is_replaced_by_the_new_tree() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("private");
        let destination = temp.path().join("public");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(source.join("new"), b"new bytes").unwrap();
        std::fs::write(destination.join("old"), b"old bytes").unwrap();
        publish_atomic_directory("public", &source, &destination).unwrap();
        assert_eq!(
            std::fs::read(destination.join("new")).unwrap(),
            b"new bytes"
        );
        assert!(!destination.join("old").exists());
        #[cfg(any(target_os = "linux", target_vendor = "apple"))]
        assert_eq!(std::fs::read(source.join("old")).unwrap(), b"old bytes");
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn failed_replacement_puts_the_previous_directory_back() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("private");
        let destination = temp.path().join("public");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(destination.join("old"), b"old bytes").unwrap();
        // An open file keeps Windows from renaming the new tree into place.
        let _open = std::fs::File::create(source.join("new")).unwrap();
        publish_atomic_directory("public", &source, &destination).unwrap_err();
        assert_eq!(
            std::fs::read(destination.join("old")).unwrap(),
            b"old bytes"
        );
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 2);
    }
}
