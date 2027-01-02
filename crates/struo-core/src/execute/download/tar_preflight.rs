use std::io::{Read, Result};

use crate::RemoteIoLimits;

pub(super) const MAX_PATH_BYTES: u64 = 4096;

pub(super) fn entry_name(entry: &tar::Entry<'_, impl Read>) -> Result<String> {
    let path = entry.path_bytes();
    if path.len() as u64 > MAX_PATH_BYTES
        || entry
            .link_name_bytes()
            .is_some_and(|link| link.len() as u64 > MAX_PATH_BYTES)
    {
        return Err(std::io::Error::other(
            "tar archive path metadata limit exceeded",
        ));
    }
    Ok(String::from_utf8_lossy(&path).into_owned())
}

pub(super) fn check(
    mut reader: impl Read,
    limits: RemoteIoLimits,
    mut contents_left: u64,
) -> Result<()> {
    let mut metadata_left = limits.max_metadata_bytes;
    let mut pending_size = None;
    let mut pending_name = false;
    let mut entries = 0;
    loop {
        let mut block = [0_u8; 512];
        if reader.read(&mut block[..1])? == 0 {
            return Ok(());
        }
        reader.read_exact(&mut block[1..])?;
        if block.iter().all(|byte| *byte == 0) {
            return Ok(());
        }
        entries += 1;
        if entries > limits.max_archive_entries {
            return Err(std::io::Error::other("tar archive entry limit exceeded"));
        }
        debit(&mut metadata_left, 512, "metadata")?;
        let header = tar::Header::from_byte_slice(&block);
        let kind = header.entry_type();
        if kind.is_gnu_sparse() {
            return Err(std::io::Error::other("sparse tar entries are unsupported"));
        }
        if (kind.is_gnu_longname() || kind.is_gnu_longlink())
            && header.entry_size()? > MAX_PATH_BYTES
        {
            return Err(std::io::Error::other(
                "tar archive path metadata limit exceeded",
            ));
        }
        let extension = kind.is_gnu_longname()
            || kind.is_gnu_longlink()
            || kind.is_pax_local_extensions()
            || kind.is_pax_global_extensions();
        if kind.is_gnu_longname() && pending_name {
            return Err(std::io::Error::other("duplicate tar long name"));
        }
        pending_name = kind.is_gnu_longname() || (extension && pending_name);
        let recognized = header.as_gnu().is_some() || header.as_ustar().is_some();
        // The decoder consumes a local PAX size on an exposed name record
        // instead of forwarding it to the file, which could truncate the file.
        if kind.is_gnu_longname() && !recognized && pending_size.is_some() {
            return Err(std::io::Error::other("PAX size before mixed tar long name"));
        }
        let continuation = recognized
            && (kind.is_gnu_longname() || kind.is_gnu_longlink() || kind.is_pax_local_extensions());
        let size = if extension {
            header.entry_size()?
        } else {
            pending_size.take().unwrap_or(header.entry_size()?)
        };
        if !continuation {
            pending_size = None;
        }
        let padding = (512 - size % 512) % 512;
        debit(&mut metadata_left, padding, "metadata")?;
        if extension {
            debit(&mut metadata_left, size, "metadata")?;
        } else {
            debit(&mut contents_left, size, "expanded contents")?;
        }
        if recognized && kind.is_pax_local_extensions() {
            let mut payload = Vec::new();
            let read = reader.by_ref().take(size).read_to_end(&mut payload)?;
            if u64::try_from(read).unwrap_or(u64::MAX) != size {
                return Err(std::io::Error::other("truncated tar extension"));
            }
            let mut size_found = false;
            for field in tar::PaxExtensions::new(&payload) {
                let field = field?;
                if matches!(field.key_bytes(), b"path" | b"linkpath")
                    && field.value_bytes().len() as u64 > MAX_PATH_BYTES
                {
                    return Err(std::io::Error::other(
                        "tar archive path metadata limit exceeded",
                    ));
                }
                if !size_found && field.key_bytes() == b"size" {
                    pending_size = Some(
                        field
                            .value()
                            .map_err(std::io::Error::other)?
                            .parse::<u64>()
                            .map_err(|_| std::io::Error::other("invalid tar pax size"))?,
                    );
                    size_found = true;
                }
            }
        } else {
            discard(&mut reader, size)?;
        }
        discard(&mut reader, padding)?;
    }
}

fn debit(remaining: &mut u64, bytes: u64, resource: &str) -> Result<()> {
    *remaining = remaining
        .checked_sub(bytes)
        .ok_or_else(|| std::io::Error::other(format!("tar archive {resource} limit exceeded")))?;
    Ok(())
}

fn discard(reader: &mut impl Read, bytes: u64) -> Result<()> {
    let copied = std::io::copy(&mut reader.take(bytes), &mut std::io::sink())?;
    if copied != bytes {
        return Err(std::io::Error::other("truncated tar entry"));
    }
    Ok(())
}
