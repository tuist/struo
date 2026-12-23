#shellcheck shell=bash

Describe 'filesystem change tracker process'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  inspect_tracker_process() {
    "$SPEC_PYTHON3" - "$STRUO_BIN" "$WORKSPACE" <<'PY'
import fcntl, json, os, pathlib, resource, select, shutil, socket, subprocess, sys, time, uuid
binary, workspace = sys.argv[1:]
root = pathlib.Path(workspace)
original_binary = binary
binary = str(root.parent / 'replaceable-struo')
shutil.copy2(original_binary, binary)
# Keep the Unix socket path below the platform limit without copying its hash algorithm.
while True:
    runtime = pathlib.Path('/tmp') / uuid.uuid4().hex[:3]
    try:
        runtime.mkdir()
        break
    except FileExistsError:
        pass
env = {**os.environ, 'XDG_RUNTIME_DIR': str(runtime), 'STRUO_CHANGE_TRACKER': '1', 'STRUO_CACHE_PROVIDER': 'local'}
(root / 'modules').mkdir()
(root / 'modules/probe.star').write_text('''
def _impl(ctx):
    out = declare_output("product")
    run_action(argv = ["/bin/cp", "input.txt", out], inputs = ["input.txt"], outputs = [out], create_dirs = [ctx["build_dir"]])
    return {}
probe = target_kind(impl = _impl, verbs = [verb("build", ["default"])])
''')
manifest = root / 'struo.star'
manifest.write_text('load("modules/probe.star", "probe")\nmodules(paths = ["modules/*.star"])\nprobe(name = "app", srcs = ["input.txt"])\n')
source = root / 'input.txt'
source.write_text('first')
output = root / '.struo/out/app/product'
socket_path = None

def run(*args, **options):
    result = subprocess.run([binary, '-C', workspace, '--memory-limit', '1GiB', '--format', 'json', *args], env=env, text=True, capture_output=True, timeout=45, **options)
    assert result.returncode == 0, (args, result.stdout, result.stderr)
    return result

def snapshot(since=None):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.settimeout(12)
        client.connect(str(socket_path))
        client.sendall(json.dumps({'command': 'barrier', 'outputs': ['.struo/out/app/product'], 'since': since}).encode() + b'\n')
        client.shutdown(socket.SHUT_WR)
        with client.makefile('rb') as stream:
            response = json.loads(stream.readline(1024 * 1024))
        assert 'error' not in response, response
        return response['snapshot']

def changed(since, area, paths):
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        result = snapshot(since)
        changes = result[area + '_changes']
        if changes is None or any(path in changes for path in paths):
            assert result['position'][area + '_generation'] > since[area + '_generation'], result
            return result['position']
        time.sleep(0.05)
    raise AssertionError(('unobserved mutation', area, paths, result))

try:
    read_fd, write_fd = os.pipe()
    os.set_inheritable(write_fd, True)
    high_fd = None
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    try:
        if hard == resource.RLIM_INFINITY or hard > 5000:
            resource.setrlimit(resource.RLIMIT_NOFILE, (max(soft, 5001), hard))
            high_fd = fcntl.fcntl(write_fd, fcntl.F_DUPFD, 5000)
            resource.setrlimit(resource.RLIMIT_NOFILE, (soft, hard))
        descriptors = (write_fd,) if high_fd is None else (write_fd, high_fd)
        assert all(os.get_inheritable(fd) for fd in descriptors)
        # Reduce only the build child's limit after inheriting an actual high descriptor.
        reduced_soft = 256 if soft == resource.RLIM_INFINITY else min(soft, 256)
        run('build', 'app', pass_fds=descriptors, preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_NOFILE, (reduced_soft, hard)))
    finally:
        resource.setrlimit(resource.RLIMIT_NOFILE, (soft, hard))
        os.close(write_fd)
        if high_fd is not None:
            os.close(high_fd)
    try:
        assert select.select([read_fd], [], [], 5)[0], 'daemon kept an inherited pipe open'
        assert os.read(read_fd, 1) == b'', 'expected EOF with the daemon still alive'
    finally:
        os.close(read_fd)
    sockets = list(runtime.rglob('*.sock'))
    if sys.platform == 'darwin':
        assert not sockets, ('disabled tracker started', sockets)
        assert output.read_text() == 'first'
        for _ in range(3):
            assert manifest.read_text() and source.read_text() == 'first'
            list(root.iterdir())
            run('build', 'app')
            assert output.read_text() == 'first'
        source.write_text('other')
        run('build', 'app')
        assert output.read_text() == 'other', 'source edit did not reach the fallback build'
        output.write_text('wrong')
        restored = run('build', 'app')
        assert output.read_text() == 'other', 'fallback did not restore cached output bytes'
        assert json.loads(restored.stdout)['cache'] == 'hit', restored.stdout
        shutil.copyfile(original_binary, binary)
        run('build', 'app')
        assert output.read_text() == 'other'
        assert not list(runtime.rglob('*.sock')), 'fallback build started a tracker'
        assert not (root / '.struo/build-receipts').exists(), 'fallback supplied receipt authority'
        print('filesystem fallback, inherited pipe EOF, source edits and cached output restoration verified')
        sys.exit(0)
    assert len(sockets) == 1, ('build did not start its tracker', sockets)
    socket_path = sockets[0]
    assert output.read_text() == 'first'
    previous = snapshot()['position']
    for _ in range(20):
        current = snapshot(previous)
        if current['position'] == previous:
            break
        previous = current['position']
    else:
        raise AssertionError('tracker did not settle')
    for _ in range(3):
        assert manifest.read_text()
        assert source.read_text() == 'first'
        assert output.read_text() == 'first'
        list(root.iterdir())
        current = snapshot(previous)
        assert current['position'] == previous, ('read-only access invalidated files', current)
        assert current['source_changes'] == [] and current['output_changes'] == [], current
    run('build', 'app')
    current = snapshot(previous)
    assert current['position'] == previous, ('no-op build invalidated files', current)

    source.write_text('second')
    previous = changed(previous, 'source', ['input.txt'])
    renamed = root / 'renamed.txt'
    source.rename(renamed)
    previous = changed(previous, 'source', ['input.txt', 'renamed.txt'])
    renamed.rename(source)
    previous = changed(previous, 'source', ['input.txt', 'renamed.txt'])
    source.chmod(source.stat().st_mode ^ 0o100)
    previous = changed(previous, 'source', ['input.txt'])
    created = root / 'created.txt'
    created.write_text('created')
    previous = changed(previous, 'source', ['created.txt'])
    created.unlink()
    previous = changed(previous, 'source', ['created.txt'])
    run('build', 'app')
    assert output.read_text() == 'second', 'source invalidation did not reach the build'
    previous = snapshot()['position']
    output.write_text('tampered')
    previous = changed(previous, 'output', ['.struo/out/app/product'])
    run('build', 'app')
    assert output.read_text() == 'second', 'output invalidation did not restore cached bytes'
    literal = run('exec', '--', sys.executable, '-c', 'import sys; print(sys.argv[1])', '__change-tracker')
    assert '__change-tracker' in literal.stdout, literal
    # The private launcher lets the user-facing executable be replaced while the
    # daemon lives. Linux can report the file busy for a moment after the last
    # process that ran it exited, so allow a short wait; a daemon running from
    # this file would keep it busy for its whole lifetime.
    deadline = time.monotonic() + 5
    while True:
        try:
            shutil.copyfile(original_binary, binary)
            break
        except OSError as error:
            if time.monotonic() >= deadline:
                holders = []
                for entry in pathlib.Path('/proc').glob('[0-9]*'):
                    try:
                        if os.path.samefile(entry / 'exe', binary):
                            cmdline = (entry / 'cmdline').read_bytes().replace(b'\0', b' ').decode(errors='replace')
                            holders.append(f'pid {entry.name}: {cmdline}')
                    except OSError:
                        continue
                raise AssertionError(('binary stayed busy while the daemon lived', error, holders))
            time.sleep(0.05)
    run('build', 'app')
    print('daemon startup, inherited pipe EOF, read-only stability, mutations and barriers verified')
    print('high descriptor above reduced soft limit verified' if high_fd is not None else 'high descriptor unavailable under hard limit')
finally:
    failed = sys.exc_info()[0] is not None
    shutil.rmtree(root, ignore_errors=True)
    try:
        if socket_path is not None:
            deadline = time.monotonic() + 5
            while socket_path.exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            if socket_path.exists():
                if not failed:
                    raise AssertionError('daemon did not exit after workspace removal')
                print('cleanup: daemon did not exit after workspace removal', file=sys.stderr)
    finally:
        shutil.rmtree(runtime)
PY
  }

  It 'isolates inherited pipes and validates mutations under the platform tracker policy'
    Skip if 'requires Unix descriptors and filesystem notifications' test "$(uname -s)" = "Windows_NT"
    When call inspect_tracker_process
    The status should be success
    if [ "$(uname -s)" = Darwin ]; then
      The stdout should include 'filesystem fallback, inherited pipe EOF, source edits and cached output restoration verified'
    else
      The stdout should include 'daemon startup, inherited pipe EOF, read-only stability, mutations and barriers verified'
    fi
  End

  inspect_slow_tracker_startup() {
    "$SPEC_PYTHON3" - "$STRUO_BIN" "$SPEC_ROOT" <<'PY'
import fcntl, os, pathlib, shutil, subprocess, sys, tempfile, time

binary, spec_root = sys.argv[1:]
root = pathlib.Path(spec_root)
# The fallback socket path must also fit sun_path when the spec runs under macOS's long TMPDIR.
runtime = tempfile.TemporaryDirectory(dir='/tmp', prefix='struo-ct-')
tracker_root = pathlib.Path(runtime.name)
env = {**os.environ, 'TMPDIR': runtime.name, 'XDG_RUNTIME_DIR': runtime.name, 'STRUO_CHANGE_TRACKER': '1',
       'STRUO_CACHE_PROVIDER': 'local', 'RUST_LOG': 'struo::commands::change_tracker::client=debug',
       'STRUO_CHANGE_TRACKER_WATCH_TIMEOUT_SECS': '10', 'STRUO_CHANGE_TRACKER_FENCE_TIMEOUT_SECS': '9'}

def workspace(name):
    path = root / name
    (path / 'modules').mkdir(parents=True)
    (path / 'modules/probe.star').write_text('''
def _impl(ctx):
    out = declare_output("product")
    write_path(out, "constant")
    return {}
probe = target_kind(impl = _impl, verbs = [verb("build", ["default"])])
''')
    (path / 'struo.star').write_text('load("modules/probe.star", "probe")\nmodules(paths = ["modules/*.star"])\nprobe(name = "app")\n')
    return path

def build(path, mode='normal'):
    start = time.monotonic()
    result = subprocess.run([binary, '-C', str(path), '--memory-limit', '1GiB', '--format', 'json', 'build', 'app'],
                            env={**env, 'TRACKER_TEST_MODE': mode}, text=True, capture_output=True, timeout=40)
    assert result.returncode == 0, (result.stdout, result.stderr)
    assert (path / '.struo/out/app/product').read_text() == 'constant'
    return time.monotonic() - start, result.stderr

def receipts(path):
    return list((path / '.struo/build-receipts').glob('*.json'))

def markers():
    return set(tracker_root.rglob('*.startup-failed'))

prime, slow, duplicate, unavailable = map(workspace, ('prime', 'slow', 'duplicate', 'unavailable'))
try:
    build(prime)
    if sys.platform == 'darwin':
        for path, mode in ((prime, 'normal'), (slow, 'slow'), (duplicate, 'duplicate'), (unavailable, 'unavailable')):
            build(path, mode)
            (path / '.struo/out/app/product').write_text('tampered')
            build(path, mode)
            assert not receipts(path), 'disabled tracker supplied receipt authority'
        assert not list(tracker_root.rglob('tracker-*')), 'disabled tracker materialized a launcher'
        assert not list(tracker_root.rglob('*.sock')), 'disabled tracker started a daemon'
        assert not markers(), 'disabled tracker recorded a startup failure'
        print('tracker-disabled first builds and output restoration verified without launchers or receipts')
        sys.exit(0)
    assert receipts(prime), 'undelayed first build did not save a receipt'
    launcher, = tracker_root.rglob('tracker-*')
    original = launcher.with_name('original-tracker')
    launcher.rename(original)
    env['TRACKER_TEST_REAL'] = str(original)
    launcher.write_text('''#!/bin/sh
case "$TRACKER_TEST_MODE" in
    slow) sleep 1.6 ;;
    duplicate)
        (sleep 0.8; exec "$TRACKER_TEST_REAL" "$@") &
        exit 0 ;;
    unavailable) exit 42 ;;
    contender|failing-contender)
        : > "$TMPDIR/contender-started"
        while [ ! -e "$TMPDIR/contender-release" ]; do sleep 0.01; done
        [ "$TRACKER_TEST_MODE" != failing-contender ] || exit 42
        exit 0 ;;
esac
exec "$TRACKER_TEST_REAL" "$@"
''')
    launcher.chmod(0o755)

    elapsed, stderr = build(slow, 'slow')
    if not receipts(slow):
        failed = markers()
        deadline = time.monotonic() + 12
        while len(list(tracker_root.rglob('*.sock'))) < 2 and time.monotonic() < deadline:
            time.sleep(0.02)
        build(slow, 'unavailable')
        raise AssertionError(f'slow first build saved no receipt in {elapsed:.2f}s; '
                             f'startup-failed={bool(failed)}; retry saved receipt={bool(receipts(slow))}\n{stderr}')
    assert not markers(), 'slow but healthy tracker was marked failed'
    print(f'slow first build saved a receipt in {elapsed:.2f}s')

    _, stderr = build(duplicate, 'duplicate')
    assert receipts(duplicate) and not markers(), f'successful launcher exit hid the later tracker\n{stderr}'

    elapsed, stderr = build(unavailable, 'unavailable')
    assert 'launcher exited before the tracker became ready' in stderr, stderr
    marker, = markers()
    modified = marker.stat().st_mtime_ns
    assert not receipts(unavailable), 'unavailable tracker did not fall back'
    _, retry_stderr = build(unavailable)
    assert 'skipping filesystem change tracker startup after a recent failure' in retry_stderr, retry_stderr
    assert marker.stat().st_mtime_ns == modified and not receipts(unavailable), 'cooldown was refreshed'
    print(f'exited launcher fell back in {elapsed:.2f}s')

    expired = time.time_ns() - 61 * 1_000_000_000
    os.utime(marker, ns=(expired, expired))
    with open(str(marker) + '.lock', 'a') as publication_lock:
        fcntl.flock(publication_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        _, diagnostics = build(unavailable, 'unavailable')
        assert 'launcher exited before the tracker became ready' in diagnostics, diagnostics
        assert marker.stat().st_mtime_ns == expired, 'publisher ignored the cooldown publication lock'
    build(unavailable, 'unavailable')
    assert marker.stat().st_mtime_ns > expired, 'expired cooldown never retried after lock release'

    for mode in ('contender', 'failing-contender'):
        marker.unlink()
        (tracker_root / 'contender-started').unlink(missing_ok=True)
        (tracker_root / 'contender-release').unlink(missing_ok=True)
        with tempfile.TemporaryFile(mode='w+') as output:
            contender = subprocess.Popen([binary, '-C', str(unavailable), '--memory-limit', '1GiB',
                                          '--format', 'json', 'build', 'app'],
                                         env={**env, 'TRACKER_TEST_MODE': mode}, stdout=output, stderr=output)
            try:
                deadline = time.monotonic() + 5
                while not (tracker_root / 'contender-started').exists():
                    assert contender.poll() is None and time.monotonic() < deadline, 'contender did not launch'
                    time.sleep(0.01)
                build(unavailable, 'unavailable')
                modified = marker.stat().st_mtime_ns
                assert contender.poll() is None, 'contender escaped the release gate'
                (tracker_root / 'contender-release').touch()
                assert contender.wait(timeout=20) == 0
                output.seek(0)
                diagnostics = output.read()
                assert marker.stat().st_mtime_ns == modified, f'{mode} refreshed cooldown after owner failure\n{diagnostics}'
                if mode == 'contender':
                    assert 'skipping filesystem change tracker startup after a recent failure' in diagnostics, diagnostics
                else:
                    assert 'launcher exited before the tracker became ready' in diagnostics, diagnostics
            finally:
                (tracker_root / 'contender-release').touch()
                if contender.poll() is None:
                    contender.kill()
                    contender.wait()
finally:
    for path in (prime, slow, duplicate, unavailable):
        shutil.rmtree(path)
    deadline = time.monotonic() + 3
    while list(tracker_root.rglob('*.sock')) and time.monotonic() < deadline:
        time.sleep(0.02)
    runtime.cleanup()
PY
  }

  It 'builds safely with slow or unavailable tracker startup under the platform policy'
    Skip if 'requires Unix descriptors and filesystem notifications' test "$(uname -s)" = "Windows_NT"
    When call inspect_slow_tracker_startup
    The status should be success
    if [ "$(uname -s)" = Darwin ]; then
      The stdout should include 'tracker-disabled first builds and output restoration verified without launchers or receipts'
    else
      The stdout should include 'slow first build saved a receipt'
      The stdout should include 'exited launcher fell back'
    fi
  End
End
