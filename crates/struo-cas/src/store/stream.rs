use std::io::{self, Read};
use std::path::Path;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::mpsc;

use crate::{Digest, Error, Result};

use super::STREAM_CHUNK;

#[cfg(test)]
#[path = "stream_decode_tests.rs"]
mod decode_tests;
#[path = "stream_encoder.rs"]
mod encoder;
#[cfg(test)]
#[path = "stream_guard_tests.rs"]
mod guard_tests;
#[path = "stream_input.rs"]
mod input;
#[path = "stream_writer.rs"]
mod output;
#[path = "stream_producer.rs"]
mod producer;
#[path = "stream_window.rs"]
mod window;
pub(super) use encoder::Mode;
pub(super) use producer::{produce, produce_prefixed_file_fast, produce_prefixed_file_raw};

pub(super) fn window_limit_exceeded(error: &Error) -> bool {
    window::exceeded(error)
}

#[cfg(test)]
pub(super) async fn ingest<R: AsyncRead + Unpin>(
    scratch: &Path,
    reader: R,
) -> Result<(tempfile::TempPath, Digest)> {
    let (path, digest, _, _) =
        ingest_impl::<R, (), io::Sink>(scratch, reader, None, (), false, None).await?;
    Ok((path, digest))
}

pub(super) async fn prepare<R: AsyncRead + Unpin>(
    scratch: &Path,
    reader: R,
    expected: Option<u64>,
) -> Result<(tempfile::TempPath, Digest, std::fs::File)> {
    let (path, digest, file, _) = ingest_impl::<R, (), io::Sink>(
        scratch,
        reader,
        expected.map(|size| (size, false, None)),
        (),
        true,
        None,
    )
    .await?;
    Ok((path, digest, file))
}

pub(super) async fn ingest_remote<R: AsyncRead + Unpin, G: Send + 'static>(
    scratch: &Path,
    reader: R,
    expected: u64,
    compressed: bool,
    guard: G,
) -> Result<(tempfile::TempPath, Digest)> {
    ingest_remote_verified(scratch, reader, expected, compressed, None, guard).await
}

pub(super) async fn ingest_remote_verified<R: AsyncRead + Unpin, G: Send + 'static>(
    scratch: &Path,
    reader: R,
    expected: u64,
    compressed: bool,
    sha256: Option<String>,
    guard: G,
) -> Result<(tempfile::TempPath, Digest)> {
    let (path, digest, _, _) = ingest_impl::<R, G, io::Sink>(
        scratch,
        reader,
        Some((expected, compressed, sha256)),
        guard,
        false,
        None,
    )
    .await?;
    Ok((path, digest))
}

pub(super) async fn ingest_remote_verified_with_tee<
    R: AsyncRead + Unpin,
    W: io::Write + Send + 'static,
    G: Send + 'static,
>(
    scratch: &Path,
    reader: R,
    expected: u64,
    compressed: bool,
    sha256: Option<String>,
    tee: W,
    guard: G,
) -> Result<(tempfile::TempPath, Digest, W)> {
    let (path, digest, _, tee) = ingest_impl(
        scratch,
        reader,
        Some((expected, compressed, sha256)),
        guard,
        true,
        Some(tee),
    )
    .await?;
    Ok((path, digest, tee.expect("tee sink returned")))
}

async fn ingest_impl<R: AsyncRead + Unpin, G: Send + 'static, W: io::Write + Send + 'static>(
    scratch: &Path,
    mut reader: R,
    remote: Option<(u64, bool, Option<String>)>,
    guard: G,
    deferred_sync: bool,
    tee: Option<W>,
) -> Result<(tempfile::TempPath, Digest, std::fs::File, Option<W>)> {
    let (raw_file, raw_path) = temporary(scratch, "stream-")?.into_parts();
    let (encoded_file, encoded_path) = temporary(scratch, "zstd-")?.into_parts();
    let path = raw_path.to_path_buf();
    let (sender, receiver) = mpsc::channel(8);
    let worker = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        encode(raw_file, encoded_file, receiver, remote, deferred_sync, tee)
    });
    let read = async {
        loop {
            // Read into spare capacity: zero-filling a chunk this large makes
            // the allocator purge pages for every read, however short.
            let mut bytes = Vec::with_capacity(STREAM_CHUNK);
            let count = reader.read_buf(&mut bytes).await?;
            let chunk = (count != 0).then_some(bytes);
            sender
                .send(chunk)
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "stream encoder stopped"))?;
            if count == 0 {
                return Ok::<_, io::Error>(());
            }
        }
    }
    .await;
    drop(sender);
    let encoded = worker.await.map_err(|source| Error::Io {
        path: path.clone(),
        source: io::Error::other(source.to_string()),
    })?;
    if let Err(source) = read {
        if source.kind() != io::ErrorKind::BrokenPipe || encoded.is_ok() {
            return Err(Error::Io { path, source });
        }
    }
    let (compressed, digest, file, tee) = encoded.map_err(|source| Error::Io { path, source })?;
    Ok((
        if compressed { encoded_path } else { raw_path },
        digest,
        file,
        tee,
    ))
}

fn temporary(scratch: &Path, prefix: &str) -> Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix(prefix)
        .make_in(scratch, |path| {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(path)
        })
        .map_err(|source| Error::Io {
            path: scratch.to_path_buf(),
            source,
        })
}

#[allow(clippy::too_many_lines)]
fn encode<W: io::Write + Send>(
    raw: std::fs::File,
    encoded: std::fs::File,
    mut receiver: mpsc::Receiver<Option<Vec<u8>>>,
    remote: Option<(u64, bool, Option<String>)>,
    deferred_sync: bool,
    mut tee: Option<W>,
) -> io::Result<(bool, Digest, std::fs::File, Option<W>)> {
    let expected = remote.as_ref().map(|(size, _, _)| *size);
    let compressed = remote
        .as_ref()
        .is_some_and(|(_, compressed, _)| *compressed);
    let sha256 = remote.and_then(|(_, _, sha256)| sha256);
    if compressed {
        let mut output = output::Writer::raw(raw, expected).with_sha256(sha256);
        let mut decoder = zstd::stream::read::Decoder::new(input::Chunks::new(receiver, encoded)?)?;
        decoder.window_log_max(window::MAX_WINDOW_LOG)?;
        if expected.is_some_and(|size| size >= 2 * 1024 * 1024) {
            if let Some(mut sink) = tee.take() {
                const PIPE_CHUNK: usize = 256 * 1024;
                const PIPE_SLOTS: usize = 4;
                let (hash_tx, hash_rx) =
                    std::sync::mpsc::sync_channel::<(Vec<u8>, u64)>(PIPE_SLOTS);
                let (tee_tx, tee_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(PIPE_SLOTS);
                let (free_tx, free_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(PIPE_SLOTS);
                for _ in 0..PIPE_SLOTS {
                    let _ = free_tx.send(vec![0_u8; PIPE_CHUNK]);
                }
                let (output, sink) =
                    std::thread::scope(|scope| -> io::Result<(output::Writer, W)> {
                        let hasher_thread = scope.spawn(move || -> io::Result<output::Writer> {
                            while let Ok((chunk, received)) = hash_rx.recv() {
                                output.push(&chunk)?;
                                output.consider_captured(received);
                                if tee_tx.send(chunk).is_err() {
                                    return Err(io::Error::new(
                                        io::ErrorKind::BrokenPipe,
                                        "tee writer stopped",
                                    ));
                                }
                            }
                            Ok(output)
                        });
                        let tee_thread = scope.spawn(move || -> io::Result<W> {
                            while let Ok(chunk) = tee_rx.recv() {
                                sink.write_all(&chunk)?;
                                let _ = free_tx.try_send(chunk);
                            }
                            sink.flush()?;
                            Ok(sink)
                        });

                        let mut decode_err = None;
                        loop {
                            let Ok(mut buf) = free_rx.recv() else {
                                decode_err = Some(io::Error::new(
                                    io::ErrorKind::BrokenPipe,
                                    "tee writer stopped",
                                ));
                                break;
                            };
                            buf.resize(PIPE_CHUNK, 0);
                            let mut filled = 0;
                            while filled < PIPE_CHUNK {
                                match decoder.read(&mut buf[filled..]) {
                                    Ok(0) => break,
                                    Ok(n) => filled += n,
                                    Err(err) => {
                                        decode_err = Some(window::decode_error(err));
                                        break;
                                    }
                                }
                            }
                            if decode_err.is_some() {
                                break;
                            }
                            if filled == 0 {
                                break;
                            }
                            buf.truncate(filled);
                            let bytes_read = decoder.get_ref().get_ref().received();
                            if hash_tx.send((buf, bytes_read)).is_err() {
                                decode_err = Some(io::Error::new(
                                    io::ErrorKind::BrokenPipe,
                                    "blob verifier stopped",
                                ));
                                break;
                            }
                        }
                        drop(hash_tx);
                        let hash_res = hasher_thread
                            .join()
                            .map_err(|_| io::Error::other("blob verifier thread panicked"))?;
                        let tee_res = tee_thread
                            .join()
                            .map_err(|_| io::Error::other("blob tee thread panicked"))?;
                        if let Some(err) = decode_err {
                            return Err(err);
                        }
                        Ok((hash_res?, tee_res?))
                    })?;
                let captured = decoder.finish().into_inner().finish()?;
                let (compressed, digest, file) = finish(output, Some(captured), deferred_sync)?;
                return Ok((compressed, digest, file, Some(sink)));
            }
        }
        let mut buffer = vec![0_u8; STREAM_CHUNK * 2];
        let mut filled = 0;
        loop {
            let count = decoder
                .read(&mut buffer[filled..])
                .map_err(window::decode_error)?;
            filled += count;
            if count == 0 || filled == buffer.len() {
                if filled > 0 {
                    if let Some(sink) = &mut tee {
                        sink.write_all(&buffer[..filled])?;
                    }
                    output.push(&buffer[..filled])?;
                    output.consider_captured(decoder.get_ref().get_ref().received());
                }
                filled = 0;
            }
            if count == 0 {
                break;
            }
        }
        drop(buffer);
        if let Some(sink) = &mut tee {
            sink.flush()?;
        }
        let captured = decoder.finish().into_inner().finish()?;
        let (compressed, digest, file) = finish(output, Some(captured), deferred_sync)?;
        Ok((compressed, digest, file, tee))
    } else {
        let mut output =
            output::Writer::new(raw, encoded, expected, Mode::Inline)?.with_sha256(sha256);
        loop {
            let chunk = receiver.blocking_recv().ok_or_else(|| {
                io::Error::new(io::ErrorKind::UnexpectedEof, "blob stream interrupted")
            })?;
            let Some(chunk) = chunk else { break };
            if let Some(sink) = &mut tee {
                sink.write_all(&chunk)?;
            }
            output.push(&chunk)?;
        }
        if let Some(sink) = &mut tee {
            sink.flush()?;
        }
        let (compressed, digest, file) = finish(output, None, deferred_sync)?;
        Ok((compressed, digest, file, tee))
    }
}

fn finish(
    output: output::Writer,
    captured: Option<std::fs::File>,
    deferred_sync: bool,
) -> io::Result<(bool, Digest, std::fs::File)> {
    let (compressed, digest, file) = output.prepare(captured)?;
    if !deferred_sync {
        file.sync_all()?;
    }
    Ok((compressed, digest, file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blob;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn fragmented_magic_prefix_and_empty_stream_roundtrip() {
        for bytes in [blob::ZSTD_BLOB_MAGIC.to_vec(), Vec::new()] {
            let temp = tempfile::tempdir().unwrap();
            let expected = bytes.clone();
            let (mut writer, reader) = tokio::io::duplex(1);
            let producer = async move {
                for byte in bytes {
                    writer.write_all(&[byte]).await.unwrap();
                }
            };
            let ((), stored) = tokio::join!(producer, ingest(temp.path(), reader));
            let (path, digest) = stored.unwrap();
            assert_eq!(digest, Digest::of_bytes(&expected));
            assert_eq!(
                blob::decode_bytes(std::fs::read(&path).unwrap()).unwrap(),
                expected
            );
        }
    }

    #[tokio::test]
    async fn cancellation_discards_both_temporary_representations() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let (mut writer, reader) = tokio::io::duplex(64);
        let task = tokio::spawn(async move { ingest(&root, reader).await });
        writer.write_all(&[42; 64]).await.unwrap();
        tokio::task::yield_now().await;
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }
}
