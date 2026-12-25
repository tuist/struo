use serde::{Deserialize, Serialize};
use struo_cache_core::Digest;

/// A source preimage over exact raw file bytes, with no metadata, decoding,
/// or newline normalization. The `Digest` value in `Sha256` stores SHA-256
/// bits using the existing lowercase hex codec; do not use `Digest::of_bytes`
/// to construct it, because that function computes BLAKE3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "digest", rename_all = "snake_case")]
pub enum SourceState {
    Absent,
    Sha256(Digest),
}

impl SourceState {
    pub fn of_bytes(bytes: &[u8]) -> Self {
        use sha2::Digest as _;
        Self::Sha256(Digest::from_bytes(sha2::Sha256::digest(bytes).into()))
    }
}
