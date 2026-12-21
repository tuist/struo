//! Names a secret value without revealing it.
//!
//! A fingerprint is an HMAC-SHA256 of the value. Without the key, a record
//! or cache key that holds a fingerprint can't be used to test a guessed
//! value. Every machine with the same key gets the same fingerprint for the
//! same value, so records from different machines can be matched, and a
//! leaked value can be traced by fingerprinting it with the key.

use std::io::Write as _;
use std::path::Path;

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use super::resolve::SecretValue;

/// Shortest shared key Struo accepts.
pub const MIN_FINGERPRINT_KEY_BYTES: usize = 32;

const BLOCK: usize = 64;

/// Who else computes the same fingerprints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FingerprintScope {
    /// Every machine configured with the workspace's shared key.
    Shared,
    /// Only this machine, whose own key never leaves it.
    Machine,
}

pub struct Fingerprinter {
    key: Vec<u8>,
    scope: FingerprintScope,
}

/// The key bytes are secret.
impl std::fmt::Debug for Fingerprinter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fingerprinter")
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

impl Fingerprinter {
    /// A fingerprinter whose key the workspace's machines share.
    pub fn shared(key: &[u8]) -> Result<Self, String> {
        if key.len() < MIN_FINGERPRINT_KEY_BYTES {
            return Err(format!(
                "the secret fingerprint key must be at least {MIN_FINGERPRINT_KEY_BYTES} bytes"
            ));
        }
        Ok(Self {
            key: key.to_vec(),
            scope: FingerprintScope::Shared,
        })
    }

    /// A fingerprinter with this machine's own key, created at `path` the
    /// first time and readable only by its owner. The key is written in
    /// full before it appears at `path`, so a concurrent run never reads a
    /// partial key.
    pub fn machine(path: &Path) -> std::io::Result<Self> {
        let key = match std::fs::read(path) {
            Ok(key) => key,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let parent = path
                    .parent()
                    .ok_or_else(|| std::io::Error::other("the key path has no directory"))?;
                std::fs::create_dir_all(parent)?;
                let key: Vec<u8> = [uuid::Uuid::new_v4(), uuid::Uuid::new_v4()]
                    .iter()
                    .flat_map(|id| *id.as_bytes())
                    .collect();
                let mut file = tempfile::NamedTempFile::new_in(parent)?;
                file.write_all(&key)?;
                file.as_file().sync_all()?;
                match file.persist_noclobber(path) {
                    Ok(_) => key,
                    // Another Struo process created it first; use theirs.
                    Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                        std::fs::read(path)?
                    }
                    Err(error) => return Err(error.error),
                }
            }
            Err(error) => return Err(error),
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(path)?.permissions().mode();
            if mode & 0o077 != 0 {
                return Err(std::io::Error::other(format!(
                    "`{}` can be read by other users; run `chmod 600` on it",
                    path.display()
                )));
            }
        }
        if key.len() < MIN_FINGERPRINT_KEY_BYTES {
            return Err(std::io::Error::other(format!(
                "`{}` holds fewer than {MIN_FINGERPRINT_KEY_BYTES} bytes; remove it and Struo creates a new key",
                path.display()
            )));
        }
        Ok(Self {
            key,
            scope: FingerprintScope::Machine,
        })
    }

    #[must_use]
    pub fn scope(&self) -> FingerprintScope {
        self.scope
    }

    /// `hmac-sha256:` and the hex HMAC of the value. The secret's name is
    /// left out, so one value used under two names has one fingerprint.
    #[must_use]
    pub fn fingerprint(&self, value: &SecretValue) -> String {
        format!(
            "hmac-sha256:{}",
            hex::encode(hmac_sha256(&self.key, value.expose().as_bytes()))
        )
    }
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|k| k ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        assert_eq!(
            hex::encode(hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6, a key longer than the block.
        assert_eq!(
            hex::encode(hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }
}
