"""Paired cold builds of Helix hx: Cargo vs Struo routes, rotating order, empty outputs and caches each time.

usage: cold.py OUT ROUNDS LABEL=BINARY[:ENV=VALUE] ...
"""
import hashlib, json, os, shutil, subprocess, sys, time


def cpu():
    v = [int(x) for x in open('/proc/stat').readline().split()[1:9]]
    return v[7], sum(v)

from pathlib import Path

out = Path(sys.argv[1]); rounds = int(sys.argv[2])
routes = {'cargo': None}
for arg in sys.argv[3:]:
    label, spec = arg.split('=', 1)
    binary, _, extra = spec.partition(':')
    routes[label] = (binary, dict(item.split('=', 1) for item in extra.split(',')) if extra else {})
out.mkdir(parents=True)
prepared = Path('/home/user/hx/prepared')
state = Path('/home/user/hx/cold')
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
manifest = Path('/tmp/hxbench/struo.toml').read_text()
work = state / 'helix'
if state.exists():
    shutil.rmtree(state)
state.mkdir(parents=True)
shutil.copytree(prepared, work, symlinks=True)
rows = []
for number in range(1, rounds + 1):
    names = list(routes)
    order = names[number % len(names):] + names[:number % len(names)]
    for route in order:
        for path in (work / 'target', work / '.struo', state / 'cache', state / 'config', state / 'logs', work / 'struo.toml'):
            if path.is_dir():
                shutil.rmtree(path)
            elif path.exists():
                path.unlink()
        e = dict(env, XDG_CACHE_HOME=str(state / 'cache'), XDG_CONFIG_HOME=str(state / 'config'), XDG_STATE_HOME=str(state / 'logs'))
        if route == 'cargo':
            command = [cargo, 'build', '--locked', '--quiet', '-p', 'helix-term', '--bin', 'hx', '-j', '8', '--offline']
        else:
            binary, extra = routes[route]
            extra = dict(extra)
            toml = Path(extra.pop('STRUO_TOML')).read_text() if 'STRUO_TOML' in extra else manifest
            e.update(extra)
            (work / 'struo.toml').write_text(toml)
            command = [binary, '--cpu-limit', '8', '--memory-limit', '6GiB', 'build', 'cargo_helix_term_bin_hx', '--quiet']
        subprocess.run(['sync'])
        steal0 = cpu()
        start = time.perf_counter()
        proc = subprocess.run(command, cwd=work, env=e, capture_output=True, text=True)
        seconds = time.perf_counter() - start
        steal1 = cpu(); steal = (steal1[0] - steal0[0]) / max(1, steal1[1] - steal0[1])
        hx = work / ('target/debug/hx' if route == 'cargo' else '.struo/out/cargo_helix_term_bin_hx/hx')
        version = subprocess.run([str(hx), '--version'], capture_output=True, text=True).stdout.strip() if proc.returncode == 0 else ''
        folder = out / 'raw' / f'{number}-{route}'
        folder.mkdir(parents=True)
        (folder / 'stderr').write_text(proc.stderr)
        for log in (state / 'logs').rglob('*.log') if (state / 'logs').exists() else []:
            shutil.copy(log, folder / log.name)
        if route != 'cargo' and proc.returncode == 0:
            hashes = {}
            for p in sorted((work / '.struo/out').rglob('*')):
                if p.is_file() and not p.is_symlink():
                    with open(p, 'rb') as stream:
                        hashes[str(p.relative_to(work))] = hashlib.file_digest(stream, 'sha256').hexdigest()
            (folder / 'outputs.json').write_text(json.dumps(hashes, indent=0))
        rows.append(dict(round=number, route=route, seconds=seconds, steal=round(steal, 4), exit=proc.returncode, version=version))
        print(json.dumps(rows[-1]), flush=True)
(out / 'timings.json').write_text(json.dumps(rows, indent=2) + '\n')
