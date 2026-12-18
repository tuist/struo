use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::encoder::Mode;
use super::{output, temporary, STREAM_CHUNK};
use crate::{Cas, Digest, Error, Result};

struct Cancellation(Arc<AtomicBool>);
impl Drop for Cancellation {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct Sink {
    output: output::Writer,
    cancelled: Arc<AtomicBool>,
    bounded_writes: bool,
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        check(&self.cancelled)?;
        let bytes = if self.bounded_writes {
            &bytes[..bytes.len().min(super::encoder::PIPELINE_CHUNK)]
        } else {
            bytes
        };
        self.output.push(bytes)?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        check(&self.cancelled)
    }
}

fn check(cancelled: &AtomicBool) -> io::Result<()> {
    if cancelled.load(Ordering::Acquire) {
        Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "blob producer cancelled",
        ))
    } else {
        Ok(())
    }
}

pub(in crate::store) async fn produce<W, G>(
    cas: &Cas,
    guard: G,
    produce: W,
    mode: Mode,
    expected: Option<u64>,
) -> Result<Digest>
where
    W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
    G: Send + 'static,
{
    let scratch = cas.scratch_dir();
    crate::filesystem::ensure_dir(&scratch).await?;
    if matches!(mode, Mode::Raw) {
        return produce_raw(cas, scratch, guard, produce, expected).await;
    }
    let (raw, raw_path) = temporary(&scratch, "stream-")?.into_parts();
    let (encoded, encoded_path) = temporary(&scratch, "zstd-")?.into_parts();
    let raw_name = raw_path.to_path_buf();
    let encoded_name = encoded_path.to_path_buf();
    let owned = cas.clone();
    let cancellation = Cancellation(Arc::new(AtomicBool::new(false)));
    let cancelled = Arc::clone(&cancellation.0);
    let worker = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let mut sink = Sink {
            output: output::Writer::new(raw, encoded, expected, mode)?,
            cancelled,
            bounded_writes: !matches!(mode, Mode::Inline | Mode::Raw),
        };
        {
            let mut writer = io::BufWriter::with_capacity(STREAM_CHUNK, &mut sink);
            produce(&mut writer)?;
            writer.flush()?;
        }
        check(&sink.cancelled)?;
        let (compressed, digest, file) = sink.output.prepare(None)?;
        let destination = owned.blob_path(&digest);
        if destination.try_exists().unwrap_or(false) {
            crate::filesystem::mark_used_blocking(&destination);
        } else {
            file.sync_all()?;
            drop(file);
            check(&sink.cancelled)?;
            let parent = destination.parent().expect("blob shard has a parent");
            std::fs::create_dir_all(parent)?;
            let renamed = std::fs::rename(
                if compressed { &encoded_name } else { &raw_name },
                &destination,
            );
            if renamed.is_err() && !crate::filesystem::already_placed(&destination) {
                renamed?;
            }
            sync_directory(parent)?;
        }
        Ok::<_, io::Error>(digest)
    });
    let result = worker
        .await
        .map_err(|source| Error::Io {
            path: scratch.clone(),
            source: io::Error::other(source.to_string()),
        })?
        .map_err(|source| Error::Io {
            path: scratch,
            source,
        });
    drop((raw_path, encoded_path));
    result
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    std::fs::File::open(path)?.sync_all()
}
#[cfg(not(unix))]
fn sync_directory(_: &Path) -> io::Result<()> {
    Ok(())
}

struct RawSink<'a> {
    file: io::BufWriter<std::fs::File>,
    cancelled: &'a AtomicBool,
    expected: Option<u64>,
    size: u64,
    prefix: Vec<u8>,
    hash_tx: Option<std::sync::mpsc::SyncSender<Vec<u8>>>,
    reuse_rx: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
    hasher: Option<blake3::Hasher>,
}

impl Write for RawSink<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        check(self.cancelled)?;
        if bytes.is_empty() {
            return Ok(0);
        }
        let magic = crate::blob::ZSTD_BLOB_MAGIC;
        if self.prefix.len() < magic.len() {
            let take = (magic.len() - self.prefix.len()).min(bytes.len());
            self.prefix.extend_from_slice(&bytes[..take]);
        }
        self.size = self
            .size
            .checked_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "blob is too large"))?;
        if self.expected.is_some_and(|expected| self.size > expected) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "blob exceeds declared size",
            ));
        }
        if let (Some(tx), Some(rx)) = (&self.hash_tx, &self.reuse_rx) {
            let mut buf = rx
                .try_recv()
                .unwrap_or_else(|_| Vec::with_capacity(bytes.len()));
            buf.clear();
            buf.extend_from_slice(bytes);
            if tx.send(buf).is_err() {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "raw blob hasher stopped",
                ));
            }
        } else if let Some(hasher) = &mut self.hasher {
            hasher.update(bytes);
        }
        self.file.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        check(self.cancelled)?;
        self.file.flush()
    }
}

fn write_raw_stream<W>(
    raw: std::fs::File,
    cancelled: &AtomicBool,
    expected: Option<u64>,
    produce: W,
) -> io::Result<(Digest, u64, Vec<u8>)>
where
    W: FnOnce(&mut dyn Write) -> io::Result<()>,
{
    const RAW_CHUNK: usize = 512 * 1024;
    const SMALL_CHUNK: usize = 64 * 1024;
    const PIPELINE_SLOTS: usize = 4;

    if expected.is_some_and(|len| len >= 2 * 1024 * 1024) {
        let (hash_tx, hash_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(PIPELINE_SLOTS);
        let (reuse_tx, reuse_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(PIPELINE_SLOTS);
        return std::thread::scope(|scope| {
            let hasher_thread = scope.spawn(move || {
                let mut hasher = blake3::Hasher::new();
                while let Ok(chunk) = hash_rx.recv() {
                    hasher.update(&chunk);
                    let _ = reuse_tx.try_send(chunk);
                }
                Digest::from_bytes(*hasher.finalize().as_bytes())
            });
            let mut sink = RawSink {
                file: io::BufWriter::with_capacity(RAW_CHUNK, raw),
                cancelled,
                expected,
                size: 0,
                prefix: Vec::with_capacity(crate::blob::ZSTD_BLOB_MAGIC.len()),
                hash_tx: Some(hash_tx),
                reuse_rx: Some(reuse_rx),
                hasher: None,
            };
            let write_res = {
                let mut writer = io::BufWriter::with_capacity(RAW_CHUNK, &mut sink);
                produce(&mut writer).and_then(|()| writer.flush())
            };
            sink.hash_tx.take();
            let digest = hasher_thread
                .join()
                .map_err(|_| io::Error::other("raw blob hasher thread panicked"))?;
            write_res?;
            sink.file.flush()?;
            Ok((digest, sink.size, sink.prefix))
        });
    }
    let buf_cap = expected
        .and_then(|len| usize::try_from(len).ok())
        .map_or(SMALL_CHUNK, |len| len.clamp(8 * 1024, SMALL_CHUNK));
    let mut sink = RawSink {
        file: io::BufWriter::with_capacity(buf_cap, raw),
        cancelled,
        expected,
        size: 0,
        prefix: Vec::with_capacity(crate::blob::ZSTD_BLOB_MAGIC.len()),
        hash_tx: None,
        reuse_rx: None,
        hasher: Some(blake3::Hasher::new()),
    };
    {
        let mut writer = io::BufWriter::with_capacity(buf_cap, &mut sink);
        produce(&mut writer)?;
        writer.flush()?;
    }
    sink.file.flush()?;
    let digest = Digest::from_bytes(
        *sink
            .hasher
            .expect("inline hasher present")
            .finalize()
            .as_bytes(),
    );
    Ok((digest, sink.size, sink.prefix))
}

/// Fast path for capturing an existing regular file with a prefix header into
/// raw local CAS storage. Reads the source file once into reusable 1 MiB
/// buffers passed through a 3-stage reader -> hasher -> writer pipeline so
/// disk reads, BLAKE3 hashing, and disk writes overlap with zero extra copies
/// and strict byte-for-byte digest consistency.
pub(in crate::store) async fn produce_prefixed_file_raw<G>(
    cas: &Cas,
    source: std::path::PathBuf,
    header: Vec<u8>,
    expected_file_len: u64,
    guard: G,
) -> Result<Digest>
where
    G: Send + 'static,
{
    produce_prefixed_file_impl(cas, source, header, expected_file_len, None, guard).await
}

/// Fast path for capturing a workspace-local regular file with a prefix header.
/// Small files stay raw; large files (>= 2 MiB) stream through multi-threaded
/// fast zstd (`level = -1`) in the writer stage, cutting disk write traffic and
/// writeback stalls by ~3-4x while keeping standard `ZSTD_BLOB_MAGIC` blobs.
pub(in crate::store) async fn produce_prefixed_file_fast<G>(
    cas: &Cas,
    source: std::path::PathBuf,
    header: Vec<u8>,
    expected_file_len: u64,
    workers: u32,
    guard: G,
) -> Result<Digest>
where
    G: Send + 'static,
{
    produce_prefixed_file_impl(
        cas,
        source,
        header,
        expected_file_len,
        Some(workers.max(1)),
        guard,
    )
    .await
}

#[allow(clippy::too_many_lines)]
async fn produce_prefixed_file_impl<G>(
    cas: &Cas,
    source: std::path::PathBuf,
    header: Vec<u8>,
    expected_file_len: u64,
    compress_workers: Option<u32>,
    guard: G,
) -> Result<Digest>
where
    G: Send + 'static,
{
    use std::io::{BufRead, Read};

    const CHUNK_BYTES: usize = 256 * 1024;
    const PIPELINE_THRESHOLD: u64 = 2 * 1024 * 1024;
    const BUFFER_SLOTS: usize = 4;
    const FAST_ZSTD_LEVEL: i32 = -1;

    let scratch = cas.scratch_dir();
    crate::filesystem::ensure_dir(&scratch).await?;
    let (mut raw, raw_path) = temporary(&scratch, "stream-")?.into_parts();
    let raw_name = raw_path.to_path_buf();
    let owned = cas.clone();
    let cancellation = Cancellation(Arc::new(AtomicBool::new(false)));
    let cancelled = Arc::clone(&cancellation.0);

    let worker = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let magic = crate::blob::ZSTD_BLOB_MAGIC;
        let mut prefix = Vec::with_capacity(magic.len());
        let take = magic.len().min(header.len());
        prefix.extend_from_slice(&header[..take]);
        let mut src = std::fs::File::open(&source)?;
        let use_fast_zstd = compress_workers.filter(|_| expected_file_len >= PIPELINE_THRESHOLD);

        let (digest, read_bytes) = if expected_file_len >= PIPELINE_THRESHOLD {
            let (hash_tx, hash_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(BUFFER_SLOTS);
            let (write_tx, write_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(BUFFER_SLOTS);
            let (free_tx, free_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(BUFFER_SLOTS);
            for _ in 0..BUFFER_SLOTS {
                let _ = free_tx.send(vec![0_u8; CHUNK_BYTES]);
            }
            let header_for_hash = header.clone();
            let header_for_write = header;
            let total_raw_len = u64::try_from(header_for_write.len())
                .ok()
                .and_then(|len| len.checked_add(expected_file_len))
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "blob is too large"))?;
            let cancel_ref = &cancelled;
            std::thread::scope(|scope| -> io::Result<(Digest, u64)> {
                let hasher_thread = scope.spawn(move || -> Digest {
                    let mut hasher = blake3::Hasher::new();
                    hasher.update(&header_for_hash);
                    while let Ok(chunk) = hash_rx.recv() {
                        hasher.update(&chunk);
                        if write_tx.send(chunk).is_err() {
                            break;
                        }
                    }
                    Digest::from_bytes(*hasher.finalize().as_bytes())
                });
                let writer_thread = scope.spawn(move || -> io::Result<()> {
                    if let Some(workers) = use_fast_zstd {
                        raw.write_all(&crate::blob::zstd_blob_header(total_raw_len))?;
                        let mut encoder = zstd::stream::write::Encoder::new(
                            io::BufWriter::with_capacity(CHUNK_BYTES, raw),
                            FAST_ZSTD_LEVEL,
                        )?;
                        encoder.set_pledged_src_size(Some(total_raw_len))?;
                        // Each parallel capture keeps several jobs in flight. Use
                        // zstd's minimum parallel job size and a matching window.
                        encoder.window_log(19)?;
                        if workers > 1 && encoder.multithread(workers).is_ok() {
                            let _ = encoder
                                .set_parameter(zstd::zstd_safe::CParameter::JobSize(512 * 1024));
                        }
                        encoder.write_all(&header_for_write)?;
                        while let Ok(chunk) = write_rx.recv() {
                            encoder.write_all(&chunk)?;
                            let _ = free_tx.try_send(chunk);
                        }
                        let mut buffered = encoder.finish()?;
                        buffered.flush()?;
                    } else {
                        raw.write_all(&header_for_write)?;
                        while let Ok(chunk) = write_rx.recv() {
                            raw.write_all(&chunk)?;
                            let _ = free_tx.try_send(chunk);
                        }
                    }
                    Ok(())
                });
                let mut total = 0_u64;
                let mut read_err = None;
                loop {
                    if let Err(err) = check(cancel_ref) {
                        read_err = Some(err);
                        break;
                    }
                    let Ok(mut buf) = free_rx.recv() else {
                        read_err = Some(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "raw blob writer stopped",
                        ));
                        break;
                    };
                    buf.resize(CHUNK_BYTES, 0);
                    let mut filled = 0;
                    while filled < CHUNK_BYTES {
                        match src.read(&mut buf[filled..]) {
                            Ok(0) => break,
                            Ok(n) => filled += n,
                            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                            Err(err) => {
                                read_err = Some(err);
                                break;
                            }
                        }
                    }
                    if read_err.is_some() {
                        break;
                    }
                    if filled == 0 {
                        break;
                    }
                    buf.truncate(filled);
                    if prefix.len() < magic.len() {
                        let need = (magic.len() - prefix.len()).min(buf.len());
                        prefix.extend_from_slice(&buf[..need]);
                    }
                    total = total.saturating_add(u64::try_from(filled).unwrap_or(u64::MAX));
                    if total > expected_file_len {
                        read_err = Some(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "blob exceeds declared size",
                        ));
                        break;
                    }
                    if hash_tx.send(buf).is_err() {
                        read_err = Some(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "raw blob hasher stopped",
                        ));
                        break;
                    }
                }
                drop(hash_tx);
                let digest = hasher_thread
                    .join()
                    .map_err(|_| io::Error::other("raw blob hasher thread panicked"))?;
                let write_res = writer_thread
                    .join()
                    .map_err(|_| io::Error::other("raw blob writer thread panicked"))?;
                if let Some(err) = read_err {
                    return Err(err);
                }
                write_res?;
                Ok((digest, total))
            })?
        } else {
            let mut hasher = blake3::Hasher::new();
            hasher.update(&header);
            raw.write_all(&header)?;
            let buf_len = usize::try_from(expected_file_len)
                .unwrap_or(256 * 1024)
                .clamp(8 * 1024, 256 * 1024);
            // A `BufReader` reads into uninitialized memory, so no buffer is
            // zero-filled per file.
            let mut src = io::BufReader::with_capacity(buf_len, src);
            let mut total = 0_u64;
            loop {
                check(&cancelled)?;
                let slice = match src.fill_buf() {
                    Ok([]) => break,
                    Ok(slice) => slice,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) => return Err(err),
                };
                let n = slice.len();
                if prefix.len() < magic.len() {
                    let need = (magic.len() - prefix.len()).min(slice.len());
                    prefix.extend_from_slice(&slice[..need]);
                }
                total = total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
                if total > expected_file_len {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "blob exceeds declared size",
                    ));
                }
                hasher.update(slice);
                raw.write_all(slice)?;
                src.consume(n);
            }
            (Digest::from_bytes(*hasher.finalize().as_bytes()), total)
        };

        check(&cancelled)?;
        if read_bytes != expected_file_len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "blob does not match declared size",
            ));
        }
        if use_fast_zstd.is_none() && prefix == magic {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "an uncompressed blob cannot begin with the compressed-blob marker",
            ));
        }
        let destination = owned.blob_path(&digest);
        if destination.try_exists().unwrap_or(false) {
            crate::filesystem::mark_used_blocking(&destination);
        } else {
            let parent = destination.parent().expect("blob shard has a parent");
            std::fs::create_dir_all(parent)?;
            let renamed = std::fs::rename(&raw_name, &destination);
            if renamed.is_err() && !crate::filesystem::already_placed(&destination) {
                renamed?;
            }
        }
        Ok::<_, io::Error>(digest)
    });
    let result = worker
        .await
        .map_err(|source| Error::Io {
            path: scratch.clone(),
            source: io::Error::other(source.to_string()),
        })?
        .map_err(|source| Error::Io {
            path: scratch,
            source,
        });
    drop(raw_path);
    result
}

/// Fast path for workspace-private uncompressed blobs: skips creating the
/// unused zstd temporary file, overlaps BLAKE3 hashing with writing through a
/// bounded channel, and relies on atomic rename plus read-time digest
/// verification instead of synchronous `fsync` on large debug executables.
async fn produce_raw<W, G>(
    cas: &Cas,
    scratch: std::path::PathBuf,
    guard: G,
    produce: W,
    expected: Option<u64>,
) -> Result<Digest>
where
    W: FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
    G: Send + 'static,
{
    let (raw, raw_path) = temporary(&scratch, "stream-")?.into_parts();
    let raw_name = raw_path.to_path_buf();
    let owned = cas.clone();
    let cancellation = Cancellation(Arc::new(AtomicBool::new(false)));
    let cancelled = Arc::clone(&cancellation.0);

    let worker = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let (digest, size, prefix) = write_raw_stream(raw, &cancelled, expected, produce)?;
        check(&cancelled)?;
        if expected.is_some_and(|expected| size != expected) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "blob does not match declared size",
            ));
        }
        if prefix == crate::blob::ZSTD_BLOB_MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "an uncompressed blob cannot begin with the compressed-blob marker",
            ));
        }
        let destination = owned.blob_path(&digest);
        if destination.try_exists().unwrap_or(false) {
            crate::filesystem::mark_used_blocking(&destination);
        } else {
            let parent = destination.parent().expect("blob shard has a parent");
            std::fs::create_dir_all(parent)?;
            let renamed = std::fs::rename(&raw_name, &destination);
            if renamed.is_err() && !crate::filesystem::already_placed(&destination) {
                renamed?;
            }
        }
        Ok::<_, io::Error>(digest)
    });
    let result = worker
        .await
        .map_err(|source| Error::Io {
            path: scratch.clone(),
            source: io::Error::other(source.to_string()),
        })?
        .map_err(|source| Error::Io {
            path: scratch,
            source,
        });
    drop(raw_path);
    result
}
