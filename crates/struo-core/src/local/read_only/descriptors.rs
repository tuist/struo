//! Scoped FFI boundary for descriptor inheritance. After fork, only
//! async-signal-safe fstat, fcntl, `close_range` and prctl calls run.

use std::io;
use tokio::process::Command;

pub(in crate::local) fn uid() -> u32 {
    // SAFETY: getuid has no preconditions and reads process state.
    unsafe { libc::getuid() }
}

pub(in crate::local) fn arm(command: &mut Command) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let null_device = std::fs::metadata("/dev/null")?.rdev();
    #[cfg(target_vendor = "apple")]
    let null_device = libc::dev_t::try_from(null_device)
        .map_err(|_| super::invalid("null device out of range"))?;
    #[cfg(target_os = "linux")]
    // SAFETY: an invalid descriptor range cannot affect an open descriptor.
    if unsafe {
        libc::syscall(
            libc::SYS_close_range,
            u32::MAX,
            u32::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    #[cfg(target_os = "macos")]
    let limit = {
        // SAFETY: sysconf reads the descriptor limit in the parent.
        let limit = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
        let mut limit = i32::try_from(limit)
            .map_err(|_| super::invalid("cannot bound inherited descriptors"))?;
        // Existing descriptors can exceed a soft limit lowered after opening.
        for entry in std::fs::read_dir("/dev/fd")? {
            let entry = entry?;
            let fd = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<i32>().ok())
                .ok_or_else(|| super::invalid("cannot enumerate inherited descriptors"))?;
            limit = limit.max(
                fd.checked_add(1)
                    .ok_or_else(|| super::invalid("descriptor out of range"))?,
            );
        }
        limit
    };
    // SAFETY: this closure uses only async-signal-safe syscalls on stack data.
    // It preserves the standard library's close-on-exec spawn error pipe.
    unsafe {
        command.pre_exec(move || {
            let mut input: libc::stat = std::mem::zeroed();
            if libc::fstat(0, &raw mut input) != 0 {
                return Err(io::Error::last_os_error());
            }
            if input.st_mode & libc::S_IFMT != libc::S_IFCHR || input.st_rdev != null_device {
                return Err(io::Error::from_raw_os_error(libc::EPERM));
            }
            for fd in 1..=2 {
                let mut stat: libc::stat = std::mem::zeroed();
                if libc::fstat(fd, &raw mut stat) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if stat.st_mode & libc::S_IFMT != libc::S_IFIFO {
                    return Err(io::Error::from_raw_os_error(libc::EPERM));
                }
            }
            #[cfg(target_os = "linux")]
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) != 0
                || libc::prctl(
                    libc::PR_CAP_AMBIENT,
                    libc::PR_CAP_AMBIENT_CLEAR_ALL,
                    0,
                    0,
                    0,
                ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            #[cfg(target_os = "macos")]
            for fd in 3..limit {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags < 0 {
                    if io::Error::last_os_error().raw_os_error() != Some(libc::EBADF) {
                        return Err(io::Error::last_os_error());
                    }
                } else if libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    Ok(())
}
