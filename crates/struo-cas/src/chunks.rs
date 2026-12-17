//! Large blobs stored as a list of content-defined chunks.
//!
//! A large output that differs from an earlier one in a few places, such as
//! an image layout that adds one layer to its parent's, would otherwise be
//! stored again in full. Cutting the bytes where their content says to, not
//! at fixed offsets, makes the unchanged parts produce the same chunks even
//! when an insertion shifts them, and each chunk is stored once.
//!
//! A chunked blob's file holds a chunk list instead of its bytes. Its digest
//! is still the digest of the whole content, so nothing above the store can
//! tell how it is kept. Chunks are ordinary blobs in the same store, verified
//! as they are read; a chunk that fails is removed so it cannot be reused.

use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};

use crate::filesystem::mark_used_blocking;
use crate::integrity::CorruptBlob;
use crate::{blob, Digest};

/// A chunk list is a zstd-wrapped body whose zstd data begins with this
/// skippable frame. The encoder never writes skippable frames, so no stored
/// body of another kind starts this way, and the zstd header already carries
/// the decoded size for readers that only need that.
const SKIPPABLE_FRAME: [u8; 4] = 0x184d_2a5e_u32.to_le_bytes();
const LIST_TAG: &[u8] = b"struo.chunks.v1\0";
const LIST_PREFIX_LEN: usize = blob::ZSTD_BLOB_HEADER_LEN + 4;
const LIST_HEADER_LEN: usize = LIST_PREFIX_LEN + 4 + LIST_TAG.len() + 4;
const ENTRY_LEN: usize = Digest::LEN + 8;
const MIN_CHUNK: usize = 256 * 1024;
const MAX_CHUNK: usize = 4 * 1024 * 1024;
/// With the minimum, cuts land about a mebibyte apart.
const CUT_MASK: u64 = (1 << 20) - 1;
/// A list of more entries than this is not one the writer produced.
const MAX_ENTRIES: usize = 1 << 20;

static GEAR: [u64; 256] = gear();

const fn gear() -> [u64; 256] {
    let mut table = [0_u64; 256];
    let mut state = 0x5354_5255_4f43_4153_u64;
    let mut index = 0;
    while index < 256 {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        table[index] = mixed ^ (mixed >> 31);
        index += 1;
    }
    table
}

pub(crate) struct ChunkList {
    pub(crate) raw_size: u64,
    pub(crate) chunks: Vec<(Digest, u64)>,
}

impl ChunkList {
    fn encode(&self) -> Vec<u8> {
        let frame = LIST_TAG.len() + 4 + self.chunks.len() * ENTRY_LEN;
        let mut out = Vec::with_capacity(LIST_PREFIX_LEN + 4 + frame);
        out.extend_from_slice(&blob::zstd_blob_header(self.raw_size));
        out.extend_from_slice(&SKIPPABLE_FRAME);
        out.extend_from_slice(&u32::try_from(frame).unwrap_or(u32::MAX).to_le_bytes());
        out.extend_from_slice(LIST_TAG);
        out.extend_from_slice(
            &u32::try_from(self.chunks.len())
                .unwrap_or(u32::MAX)
                .to_le_bytes(),
        );
        for (digest, len) in &self.chunks {
            out.extend_from_slice(digest.as_bytes());
            out.extend_from_slice(&len.to_le_bytes());
        }
        out
    }

    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        if !is_list(bytes) {
            return None;
        }
        let raw_size = blob::raw_size_from_header(bytes)?;
        let frame = u32::from_le_bytes(
            bytes
                .get(LIST_PREFIX_LEN..LIST_PREFIX_LEN + 4)?
                .try_into()
                .ok()?,
        ) as usize;
        let body = bytes.get(LIST_PREFIX_LEN + 4..)?;
        if body.len() != frame {
            return None;
        }
        let body = body.strip_prefix(LIST_TAG)?;
        let count = u32::from_le_bytes(body.get(..4)?.try_into().ok()?) as usize;
        let entries = &body[4..];
        if count > MAX_ENTRIES || entries.len() != count * ENTRY_LEN {
            return None;
        }
        let chunks = entries
            .as_chunks::<ENTRY_LEN>()
            .0
            .iter()
            .map(|entry| {
                let digest = Digest::from_bytes(entry[..Digest::LEN].try_into().ok()?);
                let len = u64::from_le_bytes(entry[Digest::LEN..].try_into().ok()?);
                Some((digest, len))
            })
            .collect::<Option<Vec<_>>>()?;
        let total = chunks
            .iter()
            .try_fold(0_u64, |total, (_, len)| total.checked_add(*len))?;
        (total == raw_size).then_some(Self { raw_size, chunks })
    }
}

/// The chunk list `file` holds, if it holds one. Either way the file is left
/// at its start.
pub(crate) fn read_list(file: &mut File, expected: &Digest) -> io::Result<Option<ChunkList>> {
    let mut prefix = Vec::with_capacity(LIST_PREFIX_LEN);
    (&mut *file)
        .take(LIST_PREFIX_LEN as u64)
        .read_to_end(&mut prefix)?;
    file.rewind()?;
    if !is_list(&prefix) {
        return Ok(None);
    }
    let limit = (LIST_HEADER_LEN + MAX_ENTRIES * ENTRY_LEN) as u64;
    let mut bytes = Vec::new();
    (&mut *file).take(limit + 1).read_to_end(&mut bytes)?;
    file.rewind()?;
    ChunkList::parse(&bytes)
        .map(Some)
        .ok_or_else(|| CorruptBlob::io_error(*expected, "malformed chunk list"))
}

/// Write the content `list` names to `sink`, verifying it against `expected`.
pub(crate) fn stream_list<W: Write>(
    blobs: &Path,
    expected: Digest,
    list: ChunkList,
    sink: W,
) -> io::Result<W> {
    let size = list.raw_size;
    let mut reader = ChunkReader::new(blobs, expected, list).take(size.saturating_add(1));
    let mut writer = crate::integrity::HashingWriter::new(sink);
    if io::copy(&mut reader, &mut writer)? != size {
        return Err(CorruptBlob::io_error(
            expected,
            "chunked blob decoded size mismatch",
        ));
    }
    crate::integrity::verify(&expected, &writer.digest())?;
    let mut sink = writer.into_inner();
    sink.flush()?;
    Ok(sink)
}

/// Whether a stored body is a chunk list, judging by its first bytes.
pub(crate) fn is_list(prefix: &[u8]) -> bool {
    prefix.starts_with(blob::ZSTD_BLOB_MAGIC)
        && prefix.get(blob::ZSTD_BLOB_HEADER_LEN..LIST_PREFIX_LEN) == Some(&SKIPPABLE_FRAME[..])
}

/// The digests a chunk list file names, for collection. A file that is not a
/// well-formed list names none.
pub(crate) fn listed_digests(path: &Path) -> Vec<Digest> {
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    match read_list(&mut file, &Digest::from_bytes([0; Digest::LEN])) {
        Ok(Some(list)) => list.chunks.into_iter().map(|(digest, _)| digest).collect(),
        _ => Vec::new(),
    }
}

fn chunk_path(blobs: &Path, digest: &Digest) -> PathBuf {
    let hex = digest.to_hex();
    let (prefix, rest) = hex.split_at(2);
    blobs.join(prefix).join(rest)
}

/// Reads the decoded bytes of a chunked blob, verifying each chunk.
pub(crate) struct ChunkReader {
    blobs: PathBuf,
    parent: Digest,
    pending: std::vec::IntoIter<(Digest, u64)>,
    current: Option<Current>,
}

struct Current {
    reader: Box<dyn Read + Send>,
    hasher: blake3::Hasher,
    remaining: u64,
    digest: Digest,
    path: PathBuf,
}

impl ChunkReader {
    pub(crate) fn new(blobs: &Path, parent: Digest, list: ChunkList) -> Self {
        Self {
            blobs: blobs.to_path_buf(),
            parent,
            pending: list.chunks.into_iter(),
            current: None,
        }
    }

    fn open(&self, digest: Digest, len: u64) -> io::Result<Current> {
        let path = chunk_path(&self.blobs, &digest);
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(CorruptBlob::io_error(self.parent, "a chunk is missing"));
            }
            Err(error) => return Err(error),
        };
        let mut header = Vec::with_capacity(blob::ZSTD_BLOB_HEADER_LEN);
        (&mut file)
            .take(blob::ZSTD_BLOB_HEADER_LEN as u64)
            .read_to_end(&mut header)?;
        let reader: Box<dyn Read + Send> = match blob::raw_size_from_header(&header) {
            Some(size) if size == len => {
                let mut decoder = zstd::stream::read::Decoder::new(file)?;
                decoder.window_log_max(23)?;
                Box::new(decoder.take(len + 1))
            }
            Some(_) => return Err(self.corrupt(&path, "chunk size differs from its list")),
            None => {
                file.rewind()?;
                Box::new(file.take(len + 1))
            }
        };
        Ok(Current {
            reader,
            hasher: blake3::Hasher::new(),
            remaining: len,
            digest,
            path,
        })
    }

    fn corrupt(&self, path: &Path, detail: &str) -> io::Error {
        tracing::warn!(blob_digest = %self.parent, chunk = %path.display(), detail, "removing a corrupt cache chunk");
        let _ = std::fs::remove_file(path);
        CorruptBlob::io_error(self.parent, detail)
    }
}

impl Read for ChunkReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.current.is_none() {
                let Some((digest, len)) = self.pending.next() else {
                    return Ok(0);
                };
                self.current = Some(self.open(digest, len)?);
            }
            let current = self.current.as_mut().expect("chunk is open");
            let read = match current.reader.read(buf) {
                Ok(read) => read,
                Err(error)
                    if error.raw_os_error().is_none()
                        && error.kind() != io::ErrorKind::Interrupted =>
                {
                    let path = current.path.clone();
                    return Err(self.corrupt(&path, "chunk failed to decode"));
                }
                Err(error) => return Err(error),
            };
            if read as u64 > current.remaining {
                let path = current.path.clone();
                return Err(self.corrupt(&path, "chunk is longer than its list says"));
            }
            if read > 0 {
                current.hasher.update(&buf[..read]);
                current.remaining -= read as u64;
                return Ok(read);
            }
            let finished = self.current.take().expect("chunk is open");
            if finished.remaining != 0
                || Digest::from_bytes(*finished.hasher.finalize().as_bytes()) != finished.digest
            {
                return Err(self.corrupt(&finished.path, "chunk failed its integrity check"));
            }
        }
    }
}

/// Cuts written bytes into content-defined chunks and stores each new one.
pub(crate) struct ChunkWriter {
    blobs: PathBuf,
    scratch: PathBuf,
    buf: Vec<u8>,
    rolling: u64,
    whole: blake3::Hasher,
    total: u64,
    chunks: Vec<(Digest, u64)>,
}

impl ChunkWriter {
    pub(crate) fn new(blobs: PathBuf, scratch: PathBuf) -> Self {
        Self {
            blobs,
            scratch,
            buf: Vec::with_capacity(MAX_CHUNK),
            rolling: 0,
            whole: blake3::Hasher::new(),
            total: 0,
            chunks: Vec::new(),
        }
    }

    fn cut(&mut self) -> io::Result<()> {
        let digest = Digest::of_bytes(&self.buf);
        store(&self.blobs, &self.scratch, &digest, &self.buf)?;
        self.chunks.push((digest, self.buf.len() as u64));
        self.buf.clear();
        self.rolling = 0;
        Ok(())
    }

    /// Store the remaining bytes and the list that names every chunk.
    /// Returns the digest of everything written.
    pub(crate) fn finish(mut self, expected: Option<u64>) -> io::Result<Digest> {
        if expected.is_some_and(|expected| expected != self.total) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "blob does not match declared size",
            ));
        }
        if !self.buf.is_empty() || self.chunks.is_empty() {
            self.cut()?;
        }
        let digest = Digest::from_bytes(*self.whole.finalize().as_bytes());
        // A blob that fits one chunk is that chunk, stored as itself.
        if self.chunks.len() > 1 {
            let list = ChunkList {
                raw_size: self.total,
                chunks: self.chunks,
            };
            store_body(&self.blobs, &self.scratch, &digest, &list.encode())?;
        }
        Ok(digest)
    }
}

impl Write for ChunkWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.whole.update(data);
        self.total += data.len() as u64;
        let mut start = 0;
        for (index, byte) in data.iter().enumerate() {
            self.rolling = (self.rolling << 1).wrapping_add(GEAR[usize::from(*byte)]);
            let len = self.buf.len() + index + 1 - start;
            if len >= MAX_CHUNK || (len >= MIN_CHUNK && self.rolling & CUT_MASK == 0) {
                self.buf.extend_from_slice(&data[start..=index]);
                self.cut()?;
                start = index + 1;
            }
        }
        self.buf.extend_from_slice(&data[start..]);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Store `bytes` as the blob `digest` unless the store already holds it.
fn store(blobs: &Path, scratch: &Path, digest: &Digest, bytes: &[u8]) -> io::Result<()> {
    let path = chunk_path(blobs, digest);
    if path.exists() {
        mark_used_blocking(&path);
        return Ok(());
    }
    store_body(blobs, scratch, digest, &blob::encode_bytes(bytes)?)
}

fn store_body(blobs: &Path, scratch: &Path, digest: &Digest, body: &[u8]) -> io::Result<()> {
    let path = chunk_path(blobs, digest);
    if path.exists() {
        mark_used_blocking(&path);
        return Ok(());
    }
    std::fs::create_dir_all(scratch)?;
    let mut temporary = tempfile::NamedTempFile::new_in(scratch)?;
    temporary.write_all(body)?;
    temporary.as_file().sync_all()?;
    std::fs::create_dir_all(path.parent().expect("shard path has a parent"))?;
    match temporary.persist(&path) {
        Ok(_) => Ok(()),
        Err(_) if path.exists() => Ok(()),
        Err(error) => Err(error.error),
    }
}

#[cfg(test)]
#[path = "chunks_tests.rs"]
mod tests;
