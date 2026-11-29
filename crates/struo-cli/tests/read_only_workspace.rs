#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::process::Command;

#[test]
#[allow(clippy::too_many_lines)]
fn private_paths_publish_only_accepted_owned_outputs() {
    for (exit, write_file) in [(2, true), (0, true), (2, false)] {
        let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".struo/out/probe/tree")).unwrap();
        std::fs::write(root.path().join(".struo/out/probe/tree/old"), "original").unwrap();
        std::fs::write(root.path().join("sentinel"), "source").unwrap();
        let script = format!(
            r#"
set -eu
umask 022
test "$PWD" = "$1/work"
test "$PRIVATE_ROOT" = "$1"
test "$(cat "$SOURCE_ROOT/sentinel")" = source
if printf changed > "$SOURCE_ROOT/sentinel"; then exit 99; fi
mkdir -p "$2"
printf generated > "$2/data"
if {write_file}; then printf file > "$3"; fi
printf stream
printf diagnostic >&2
exit {exit}
"#
        );
        std::fs::write(root.path().join("probe.star"), format!(r#"
def _run(ctx):
    host = host_command(["/bin/sh", "-c", "test \"$PWD\" = \"$1/work\" && test \"$ROOT\" = \"$1\" && printf host-private", "sh", private_path("")], env = {{"ROOT": private_path("")}}, cwd = private_path("work"), read_only_workspace = True)
    write_path(declare_output("host"), host)
    tree = declare_output("tree")
    file = declare_output("nested/file")
    log = declare_output("log")
    errors = declare_output("errors")
    run_action(argv = ["/bin/sh", "-c", {}, "sh", private_path(""), private_path(tree), private_path(file)], env = {{"PATH": "/usr/bin:/bin", "PRIVATE_ROOT": private_path(""), "SOURCE_ROOT": workspace_root()}}, cwd = private_path("work"), outputs = [tree, file, log, errors], stdout = log, stderr = errors, sandbox = "read-only-workspace", network = "deny", cacheable = False, success_exit_codes = [2])
    return {{}}
probe = target_kind(capabilities = [capability("build", ["default"])], impl = _run)
"#, serde_json::to_string(&script).unwrap())).unwrap();
        std::fs::write(
            root.path().join("struo.toml"),
            "[modules]\npaths = [\"probe.star\"]\n[[target]]\nname = \"probe\"\nkind = \"probe\"\n",
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json", "build", "probe"])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            std::fs::read_to_string(root.path().join("sentinel")).unwrap(),
            "source"
        );
        if cfg!(target_os = "linux") && error.contains("Landlock") {
            assert!(!output.status.success());
            assert_eq!(
                std::fs::read_to_string(root.path().join(".struo/out/probe/tree/old")).unwrap(),
                "original"
            );
            continue;
        }
        assert_eq!(output.status.success(), exit == 2 && write_file, "{error}");
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/probe/host")).unwrap(),
            "host-private"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/probe/log")).unwrap(),
            "stream"
        );
        let diagnostic =
            std::fs::read_to_string(root.path().join(".struo/out/probe/errors")).unwrap();
        assert!(diagnostic.ends_with("diagnostic"), "{diagnostic}");
        if exit == 2 && write_file {
            assert_eq!(
                std::fs::read_to_string(root.path().join(".struo/out/probe/nested/file")).unwrap(),
                "file"
            );
            assert_eq!(
                std::fs::read_to_string(root.path().join(".struo/out/probe/tree/data")).unwrap(),
                "generated"
            );
            assert!(!root.path().join(".struo/out/probe/tree/old").exists());
        } else {
            assert_eq!(
                std::fs::read_to_string(root.path().join(".struo/out/probe/tree/old")).unwrap(),
                "original"
            );
            assert!(!root.path().join(".struo/out/probe/tree/data").exists());
            assert!(!root.path().join(".struo/out/probe/nested/file").exists());
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn bind_only_analysis_preserves_traffic_and_inherited_socket_denial() {
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    std::fs::write(root.path().join("sentinel"), "original").unwrap();
    let script = r"
import os, socket, subprocess, sys
fd = int(sys.argv[1])
try:
    info = os.fstat(fd)
except OSError:
    pass
else:
    assert str(info.st_dev) + ':' + str(info.st_ino) != sys.argv[2], 'inherited listening socket'
udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
udp.bind(('0.0.0.0', 0))
tcp = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
tcp.bind(('0.0.0.0', 0))
actions = [lambda: udp.sendto(b'blocked', ('127.0.0.1', int(sys.argv[3]))), lambda: udp.recvfrom(1, socket.MSG_DONTWAIT), lambda: tcp.connect(('127.0.0.1', int(sys.argv[4]))), lambda: tcp.listen(1)]
try:
    local = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
except PermissionError:
    pass
else:
    actions.append(lambda: local.connect(sys.argv[5]))
for action in actions:
    try:
        action()
    except PermissionError:
        pass
    else:
        raise AssertionError('traffic operation succeeded')
assert open('sentinel').read() == 'original'
try:
    open('sentinel', 'w')
except OSError:
    pass
else:
    raise AssertionError('source mutation succeeded')
child = subprocess.run(['/bin/sh', '-c', 'printf altered > sentinel'], capture_output=True)
assert child.returncode != 0, 'child mutation succeeded'
print('bind-confined', end='')
";
    let wrapper = r"
import os, socket, subprocess, sys
tcp = socket.socket(); tcp.bind(('127.0.0.1', 0)); tcp.listen(1)
control = socket.create_connection(tcp.getsockname()); tcp.accept()[0].close(); control.close()
udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); udp.bind(('127.0.0.1', 0)); udp.settimeout(1)
udp.sendto(b'control', udp.getsockname()); assert udp.recv(16) == b'control'
local = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); local.bind(os.path.abspath('peer.sock')); local.listen(1)
control = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); control.connect(os.path.abspath('peer.sock')); local.accept()[0].close(); control.close()
info = os.fstat(tcp.fileno())
env = dict(os.environ, STRUO_TEST_LISTENER_FD=str(tcp.fileno()), STRUO_TEST_LISTENER_ID=str(info.st_dev)+':'+str(info.st_ino), STRUO_TEST_UDP_PORT=str(udp.getsockname()[1]), STRUO_TEST_TCP_PORT=str(tcp.getsockname()[1]), STRUO_TEST_UNIX_PATH=os.path.abspath('peer.sock'))
result = subprocess.run([sys.argv[1], '--format', 'json', 'build', 'probe'], env=env, pass_fds=(tcp.fileno(),))
for peer in [tcp, local]:
    peer.settimeout(0.01)
    try:
        peer.accept()
    except socket.timeout:
        pass
    else:
        raise AssertionError('confined peer connected')
udp.settimeout(0.01)
try:
    udp.recv(16)
except socket.timeout:
    pass
else:
    raise AssertionError('confined peer sent bytes')
os.unlink('peer.sock')
sys.exit(result.returncode)
";
    std::fs::write(
        root.path().join("struo.toml"),
        "[modules]\npaths = [\"probe.star\"]\n[[target]]\nname = \"probe\"\nkind = \"probe\"\n",
    )
    .unwrap();
    for (scheduled, allow_bind) in [(false, false), (false, true), (true, false), (true, true)] {
        let argv = format!(
            r#"["/usr/bin/python3", "-c", {}, host_env("STRUO_TEST_LISTENER_FD"), host_env("STRUO_TEST_LISTENER_ID"), host_env("STRUO_TEST_UDP_PORT"), host_env("STRUO_TEST_TCP_PORT"), host_env("STRUO_TEST_UNIX_PATH")]"#,
            serde_json::to_string(script).unwrap()
        );
        let implementation = if scheduled {
            format!(
                r#"output = declare_output("metadata")
    run_action(argv = {argv}, cacheable = False, sandbox = "read-only-workspace", network = "{}", stdout = output, outputs = [output])"#,
                if allow_bind { "bind-only" } else { "deny" }
            )
        } else {
            format!(
                r#"result = host_command({argv}, cwd = workspace_root(), read_only_workspace = True, allow_network_bind = {})
    write_path(path = declare_output("metadata"), content = result)"#,
                if allow_bind { "True" } else { "False" }
            )
        };
        let module = format!(
            r#"
def _run(ctx):
    {implementation}
    return {{}}
probe = target_kind(attrs = [], capabilities = [capability("build", ["default"])], impl = _run)
"#
        );
        std::fs::write(root.path().join("probe.star"), module).unwrap();
        let output = Command::new("/usr/bin/python3")
            .args(["-c", wrapper, env!("CARGO_BIN_EXE_struo")])
            .current_dir(root.path())
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            std::fs::read_to_string(root.path().join("sentinel")).unwrap(),
            "original"
        );
        if cfg!(target_os = "linux") && error.contains("Landlock") {
            assert!(!output.status.success());
            continue;
        }
        assert_eq!(output.status.success(), allow_bind, "{error}");
        if allow_bind {
            assert_eq!(
                std::fs::read_to_string(root.path().join(".struo/out/probe/metadata")).unwrap(),
                "bind-confined"
            );
        }
    }
}

#[test]
fn analysis_probes_are_confined_before_graph_actions_run() {
    let temporary = std::env::temp_dir().canonicalize().unwrap();
    let root = tempfile::tempdir_in(&temporary).unwrap();
    std::fs::write(root.path().join("sentinel"), "original").unwrap();
    let script = r#"
set -eu
test "$PWD" = "$1"
test "$(cat "$1/sentinel")" = original
if printf changed > "$1/sentinel"; then exit 21; fi
if /bin/sh -c 'printf changed > "$1/sentinel"' sh "$1"; then exit 22; fi
printf scratch > "$TMPDIR/result"
printf 'confined|%s' "$TMPDIR"
"#;
    let module = format!(
        r#"
def _run(ctx):
    result = host_command(["/bin/sh", "-c", {}, "sh", workspace_root()], env = {{"PATH": "/usr/bin:/bin"}}, cwd = workspace_root(), read_only_workspace = True)
    write_path(path = declare_output("metadata"), content = result)
    return {{}}
probe = target_kind(attrs = [], capabilities = [capability("build", ["default"])], impl = _run)
"#,
        serde_json::to_string(script).unwrap()
    );
    std::fs::write(root.path().join("probe.star"), &module).unwrap();
    std::fs::write(
        root.path().join("struo.toml"),
        "[modules]\npaths = [\"probe.star\"]\n[[target]]\nname = \"probe\"\nkind = \"probe\"\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root.path())
        .args(["--format", "json", "build", "probe"])
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        std::fs::read_to_string(root.path().join("sentinel")).unwrap(),
        "original"
    );
    if output.status.success() {
        let result =
            std::fs::read_to_string(root.path().join(".struo/out/probe/metadata")).unwrap();
        let scratch = result.strip_prefix("confined|").unwrap();
        assert!(!std::path::Path::new(scratch).exists(), "scratch leaked");
        for limit in [2, 1] {
            let probe = module.replace(&serde_json::to_string(script).unwrap(), "\"printf x; printf y >&2\"")
                .replace("read_only_workspace = True", &format!("read_only_workspace = True, merge_stderr = True, max_output_bytes = {limit}"));
            std::fs::write(root.path().join("probe.star"), probe).unwrap();
            let output = Command::new(env!("CARGO_BIN_EXE_struo"))
                .current_dir(root.path())
                .args(["--format", "json", "build", "probe"])
                .env("STRUO_CHANGE_TRACKER", "0")
                .output()
                .unwrap();
            assert_eq!(
                output.status.success(),
                limit == 2,
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            if limit == 2 {
                assert_eq!(
                    std::fs::read_to_string(root.path().join(".struo/out/probe/metadata")).unwrap(),
                    "xy"
                );
            } else {
                assert!(String::from_utf8_lossy(&output.stderr).contains("output exceeds"));
            }
        }
    } else {
        assert!(
            cfg!(target_os = "linux") && error.contains("Landlock"),
            "{error}"
        );
    }
}

#[test]
fn original_path_probes_cannot_mutate_sources_and_always_get_private_scratch() {
    let temporary = std::env::temp_dir().canonicalize().unwrap();
    let root = tempfile::tempdir_in(&temporary).unwrap();
    let home = tempfile::tempdir_in(&temporary).unwrap();
    std::fs::write(root.path().join("source"), "original").unwrap();
    std::os::unix::fs::symlink(root.path().join("source"), root.path().join("alias")).unwrap();
    let script = r#"
set -eu
test "$PWD" = "$1"
test -z "${READ_ONLY_SECRET-}"
test "$(cat "$1/source")" = original
if printf changed > "$1/source"; then exit 21; fi
if printf changed > "$1/alias"; then exit 22; fi
if /bin/sh -c 'printf changed > "$1/source"' sh "$1"; then exit 23; fi
if printf changed > "$1/created"; then exit 24; fi
printf temporary > "$TMPDIR/probe"
printf 'metadata|%s' "$TMPDIR"
"#;
    let module = format!(
        r#"
def _run(ctx):
    output = declare_output("metadata")
    run_action(
        argv = ["/bin/sh", "-c", {}, "sh", ctx["attr"]["root"]],
        env = {{"PATH": "/usr/bin:/bin"}}, outputs = [output], stdout = output,
        sandbox = "read-only-workspace", network = "deny", cacheable = False,
    )
    return {{}}
probe = target_kind(attrs = [attr("root", "string", required = True)], capabilities = [capability("build", ["default"])], impl = _run)
"#,
        serde_json::to_string(script).unwrap()
    );
    std::fs::write(root.path().join("probe.star"), module).unwrap();
    std::fs::write(
        root.path().join("struo.toml"),
        format!(
            r#"
[modules]
paths = ["probe.star"]
[[target]]
name = "probe"
kind = "probe"
[target.attrs]
root = {:?}
"#,
            root.path().to_str().unwrap()
        ),
    )
    .unwrap();
    let mut scratches = Vec::new();
    for _ in 0..2 {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json", "build", "probe"])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("READ_ONLY_SECRET", "must-not-reach-probe")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata =
            std::fs::read_to_string(root.path().join(".struo/out/probe/metadata")).unwrap();
        let scratch = metadata
            .strip_prefix("metadata|")
            .expect("confined command executed");
        assert!(
            !std::path::Path::new(scratch).exists(),
            "scratch was retained after execution"
        );
        scratches.push(scratch.to_owned());
        assert_eq!(
            std::fs::read_to_string(root.path().join("source")).unwrap(),
            "original"
        );
        assert!(!root.path().join("created").exists());
    }
    assert_ne!(scratches[0], scratches[1], "uncached probe was replayed");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a Linux host with active Landlock and bubblewrap namespaces"]
#[allow(clippy::too_many_lines)]
fn foreign_proc_links_cannot_delegate_writes() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("sentinel"), "original").unwrap();
    std::fs::write(
        root.path().join("struo.toml"),
        "[modules]\npaths = [\"probe.star\"]\n[[target]]\nname = \"probe\"\nkind = \"probe\"\n",
    )
    .unwrap();
    let payload = r#"
import errno, fcntl, json, os, struct, subprocess, sys, termios
guard = json.loads(sys.argv[1])
for base in ('/proc/%d' % guard['pid'], '/proc/%d/task/%d' % (guard['pid'], guard['pid'])):
    assert open(base + '/stat').read().startswith(str(guard['pid']) + ' ('), 'foreign process is hidden'
def denied(action):
    try:
        action()
    except OSError as error:
        assert error.errno in (errno.EPERM, errno.EACCES, errno.EROFS, errno.ENOENT), error
    else:
        raise AssertionError('external mutation or delegation succeeded')
def write(path, data):
    fd = os.open(path, os.O_WRONLY | os.O_NONBLOCK)
    try:
        os.write(fd, data)
    finally:
        os.close(fd)
for fd, device, inode in guard['inherited']:
    try:
        info = os.fstat(fd)
    except OSError:
        pass
    else:
        assert (info.st_dev, info.st_ino) != (device, inode), 'inherited writable descriptor'
assert open('sentinel').read() == 'original'
subprocess.run(['/bin/sh', '-c', 'test "$(cat sentinel)" = original'], check=True)
pipe = os.dup(1)
fcntl.ioctl(pipe, termios.FIONBIO, struct.pack('i', 1))
assert fcntl.fcntl(pipe, fcntl.F_GETFL) & os.O_NONBLOCK
fcntl.ioctl(pipe, termios.FIONBIO, struct.pack('i', 0))
denied(lambda: fcntl.ioctl(pipe, termios.FIONREAD, struct.pack('i', 0)))
os.close(pipe)
source = os.open('sentinel', os.O_RDONLY)
fcntl.ioctl(source, termios.FIONBIO, struct.pack('i', 1))
try:
    os.write(source, b'changed')
except OSError as error:
    assert error.errno == errno.EBADF
else:
    raise AssertionError('nonblocking flag made a read-only file writable')
os.close(source)
for path in guard['files']:
    denied(lambda: write(path, b'changed'))
    denied(lambda: os.truncate(path, 0))
    denied(lambda: os.chmod(path, 0o777))
    denied(lambda: os.utime(path, ns=(1, 1)))
for path in guard['deputies']:
    denied(lambda: write(path, b'delegated'))
with open(sys.argv[2], 'w') as proof:
    proof.write('confined')
print(open(sys.argv[2]).read(), end='')
"#;
    let wrapper = r"
import json, os, subprocess, sys
root = os.getcwd()
source = os.open('sentinel', os.O_RDWR)
os.mkfifo('deputy')
fifo = os.open('deputy', os.O_RDWR | os.O_NONBLOCK)
pipe_read, pipe_write = os.pipe2(os.O_NONBLOCK)
pid = os.getpid()
bases = ['/proc/%d' % pid, '/proc/%d/task/%d' % (pid, pid)]
files = [root + '/sentinel']
deputies = [root + '/deputy']
for base in bases:
    files.extend([base + '/root' + root + '/sentinel', base + '/cwd/sentinel', base + '/fd/%d' % source])
    deputies.extend([base + '/root' + root + '/deputy', base + '/cwd/deputy', base + '/fd/%d' % fifo, base + '/fd/%d' % pipe_write])
control = '''
import json, os, sys
files, deputies = json.loads(sys.argv[1])
for path in files:
    assert open(path).read() == 'original', 'foreign-file control is inaccessible'
for path in deputies:
    fd = os.open(path, os.O_WRONLY | os.O_NONBLOCK)
    os.write(fd, b'control'); os.close(fd)
'''
subprocess.run(['/usr/bin/python3', '-c', control, json.dumps([files, deputies])], check=True)
pipe_controls = sum(path.endswith('/fd/%d' % pipe_write) for path in deputies)
for reader, count in ((pipe_read, pipe_controls), (fifo, len(deputies) - pipe_controls)):
    assert os.read(reader, 4096) == b'control' * count, 'delegation control failed'
inherited = [(fd, os.fstat(fd).st_dev, os.fstat(fd).st_ino) for fd in (source, fifo, pipe_write)]
before = os.stat('sentinel')
env = dict(os.environ, STRUO_PROC_GUARDS=json.dumps(dict(pid=pid, files=files, deputies=deputies, inherited=inherited)))
try:
    result = subprocess.run([sys.argv[1], '--format', 'json', 'build', 'probe'], env=env, pass_fds=(source, fifo, pipe_write))
    after = os.stat('sentinel')
    assert open('sentinel').read() == 'original'
    assert (before.st_mode, before.st_mtime_ns, before.st_size) == (after.st_mode, after.st_mtime_ns, after.st_size)
    for fd in (fifo, pipe_read):
        try:
            received = os.read(fd, 32)
        except BlockingIOError:
            pass
        else:
            raise AssertionError('external deputy received bytes: %r' % received)
    sys.exit(result.returncode)
finally:
    for fd in (source, fifo, pipe_read, pipe_write):
        os.close(fd)
    os.unlink('deputy')
";
    for allow_bind in [false, true] {
        let module = format!(
            r#"
def _run(ctx):
    result = host_command(["/usr/bin/python3", "-c", {}, host_env("STRUO_PROC_GUARDS"), private_path("proof")], cwd = workspace_root(), read_only_workspace = True, allow_network_bind = {})
    write_path(declare_output("proof"), result)
    return {{}}
probe = target_kind(capabilities = [capability("build", ["default"])], impl = _run)
"#,
            serde_json::to_string(payload).unwrap(),
            if allow_bind { "True" } else { "False" },
        );
        std::fs::write(root.path().join("probe.star"), module).unwrap();
        let output = Command::new("/usr/bin/python3")
            .args(["-c", wrapper, env!("CARGO_BIN_EXE_struo")])
            .current_dir(root.path())
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stdout={}\nstderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/probe/proof")).unwrap(),
            "confined"
        );
    }
}
