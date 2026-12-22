use std::io::Read;
use std::path::Path;

use crate::{RemoteIoLimits, Result};

use super::{invalid, local, validate_repository_url};

pub(crate) const MAGIC: &[u8] = b"struo.git-snapshot.v1\0";

pub(crate) fn header(sources: &[String]) -> Result<Vec<u8>> {
    let limits = RemoteIoLimits::default();
    let size = sources.iter().fold(MAGIC.len() + 4, |size, source| {
        size.saturating_add(source.len() + 4)
    });
    if sources.is_empty()
        || sources.len() > limits.max_archive_entries
        || size.saturating_add(sources.len().saturating_mul(32)) as u64
            > limits.max_metadata_bytes / 4
    {
        return Err(invalid(
            "recursive source provenance exceeds snapshot limits",
        ));
    }
    let mut bytes = Vec::with_capacity(size);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(
        &u32::try_from(sources.len())
            .map_err(|_| invalid("too many source origins"))?
            .to_le_bytes(),
    );
    for source in sources {
        bytes.extend_from_slice(
            &u32::try_from(source.len())
                .map_err(|_| invalid("source origin too long"))?
                .to_le_bytes(),
        );
        bytes.extend_from_slice(source.as_bytes());
    }
    Ok(bytes)
}

pub(crate) fn restore(
    logical: &str,
    destination: &Path,
    mut input: impl Read,
    limits: RemoteIoLimits,
) -> Result<()> {
    validate(&[destination.to_path_buf()], &mut input, limits)?;
    let magic = crate::directory_blob::ATOMIC_DIRECTORY_BLOB_MAGIC;
    let mut observed = vec![0; magic.len()];
    input
        .read_exact(&mut observed)
        .map_err(|_| invalid("incomplete source snapshot body"))?;
    if observed != magic {
        return Err(invalid("source snapshot body must be atomic"));
    }
    crate::directory_blob::restore_directory_blob_from_reader(
        logical,
        destination,
        std::io::Cursor::new(observed).chain(input),
    )
}

/// Check the snapshot's header and return the origins it lists.
pub(crate) fn validate(
    destinations: &[std::path::PathBuf],
    input: &mut (impl Read + ?Sized),
    limits: RemoteIoLimits,
) -> Result<Vec<String>> {
    let mut magic = vec![0; MAGIC.len()];
    input
        .read_exact(&mut magic)
        .map_err(|_| invalid("incomplete source snapshot"))?;
    if magic != MAGIC {
        return Err(invalid("invalid source snapshot"));
    }
    let count = read_u32(input)? as usize;
    let mut metadata = (MAGIC.len() + 4) as u64 + (count as u64).saturating_mul(32);
    let format_limit = RemoteIoLimits::default().max_metadata_bytes / 4;
    if count == 0 || count > limits.max_archive_entries || metadata > format_limit {
        return Err(invalid("source snapshot origin count exceeds limits"));
    }
    let outputs: Vec<_> = destinations
        .iter()
        .map(|path| crate::execute::canonicalize_existing_prefix(path))
        .collect();
    let mut origins = Vec::new();
    for _ in 0..count {
        let length = read_u32(input)? as usize;
        metadata = metadata.saturating_add(length as u64 + 4);
        if metadata > format_limit || length as u64 > limits.max_metadata_bytes / 4 {
            return Err(invalid("source snapshot provenance exceeds limits"));
        }
        let mut source = vec![0; length];
        input
            .read_exact(&mut source)
            .map_err(|_| invalid("incomplete source snapshot origin"))?;
        let source =
            String::from_utf8(source).map_err(|_| invalid("non-UTF-8 source snapshot origin"))?;
        validate_repository_url(&source)?;
        if let Ok(path) = reqwest::Url::parse(&source)
            .map_err(|_| invalid("invalid source snapshot origin"))?
            .to_file_path()
        {
            local::validate_source(&path)?;
            let path = crate::execute::canonicalize_existing_prefix(&path);
            if outputs
                .iter()
                .any(|output| output.starts_with(&path) || path.starts_with(output))
            {
                return Err(invalid("cached source snapshot overlaps a retained origin"));
            }
        }
        origins.push(source);
    }
    Ok(origins)
}

fn read_u32(input: &mut (impl Read + ?Sized)) -> Result<u32> {
    let mut bytes = [0; 4];
    input
        .read_exact(&mut bytes)
        .map_err(|_| invalid("incomplete source snapshot header"))?;
    Ok(u32::from_le_bytes(bytes))
}
