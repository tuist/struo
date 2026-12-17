use super::{CacheProvider, STREAM_REMOTE_UPLOAD_LIMIT};
use crate::{Digest, Result};
use std::io::{self, Write};

impl CacheProvider {
    /// Store bytes from an owned synchronous producer without an intermediate file.
    ///
    /// The producer runs on a blocking worker and must finish successfully before
    /// publication. `guard` stays with that worker through encoding and durable
    /// local publication, including after caller cancellation. Use `()` when no
    /// additional lifetime reservation is needed. Writes notice cancellation;
    /// scratch paths are removed immediately when the future is dropped.
    /// Remote mirroring follows the same bounded policy as [`put_stream`](Self::put_stream).
    pub async fn put_produced<W, G>(&self, guard: G, produce: W) -> Result<Digest>
    where
        W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
        G: Send + 'static,
    {
        self.put_produced_sized(guard, None, produce).await
    }

    /// Like [`put_produced`](Self::put_produced), validating a known byte length
    /// before publication and using it to size the compression workspace.
    pub async fn put_produced_sized<W, G>(
        &self,
        guard: G,
        expected: Option<u64>,
        produce: W,
    ) -> Result<Digest>
    where
        W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
        G: Send + 'static,
    {
        let digest = match self {
            Self::Local(cas) => cas.put_produced_sized(guard, expected, produce).await?,
            Self::Tuist(cache) => {
                cache
                    .local()
                    .put_produced_sized(guard, expected, produce)
                    .await?
            }
            Self::Remote(cache) => {
                cache
                    .local()
                    .put_produced_sized(guard, expected, produce)
                    .await?
            }
        };
        self.mirror_produced(digest).await
    }

    /// Like [`put_produced_sized`](Self::put_produced_sized), storing the
    /// bytes locally as content-defined chunks. A large blob that repeats most
    /// of one already stored adds only its new chunks to the local cache.
    /// Remote mirroring is unchanged: remote caches receive the whole blob.
    pub async fn put_produced_chunked<W, G>(
        &self,
        guard: G,
        expected: Option<u64>,
        produce: W,
    ) -> Result<Digest>
    where
        W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
        G: Send + 'static,
    {
        let digest = self
            .local()
            .put_produced_chunked(guard, expected, produce)
            .await?;
        self.mirror_produced(digest).await
    }

    /// Overlap compression with an owned synchronous blob producer.
    ///
    /// The caller supplies a guard covering two worker reservations. One worker
    /// produces and hashes bytes; a second compresses from a bounded one-chunk queue. Both
    /// workers finish before the guard is released, even on error or cancellation.
    /// Use [`put_produced`](Self::put_produced) when no additional capacity is available.
    /// Publication, digest validation and remote mirroring semantics are unchanged.
    pub async fn put_produced_pipelined<W, G>(&self, guard: G, produce: W) -> Result<Digest>
    where
        W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
        G: Send + 'static,
    {
        self.put_produced_pipelined_sized(guard, None, produce)
            .await
    }

    /// Like [`put_produced_pipelined`](Self::put_produced_pipelined), with a
    /// known byte length validated before publication.
    pub async fn put_produced_pipelined_sized<W, G>(
        &self,
        guard: G,
        expected: Option<u64>,
        produce: W,
    ) -> Result<Digest>
    where
        W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
        G: Send + 'static,
    {
        let digest = match self {
            Self::Local(cas) => {
                cas.put_produced_pipelined_sized(guard, expected, produce)
                    .await?
            }
            Self::Tuist(cache) => {
                cache
                    .local()
                    .put_produced_pipelined_sized(guard, expected, produce)
                    .await?
            }
            Self::Remote(cache) => {
                cache
                    .local()
                    .put_produced_pipelined_sized(guard, expected, produce)
                    .await?
            }
        };
        self.mirror_produced(digest).await
    }

    /// Like [`put_produced_sized`](Self::put_produced_sized), storing the bytes
    /// uncompressed. Trades local disk for capture time on large outputs.
    pub async fn put_produced_raw_sized<W, G>(
        &self,
        guard: G,
        expected: Option<u64>,
        produce: W,
    ) -> Result<Digest>
    where
        W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
        G: Send + 'static,
    {
        let digest = self
            .local()
            .put_produced_raw_sized(guard, expected, produce)
            .await?;
        self.mirror_produced(digest).await
    }

    /// Store an existing regular file with a prefix header uncompressed in the
    /// local tier, overlapping disk reads, BLAKE3 hashing, and writes.
    pub async fn put_prefixed_file_raw_sized<G>(
        &self,
        guard: G,
        source: std::path::PathBuf,
        header: Vec<u8>,
        expected_file_len: u64,
    ) -> Result<Digest>
    where
        G: Send + 'static,
    {
        let digest = self
            .local()
            .put_prefixed_file_raw_sized(guard, source, header, expected_file_len)
            .await?;
        self.mirror_produced(digest).await
    }

    /// Store an existing regular file with a prefix header in the local tier,
    /// using fast multi-threaded zstd compression for large files (>= 2 MiB)
    /// to cut disk write amplification while overlapping reads and hashing.
    pub async fn put_prefixed_file_fast_sized<G>(
        &self,
        guard: G,
        source: std::path::PathBuf,
        header: Vec<u8>,
        expected_file_len: u64,
        workers: u32,
    ) -> Result<Digest>
    where
        G: Send + 'static,
    {
        let digest = self
            .local()
            .put_prefixed_file_fast_sized(guard, source, header, expected_file_len, workers)
            .await?;
        self.mirror_produced(digest).await
    }

    /// Produce and hash on one worker and compress on two zstd workers.
    /// Supply a guard covering all three reservations; the encoder and its
    /// workers are destroyed before this guard is released, even on cancellation.
    pub async fn put_produced_parallel_sized<W, G>(
        &self,
        guard: G,
        expected: u64,
        produce: W,
    ) -> Result<Digest>
    where
        W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
        G: Send + 'static,
    {
        self.put_produced_parallel_sized_with_extra(guard, expected, false, produce)
            .await
    }

    /// Internal capture path. Set `third_worker` only when `guard` covers a
    /// fourth reservation in addition to the producer and two codec workers.
    #[doc(hidden)]
    pub async fn put_produced_parallel_sized_with_extra<W, G>(
        &self,
        guard: G,
        expected: u64,
        third_worker: bool,
        produce: W,
    ) -> Result<Digest>
    where
        W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
        G: Send + 'static,
    {
        let digest = self
            .local()
            .put_produced_parallel_sized(guard, expected, 2 + u32::from(third_worker), produce)
            .await?;
        self.mirror_produced(digest).await
    }

    async fn mirror_produced(&self, digest: Digest) -> Result<Digest> {
        if let Self::Tuist(cache) = self {
            if cache.local().blob_size(&digest).await? <= STREAM_REMOTE_UPLOAD_LIMIT {
                let bytes = cache.local().get_blob(&digest).await?;
                let _ = cache.put_blob(&bytes).await?;
            }
        }
        if let Self::Remote(cache) = self {
            if cache.local().blob_size(&digest).await? <= STREAM_REMOTE_UPLOAD_LIMIT {
                cache.publish_local_blob(&digest).await;
            }
        }
        Ok(digest)
    }
}
