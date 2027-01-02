use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::{Mutex, RwLock};

use base64::Engine;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::{ActionResult, Cas, Digest, Result};

const BUNDLE_SCHEMA: u32 = 1;
pub(super) const MAX_BUNDLE_ENCODED_BYTES: u64 = 8 * 1024 * 1024;
const MAX_BUNDLE_DECODED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_OBSERVED_ACTIONS: usize = 16_384;
const MAX_INLINE_BLOB_BYTES: u64 = 32 * 1024;
const MAX_TOTAL_INLINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PREFETCH_BLOBS: usize = 16;

/// A blob eagerly streamed from the remote cache into a verified temporary file.
///
/// When a caller requested header stripping via `(magic, header_len)` and the
/// decoded blob began with `magic`, `header` holds those leading bytes and
/// `file` contains only the body that followed them.
#[derive(Debug)]
pub struct PrefetchedFile {
    /// Verified temporary file holding the decoded blob (or body after `header`).
    pub file: tempfile::NamedTempFile,
    /// Stripped leading header bytes when the blob matched the requested prefix.
    pub header: Vec<u8>,
}

pub(super) struct PrefetchedBlobSink {
    staging_dir: PathBuf,
    strip_header: Option<(&'static [u8], usize)>,
    header_buf: Vec<u8>,
    state: SinkState,
}

enum SinkState {
    Sniffing,
    Writing {
        file: io::BufWriter<tempfile::NamedTempFile>,
        stripped_header: Vec<u8>,
    },
}

impl PrefetchedBlobSink {
    pub(super) fn new(staging_dir: PathBuf, strip_header: Option<(&'static [u8], usize)>) -> Self {
        let cap = strip_header.map_or(0, |(_, len)| len);
        Self {
            staging_dir,
            strip_header,
            header_buf: Vec::with_capacity(cap),
            state: SinkState::Sniffing,
        }
    }

    fn start_file(&mut self) -> io::Result<()> {
        let mut temp = tempfile::Builder::new()
            .prefix(".struo-prefetch-")
            .tempfile_in(&self.staging_dir)?;
        let stripped_header = match self.strip_header {
            Some((magic, header_len))
                if self.header_buf.len() == header_len && self.header_buf.starts_with(magic) =>
            {
                std::mem::take(&mut self.header_buf)
            }
            _ => {
                if !self.header_buf.is_empty() {
                    temp.write_all(&self.header_buf)?;
                    self.header_buf.clear();
                }
                Vec::new()
            }
        };
        self.state = SinkState::Writing {
            file: io::BufWriter::with_capacity(512 * 1024, temp),
            stripped_header,
        };
        Ok(())
    }

    pub(super) fn finish(mut self) -> io::Result<PrefetchedFile> {
        if matches!(self.state, SinkState::Sniffing) {
            self.start_file()?;
        }
        match self.state {
            SinkState::Sniffing => unreachable!(),
            SinkState::Writing {
                file,
                stripped_header,
            } => {
                let file = file.into_inner().map_err(io::IntoInnerError::into_error)?;
                Ok(PrefetchedFile {
                    file,
                    header: stripped_header,
                })
            }
        }
    }
}

impl Write for PrefetchedBlobSink {
    fn write(&mut self, mut buf: &[u8]) -> io::Result<usize> {
        let total = buf.len();
        if matches!(self.state, SinkState::Sniffing) {
            match self.strip_header {
                Some((_, header_len)) if header_len > 0 => {
                    let need = header_len.saturating_sub(self.header_buf.len());
                    let take = need.min(buf.len());
                    self.header_buf.extend_from_slice(&buf[..take]);
                    buf = &buf[take..];
                    if self.header_buf.len() == header_len {
                        self.start_file()?;
                    }
                }
                _ => {
                    self.start_file()?;
                }
            }
        }
        if !buf.is_empty() {
            match &mut self.state {
                SinkState::Sniffing => unreachable!(),
                SinkState::Writing { file, .. } => file.write_all(buf)?,
            }
        }
        Ok(total)
    }

    fn flush(&mut self) -> io::Result<()> {
        match &mut self.state {
            SinkState::Sniffing => Ok(()),
            SinkState::Writing { file, .. } => file.flush(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ActionBundle {
    schema: u32,
    actions: Vec<(Digest, ActionResult)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    inline_blobs: Vec<(Digest, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    prefetch_blobs: Vec<Digest>,
}

#[derive(Debug, Clone)]
pub(super) struct PrefetchDestination {
    pub staging_dir: Option<PathBuf>,
    pub strip_header: Option<(&'static [u8], usize)>,
}

/// A bundled result to write to the local cache once the build is done.
#[derive(Debug)]
pub(super) struct PendingMirror {
    pub action: Digest,
    pub result: ActionResult,
    /// The local record at the time of the lookup.
    pub replaces: Option<Vec<u8>>,
}

#[derive(Debug, Default)]
pub(super) struct BundleState {
    prefetched_actions: RwLock<HashMap<Digest, ActionResult>>,
    prefetched_blobs: RwLock<HashMap<Digest, Vec<u8>>>,
    observed_actions: Mutex<HashMap<Digest, ActionResult>>,
    pending_mirrors: Mutex<Vec<PendingMirror>>,
    pub(super) output_hints: Mutex<HashMap<Digest, PrefetchDestination>>,
    prefetched_files: Mutex<HashMap<Digest, oneshot::Receiver<Option<PrefetchedFile>>>>,
    prefetch_tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Drop for BundleState {
    fn drop(&mut self) {
        self.cancel_unclaimed_prefetches();
    }
}

pub(super) fn bundle_key(digest: &Digest) -> String {
    format!("ac-bundle/{}", digest.to_hex())
}

impl BundleState {
    pub(super) fn cancel_unclaimed_prefetches(&self) {
        if let Ok(mut hints) = self.output_hints.lock() {
            hints.clear();
        }
        if let Ok(mut map) = self.prefetched_files.lock() {
            map.clear();
        }
        if let Ok(mut tasks) = self.prefetch_tasks.lock() {
            for handle in tasks.drain(..) {
                handle.abort();
            }
        }
    }

    pub(super) fn record_observed(&self, action: Digest, result: &ActionResult) {
        let Ok(mut map) = self.observed_actions.lock() else {
            return;
        };
        if map.len() < MAX_OBSERVED_ACTIONS || map.contains_key(&action) {
            map.insert(action, result.clone());
        }
    }

    pub(super) fn update_prefetched_action(&self, action: Digest, result: &ActionResult) {
        if let Ok(mut map) = self.prefetched_actions.write() {
            if !map.is_empty() {
                map.insert(action, result.clone());
            }
        }
    }

    pub(super) fn lookup_action(&self, action: &Digest) -> Option<ActionResult> {
        self.prefetched_actions
            .read()
            .ok()
            .and_then(|map| map.get(action).cloned())
    }

    pub(super) fn has_blob(&self, digest: &Digest) -> bool {
        self.prefetched_blobs
            .read()
            .is_ok_and(|map| map.contains_key(digest))
    }

    pub(super) fn lookup_blob(&self, digest: &Digest) -> Option<Vec<u8>> {
        self.prefetched_blobs
            .read()
            .ok()
            .and_then(|map| map.get(digest).cloned())
    }

    pub(super) fn queue_mirror(&self, mirror: PendingMirror) -> usize {
        let Ok(mut queue) = self.pending_mirrors.lock() else {
            return 0;
        };
        queue.push(mirror);
        queue.len()
    }

    pub(super) fn take_pending_mirrors(&self) -> Vec<PendingMirror> {
        let Ok(mut queue) = self.pending_mirrors.lock() else {
            return Vec::new();
        };
        std::mem::take(&mut *queue)
    }

    pub(super) fn register_file_prefetch(
        &self,
        digest: Digest,
    ) -> Option<oneshot::Sender<Option<PrefetchedFile>>> {
        let Ok(mut map) = self.prefetched_files.lock() else {
            return None;
        };
        if map.contains_key(&digest) {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        map.insert(digest, rx);
        Some(tx)
    }

    pub(super) fn track_prefetch_task(&self, handle: JoinHandle<()>) {
        if let Ok(mut tasks) = self.prefetch_tasks.lock() {
            tasks.push(handle);
        }
    }

    pub(super) fn take_file_prefetch_rx(
        &self,
        digest: &Digest,
    ) -> Option<oneshot::Receiver<Option<PrefetchedFile>>> {
        self.prefetched_files
            .lock()
            .ok()
            .and_then(|mut map| map.remove(digest))
    }

    pub(super) async fn encode(
        &self,
        local: &Cas,
        prefetch_candidates: &[Digest],
    ) -> Result<Option<Bytes>> {
        let actions: Vec<(Digest, ActionResult)> = {
            let Ok(map) = self.observed_actions.lock() else {
                return Ok(None);
            };
            map.iter().map(|(k, v)| (*k, v.clone())).collect()
        };
        if actions.is_empty() {
            return Ok(None);
        }

        let mut candidate_blobs = HashSet::new();
        for (_, result) in &actions {
            if let Some(digest) = result.stdout {
                candidate_blobs.insert(digest);
            }
            if let Some(digest) = result.stderr {
                candidate_blobs.insert(digest);
            }
            for digest in result.outputs.values() {
                candidate_blobs.insert(*digest);
            }
        }

        let mut inline_blobs = Vec::new();
        let mut inlined_set = HashSet::new();
        let mut total_inline = 0usize;
        for digest in candidate_blobs {
            if total_inline >= MAX_TOTAL_INLINE_BYTES {
                break;
            }
            let Ok(size) = local.blob_size(&digest).await else {
                continue;
            };
            if size == 0 || size > MAX_INLINE_BLOB_BYTES {
                continue;
            }
            let Ok(bytes) = local.get_blob(&digest).await else {
                continue;
            };
            if bytes.len() as u64 > MAX_INLINE_BLOB_BYTES
                || total_inline.saturating_add(bytes.len()) > MAX_TOTAL_INLINE_BYTES
            {
                continue;
            }
            total_inline += bytes.len();
            inlined_set.insert(digest);
            inline_blobs.push((
                digest,
                base64::engine::general_purpose::STANDARD.encode(&bytes),
            ));
        }

        let mut sized_prefetch = Vec::new();
        let mut seen_prefetch = HashSet::new();
        for &digest in prefetch_candidates {
            if inlined_set.contains(&digest) || !seen_prefetch.insert(digest) {
                continue;
            }
            let size = local.blob_size(&digest).await.unwrap_or(0);
            if size == 0 {
                continue;
            }
            sized_prefetch.push((size, digest));
        }
        sized_prefetch.sort_by_key(|a| std::cmp::Reverse(a.0));
        sized_prefetch.truncate(MAX_PREFETCH_BLOBS);
        let prefetch_blobs: Vec<Digest> = sized_prefetch.into_iter().map(|(_, d)| d).collect();

        let bundle = ActionBundle {
            schema: BUNDLE_SCHEMA,
            actions,
            inline_blobs,
            prefetch_blobs,
        };
        let encoded = tokio::task::spawn_blocking(move || -> io::Result<Vec<u8>> {
            let json = serde_json::to_vec(&bundle).map_err(io::Error::other)?;
            let mut encoder = zstd::Encoder::new(Vec::new(), 3)?;
            encoder.write_all(&json)?;
            encoder.finish()
        })
        .await
        .map_err(|error| crate::Error::Io {
            path: local.root().to_path_buf(),
            source: io::Error::other(error.to_string()),
        })?
        .map_err(|source| crate::Error::Io {
            path: local.root().to_path_buf(),
            source,
        })?;

        if encoded.len() as u64 > MAX_BUNDLE_ENCODED_BYTES {
            return Ok(None);
        }
        Ok(Some(Bytes::from(encoded)))
    }

    pub(super) fn decode_and_load(&self, encoded: &[u8]) -> Option<(usize, Vec<Digest>)> {
        let mut decoder = zstd::Decoder::new(encoded).ok()?;
        let mut payload = Vec::new();
        decoder
            .by_ref()
            .take(MAX_BUNDLE_DECODED_BYTES + 1)
            .read_to_end(&mut payload)
            .ok()?;
        if payload.len() as u64 > MAX_BUNDLE_DECODED_BYTES {
            return None;
        }
        let bundle: ActionBundle = serde_json::from_slice(&payload).ok()?;
        if bundle.schema != BUNDLE_SCHEMA {
            return None;
        }
        let count = bundle.actions.len();
        if let Ok(mut actions) = self.prefetched_actions.write() {
            actions.reserve(bundle.actions.len());
            for (digest, result) in bundle.actions {
                actions.insert(digest, result);
            }
        }
        if !bundle.inline_blobs.is_empty() {
            if let Ok(mut blobs) = self.prefetched_blobs.write() {
                for (digest, b64) in bundle.inline_blobs {
                    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&b64) else {
                        continue;
                    };
                    if Digest::of_bytes(&bytes) == digest {
                        blobs.insert(digest, bytes);
                    }
                }
            }
        }
        let mut prefetch_blobs = bundle.prefetch_blobs;
        prefetch_blobs.truncate(MAX_PREFETCH_BLOBS);
        Some((count, prefetch_blobs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn bundle_roundtrip_verifies_inline_blobs_and_preserves_prefetch_blobs() {
        let temp = tempfile::tempdir().unwrap();
        let cas = Cas::open(temp.path());
        let small = b"small verified output";
        let small_blob = cas.put_blob(small).await.unwrap();
        let large = vec![0xAB_u8; 64 * 1024];
        let large_blob = cas.put_blob(&large).await.unwrap();
        let action = Digest::of_bytes(b"action-1");
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([
                ("small.txt".into(), small_blob),
                ("large.bin".into(), large_blob),
            ]),
        };

        let writer = BundleState::default();
        writer.record_observed(action, &result);
        let encoded = writer
            .encode(&cas, &[small_blob, large_blob])
            .await
            .unwrap()
            .expect("bundle bytes");

        let reader = BundleState::default();
        let (count, prefetch) = reader.decode_and_load(&encoded).unwrap();
        assert_eq!(count, 1);
        assert_eq!(prefetch, vec![large_blob]);
        assert_eq!(reader.lookup_action(&action), Some(result));
        assert_eq!(
            reader.lookup_blob(&small_blob).as_deref(),
            Some(small.as_slice())
        );
    }

    #[test]
    fn prefetch_sink_strips_matching_header_and_preserves_nonmatching() {
        let dir = tempfile::tempdir().unwrap();
        let magic = b"struo.file.v1\0";
        let header_len = magic.len() + 4;

        let mut sink = PrefetchedBlobSink::new(dir.path().to_path_buf(), Some((magic, header_len)));
        sink.write_all(&magic[..5]).unwrap();
        sink.write_all(&magic[5..]).unwrap();
        sink.write_all(&0o755_u32.to_le_bytes()).unwrap();
        sink.write_all(b"payload bytes").unwrap();
        let prefetched = sink.finish().unwrap();
        assert_eq!(prefetched.header.len(), header_len);
        assert!(prefetched.header.starts_with(magic));
        assert_eq!(
            std::fs::read(prefetched.file.path()).unwrap(),
            b"payload bytes"
        );

        let mut raw_sink =
            PrefetchedBlobSink::new(dir.path().to_path_buf(), Some((magic, header_len)));
        raw_sink.write_all(b"not a file blob").unwrap();
        let raw = raw_sink.finish().unwrap();
        assert!(raw.header.is_empty());
        assert_eq!(std::fs::read(raw.file.path()).unwrap(), b"not a file blob");
    }
}
