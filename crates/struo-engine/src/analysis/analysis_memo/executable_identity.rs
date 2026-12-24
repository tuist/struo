use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;

pub(in crate::analysis) fn current() -> Option<String> {
    static IDENTITY: OnceLock<Option<String>> = OnceLock::new();
    IDENTITY
        .get_or_init(|| {
            identity(
                &struo_host_tree::program::code().ok()?,
                &struo_core::Xdg::from_env()
                    .struo_toolchains()
                    .join("executable-identity"),
            )
        })
        .clone()
}

fn identity(executable: &Path, cache: &Path) -> Option<String> {
    let before = stamp(executable);
    let entry = before
        .as_ref()
        .map(|stamp| cache.join(blake3::hash(stamp.as_bytes()).to_hex().as_str()));
    if let Some(text) = entry.as_ref().and_then(|entry| {
        let mut text = String::new();
        std::fs::File::open(entry)
            .ok()?
            .take(65)
            .read_to_string(&mut text)
            .ok()?;
        (text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(text)
    }) {
        return Some(text);
    }

    let mut hasher = blake3::Hasher::new();
    hasher
        .update_reader(std::fs::File::open(executable).ok()?)
        .ok()?;
    let digest = hasher.finalize().to_hex().to_string();
    // A metadata shortcut is sound only when the file was settled throughout hashing.
    if before.is_some() && before == stamp(executable) {
        if let Some(entry) = entry {
            let _ = std::fs::create_dir_all(cache).and_then(|()| {
                let temporary = tempfile::NamedTempFile::new_in(cache)?;
                std::fs::write(temporary.path(), &digest)?;
                temporary
                    .persist(entry)
                    .map(|_| ())
                    .map_err(|error| error.error)
            });
        }
    }
    Some(digest)
}

#[cfg(unix)]
fn stamp(executable: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;

    let metadata = std::fs::metadata(executable).ok()?;
    if struo_host_tree::unsettled_stamp(&metadata).is_some() {
        return None;
    }
    Some(format!(
        "{}:{}:{}:{}.{}:{}",
        executable.display(),
        metadata.dev(),
        metadata.ino(),
        metadata.ctime(),
        metadata.ctime_nsec(),
        metadata.len(),
    ))
}

#[cfg(not(unix))]
fn stamp(_executable: &Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::identity;

    #[test]
    fn reinstalling_identical_bytes_preserves_identity_but_rewriting_does_not() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        let original = root.path().join("original");
        let installed = root.path().join("installed");
        std::fs::write(&original, b"release A").unwrap();
        std::fs::copy(&original, &installed).unwrap();
        let expected = blake3::hash(b"release A").to_hex().to_string();
        assert_eq!(identity(&original, &cache), Some(expected.clone()));
        assert_eq!(identity(&installed, &cache), Some(expected.clone()));

        #[cfg(unix)]
        {
            std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
            assert_eq!(identity(&installed, &cache), Some(expected.clone()));
            assert!(std::fs::read_dir(&cache).unwrap().next().is_some());
        }
        let modified = std::fs::metadata(&installed).unwrap().modified().unwrap();
        std::fs::write(&installed, b"release B").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&installed)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(
            identity(&installed, &cache),
            Some(blake3::hash(b"release B").to_hex().to_string())
        );
        assert_eq!(identity(&original, &cache), Some(expected));
    }
}
