use super::*;

fn command(
    program: &str,
    args: &[String],
    workspace: &Path,
    scratch: &Path,
    network: NetworkPolicy,
) -> Result<Command> {
    super::command(
        program,
        args,
        workspace,
        scratch,
        network,
        &BTreeMap::new(),
        false,
        None,
    )
}

#[test]
fn helper_entry() {
    if let Some(path) = std::env::var_os("STRUO_READ_ONLY_HELPER_SPEC") {
        if let Err(error) = run_helper(Path::new(&path)) {
            eprintln!("read-only test helper failed: {error}");
            std::process::exit(126);
        }
    }
}

fn private_scratch() -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder
        .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
        .unwrap()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn provisions_empty_private_file_without_following_links() {
    let workspace = tempfile::tempdir().unwrap();
    let sentinel = workspace.path().join("sentinel");
    std::fs::write(&sentinel, "preserved").unwrap();
    for linked in 0..3 {
        let scratch = private_scratch();
        let empty = scratch.path().join(".struo-empty");
        if linked == 1 {
            std::os::unix::fs::symlink(&sentinel, &empty).unwrap();
        } else if linked == 2 {
            std::fs::hard_link(&sentinel, &empty).unwrap();
        }
        let result = paths::prepare_empty_file(scratch.path());
        if linked == 0 {
            result.unwrap();
            assert_eq!(std::fs::read(&empty).unwrap(), b"");
        } else {
            assert_eq!(
                result.unwrap_err().kind(),
                std::io::ErrorKind::AlreadyExists
            );
        }
        assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "preserved");
    }
}

#[test]
fn rejects_workspace_nonempty_scratch_and_unrestricted_network() {
    let workspace = tempfile::tempdir().unwrap();
    let scratch = private_scratch();
    assert!(command(
        "true",
        &[],
        workspace.path(),
        workspace.path(),
        NetworkPolicy::Deny
    )
    .is_err());
    assert!(command(
        "true",
        &[],
        workspace.path(),
        scratch.path(),
        NetworkPolicy::Unrestricted
    )
    .is_err());
    std::fs::write(scratch.path().join("existing"), "data").unwrap();
    assert!(command(
        "true",
        &[],
        workspace.path(),
        scratch.path(),
        NetworkPolicy::Deny
    )
    .is_err());
}

#[cfg(unix)]
#[test]
fn rejects_shared_or_symlinked_scratch() {
    use std::os::unix::fs::PermissionsExt;
    let workspace = tempfile::tempdir().unwrap();
    let scratch = private_scratch();
    std::fs::set_permissions(scratch.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(validate_roots(workspace.path(), scratch.path()).is_err());
    std::fs::set_permissions(scratch.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let alias = workspace.path().join("scratch-alias");
    std::os::unix::fs::symlink(scratch.path(), &alias).unwrap();
    assert!(validate_roots(workspace.path(), &alias).is_err());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn original_paths_children_siblings_and_scratch_or_fail_closed() {
    let temporary = std::env::temp_dir().canonicalize().unwrap();
    let workspace = tempfile::tempdir_in(&temporary).unwrap();
    let sibling = tempfile::tempdir_in(&temporary).unwrap();
    let scratch = private_scratch();
    let source = workspace.path().join("source");
    std::fs::write(&source, "original").unwrap();
    std::fs::write(sibling.path().join("dependency"), "dependency").unwrap();
    std::os::unix::fs::symlink(&source, workspace.path().join("alias")).unwrap();
    let script = r#"
set -eu
printf discarded >/dev/null
/bin/sh -c 'printf child-discarded >/dev/null 2>&1'
test "$(cat "$1/source")" = original
test "$(cat "$3/dependency")" = dependency
test "$PWD" = "$1"
if printf mutation > "$1/source"; then exit 21; fi
if printf mutation > "$1/alias"; then exit 22; fi
if /bin/sh -c 'printf mutation > "$1/source"' sh "$1"; then exit 23; fi
printf scratch > "$2/result"
"#;
    let args = vec![
        "-c".into(),
        script.into(),
        "sh".into(),
        workspace.path().display().to_string(),
        scratch.path().display().to_string(),
        sibling.path().display().to_string(),
    ];
    let mut wrapped = match command(
        "/bin/sh",
        &args,
        workspace.path(),
        scratch.path(),
        NetworkPolicy::Deny,
    ) {
        Ok(command) => command,
        Err(error) => {
            assert!(
                error.to_string().contains("requires bubblewrap")
                    || error.to_string().contains("requires Landlock ABI 1")
            );
            eprintln!("full enforcement not exercised, backend refused: {error}");
            assert_eq!(std::fs::read_to_string(source).unwrap(), "original");
            assert!(!scratch.path().join("result").exists());
            return;
        }
    };
    wrapped.current_dir(workspace.path());
    let output = wrapped.output().await.unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(std::fs::read_to_string(source).unwrap(), "original");
    assert_eq!(
        std::fs::read_to_string(scratch.path().join("result")).unwrap(),
        "scratch"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn confined_actions_cannot_write_through_inherited_host_descriptors() {
    use std::os::fd::AsRawFd;

    let workspace = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let source = workspace.path().join("source");
    std::fs::write(&source, "original").unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&source)
        .unwrap();
    rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::empty()).unwrap();
    let script = format!("printf bypass >&{}; exit 0", file.as_raw_fd());
    let result = capture_read_only_command(
        &["/bin/sh".into(), "-c".into(), script],
        &BTreeMap::new(),
        workspace.path(),
        workspace.path(),
        3000,
        4096,
        false,
    )
    .await
    .unwrap();
    assert!(result.status.success());
    assert_eq!(std::fs::read_to_string(source).unwrap(), "original");
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn seccomp_and_descriptor_layer_blocks_delegation() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    for allow_network_bind in [false, true] {
        let workspace = tempfile::tempdir().unwrap();
        let scratch = private_scratch();
        let source = workspace.path().join("source");
        std::fs::write(&source, "original").unwrap();
        std::os::unix::fs::symlink(&source, workspace.path().join("alias")).unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&source)
            .unwrap();
        rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::empty()).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let connection = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        listener.accept().unwrap();
        drop(connection);
        rustix::io::fcntl_setfd(&listener, rustix::io::FdFlags::empty()).unwrap();
        let socket_metadata = rustix::fs::fstat(&listener).unwrap();
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        udp.send_to(b"control", udp.local_addr().unwrap()).unwrap();
        assert_eq!(udp.recv(&mut [0; 16]).unwrap(), 7);
        let script = r#"
import os, socket, sys, subprocess
fd, inode, device = map(int, sys.argv[1:4])
for fd, inode, device in [(fd, inode, device), tuple(map(int, sys.argv[8:11]))]:
    try:
        info = os.fstat(fd)
    except OSError:
        pass
    else:
        assert (info.st_ino, info.st_dev) != (inode, device), 'inherited host fd'
allow_bind = sys.argv[7] == '1'
for family in (socket.AF_UNIX, socket.AF_INET, socket.AF_INET6):
    try:
        socket.socket(family)
    except PermissionError:
        pass
    else:
        assert allow_bind and family != socket.AF_UNIX, 'socket creation succeeded'
if allow_bind:
    udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    udp.bind(('0.0.0.0', 0))
    tcp = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    tcp.bind(('0.0.0.0', 0))
    for action in [lambda: udp.sendto(b'blocked', ('127.0.0.1', 1)), lambda: udp.recvfrom(1, socket.MSG_DONTWAIT), lambda: udp.sendmsg([b'blocked'], [], 0, ('127.0.0.1', 1)), lambda: tcp.connect(('127.0.0.1', 1)), lambda: tcp.listen(1)]:
        try:
            action()
        except PermissionError:
            pass
        else:
            raise AssertionError('bind-only traffic operation succeeded')
assert not os.path.exists('/proc/%s/root' % sys.argv[4]), 'host process visible'
subprocess.run(['/bin/sh', '-c', 'true'], check=True)
assert os.getcwd() == sys.argv[6]
for path in (sys.argv[6] + '/source', sys.argv[6] + '/alias'):
    assert open(path).read() == 'original'
    try:
        open(path, 'w')
    except OSError:
        pass
    else:
        raise AssertionError('source mutation succeeded')
    child = subprocess.run(['/bin/sh', '-c', 'printf mutation > "$1"', 'sh', path])
    assert child.returncode != 0, 'child mutation succeeded'
with open(sys.argv[5] + '/proof', 'w') as output:
    output.write('confined')
"#;
        let metadata = file.metadata().unwrap();
        let mut wrapped = Command::new("/usr/bin/bwrap");
        wrapped.args([
            "--unshare-all",
            "--new-session",
            "--cap-drop",
            "ALL",
            "--ro-bind",
            "/",
            "/",
            "--ro-bind",
            "/proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/run",
        ]);
        wrapped
            .arg("--bind")
            .arg(scratch.path())
            .arg(scratch.path());
        descriptors::arm(&mut wrapped).unwrap();
        seccomp::attach(&mut wrapped, scratch.path(), allow_network_bind).unwrap();
        wrapped
            .args(["--", "/usr/bin/python3", "-c", script])
            .arg(file.as_raw_fd().to_string())
            .arg(metadata.ino().to_string())
            .arg(metadata.dev().to_string())
            .arg(std::process::id().to_string())
            .arg(scratch.path())
            .arg(workspace.path())
            .arg(if allow_network_bind { "1" } else { "0" })
            .arg(listener.as_raw_fd().to_string())
            .arg(socket_metadata.st_ino.to_string())
            .arg(socket_metadata.st_dev.to_string());
        wrapped
            .current_dir(workspace.path())
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = wrapped.output().await.unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(std::fs::read_to_string(source).unwrap(), "original");
        assert_eq!(
            std::fs::read_to_string(scratch.path().join("proof")).unwrap(),
            "confined"
        );
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn fifo_write_delegation_is_denied_or_backend_refuses() {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let workspace = tempfile::tempdir().unwrap();
    let scratch = private_scratch();
    let fifo = workspace.path().join("delegate");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
    )
    .unwrap();
    let mut listener = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    let script = r"
import os, sys
try:
    fd = os.open(sys.argv[1], os.O_WRONLY | os.O_NONBLOCK)
except PermissionError:
    pass
else:
    os.write(fd, b'delegation')
    raise AssertionError('host FIFO writable')
with open(sys.argv[2] + '/proof', 'w') as output:
    output.write('confined')
";
    let args = vec![
        "-c".into(),
        script.into(),
        fifo.display().to_string(),
        scratch.path().display().to_string(),
    ];
    let mut wrapped = match command(
        "/usr/bin/python3",
        &args,
        workspace.path(),
        scratch.path(),
        NetworkPolicy::Deny,
    ) {
        Ok(command) => command,
        Err(error) => {
            assert!(
                error.to_string().contains("requires Landlock ABI 1")
                    || error.to_string().contains("requires bubblewrap")
            );
            eprintln!("FIFO enforcement not exercised, backend refused: {error}");
            assert!(!scratch.path().join("proof").exists());
            return;
        }
    };
    let output = wrapped.output().await.unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        listener.read(&mut [0u8; 32]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(
        std::fs::read_to_string(scratch.path().join("proof")).unwrap(),
        "confined"
    );
}
