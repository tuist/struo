use std::io::{self, Read, Seek, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::Path;

use tokio::process::Command;

use super::{invalid, SandboxProfile, HIDDEN_STATE, HIDDEN_SYSTEM_PATHS};
use crate::local::read_only::seccomp::Sockets;
use crate::local::read_only::{descriptors, landlock, seccomp};

const HELPER: &str = "/run/struo-agent-sandbox";
const PROXY_SOCKET: &str = "/run/struo-proxy.sock";

/// Bubblewrap starts from an empty root and mounts only the allowlist. The
/// sandbox has its own network namespace, so its only way out is the proxy
/// socket, relayed to the proxy's port on the namespace's loopback.
pub(super) fn command(profile: &SandboxProfile, spec: &Path) -> io::Result<Command> {
    landlock::require()?;
    let executable = bubblewrap()?;
    if !profile.caches.is_empty() && !supports_overlays(&executable)? {
        return Err(invalid(
            "cache layers need bubblewrap 0.10 or later for overlay mounts; Struo doesn't fall back to copying the cache".into(),
        ));
    }
    let helper = struo_host_tree::program::helper()?;
    let mut command = Command::new(executable);
    command.args([
        "--die-with-parent",
        "--unshare-all",
        "--new-session",
        "--cap-drop",
        "ALL",
    ]);
    for path in super::system_paths() {
        let Ok(metadata) = std::fs::symlink_metadata(path) else {
            continue;
        };
        if metadata.is_symlink() {
            command
                .arg("--symlink")
                .arg(std::fs::read_link(path)?)
                .arg(path);
        } else {
            command.args(["--ro-bind", path, path]);
        }
    }
    // Hidden system paths become empty tmpfs mounts, and stay writable until
    // the end so a toolchain listed under one, such as `/usr/local/bin`, can
    // still be mounted there.
    let hidden_system: Vec<&str> = HIDDEN_SYSTEM_PATHS
        .iter()
        .copied()
        .filter(|path| Path::new(path).is_dir())
        .collect();
    for path in &hidden_system {
        command.args(["--tmpfs", path]);
    }
    command.args([
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/run", "--tmpfs", "/tmp",
    ]);
    for (path, writable) in super::mounts(profile) {
        let flag = if writable { "--bind" } else { "--ro-bind" };
        command.arg(flag).arg(path).arg(path);
    }
    for layer in &profile.caches {
        let (upper, work) = (layer.scratch.join("upper"), layer.scratch.join("work"));
        std::fs::create_dir(&upper)?;
        std::fs::create_dir(&work)?;
        command
            .arg("--overlay-src")
            .arg(&layer.source)
            .arg("--overlay")
            .arg(&upper)
            .arg(&work)
            .arg(layer.path());
    }
    for root in profile.writable.iter().chain(&profile.read_only) {
        for name in HIDDEN_STATE {
            let hidden = root.join(name);
            match std::fs::symlink_metadata(&hidden) {
                Ok(metadata) if metadata.is_dir() => {
                    command
                        .arg("--tmpfs")
                        .arg(&hidden)
                        .arg("--remount-ro")
                        .arg(&hidden);
                }
                Ok(_) => {
                    command.arg("--ro-bind").arg("/dev/null").arg(&hidden);
                }
                Err(_) => {}
            }
        }
    }
    for path in &hidden_system {
        command.args(["--remount-ro", path]);
    }
    // A minimal hosts file, so `localhost` resolves without exposing the
    // host's own entries.
    let hosts = data_file(&profile.temp, b"127.0.0.1 localhost\n::1 localhost\n")?;
    command.args([
        "--ro-bind-data",
        &hosts.as_raw_fd().to_string(),
        "/etc/hosts",
    ]);
    if let Some(proxy) = &profile.proxy {
        command.arg("--bind").arg(&proxy.socket).arg(PROXY_SOCKET);
    }
    command.arg("--ro-bind").arg(&helper).arg(HELPER);
    command.args(["--chdir", "/"]);
    descriptors::arm(&mut command)?;
    keep_open(&mut command, hosts);
    seccomp::attach_with(&mut command, &profile.temp, Sockets::Any)?;
    command.args(["--", HELPER]);
    #[cfg(not(test))]
    command.arg(super::HELPER_VERB).arg(spec);
    #[cfg(test)]
    {
        let _ = spec;
        command.args(["--exact", super::TEST_HELPER, "--nocapture"]);
    }
    Ok(command)
}

fn bubblewrap() -> io::Result<std::path::PathBuf> {
    #[cfg(test)]
    if let Some(path) = std::env::var_os("STRUO_TEST_BWRAP") {
        return Ok(path.into());
    }
    let executable = ["/usr/bin/bwrap", "/bin/bwrap"]
        .into_iter()
        .map(std::path::PathBuf::from)
        .find(|path| path.is_file())
        .ok_or_else(|| {
            invalid("the agent sandbox needs bubblewrap; no unconfined fallback".into())
        })?;
    require_namespaces(&executable)?;
    Ok(executable)
}

/// Fails unless bubblewrap can create the sandbox's namespaces and mount a
/// fresh `/proc` on this host. Some containers refuse the mount, and the
/// sandbox would otherwise fail only once the step starts. Checked once per
/// process.
fn require_namespaces(executable: &Path) -> io::Result<()> {
    static PROBE: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    PROBE
        .get_or_init(|| {
            let output = std::process::Command::new(executable)
                .args([
                    "--unshare-all",
                    "--new-session",
                    "--ro-bind",
                    "/",
                    "/",
                    "--proc",
                    "/proc",
                    "--",
                    "/bin/sh",
                    "-c",
                    ":",
                ])
                .env_clear()
                .stdin(std::process::Stdio::null())
                .output()
                .map_err(|error| error.to_string())?;
            if output.status.success() {
                return Ok(());
            }
            Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
        })
        .clone()
        .map_err(|reason| {
            invalid(format!(
                "the agent sandbox can't start on this host ({reason}); no unconfined fallback"
            ))
        })
}

/// Whether `executable` is bubblewrap 0.10 or later, which mounts overlays
/// inside its user namespace.
fn supports_overlays(executable: &Path) -> io::Result<bool> {
    let output = std::process::Command::new(executable)
        .arg("--version")
        .env_clear()
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut parts = text
        .trim()
        .strip_prefix("bubblewrap ")
        .unwrap_or_default()
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0));
    Ok((parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= (0, 10))
}

/// An unlinked file in `scratch` holding `contents`, for `--ro-bind-data`.
fn data_file(scratch: &Path, contents: &[u8]) -> io::Result<std::fs::File> {
    let mut file = tempfile::tempfile_in(scratch)?;
    file.write_all(contents)?;
    file.seek(std::io::SeekFrom::Start(0))?;
    Ok(file)
}

/// Passes `file` to bubblewrap. It must run after the descriptor sweep,
/// which marks every inherited descriptor close-on-exec.
fn keep_open(command: &mut Command, file: std::fs::File) {
    let fd = file.as_raw_fd();
    // SAFETY: the hook only calls fcntl on the captured descriptor, which the
    // closure keeps open until spawn completes.
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(move || {
            let _keep_alive = &file;
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Serves the proxy's loopback port inside the sandbox by forwarding each
/// connection to the proxy's socket. The proxy still checks the step's
/// token on every request.
pub(super) fn relay(port: u16) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            std::thread::spawn(move || {
                if let Ok(upstream) = UnixStream::connect(PROXY_SOCKET) {
                    splice(&client, &upstream);
                }
            });
        }
    });
    Ok(())
}

fn splice(client: &TcpStream, upstream: &UnixStream) {
    let (Ok(client_out), Ok(upstream_in)) = (client.try_clone(), upstream.try_clone()) else {
        return;
    };
    let outbound = std::thread::spawn(move || {
        copy(&client_out, &upstream_in);
        let _ = upstream_in.shutdown(Shutdown::Write);
    });
    copy(upstream, client);
    let _ = client.shutdown(Shutdown::Write);
    let _ = outbound.join();
}

fn copy(mut from: impl Read, mut to: impl Write) {
    let mut buffer = [0; 16 * 1024];
    while let Ok(read) = from.read(&mut buffer) {
        if read == 0 || to.write_all(&buffer[..read]).is_err() {
            break;
        }
    }
}
