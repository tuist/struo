"""Paired warm shared-dependency edit comparison: Cargo vs one or more Struo binaries on Helix.

usage: bench.py OUT ROUNDS STRUO_LABEL=BINARY [STRUO_LABEL=BINARY ...]
Each route keeps its own checkout and state. Seeds (cold build, untimed), then
times ROUNDS cumulative novel edits to helix-core/src/lib.rs, rotating route order.
"""
import hashlib, json, os, shutil, subprocess, sys, time


def cpu():
    v = [int(x) for x in open('/proc/stat').readline().split()[1:9]]
    return v[7], sum(v)

from pathlib import Path

out = Path(sys.argv[1]); rounds = int(sys.argv[2])
struos = dict(arg.split('=', 1) for arg in sys.argv[3:])
out.mkdir(parents=True)
prepared = Path('/home/user/hx/prepared')
state = Path('/home/user/hx/state')
repo = Path('/workspace/amp/repo')
os.sched_setaffinity(0, set(sorted(os.sched_getaffinity(0))[:8]))
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'STRUO_', 'CCACHE_', 'SCCACHE_')) or key in (
        'CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER',
        'RUSTC_WORKSPACE_WRAPPER', 'RUSTC', 'RUSTDOC', 'CARGO_MAKEFLAGS', 'MAKEFLAGS'):
        del env[key]
sysroot = Path(subprocess.check_output(['rustc', '--print', 'sysroot'], env=env, text=True).strip())
env.update(CARGO_NET_OFFLINE='true', RUSTC=str(sysroot / 'bin/rustc'), STRUO_CACHE_PROVIDER='local',
           STRUO_CARGO_CACHE='1', STRUO_CHANGE_TRACKER='1', NO_COLOR='1', CARGO_TERM_COLOR='never',
           PATH=str(sysroot / 'bin') + os.pathsep + env['PATH'])
cargo = str(sysroot / 'bin/cargo')
routes = ['cargo'] + list(struos)
MANIFEST = Path('/tmp/hxbench/struo.toml').read_text()


def sha(path):
    with open(path, 'rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def work(route):
    return state / route / 'helix'


def route_env(route):
    e = dict(env)
    base = state / route
    e.update(XDG_CACHE_HOME=str(base / 'cache'), XDG_CONFIG_HOME=str(base / 'config'), XDG_STATE_HOME=str(base / 'logs'))
    return e


def command(route):
    if route == 'cargo':
        return [cargo, 'build', '--locked', '--quiet', '-p', 'helix-term', '--bin', 'hx', '-j', '8', '--offline']
    return [struos[route], '--cpu-limit', '8', '--memory-limit', '6GiB', 'build', 'cargo_helix_term_bin_hx', '--quiet']


def binary(route):
    if route == 'cargo':
        return work(route) / 'target/debug/hx'
    found = subprocess.check_output(['find', str(work(route) / '.struo'), '-path', '*bin*', '-name', 'hx', '-type', 'f'], text=True).split()
    return Path(max(found, key=lambda p: os.stat(p).st_mtime))


def run(route, label):
    logs = state / route / 'logs'
    before = set(logs.rglob('*.log')) if logs.exists() else set()
    steal0 = cpu()
    start = time.perf_counter()
    proc = subprocess.run(command(route), cwd=work(route), env=route_env(route), capture_output=True, text=True)
    seconds = time.perf_counter() - start
    steal1 = cpu(); steal = (steal1[0] - steal0[0]) / max(1, steal1[1] - steal0[1])
    folder = out / 'raw' / f'{label}-{route}'
    folder.mkdir(parents=True)
    (folder / 'stdout').write_text(proc.stdout); (folder / 'stderr').write_text(proc.stderr)
    if logs.exists():
        for log in set(logs.rglob('*.log')) - before:
            shutil.copy(log, folder / log.name)
    version = subprocess.run([str(binary(route)), '--version'], capture_output=True, text=True, env=route_env(route)).stdout.strip() if proc.returncode == 0 else ''
    return dict(route=route, label=label, seconds=seconds, steal=round(steal, 4), exit=proc.returncode, version=version)


rows = []
for route in routes:
    if work(route).exists():
        shutil.rmtree(state / route)
    (state / route).mkdir(parents=True)
    shutil.copytree(prepared, work(route), symlinks=True)
    if route != 'cargo':
        (work(route) / 'struo.toml').write_text(MANIFEST)
    rows.append(run(route, 'seed'))
    print(json.dumps(rows[-1]), flush=True)
    assert rows[-1]['exit'] == 0, rows[-1]

LIB = 'helix-core/src/lib.rs'
BODY = 'helix-core/src/comment.rs'
needle = 'pub fn toggle_line_comments(doc: &Rope, selection: &Selection, token: Option<&str>) -> Transaction {'
originals = {name: (prepared / name).read_text() for name in (LIB, BODY)}
assert originals[BODY].count(needle) == 1


def edit(route, scenario, number):
    if scenario == 'iface':
        (work(route) / LIB).write_text(originals[LIB] + f'\npub const STRUO_BENCH_EDIT: u32 = {number};\n')
    else:
        (work(route) / BODY).write_text(originals[BODY].replace(needle, needle + f'\n    std::hint::black_box({number}u32);'))


for number in range(1, rounds + 1):
    for scenario in ('iface', 'body'):
        order = routes if number % 2 else routes[::-1]
        for route in order:
            edit(route, scenario, number)
            row = run(route, f'{scenario}-{number}')
            row.update(round=number, scenario=scenario)
            rows.append(row)
            print(json.dumps(row), flush=True)
(out / 'timings.json').write_text(json.dumps(rows, indent=2) + '\n')
