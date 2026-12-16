import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import termios
import time

root = Path('/tmp/forge-large')
out = Path('/workspace/amp/repo/benchmarks/head-start/helix/runs/2026-12-14-942e3c4b-forge-dev-live')
checks = []
for tool in ('cargo-llvm', 'forge', 'struo-llvm', 'struo-forge'):
    path = root / 'editor-check.txt'
    path.write_text('original\n')
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 120, 0, 0))
    def child_setup():
        os.setsid()
        fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    env = os.environ.copy()
    env.update(TERM='xterm-256color', HELIX_RUNTIME=str(root / 'helix/runtime'),
               XDG_CONFIG_HOME=str(root / 'editor-config'), XDG_CACHE_HOME=str(root / 'editor-cache'))
    process = subprocess.Popen([str(root / f'{tool}-hx'), str(path)], stdin=slave, stdout=slave, stderr=slave,
                               cwd=root / 'helix', env=env, preexec_fn=child_setup)
    os.close(slave)
    capture = bytearray()
    def drain(seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            ready, _, _ = select.select([master], [], [], max(0, deadline - time.monotonic()))
            if not ready:
                continue
            try:
                data = os.read(master, 65536)
                if not data:
                    break
                capture.extend(data)
            except OSError:
                break
    try:
        drain(0.8)
        os.write(master, b'iFORGE-check')
        drain(0.15)
        os.write(master, b'\x1b')
        drain(0.15)
        os.write(master, b':write-quit\r')
        drain(1.0)
        exit_code = process.wait(timeout=5)
        actual = path.read_text()
        result = {'tool': tool, 'exit': exit_code, 'expected': 'FORGE-checkoriginal\n', 'actual': actual,
                  'binary_sha256': hashlib.sha256((root / f'{tool}-hx').read_bytes()).hexdigest(),
                  'origin': 'native-cold round 1 revert' if tool == 'forge' else 'live round 1 revert',
                  'passed': exit_code == 0 and actual == 'FORGE-checkoriginal\n'}
        checks.append(result)
        print(json.dumps(result), flush=True)
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
        os.close(master)
        (out / f'editor-{tool}.terminal').write_bytes(capture)
        (out / 'editor-validation.json').write_text(json.dumps(checks, indent=2))
assert all(check['passed'] for check in checks), checks
