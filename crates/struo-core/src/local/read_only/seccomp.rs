//! Scoped descriptor FFI boundary. Bubblewrap installs the filter only after
//! finishing its namespace setup, and closes the filter descriptor before exec.
//! Only connected Unix stream pairs may be created by default. Bind-only mode
//! also permits IP stream/datagram sockets inside the isolated network namespace,
//! while denying connect, listen, accept and message/receive syscalls. Inherited
//! descriptors are removed before exec, and no network configuration is allowed.

use super::invalid;
use std::io::{self, Seek, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use tokio::process::Command;

pub(super) fn attach(
    command: &mut Command,
    scratch: &Path,
    allow_network_bind: bool,
) -> io::Result<()> {
    let mut file = tempfile::tempfile_in(scratch)?;
    for (code, jt, jf, k) in instructions(allow_network_bind)? {
        file.write_all(&code.to_ne_bytes())?;
        file.write_all(&[jt, jf])?;
        file.write_all(&k.to_ne_bytes())?;
    }
    file.rewind()?;
    let fd = file.as_raw_fd();
    command.args(["--seccomp", &fd.to_string()]);
    // SAFETY: this hook follows the descriptor sweep and only calls fcntl on
    // the captured file. The closure retains the file until spawn completes.
    unsafe {
        command.pre_exec(move || {
            let _keep_alive = &file;
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}

fn instructions(allow_network_bind: bool) -> io::Result<Vec<(u16, u8, u8, u32)>> {
    let arch = if cfg!(all(target_arch = "x86_64", target_pointer_width = "64")) {
        0xc000_003e
    } else if cfg!(all(target_arch = "aarch64", target_endian = "little")) {
        0xc000_00b7
    } else {
        return Err(invalid(
            "read-only seccomp supports only x86_64 and aarch64",
        ));
    };
    let mut result = vec![
        (0x20, 0, 0, 4),
        (0x15, 1, 0, arch),
        (0x06, 0, 0, 0x8000_0000),
        (0x20, 0, 0, 0),
    ];
    if cfg!(target_arch = "x86_64") {
        result.extend([(0x45, 0, 1, 0x4000_0000), (0x06, 0, 0, 0x8000_0000)]);
    }
    result.extend([
        (
            0x15,
            0,
            4,
            u32::try_from(libc::SYS_ioctl).expect("syscall fits u32"),
        ),
        (0x20, 0, 0, 24),
        (
            0x15,
            0,
            1,
            u32::try_from(libc::FIONBIO).expect("ioctl request fits u32"),
        ),
        (0x06, 0, 0, 0x7fff_0000),
        (0x06, 0, 0, 0x0005_0000 | 0x000d),
    ]);
    result.extend([
        (
            0x15,
            0,
            7,
            u32::try_from(libc::SYS_socketpair).expect("syscall fits u32"),
        ),
        (0x20, 0, 0, 16),
        (0x15, 0, 4, 1),
        (0x20, 0, 0, 24),
        (0x54, 0, 0, 0xf),
        (0x15, 0, 1, 1),
        (0x06, 0, 0, 0x7fff_0000),
        (0x06, 0, 0, 0x0005_0000 | 0x000d),
    ]);
    if allow_network_bind {
        result.extend([
            (
                0x15,
                0,
                9,
                u32::try_from(libc::SYS_socket).expect("syscall fits u32"),
            ),
            (0x20, 0, 0, 16),
            (0x15, 1, 0, 2),
            (0x15, 0, 5, 10),
            (0x20, 0, 0, 24),
            (0x54, 0, 0, 0xf),
            (0x15, 1, 0, 2),
            (0x15, 0, 1, 1),
            (0x06, 0, 0, 0x7fff_0000),
            (0x06, 0, 0, 0x0005_0000 | 0x000d),
        ]);
    }
    for syscall in denied_syscalls(allow_network_bind) {
        result.extend([
            (
                0x15,
                0,
                1,
                u32::try_from(syscall).expect("syscall fits u32"),
            ),
            (0x06, 0, 0, 0x0005_0000 | 0x000d),
        ]);
    }
    result.extend([
        (
            0x15,
            0,
            1,
            u32::try_from(libc::SYS_clone3).expect("syscall fits u32"),
        ),
        (0x06, 0, 0, 0x0005_0000 | 0x0026),
        (
            0x15,
            0,
            3,
            u32::try_from(libc::SYS_clone).expect("syscall fits u32"),
        ),
        (0x20, 0, 0, 16),
        (0x45, 0, 1, 0x7e02_0000),
        (0x06, 0, 0, 0x0005_0000 | 0x000d),
    ]);
    result.push((0x06, 0, 0, 0x7fff_0000));
    Ok(result)
}

fn denied_syscalls(allow_network_bind: bool) -> Vec<libc::c_long> {
    let mut denied = vec![
        libc::SYS_connect,
        libc::SYS_sendto,
        libc::SYS_sendmmsg,
        libc::SYS_recvmmsg,
        libc::SYS_pidfd_getfd,
        libc::SYS_ptrace,
        libc::SYS_process_vm_writev,
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_pivot_root,
        libc::SYS_setns,
        libc::SYS_unshare,
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        libc::SYS_move_mount,
        libc::SYS_fsopen,
        libc::SYS_fsconfig,
        libc::SYS_fsmount,
        libc::SYS_mount_setattr,
        libc::SYS_open_tree,
    ];
    if allow_network_bind {
        denied.extend([
            libc::SYS_listen,
            libc::SYS_accept,
            libc::SYS_accept4,
            libc::SYS_sendmsg,
            libc::SYS_recvmsg,
            libc::SYS_recvfrom,
        ]);
    } else {
        denied.push(libc::SYS_socket);
    }
    denied
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evaluate(nr: u32, arg0: u32, arch: u32) -> u32 {
        evaluate_with_type(nr, arg0, arch, 1)
    }

    fn evaluate_with_type(nr: u32, arg0: u32, arch: u32, socket_type: u32) -> u32 {
        evaluate_policy(nr, arg0, arch, socket_type, false)
    }

    fn evaluate_policy(
        nr: u32,
        arg0: u32,
        arch: u32,
        socket_type: u32,
        allow_network_bind: bool,
    ) -> u32 {
        let program = instructions(allow_network_bind).unwrap();
        let mut pc = 0;
        let mut accumulator = 0;
        loop {
            let (code, jt, jf, k) = program[pc];
            pc += 1;
            match code {
                0x20 => {
                    accumulator = match k {
                        0 => nr,
                        4 => arch,
                        16 => arg0,
                        24 => socket_type,
                        _ => panic!("unexpected offset"),
                    }
                }
                0x15 => pc += usize::from(if accumulator == k { jt } else { jf }),
                0x45 => pc += usize::from(if accumulator & k != 0 { jt } else { jf }),
                0x54 => accumulator &= k,
                0x06 => return k,
                _ => panic!("unexpected instruction"),
            }
        }
    }

    #[test]
    #[allow(clippy::decimal_bitwise_operands)]
    fn nonblocking_stdio_does_not_enable_device_ioctls() {
        let arch = instructions(false).unwrap()[1].3;
        let number = u32::try_from(libc::SYS_ioctl).unwrap();
        for allow_bind in [false, true] {
            for descriptor in [0, 1, 2, 42] {
                assert_eq!(
                    evaluate_policy(
                        number,
                        descriptor,
                        arch,
                        u32::try_from(libc::FIONBIO).unwrap(),
                        allow_bind
                    ),
                    0x7fff_0000
                );
                for request in [
                    u32::try_from(libc::TIOCSTI).unwrap(),
                    u32::try_from(libc::FIOASYNC).unwrap(),
                    u32::try_from(libc::FIONREAD).unwrap(),
                    0,
                    u32::MAX,
                ] {
                    assert_eq!(
                        evaluate_policy(number, descriptor, arch, request, allow_bind),
                        0x0005_0000 | 13
                    );
                }
            }
        }
    }

    #[test]
    #[allow(clippy::decimal_bitwise_operands)]
    fn bind_only_sockets_cannot_exchange_traffic_or_delegate() {
        let arch = instructions(true).unwrap()[1].3;
        let number = |nr| u32::try_from(nr).unwrap();
        for family in [2, 10] {
            for kind in [1, 2, 1 | 0x80000, 2 | 0x80000] {
                assert_eq!(
                    evaluate_policy(number(libc::SYS_socket), family, arch, kind, true),
                    0x7fff_0000
                );
            }
            assert_eq!(
                evaluate_policy(number(libc::SYS_socket), family, arch, 3, true),
                0x0005_0000 | 13
            );
        }
        for family in [0, 1, 16, 17] {
            assert_eq!(
                evaluate_policy(number(libc::SYS_socket), family, arch, 1, true),
                0x0005_0000 | 13
            );
        }
        for nr in [
            libc::SYS_connect,
            libc::SYS_listen,
            libc::SYS_accept,
            libc::SYS_accept4,
            libc::SYS_sendto,
            libc::SYS_sendmsg,
            libc::SYS_recvfrom,
            libc::SYS_recvmsg,
            libc::SYS_sendmmsg,
            libc::SYS_recvmmsg,
            libc::SYS_ioctl,
        ] {
            assert_eq!(
                evaluate_policy(number(nr), 0, arch, 0, true),
                0x0005_0000 | 13
            );
        }
        for nr in [libc::SYS_bind, libc::SYS_write] {
            assert_eq!(evaluate_policy(number(nr), 0, arch, 0, true), 0x7fff_0000);
        }
    }

    #[test]
    #[allow(clippy::decimal_bitwise_operands)]
    fn blocks_delegation_and_abi_bypasses_but_allows_regular_children() {
        let arch = instructions(false).unwrap()[1].3;
        let number = |nr| u32::try_from(nr).unwrap();
        for nr in [
            libc::SYS_connect,
            libc::SYS_socket,
            libc::SYS_ioctl,
            libc::SYS_pidfd_getfd,
            libc::SYS_io_uring_setup,
            libc::SYS_setns,
            libc::SYS_mount,
        ] {
            assert_eq!(evaluate(number(nr), 0, arch), 0x0005_0000 | 13);
        }
        assert_eq!(evaluate(number(libc::SYS_clone), 17, arch), 0x7fff_0000);
        assert_eq!(
            evaluate(number(libc::SYS_clone), 0x1000_0011, arch),
            0x0005_0000 | 13
        );
        assert_eq!(
            evaluate(number(libc::SYS_clone3), 0, arch),
            0x0005_0000 | 38
        );
        assert_eq!(evaluate(number(libc::SYS_write), 1, arch), 0x7fff_0000);
        assert_eq!(evaluate(number(libc::SYS_socketpair), 1, arch), 0x7fff_0000);
        assert_eq!(
            evaluate(number(libc::SYS_socketpair), 2, arch),
            0x0005_0000 | 13
        );
        assert_eq!(
            evaluate_with_type(number(libc::SYS_socketpair), 1, arch, 2),
            0x0005_0000 | 13
        );
        assert_eq!(evaluate(number(libc::SYS_sendmsg), 0, arch), 0x7fff_0000);
        assert_eq!(evaluate(number(libc::SYS_recvmsg), 0, arch), 0x7fff_0000);
        assert_eq!(evaluate(1, 0, 0), 0x8000_0000);
        #[cfg(target_arch = "x86_64")]
        assert_eq!(evaluate(0x4000_0001, 0, arch), 0x8000_0000);
    }
}
