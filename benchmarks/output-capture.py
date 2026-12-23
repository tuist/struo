#!/usr/bin/env python3
"""Measure fresh capture and missing-output cache hits for declared files."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time


EMITTER = '''import sys
from pathlib import Path


def relative_path(index):
    return Path(f"resources/{index % 80}.lproj/nested/resource-{index}.strings")


def payload(index):
    return f'"message_{index}" = "A synthetic localized message {index}";\\n'.encode() * 64


if __name__ == "__main__":
    for index in range(int(sys.argv[1]), int(sys.argv[2])):
        path = relative_path(index)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(payload(index))
'''


def fixture(workspace, count, actions):
    (workspace / 'emit.py').write_text(EMITTER)
    (workspace / 'struo.star').write_text('''load("fixture.star", "resources")

resources(name = "demo")
''')
    (workspace / 'fixture.star').write_text(f'''
def _build(ctx):
    for group in range({actions}):
        start = group * {count} // {actions}
        end = (group + 1) * {count} // {actions}
        outputs = ["resources/%d.lproj/nested/resource-%d.strings" % (i % 80, i) for i in range(start, end)]
        run_action(argv = [{json.dumps(sys.executable)}, "emit.py", str(start), str(end)],
                   inputs = ["emit.py"], outputs = outputs, identifier = "emit-%d" % group)
    return {{}}

resources = target_kind(capabilities = [capability("build", ["default"])], impl = _build)
''')


def evidence(workspace, actions, expected_state):
    database = (workspace / '.struo/struo.sqlite').as_uri() + '?mode=ro'
    with sqlite3.connect(database, uri=True) as db:
        rows = db.execute('''
            SELECT cache, status, outputs_json
            FROM evidence_records
            WHERE subject_id = 'demo' AND subject_capability = 'build'
            ORDER BY created_at_unix_ms DESC, rowid DESC LIMIT ?
        ''', (actions,)).fetchall()
    if len(rows) != actions or any((cache, status) != (expected_state, 'passed') for cache, status, _ in rows):
        raise RuntimeError(f'expected {actions} {expected_state} actions, got {[(c, s) for c, s, _ in rows]}')
    return {path: digest for _, _, outputs in rows for path, digest in json.loads(outputs).items()}


def build(binary, workspace, env, cpus, sample_file):
    command = [binary, '-C', workspace, '--color', 'never', '--format', 'json',
               'build', 'demo', '--cpu-limit', str(cpus), '--memory-limit', '6GiB']
    started = time.perf_counter_ns()
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as build_process:
        sampler = (subprocess.Popen(['/usr/bin/sample', str(build_process.pid), '2', '1',
                                     '-mayDie', '-file', sample_file],
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                   if sample_file else None)
        stdout, stderr = build_process.communicate()
        elapsed_ns = time.perf_counter_ns() - started
        if sampler:
            if sampler.wait() != 0:
                raise RuntimeError(f'could not collect stack sample at {sample_file}')
        if build_process.returncode:
            raise RuntimeError(f'{stdout.decode()}\n{stderr.decode()}')
    return elapsed_ns


def verify(workspace, count, outputs):
    namespace = {'__name__': 'data'}
    exec(EMITTER, namespace)
    expected_paths = {namespace['relative_path'](i).as_posix(): i for i in range(count)}
    if expected_paths.keys() != outputs.keys():
        raise RuntimeError('the action result does not name exactly the declared files')
    files = hashlib.sha256()
    for relative, index in expected_paths.items():
        payload = (workspace / relative).read_bytes()
        if payload != namespace['payload'](index):
            raise RuntimeError(f'wrong content at {relative}')
        files.update(payload)
    return files.hexdigest()


def trial(args, binary, cache_cap, sample):
    with tempfile.TemporaryDirectory(prefix='struo-output-capture-', dir=args.scratch) as root:
        path = Path(root)
        workspace = path / 'workspace'
        workspace.mkdir()
        fixture(workspace, args.files, args.actions)
        env = os.environ.copy()
        for name in ('STRUO_CACHE_MAX_SIZE', 'XDG_CACHE_HOME', 'XDG_STATE_HOME', 'XDG_CONFIG_HOME', 'XDG_RUNTIME_DIR'):
            env.pop(name, None)
        env.update(HOME=str(path / 'home'), STRUO_CACHE_PROVIDER='local', STRUO_TARGET_OUTCOMES='0',
                   STRUO_CHANGE_TRACKER='0', STRUO_LOG='off', RUST_LOG='off')
        if cache_cap == 'unlimited':
            env['STRUO_CACHE_MAX_SIZE'] = '0'
        capture = build(binary, workspace, env, args.cpus, sample)
        captured = evidence(workspace, args.actions, 'miss')
        checksum = verify(workspace, args.files, captured)
        shutil.rmtree(workspace / 'resources')
        restore = build(binary, workspace, env, args.cpus, None)
        restored = evidence(workspace, args.actions, 'hit')
        if restored != captured or verify(workspace, args.files, restored) != checksum:
            raise RuntimeError('restored outputs differ from the captured outputs')
        return {'files': args.files, 'actions': args.actions, 'cache_cap': cache_cap,
                'capture_build_ns': capture, 'restore_build_ns': restore, 'product_sha256': checksum}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=lambda path: Path(path).resolve())
    parser.add_argument('--compare', type=lambda path: Path(path).resolve())
    parser.add_argument('--files', type=int, required=True)
    parser.add_argument('--actions', type=int, default=1)
    parser.add_argument('--cpus', type=int, default=16)
    parser.add_argument('--runs', type=int, default=5)
    parser.add_argument('--warmups', type=int, default=0)
    parser.add_argument('--cache-cap', choices=['default', 'unlimited'], nargs='+', default=['unlimited', 'default'])
    parser.add_argument('--scratch', type=Path)
    parser.add_argument('--sample', type=Path, help='macOS stack sample of the first capture; do not time this trial')
    args = parser.parse_args()
    if not 0 < args.actions <= args.files or args.runs < 1 or args.warmups < 0:
        parser.error('require 1 <= actions <= files, runs >= 1 and warmups >= 0')
    if args.sample and (args.runs != 1 or args.warmups or args.compare):
        parser.error('profile a single trial without warmups or a comparison binary')
    variants = [('baseline', args.binary), ('candidate', args.compare)] if args.compare else [('single', args.binary)]
    for i in range(-args.warmups, args.runs):
        caps = args.cache_cap if i % 2 == 0 else list(reversed(args.cache_cap))
        ordered = variants if i % 2 == 0 else list(reversed(variants))
        for cache_cap in caps:
            for name, binary in ordered:
                sample = args.sample if cache_cap == args.cache_cap[0] else None
                result = trial(args, binary, cache_cap, sample)
                print(json.dumps({**result, 'variant': name, 'round': i}), flush=True)


if __name__ == '__main__':
    main()
