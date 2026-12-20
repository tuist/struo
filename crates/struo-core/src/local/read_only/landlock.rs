//! Scoped Landlock FFI boundary. Read-only mounts still permit writing FIFOs.
//! Seccomp separately denies device ioctls, allowing the baseline Landlock ABI.

use super::invalid;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub(in crate::local) fn require() -> io::Result<()> {
    abi().map(|_| ())
}

fn abi() -> io::Result<i64> {
    // SAFETY: the version query accepts a null attr and changes no state.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<u8>(),
            0,
            1,
        )
    };
    if abi < 1 {
        return Err(invalid(
            "read-only execution requires Landlock ABI 1 to deny FIFO write delegation; no unconfined fallback",
        ));
    }
    Ok(abi)
}

pub(super) fn restrict(scratch: &Path) -> io::Result<()> {
    restrict_writes(&[scratch], false)
}

/// Denies writes everywhere except beneath `writable` and to `/dev/null`.
/// With `moves`, files may also be renamed and linked between directories
/// beneath `writable`, where the kernel supports it; Landlock otherwise
/// refuses every cross-directory rename.
pub(in crate::local) fn restrict_writes(writable: &[&Path], moves: bool) -> io::Result<()> {
    #[repr(C, packed)]
    struct PathBeneath {
        access: u64,
        parent: i32,
    }
    let abi = abi()?;
    // Mounts deny original-path truncation and link/rename mutations. The
    // baseline ABI supplies WRITE_FILE for FIFOs without newer access bits.
    let refer: u64 = if moves && abi >= 2 { 1 << 13 } else { 0 };
    let write_access: u64 = 0x1ff2 | refer;
    // SAFETY: pointers describe initialized UAPI structs of the exact required
    // size. Successful descriptors transfer to OwnedFd. This runs only in the
    // dedicated helper, before any untrusted native code or loader environment.
    unsafe {
        let fd = libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const write_access,
            8,
            0,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let ruleset = OwnedFd::from_raw_fd(
            i32::try_from(fd).map_err(|_| invalid("Landlock descriptor out of range"))?,
        );
        let rules = writable
            .iter()
            .map(|path| (*path, write_access))
            .chain([(Path::new("/dev/null"), 1 << 1)]);
        for (path, access) in rules {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
                .open(path)?;
            let rule = PathBeneath {
                access,
                parent: file.as_raw_fd(),
            };
            if libc::syscall(
                libc::SYS_landlock_add_rule,
                ruleset.as_raw_fd(),
                1,
                &raw const rule,
                0,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::syscall(libc::SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0) != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
