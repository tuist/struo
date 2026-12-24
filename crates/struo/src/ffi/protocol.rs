use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use struo_cas::ActionResult;

use crate::{Cache, CacheOptions, Infrastructure};

#[derive(Debug, Default, Deserialize)]
pub(super) struct CacheSelection {
    local_cache_root: Option<PathBuf>,
    workspace_root: Option<PathBuf>,
    infrastructure: Option<Infrastructure>,
}

impl CacheSelection {
    /// Whether the request leaves the choice of cache to Struo.
    pub(super) fn is_empty(&self) -> bool {
        self.local_cache_root.is_none()
            && self.workspace_root.is_none()
            && self.infrastructure.is_none()
    }

    pub(super) fn open(self) -> crate::Result<Cache> {
        let mut options = CacheOptions::new();
        if let Some(root) = self.local_cache_root {
            options = options.root(root);
        }
        if let Some(workspace) = self.workspace_root {
            options = options.workspace(workspace);
        }
        if let Some(infrastructure) = self.infrastructure {
            options = options.infrastructure(infrastructure);
        }
        options.open()
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct CacheRequest {
    #[serde(flatten)]
    pub(super) cache: CacheSelection,
}

#[derive(Debug, Deserialize)]
pub(super) struct BlobPutRequest {
    #[serde(flatten)]
    pub(super) cache: CacheSelection,
    pub(super) bytes: Vec<u8>,
}

#[derive(Debug, Deserialize)]
pub(super) struct DigestRequest {
    #[serde(flatten)]
    pub(super) cache: CacheSelection,
    pub(super) digest: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct FilePutRequest {
    #[serde(flatten)]
    pub(super) cache: CacheSelection,
    pub(super) path: PathBuf,
}

#[derive(Debug, Deserialize)]
pub(super) struct BlobFileRequest {
    #[serde(flatten)]
    pub(super) cache: CacheSelection,
    pub(super) digest: String,
    pub(super) path: PathBuf,
}

#[derive(Debug, Deserialize)]
pub(super) struct ActionResultPutRequest {
    #[serde(flatten)]
    pub(super) cache: CacheSelection,
    pub(super) action_digest: String,
    pub(super) result: ActionResult,
}

#[derive(Debug, Deserialize)]
pub(super) struct ActionDigestRequest {
    #[serde(flatten)]
    pub(super) cache: CacheSelection,
    pub(super) action_digest: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct ActionKeyRequest {
    pub(super) namespace: String,
    pub(super) inputs: Vec<ActionKeyInputRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum ActionKeyInputRequest {
    Bytes { label: String, bytes: Vec<u8> },
    Digest { label: String, digest: String },
}

#[derive(Debug, Serialize)]
pub(super) struct BlobResponse {
    pub(super) bytes: Vec<u8>,
}

#[derive(Debug, Serialize)]
pub(super) struct StatsResponse {
    pub(super) blob_count: u64,
    pub(super) blob_bytes: u64,
    pub(super) action_count: u64,
    pub(super) action_bytes: u64,
}

#[derive(Debug, Deserialize)]
pub(super) struct CollectGarbageRequest {
    #[serde(flatten)]
    pub(super) cache: CacheSelection,
    pub(super) max_bytes: u64,
}

#[derive(Debug, Serialize)]
pub(super) struct CollectGarbageResponse {
    pub(super) bytes_before: u64,
    pub(super) bytes_after: u64,
    pub(super) removed: u64,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum FfiResponse<T> {
    Ok { value: T },
    Error { kind: &'static str, message: String },
}
