//! Binary encoding for file-shaped action outputs.
//!
//! Raw file bytes alone cannot preserve Unix permission bits on restore.
//! This format stores the mode beside the contents while keeping directory
//! output encoding separate.

use std::io::Read;
use std::path::Path;

use struo_cas::Digest;

use crate::digest_writer::DigestWriter;
use crate::{Error, Result};

pub(crate) const FILE_BLOB_MAGIC: &[u8] = b"struo.file.v1\0";
const FILE_BLOB_HEADER_LEN: usize = FILE_BLOB_MAGIC.len() + size_of::<u32>();

/// Magic prefix and header byte length for regular-file CAS blobs, so callers
/// can eagerly strip the framing header while streaming remote output blobs.
pub const fn file_blob_prefetch_header() -> (&'static [u8], usize) {
    (FILE_BLOB_MAGIC, FILE_BLOB_HEADER_LEN)
}

pub(crate) fn file_blob_len(metadata: &std::fs::Metadata) -> Option<u64> {
    metadata
        .is_file()
        .then(|| metadata.len().checked_add(FILE_BLOB_HEADER_LEN as u64))
        .flatten()
}

#[cfg(test)]
pub(crate) fn capture_file_blob(path: &Path) -> std::io::Result<Vec<u8>> {
    let metadata = std::fs::metadata(path)?;
    let header = file_blob_header(&metadata);
    let content = std::fs::read(path)?;
    let mut out = Vec::with_capacity(header.len() + content.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&content);
    Ok(out)
}

pub(crate) fn write_file_blob(
    path: &Path,
    metadata: &std::fs::Metadata,
    mut writer: impl std::io::Write,
) -> std::io::Result<()> {
    writer.write_all(&file_blob_header(metadata))?;
    write_file_content(path, metadata, writer)
}

pub(crate) fn write_file_content(
    path: &Path,
    metadata: &std::fs::Metadata,
    mut writer: impl std::io::Write,
) -> std::io::Result<()> {
    let file = std::fs::File::open(path)?;
    let capacity = usize::try_from(metadata.len())
        .unwrap_or(usize::MAX)
        .clamp(8 * 1024, 256 * 1024);
    let mut reader = std::io::BufReader::with_capacity(capacity, file);
    std::io::copy(&mut reader, &mut writer)?;
    Ok(())
}

pub(crate) fn file_blob_header(metadata: &std::fs::Metadata) -> [u8; FILE_BLOB_HEADER_LEN] {
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o777
    };
    #[cfg(not(unix))]
    let mode = 0o644_u32;

    let mut header = [0u8; FILE_BLOB_HEADER_LEN];
    header[..FILE_BLOB_MAGIC.len()].copy_from_slice(FILE_BLOB_MAGIC);
    header[FILE_BLOB_MAGIC.len()..].copy_from_slice(&mode.to_le_bytes());
    header
}

/// Digest a source file for use as an action input. It matches
/// [`digest_file_blob`] for every file whose mode has no special bits, and also
/// covers the setuid, setgid, and sticky bits, which an action that runs on the
/// host can observe.
pub(crate) fn digest_source_file(
    path: &Path,
    metadata: &std::fs::Metadata,
) -> std::io::Result<Digest> {
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o7777
    };
    #[cfg(not(unix))]
    let mode = 0o644_u32;
    let mut header = Vec::with_capacity(FILE_BLOB_MAGIC.len() + 4);
    header.extend_from_slice(FILE_BLOB_MAGIC);
    header.extend_from_slice(&mode.to_le_bytes());
    let file = std::fs::File::open(path)?;
    digest_source_payload(&header, file, metadata.len())
}

fn digest_source_payload(header: &[u8], reader: impl Read, len: u64) -> std::io::Result<Digest> {
    use std::io::{BufReader, Write};

    const BUFFER: usize = 1024 * 1024;
    if len < BUFFER as u64
        || crate::resource_scope::current()
            .is_none_or(|permit| permit.request().memory_bytes < 16 * BUFFER as u64)
    {
        return Digest::of_parts_and_reader(&[header], reader);
    }

    let mut writer = DigestWriter::default();
    writer.write_all(header)?;
    std::io::copy(&mut BufReader::with_capacity(BUFFER, reader), &mut writer)?;
    Ok(writer.finish())
}

pub(crate) fn digest_file_blob(
    path: &Path,
    metadata: &std::fs::Metadata,
) -> std::io::Result<Digest> {
    let mut writer = DigestWriter::default();
    write_file_blob(path, metadata, &mut writer)?;
    Ok(writer.finish())
}

/// [`digest_file_blob`] of a large file, hashed by up to `workers` threads that
/// each read their own parts of it.
#[cfg(unix)]
pub(crate) fn digest_large_file_blob(
    path: &Path,
    metadata: &std::fs::Metadata,
    workers: usize,
) -> std::io::Result<Digest> {
    use blake3::hazmat::{merge_subtrees_non_root, merge_subtrees_root, HasherExt, Mode};
    use std::os::unix::fs::FileExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // BLAKE3 hashes a tree, so parts of a power of two bytes can be hashed on
    // their own and merged.
    const PART: u64 = 8 * 1024 * 1024;
    const BUFFER: usize = 256 * 1024;

    fn merge(parts: &[blake3::hazmat::ChainingValue]) -> blake3::hazmat::ChainingValue {
        if let [only] = parts {
            return *only;
        }
        let (left, right) = parts.split_at(parts.len().next_power_of_two() / 2);
        merge_subtrees_non_root(&merge(left), &merge(right), Mode::Hash)
    }

    let header = file_blob_header(metadata);
    let header_len = header.len() as u64;
    let total = header_len + metadata.len();
    let parts = usize::try_from(total.div_ceil(PART)).map_err(std::io::Error::other)?;
    if parts < 2 {
        return digest_file_blob(path, metadata);
    }
    let file = std::fs::File::open(path)?;
    let hash_part = |index: usize, buffer: &mut [u8]| {
        let mut offset = index as u64 * PART;
        let end = (offset + PART).min(total);
        let mut hasher = blake3::Hasher::new();
        hasher.set_input_offset(offset);
        if index == 0 {
            hasher.update(&header);
            offset = header_len;
        }
        while offset < end {
            let wanted = usize::try_from(end - offset).map_or(BUFFER, |left| left.min(BUFFER));
            file.read_exact_at(&mut buffer[..wanted], offset - header_len)?;
            hasher.update(&buffer[..wanted]);
            offset += wanted as u64;
        }
        Ok::<_, std::io::Error>(hasher.finalize_non_root())
    };
    let next = AtomicUsize::new(0);
    let work = || {
        let mut buffer = vec![0; BUFFER];
        let mut hashed = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= parts {
                return Ok::<_, std::io::Error>(hashed);
            }
            hashed.push((index, hash_part(index, &mut buffer)?));
        }
    };
    let mut hashed = std::thread::scope(|scope| {
        let helpers = (1..workers.min(parts))
            .map(|_| scope.spawn(work))
            .collect::<Vec<_>>();
        let mut hashed = work()?;
        for helper in helpers {
            hashed.extend(
                helper
                    .join()
                    .map_err(|_| std::io::Error::other("hasher thread panicked"))??,
            );
        }
        Ok::<_, std::io::Error>(hashed)
    })?;
    if file.metadata()?.len() != metadata.len() {
        return Err(std::io::Error::other("file changed while it was hashed"));
    }
    hashed.sort_unstable_by_key(|(index, _)| *index);
    let values = hashed
        .into_iter()
        .map(|(_, value)| value)
        .collect::<Vec<_>>();
    let (left, right) = values.split_at(parts.next_power_of_two() / 2);
    let root = merge_subtrees_root(&merge(left), &merge(right), Mode::Hash);
    Ok(Digest::from_bytes(*root.as_bytes()))
}

#[cfg(not(unix))]
pub(crate) fn digest_large_file_blob(
    path: &Path,
    metadata: &std::fs::Metadata,
    _workers: usize,
) -> std::io::Result<Digest> {
    digest_file_blob(path, metadata)
}

pub(crate) fn digest_raw_file(
    path: &Path,
    metadata: &std::fs::Metadata,
) -> std::io::Result<Digest> {
    let mut writer = DigestWriter::default();
    write_file_content(path, metadata, &mut writer)?;
    Ok(writer.finish())
}

pub(crate) fn read_file_blob_mode(logical_path: &str, reader: &mut impl Read) -> Result<u32> {
    let mut header = [0_u8; FILE_BLOB_MAGIC.len() + 4];
    let mut filled = 0;
    while filled < header.len() {
        match reader.read(&mut header[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(source) => {
                return Err(Error::RestoreOutput {
                    path: logical_path.to_string(),
                    source,
                });
            }
        }
    }
    let (mode, _) = decode_file_blob(logical_path, &header[..filled])?;
    Ok(mode)
}

pub(crate) fn restore_file_blob_from_reader(
    logical_path: &str,
    abs: &Path,
    mut reader: impl Read,
) -> Result<()> {
    let mode = read_file_blob_mode(logical_path, &mut reader)?;
    crate::restore_file::restore(abs, reader, mode, None).map_err(|source| Error::RestoreOutput {
        path: logical_path.to_string(),
        source,
    })
}

fn decode_file_blob<'a>(logical_path: &str, bytes: &'a [u8]) -> Result<(u32, &'a [u8])> {
    if !bytes.starts_with(FILE_BLOB_MAGIC) {
        return Err(Error::InvalidFileOutput {
            path: logical_path.to_string(),
            message: "missing file blob magic".to_string(),
        });
    }
    let mode_bytes = bytes
        .get(FILE_BLOB_MAGIC.len()..FILE_BLOB_MAGIC.len() + 4)
        .ok_or_else(|| Error::InvalidFileOutput {
            path: logical_path.to_string(),
            message: "truncated file mode".to_string(),
        })?;
    let content = bytes.get(FILE_BLOB_MAGIC.len() + 4..).unwrap_or_default();
    let mut raw_mode = [0u8; 4];
    raw_mode.copy_from_slice(mode_bytes);
    Ok((u32::from_le_bytes(raw_mode) & 0o777, content))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn admitted_large_source_reads_serially_to_eof_with_a_larger_buffer() {
        use std::io::{self, Cursor};
        use std::sync::Arc;

        struct Observe<'a> {
            reader: Cursor<&'a [u8]>,
            requests: &'a mut Vec<usize>,
            interrupted: bool,
            fail_after_first_read: bool,
        }

        impl Read for Observe<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if !std::mem::replace(&mut self.interrupted, true) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                if self.fail_after_first_read && self.reader.position() > 0 {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                let len = buf.len().min(80 * 1024);
                let count = self.reader.read(&mut buf[..len])?;
                if count > 0 {
                    self.requests.push(buf.len());
                }
                Ok(count)
            }
        }

        const MIB: usize = 1024 * 1024;
        let header = b"struo.file.v1\0\xed\x09\0\0";
        let bytes = [&[0xab; 13][..], &vec![0x37; MIB][..], b"tail"].concat();
        let expected = Digest::of_bytes(&[&header[..], &bytes].concat());
        let hash = |observed: &mut Vec<usize>, len, fail_after_first_read| {
            observed.clear();
            digest_source_payload(
                header,
                Observe {
                    reader: Cursor::new(bytes.as_slice()),
                    requests: observed,
                    interrupted: false,
                    fail_after_first_read,
                },
                len,
            )
        };
        let pool = Arc::new(crate::ResourcePool::new(crate::ResourceLimits::new(
            1,
            64 * MIB as u64,
        )));
        let request = crate::ResourceRequest::new(1, 32 * MIB as u64);
        let permit = pool.acquire(request).await;
        let mut observed = Vec::new();
        assert_eq!(hash(&mut observed, MIB as u64, false).unwrap(), expected);
        let fallback_max = *observed.iter().max().unwrap();
        crate::with_resource_permit(permit, async {
            assert_eq!(hash(&mut observed, MIB as u64, false).unwrap(), expected);
            assert!(observed.iter().filter(|&&size| size == MIB).count() > 1);
            assert_eq!(
                hash(&mut observed, MIB as u64 - 1, false).unwrap(),
                expected
            );
            assert_eq!(observed.iter().max(), Some(&fallback_max));
            assert_eq!(
                hash(&mut observed, MIB as u64, true).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        })
        .await;
        let small = pool
            .acquire(crate::ResourceRequest::new(1, 16 * MIB as u64 - 1))
            .await;
        crate::with_resource_permit(small, async {
            assert_eq!(hash(&mut observed, MIB as u64, false).unwrap(), expected);
            assert_eq!(observed.iter().max(), Some(&fallback_max));
        })
        .await;
    }

    #[test]
    fn streamed_modern_and_legacy_digests_match_exact_reference_bytes() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("file");
        for size in [0_usize, 4096, 256 * 1024 + 37, 1024 * 1024 + 5] {
            let bytes: Vec<u8> = (0..size).map(|index| index.to_le_bytes()[0]).collect();
            std::fs::write(&path, &bytes).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();
            assert_eq!(
                digest_raw_file(&path, &metadata).unwrap(),
                Digest::of_bytes(&bytes)
            );
            assert_eq!(
                digest_file_blob(&path, &metadata).unwrap(),
                Digest::of_bytes(&capture_file_blob(&path).unwrap())
            );
        }
    }

    #[test]
    fn restoring_a_file_preserves_existing_readers() {
        use std::io::Seek;

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("output");
        std::fs::write(&path, b"original output").unwrap();
        let mut reader = std::fs::File::open(&path).unwrap();
        let mut blob = file_blob_header(&std::fs::metadata(&path).unwrap()).to_vec();
        blob.extend_from_slice(b"replacement output");

        restore_file_blob_from_reader("output", &path, std::io::Cursor::new(blob)).unwrap();

        reader.rewind().unwrap();
        let mut original = Vec::new();
        reader.read_to_end(&mut original).unwrap();
        assert_eq!(original, b"original output");
        assert_eq!(std::fs::read(path).unwrap(), b"replacement output");
    }

    #[test]
    fn failed_file_restore_preserves_the_existing_output() {
        struct FailedReader;
        impl Read for FailedReader {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("interrupted blob read"))
            }
        }

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("output");
        std::fs::write(&path, b"original output").unwrap();
        let header = file_blob_header(&std::fs::metadata(&path).unwrap());
        let reader = std::io::Cursor::new(header).chain(FailedReader);

        assert!(restore_file_blob_from_reader("output", &path, reader).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"original output");
    }

    #[test]
    fn decode_rejects_missing_magic() {
        let error = decode_file_blob("out/file", b"raw").unwrap_err();

        assert!(matches!(error, Error::InvalidFileOutput { .. }));
        assert!(error.to_string().contains("missing file blob magic"));
    }

    #[test]
    fn decode_rejects_truncated_mode() {
        let mut bytes = Vec::from(FILE_BLOB_MAGIC);
        bytes.extend_from_slice(&[1, 2, 3]);

        let error = decode_file_blob("out/file", &bytes).unwrap_err();

        assert!(matches!(error, Error::InvalidFileOutput { .. }));
        assert!(error.to_string().contains("truncated file mode"));
    }

    #[test]
    fn streaming_digest_matches_captured_file_blob() {
        let tmp = TempDir::new().unwrap();
        for (name, bytes) in [
            ("empty", Vec::new()),
            ("small", b"x".to_vec()),
            ("large", vec![b'x'; 1024 * 1024]),
        ] {
            let path = tmp.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();

            assert_eq!(
                digest_file_blob(&path, &metadata).unwrap(),
                Digest::of_bytes(&capture_file_blob(&path).unwrap())
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn streaming_digest_matches_non_default_file_modes() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("mode");
        std::fs::write(&path, b"content").unwrap();
        for mode in [0o600, 0o755] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();

            assert_eq!(
                digest_file_blob(&path, &metadata).unwrap(),
                Digest::of_bytes(&capture_file_blob(&path).unwrap())
            );
        }
    }

    #[test]
    fn hashing_a_file_in_parts_matches_hashing_it_whole() {
        const PART: usize = 8 * 1024 * 1024;
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("source");
        let bytes = (0..5 * PART + 7)
            .map(|index| u8::try_from(index % 251).unwrap())
            .collect::<Vec<_>>();
        for blob_len in [PART, PART + 1, 2 * PART, 3 * PART - 1, 5 * PART + 7] {
            std::fs::write(&path, &bytes[..blob_len - FILE_BLOB_HEADER_LEN]).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();
            let whole = digest_file_blob(&path, &metadata).unwrap();
            for workers in [1, 3, 8] {
                assert_eq!(
                    digest_large_file_blob(&path, &metadata, workers).unwrap(),
                    whole,
                    "{blob_len} bytes, {workers} workers"
                );
            }
        }
    }

    #[test]
    fn streaming_restore_matches_buffered_restore() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("source");
        let restored = tmp.path().join("restored");
        let bytes = vec![b'x'; 1024 * 1024];
        std::fs::write(&source, &bytes).unwrap();
        let blob = capture_file_blob(&source).unwrap();

        restore_file_blob_from_reader("restored", &restored, blob.as_slice()).unwrap();

        assert_eq!(std::fs::read(restored).unwrap(), bytes);
    }

    #[test]
    #[cfg(unix)]
    fn restore_replaces_a_read_only_output_left_by_an_earlier_restore() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let restored = dir.path().join("restored");
        std::fs::write(&source, b"signed").unwrap();
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o555)).unwrap();
        let blob = capture_file_blob(&source).unwrap();

        restore_file_blob_from_reader("restored", &restored, blob.as_slice()).unwrap();
        restore_file_blob_from_reader("restored", &restored, blob.as_slice()).unwrap();

        assert_eq!(std::fs::read(restored).unwrap(), b"signed");
    }
}
