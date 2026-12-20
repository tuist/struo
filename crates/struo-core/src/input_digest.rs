//! Streaming builder for action `input_digest` values.
//!
//! Plugins all need the same shape: a domain-separation prefix, a
//! deterministic concatenation of `(label, content_digest)` pairs, and
//! a small set of plugin-specific tail values (toolchain identity,
//! Apple SDK env, dep action digests). Open-coding it in every plugin
//! invites subtle drift: a missed sort, a forgotten NUL terminator, a
//! domain prefix that collides across two plugins. This builder is the
//! one canonical implementation.

use std::path::Path;

use serde::{Deserialize, Serialize};
use struo_cas::Digest;

use crate::directory_blob::digest_directory_blob;
use crate::OutputSymlinkMode;

pub const INPUT_FINGERPRINT_SCHEMA: &str = "struo.input_fingerprint.v1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InputFingerprintComponent {
    pub category: String,
    pub label: String,
    pub digest: Digest,
}

impl InputFingerprintComponent {
    #[must_use]
    pub fn new(category: impl Into<String>, label: impl Into<String>, digest: Digest) -> Self {
        Self {
            category: category.into(),
            label: label.into(),
            digest,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InputFingerprintManifest {
    pub schema: String,
    pub input_digest: Digest,
    pub components: Vec<InputFingerprintComponent>,
}

impl InputFingerprintManifest {
    #[must_use]
    pub fn new(input_digest: Digest, components: Vec<InputFingerprintComponent>) -> Self {
        Self {
            schema: INPUT_FINGERPRINT_SCHEMA.to_string(),
            input_digest,
            components,
        }
    }
}

pub fn digest_source_path<P: AsRef<Path>>(
    workspace_root: P,
    ws_rel: &str,
) -> std::io::Result<Digest> {
    let workspace_root = workspace_root.as_ref();
    digest_source_abs(workspace_root, &workspace_root.join(ws_rel))
}

fn digest_source_abs(workspace_root: &Path, abs: &Path) -> std::io::Result<Digest> {
    let metadata = std::fs::symlink_metadata(abs)?;
    if metadata.file_type().is_symlink() {
        let target = std::fs::read_link(abs)?;
        let mut bytes = b"struo.symlink.input.v1\0".to_vec();
        bytes.extend_from_slice(target.to_string_lossy().as_bytes());
        // An action that follows the link reads what it resolves to, and the
        // same link text resolves to different bytes in another checkout.
        // Inside the workspace those bytes are the graph's own sources and
        // outputs, which it tracks by their paths, possibly before they are
        // restored, so only a link that leaves the workspace is followed.
        if let Some(resolved) = external_link_digest(workspace_root, abs)? {
            bytes.extend_from_slice(b"\0resolved\0");
            bytes.extend_from_slice(resolved.as_bytes());
        }
        Ok(Digest::of_bytes(&bytes))
    } else if metadata.is_dir() {
        let blob = digest_directory_blob(abs, OutputSymlinkMode::Preserve)?;
        let special = special_permission_entries(abs)?;
        if special.is_empty() {
            return Ok(blob);
        }
        let mut bytes = b"struo.directory.special-modes.v1\0".to_vec();
        bytes.extend_from_slice(blob.as_bytes());
        for (path, bits) in special {
            bytes.extend_from_slice(path.as_bytes());
            bytes.push(0);
            bytes.extend_from_slice(&bits.to_le_bytes());
        }
        Ok(Digest::of_bytes(&bytes))
    } else {
        // The permission bits are part of what an action sees when the file is
        // copied into its workspace, so they belong in the digest. Without
        // them, making a script executable would keep serving a result built
        // from the non-executable file.
        crate::file_blob::digest_source_file(abs, &metadata)
    }
}

/// Whether the symbolic link at `abs` resolves to a path inside
/// `workspace_root`. A link that dangles or loops resolves nowhere.
#[must_use]
pub fn symlink_resolves_inside(workspace_root: &Path, abs: &Path) -> bool {
    match (
        std::fs::canonicalize(workspace_root),
        std::fs::canonicalize(abs),
    ) {
        (Ok(root), Ok(resolved)) => resolved.starts_with(root),
        _ => false,
    }
}

/// The digest of the file or directory a symbolic link resolves to outside
/// the workspace, or `None` when it resolves inside it, dangles, loops,
/// cannot be read, or resolves to something that is not a regular file or
/// directory, such as a FIFO or device that reading would never finish.
/// Those keep the digest of the link text alone.
fn external_link_digest(workspace_root: &Path, link: &Path) -> std::io::Result<Option<Digest>> {
    let unresolvable = |error: &std::io::Error| {
        matches!(
            error.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
        ) || {
            #[cfg(unix)]
            let looped = error.raw_os_error() == Some(libc::ELOOP);
            // ERROR_CANT_RESOLVE_FILENAME
            #[cfg(windows)]
            let looped = error.raw_os_error() == Some(1921);
            #[cfg(not(any(unix, windows)))]
            let looped = false;
            looped
        }
    };
    if symlink_resolves_inside(workspace_root, link) {
        return Ok(None);
    }
    let resolved = match std::fs::canonicalize(link)
        .and_then(|resolved| std::fs::metadata(&resolved).map(|metadata| (resolved, metadata)))
    {
        Ok((resolved, metadata)) if metadata.is_file() || metadata.is_dir() => resolved,
        Ok(_) => return Ok(None),
        Err(error) if unresolvable(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    match digest_source_abs(workspace_root, &resolved) {
        Ok(digest) => Ok(Some(digest)),
        Err(error) if unresolvable(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The setuid, setgid, and sticky bits of every regular file under `root`, by
/// path. The directory digest records only read, write, and execute bits, so
/// these are folded in separately and only when some file has one.
fn special_permission_entries(root: &Path) -> std::io::Result<Vec<(String, u32)>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut found = Vec::new();
        let mut pending = vec![(root.to_path_buf(), String::new())];
        while let Some((directory, prefix)) = pending.pop() {
            for entry in std::fs::read_dir(&directory)? {
                let entry = entry?;
                let metadata = std::fs::symlink_metadata(entry.path())?;
                let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if metadata.is_dir() {
                    pending.push((entry.path(), format!("{name}/")));
                } else if metadata.is_file() {
                    let bits = metadata.permissions().mode() & 0o7000;
                    if bits != 0 {
                        found.push((name, bits));
                    }
                }
            }
        }
        found.sort();
        Ok(found)
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        Ok(Vec::new())
    }
}

#[derive(Debug)]
/// Build an input digest piece by piece.
///
/// The encoding is `domain || (label || 0 || digest_bytes || 0)*` plus
/// any caller-appended tail bytes. NUL terminators delimit fields so
/// that two distinct `(label, digest)` sequences can never collide
/// after concatenation. Sources should be added in sorted order; the
/// builder does not sort on the caller's behalf because some plugins
/// (the Rust compiler, for example) need to mix sources, dep digests,
/// and tail keys in a specific order that's part of their cache-key
/// contract.
#[must_use]
pub struct InputDigestBuilder {
    hasher: blake3::Hasher,
    components: Vec<InputFingerprintComponent>,
}

impl InputDigestBuilder {
    /// Begin a new digest with `domain` as the leading prefix. Bumping
    /// the domain (e.g. from `struo.rust.input.v1` to `...v2`) is the
    /// portable way to invalidate an entire plugin's cache namespace
    /// when its encoding changes.
    pub fn new(domain: &[u8]) -> Self {
        let mut hasher = blake3::Hasher::new();
        hasher.update(domain);
        Self {
            hasher,
            components: Vec::new(),
        }
    }

    /// Append a `(label, digest)` pair. Most plugins use this for
    /// source files (label = workspace path) and for dep records
    /// (label = `dep:<label>` or similar prefix).
    pub fn push_keyed(&mut self, label: &[u8], digest: &Digest) -> &mut Self {
        self.hasher.update(label);
        self.hasher.update(&[0]);
        self.hasher.update(digest.as_bytes());
        self.hasher.update(&[0]);
        self
    }

    pub fn push_keyed_component(
        &mut self,
        category: impl Into<String>,
        label: impl Into<String>,
        encoded_label: &[u8],
        digest: &Digest,
    ) -> &mut Self {
        self.push_keyed(encoded_label, digest);
        self.components
            .push(InputFingerprintComponent::new(category, label, *digest));
        self
    }

    /// Append arbitrary bytes (e.g. a toolchain identifier).
    pub fn push_bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.hasher.update(bytes);
        self.hasher.update(&[0]);
        self
    }

    pub fn push_bytes_component(
        &mut self,
        category: impl Into<String>,
        label: impl Into<String>,
        bytes: &[u8],
    ) -> &mut Self {
        self.push_bytes(bytes);
        self.record_bytes(category, label, bytes)
    }

    pub fn record_digest(
        &mut self,
        category: impl Into<String>,
        label: impl Into<String>,
        digest: Digest,
    ) -> &mut Self {
        self.components
            .push(InputFingerprintComponent::new(category, label, digest));
        self
    }

    pub fn record_bytes(
        &mut self,
        category: impl Into<String>,
        label: impl Into<String>,
        bytes: &[u8],
    ) -> &mut Self {
        self.record_digest(category, label, Digest::of_bytes(bytes))
    }

    /// Hash a workspace-relative source file, symbolic link, or
    /// directory and append the result keyed by the workspace-relative
    /// path. Files stream through [`Digest::of_reader`], symbolic links
    /// hash their link text and, when they leave the workspace, what they
    /// resolve to, and directories use the same stable encoding as cached
    /// directory outputs.
    pub fn push_source<P: AsRef<Path>>(
        &mut self,
        workspace_root: P,
        ws_rel: &str,
    ) -> std::io::Result<&mut Self> {
        let digest = digest_source_path(workspace_root, ws_rel)?;
        Ok(self.push_keyed(ws_rel.as_bytes(), &digest))
    }

    /// Finalise the buffer into a [`Digest`].
    pub fn finish(self) -> Digest {
        Digest::from_bytes(*self.hasher.finalize().as_bytes())
    }

    #[must_use]
    pub fn finish_with_fingerprint(self) -> InputFingerprintManifest {
        let input_digest = Digest::from_bytes(*self.hasher.finalize().as_bytes());
        InputFingerprintManifest::new(input_digest, self.components)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn empty_digest_only_hashes_the_domain() {
        let a = InputDigestBuilder::new(b"d").finish();
        let b = InputDigestBuilder::new(b"d").finish();
        assert_eq!(a, b, "deterministic for the same domain");
        let c = InputDigestBuilder::new(b"d2").finish();
        assert_ne!(a, c, "domain bump partitions cache slots");
    }

    #[test]
    fn pushed_pairs_change_the_digest() {
        let one = {
            let mut b = InputDigestBuilder::new(b"d");
            b.push_keyed(b"path", &Digest::of_bytes(b"X"));
            b.finish()
        };
        let two = {
            let mut b = InputDigestBuilder::new(b"d");
            b.push_keyed(b"path", &Digest::of_bytes(b"Y"));
            b.finish()
        };
        assert_ne!(one, two);
    }

    #[test]
    fn fingerprint_recording_does_not_change_the_input_digest() {
        let source = Digest::of_bytes(b"source");
        let plain = {
            let mut builder = InputDigestBuilder::new(b"domain");
            builder.push_bytes(b"toolchain");
            builder.push_keyed(b"src/lib.rs", &source);
            builder.finish()
        };
        let fingerprinted = {
            let mut builder = InputDigestBuilder::new(b"domain");
            builder.push_bytes_component("toolchain", "identity", b"toolchain");
            builder.push_keyed_component("source", "src/lib.rs", b"src/lib.rs", &source);
            builder.finish_with_fingerprint()
        };

        assert_eq!(fingerprinted.input_digest, plain);
        assert_eq!(
            fingerprinted.components,
            vec![
                InputFingerprintComponent::new(
                    "toolchain",
                    "identity",
                    Digest::of_bytes(b"toolchain"),
                ),
                InputFingerprintComponent::new("source", "src/lib.rs", source),
            ]
        );
    }

    #[test]
    fn recorded_bytes_are_not_serialized_in_plaintext() {
        let mut builder = InputDigestBuilder::new(b"domain");
        builder.push_bytes_component("environment", "declared", b"secret-value");
        let encoded = serde_json::to_string(&builder.finish_with_fingerprint()).unwrap();

        assert!(!encoded.contains("secret-value"));
        assert!(encoded.contains("\"category\":\"environment\""));
        assert!(encoded.contains("\"label\":\"declared\""));
    }

    #[test]
    fn push_source_hashes_file_contents() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("pkg")).unwrap();
        std::fs::write(tmp.path().join("pkg/main.rs"), b"fn main() {}").unwrap();

        let first = {
            let mut b = InputDigestBuilder::new(b"test.input.v1");
            b.push_source(tmp.path(), "pkg/main.rs").unwrap();
            b.finish()
        };
        let second = {
            let mut b = InputDigestBuilder::new(b"test.input.v1");
            b.push_source(tmp.path(), "pkg/main.rs").unwrap();
            b.finish()
        };
        assert_eq!(first, second, "stable for identical content");

        std::fs::write(tmp.path().join("pkg/main.rs"), b"fn main() { /*!*/ }").unwrap();
        let third = {
            let mut b = InputDigestBuilder::new(b"test.input.v1");
            b.push_source(tmp.path(), "pkg/main.rs").unwrap();
            b.finish()
        };
        assert_ne!(first, third, "content change invalidates the digest");
    }

    #[test]
    fn push_source_hashes_directory_contents() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("Framework.framework");
        std::fs::create_dir_all(source.join("Modules")).unwrap();
        std::fs::write(source.join("Framework"), b"binary").unwrap();
        std::fs::write(
            source.join("Modules/module.modulemap"),
            b"module Framework {}",
        )
        .unwrap();

        let digest = |tmp: &TempDir| {
            let mut builder = InputDigestBuilder::new(b"test.input.v1");
            builder
                .push_source(tmp.path(), "Framework.framework")
                .unwrap();
            builder.finish()
        };
        let first = digest(&tmp);
        assert_eq!(first, digest(&tmp));

        std::fs::write(source.join("Framework"), b"changed").unwrap();
        assert_ne!(first, digest(&tmp));
    }

    #[test]
    fn push_source_distinguishes_an_empty_file_from_an_empty_directory() {
        let tmp = TempDir::new().unwrap();
        let entry = tmp.path().join("entry");
        std::fs::write(&entry, []).unwrap();
        let file_digest = {
            let mut builder = InputDigestBuilder::new(b"test.input.v1");
            builder.push_source(tmp.path(), "entry").unwrap();
            builder.finish()
        };

        std::fs::remove_file(&entry).unwrap();
        std::fs::create_dir(&entry).unwrap();
        let directory_digest = {
            let mut builder = InputDigestBuilder::new(b"test.input.v1");
            builder.push_source(tmp.path(), "entry").unwrap();
            builder.finish()
        };

        assert_ne!(file_digest, directory_digest);
    }

    #[test]
    fn push_source_hashes_directory_entries_and_contents() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("tree/nested")).unwrap();
        std::fs::write(tmp.path().join("tree/nested/value.txt"), b"one").unwrap();

        let digest = || {
            let mut builder = InputDigestBuilder::new(b"test.directory.v1");
            builder.push_source(tmp.path(), "tree").unwrap();
            builder.finish()
        };
        let first = digest();
        let second = digest();
        assert_eq!(first, second);

        std::fs::write(tmp.path().join("tree/nested/value.txt"), b"two").unwrap();
        let changed_content = digest();
        assert_ne!(first, changed_content);

        std::fs::rename(
            tmp.path().join("tree/nested/value.txt"),
            tmp.path().join("tree/nested/renamed.txt"),
        )
        .unwrap();
        assert_ne!(changed_content, digest());
    }

    #[cfg(unix)]
    #[test]
    fn push_source_hashes_directory_symbolic_link_targets() {
        use std::os::unix::fs::symlink;

        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("tree")).unwrap();
        std::fs::write(tmp.path().join("tree/one.txt"), b"same").unwrap();
        std::fs::write(tmp.path().join("tree/two.txt"), b"same").unwrap();
        symlink("one.txt", tmp.path().join("tree/current.txt")).unwrap();

        let digest = || {
            let mut builder = InputDigestBuilder::new(b"test.directory.v1");
            builder.push_source(tmp.path(), "tree").unwrap();
            builder.finish()
        };
        let first = digest();

        std::fs::remove_file(tmp.path().join("tree/current.txt")).unwrap();
        symlink("two.txt", tmp.path().join("tree/current.txt")).unwrap();
        assert_ne!(first, digest());
    }

    #[cfg(unix)]
    #[test]
    fn push_source_hashes_direct_symbolic_links_and_what_they_resolve_to() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let external = TempDir::new().unwrap();
        std::fs::write(external.path().join("one.txt"), b"one").unwrap();
        std::fs::write(external.path().join("two.txt"), b"one").unwrap();
        let link = workspace.path().join("current.txt");
        symlink(external.path().join("one.txt"), &link).unwrap();

        let digest = || digest_source_path(workspace.path(), "current.txt").unwrap();
        let first = digest();

        std::fs::write(external.path().join("one.txt"), b"changed").unwrap();
        let edited = digest();
        assert_ne!(first, edited, "editing the linked file changes the digest");

        std::fs::remove_file(&link).unwrap();
        symlink(external.path().join("two.txt"), &link).unwrap();
        assert_ne!(first, digest(), "retargeting changes the link text");

        std::fs::remove_file(&link).unwrap();
        symlink(external.path().join("missing.txt"), &link).unwrap();
        let mut dangling = b"struo.symlink.input.v1\0".to_vec();
        dangling.extend_from_slice(
            external
                .path()
                .join("missing.txt")
                .to_str()
                .unwrap()
                .as_bytes(),
        );
        assert_eq!(
            digest(),
            Digest::of_bytes(&dangling),
            "a dangling link hashes its text"
        );

        std::fs::remove_file(&link).unwrap();
        symlink("current.txt", &link).unwrap();
        digest_source_path(workspace.path(), "current.txt").unwrap();

        let fifo = external.path().join("fifo");
        assert!(std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success());
        std::fs::remove_file(&link).unwrap();
        symlink(&fifo, &link).unwrap();
        let mut unread = b"struo.symlink.input.v1\0".to_vec();
        unread.extend_from_slice(fifo.to_str().unwrap().as_bytes());
        assert_eq!(
            digest(),
            Digest::of_bytes(&unread),
            "a link to a FIFO is not read"
        );

        std::fs::create_dir(workspace.path().join("package")).unwrap();
        std::fs::write(workspace.path().join("package/dist.js"), b"one").unwrap();
        std::fs::remove_file(&link).unwrap();
        symlink("package", &link).unwrap();
        let inside = digest();
        std::fs::write(workspace.path().join("package/dist.js"), b"two").unwrap();
        assert_eq!(
            inside,
            digest(),
            "a link inside the workspace leaves its target to the graph"
        );
    }

    #[cfg(unix)]
    #[test]
    fn equal_relative_links_to_different_bytes_differ_across_checkouts() {
        use std::os::unix::fs::symlink;

        let digests = ["red", "green"].map(|content| {
            let root = TempDir::new().unwrap();
            std::fs::create_dir_all(root.path().join("checkout/Resources")).unwrap();
            std::fs::create_dir_all(root.path().join("external/data")).unwrap();
            std::fs::write(root.path().join("external/Demo.txt"), content).unwrap();
            std::fs::write(root.path().join("external/data/Demo.txt"), content).unwrap();
            symlink(
                "../../external/Demo.txt",
                root.path().join("checkout/Resources/Demo.txt"),
            )
            .unwrap();
            symlink(
                "../../external/data",
                root.path().join("checkout/Resources/data"),
            )
            .unwrap();
            let checkout = root.path().join("checkout");
            (
                digest_source_path(&checkout, "Resources/Demo.txt").unwrap(),
                digest_source_path(&checkout, "Resources/data").unwrap(),
            )
        });

        assert_ne!(digests[0].0, digests[1].0, "linked file");
        assert_ne!(digests[0].1, digests[1].1, "linked directory");
    }

    #[test]
    fn push_source_propagates_io_errors() {
        let tmp = TempDir::new().unwrap();
        let mut b = InputDigestBuilder::new(b"d");
        let err = b.push_source(tmp.path(), "missing.rs").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    }
}

#[cfg(all(test, unix))]
mod permission_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[tokio::test]
    async fn source_digest_changes_when_only_the_permission_bits_change() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("script.sh");
        let mut bytes = vec![b'x'; 1024 * 1024 + 1];
        std::fs::write(&path, &bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let plain = digest_source_path(workspace.path(), "script.sh").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let executable = digest_source_path(workspace.path(), "script.sh").unwrap();
        assert_ne!(plain, executable);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o4755)).unwrap();
        let setuid = digest_source_path(workspace.path(), "script.sh").unwrap();
        assert_ne!(executable, setuid);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o1755)).unwrap();
        let sticky = digest_source_path(workspace.path(), "script.sh").unwrap();
        assert_ne!(setuid, sticky);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            plain,
            digest_source_path(workspace.path(), "script.sh").unwrap()
        );
        let pool = std::sync::Arc::new(crate::ResourcePool::new(crate::ResourceLimits::new(
            1,
            32 * 1024 * 1024,
        )));
        let permit = pool.acquire(crate::ResourceRequest::default()).await;
        crate::with_resource_permit(permit, async {
            let digest = || digest_source_path(workspace.path(), "script.sh").unwrap();
            assert_eq!(digest(), plain);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o4755)).unwrap();
            assert_eq!(digest(), setuid);
            *bytes.last_mut().unwrap() = b'y';
            std::fs::write(&path, &bytes).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o4755)).unwrap();
            assert_ne!(digest(), setuid);
        })
        .await;
    }

    #[test]
    fn directory_digest_changes_when_a_file_inside_gains_a_special_bit() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir(workspace.path().join("tree")).unwrap();
        let file = workspace.path().join("tree/tool");
        std::fs::write(&file, "x").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plain = digest_source_path(workspace.path(), "tree").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o4755)).unwrap();
        let setuid = digest_source_path(workspace.path(), "tree").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o1755)).unwrap();
        let sticky = digest_source_path(workspace.path(), "tree").unwrap();
        assert_ne!(plain, setuid);
        assert_ne!(setuid, sticky);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(plain, digest_source_path(workspace.path(), "tree").unwrap());
    }
}
