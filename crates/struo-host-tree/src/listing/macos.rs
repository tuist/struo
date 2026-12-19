#![allow(unsafe_code)]

use std::ffi::OsString;
use std::os::fd::AsRawFd as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use super::EntryStat;

/// Not in `libc`. When requested, the kernel packs it right after the
/// returned-attributes set rather than in bit order.
const ATTR_CMN_ERROR: u32 = 0x2000_0000;

const COMMON: u32 = libc::ATTR_CMN_RETURNED_ATTRS
    | ATTR_CMN_ERROR
    | libc::ATTR_CMN_NAME
    | libc::ATTR_CMN_DEVID
    | libc::ATTR_CMN_OBJTYPE
    | libc::ATTR_CMN_MODTIME
    | libc::ATTR_CMN_CHGTIME
    | libc::ATTR_CMN_ACCESSMASK
    | libc::ATTR_CMN_FILEID;
/// Everything in [`COMMON`] the description needs.
const REQUIRED: u32 = COMMON & !(libc::ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_ERROR);

/// Bounded so a deep walk holds little memory; a directory larger than this
/// takes more calls.
const BUFFER_LEN: usize = 32 * 1024;

pub(super) fn entries(directory: &Path) -> std::io::Result<Vec<(OsString, EntryStat)>> {
    let handle = std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(directory)?;
    let mut request = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: COMMON,
        volattr: 0,
        dirattr: libc::ATTR_DIR_DATALENGTH,
        fileattr: libc::ATTR_FILE_DATALENGTH,
        forkattr: 0,
    };
    let mut buffer = vec![0_u8; BUFFER_LEN];
    let mut entries = Vec::new();
    loop {
        // SAFETY: `request` and `buffer` outlive the call, and the kernel
        // writes at most `buffer.len()` bytes.
        let count = unsafe {
            libc::getattrlistbulk(
                handle.as_raw_fd(),
                (&raw mut request).cast(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                0,
            )
        };
        let count = match usize::try_from(count) {
            Ok(0) => break,
            Ok(count) => count,
            Err(_) => {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
        };
        let mut rest = buffer.as_slice();
        for _ in 0..count {
            let length = usize::try_from(u32::from_ne_bytes(take(rest, 0)?)).map_err(malformed)?;
            let record = rest.get(..length).ok_or_else(|| malformed(()))?;
            rest = &rest[length..];
            let (name, stat) = parse(record)?;
            let stat = match stat {
                Some(stat) => stat,
                None => EntryStat::from(&std::fs::symlink_metadata(directory.join(&name))?),
            };
            entries.push((name, stat));
        }
    }
    Ok(entries)
}

/// One packed entry. Its description is `None` when the kernel could not
/// report every attribute in the form `lstat` would, so the caller asks
/// `lstat` instead.
fn parse(record: &[u8]) -> std::io::Result<(OsString, Option<EntryStat>)> {
    let mut at = 4;
    let common = u32::from_ne_bytes(take(record, at)?);
    let directory = u32::from_ne_bytes(take(record, at + 8)?);
    let file = u32::from_ne_bytes(take(record, at + 12)?);
    at += std::mem::size_of::<libc::attribute_set_t>();
    let mut failed = false;
    if common & ATTR_CMN_ERROR != 0 {
        failed = u32::from_ne_bytes(take(record, at)?) != 0;
        at += 4;
    }
    if common & libc::ATTR_CMN_NAME == 0 {
        return Err(malformed(()));
    }
    let name_offset = i32::from_ne_bytes(take(record, at)?);
    let name_length = u32::from_ne_bytes(take(record, at + 4)?);
    let name_start = at
        .checked_add_signed(isize::try_from(name_offset).map_err(malformed)?)
        .ok_or_else(|| malformed(()))?;
    let name = record
        .get(name_start..name_start + usize::try_from(name_length).map_err(malformed)?)
        .ok_or_else(|| malformed(()))?;
    let name = name.split(|byte| *byte == 0).next().unwrap_or_default();
    let name = std::ffi::OsStr::from_bytes(name).to_os_string();
    at += 8;
    if failed || common & REQUIRED != REQUIRED {
        return Ok((name, None));
    }
    let dev = i32::from_ne_bytes(take(record, at)?);
    let object_type = u32::from_ne_bytes(take(record, at + 4)?);
    let mtime = i64::from_ne_bytes(take(record, at + 8)?);
    let mtime_nsec = i64::from_ne_bytes(take(record, at + 16)?);
    let ctime = i64::from_ne_bytes(take(record, at + 24)?);
    let ctime_nsec = i64::from_ne_bytes(take(record, at + 32)?);
    let access = u32::from_ne_bytes(take(record, at + 40)?);
    let ino = u64::from_ne_bytes(take(record, at + 44)?);
    at += 52;
    let Some(file_type) = file_type(object_type) else {
        return Ok((name, None));
    };
    let length = if file_type == super::DIRECTORY {
        if directory & libc::ATTR_DIR_DATALENGTH == 0 {
            return Ok((name, None));
        }
        i64::from_ne_bytes(take(record, at)?)
    } else {
        if file & libc::ATTR_FILE_DATALENGTH == 0 {
            return Ok((name, None));
        }
        if directory & libc::ATTR_DIR_DATALENGTH != 0 {
            at += 8;
        }
        i64::from_ne_bytes(take(record, at)?)
    };
    let Ok(len) = u64::try_from(length) else {
        return Ok((name, None));
    };
    Ok((
        name,
        Some(EntryStat {
            mode: file_type | (access & 0o7777),
            len,
            mtime,
            mtime_nsec,
            ctime,
            ctime_nsec,
            ino,
            // `dev_t` is signed here; widen it the way `MetadataExt::dev` does.
            dev: u64::from_ne_bytes(i64::from(dev).to_ne_bytes()),
        }),
    ))
}

/// `st_mode` file type bits for a `vtype`.
fn file_type(object_type: u32) -> Option<u32> {
    Some(match object_type {
        1 => 0o100_000,
        2 => super::DIRECTORY,
        3 => 0o060_000,
        4 => 0o020_000,
        5 => super::SYMLINK,
        6 => 0o140_000,
        7 => 0o010_000,
        _ => return None,
    })
}

fn take<const N: usize>(bytes: &[u8], at: usize) -> std::io::Result<[u8; N]> {
    bytes
        .get(at..at + N)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| malformed(()))
}

fn malformed<E>(_: E) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "getattrlistbulk returned a malformed entry",
    )
}
