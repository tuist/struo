import collections
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import statistics
import subprocess
import time

repo = Path('/workspace/amp/repo')
state = Path('/tmp/forge-overhead')
work = state / 'helix'
out = repo / 'benchmarks/head-start/helix/runs/2026-12-15-942e3c4b-forge-overhead'
out.mkdir(exist_ok=False)
(out / 'raw').mkdir()
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'FORGE_STORE_S3_')) or key in ('CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTC_BOOTSTRAP'):
        del env[key]
env.update(FORGE_HOME=str(state / 'home'), STRUO_CACHE_PROVIDER='local', STRUO_CARGO_CACHE='1',
           STRUO_CHANGE_TRACKER='1', XDG_CACHE_HOME=str(state / 'cache'),
           XDG_CONFIG_HOME=str(state / 'config'), XDG_STATE_HOME=str(state / 'logs'),
           HELIX_RUNTIME=str(work / 'runtime'))
Path(env['XDG_CONFIG_HOME']).mkdir(exist_ok=True)
binary = str(repo / 'target/release/struo')
variants = {'llvm-managed': ('llvm', True), 'llvm-stateless': ('llvm', False),
            'forge-stateless': ('forge', False), 'forge-managed': ('forge', True)}
manifest = (work / 'struo.toml').read_text()
leaf = work / 'helix-term/src/main.rs'
original = leaf.read_text()
assert original.count('println!("helix {}", VERSION_AND_GIT_HASH);') == 1

def output(args, cwd=repo):
    return subprocess.check_output(args, cwd=cwd, env=env, text=True)

def sha(path):
    with open(path, 'rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()

metadata = {'utc': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
            'host': platform.uname()._asdict(), 'cpus': os.cpu_count(),
            'meminfo': Path('/proc/meminfo').read_text(),
            'struo_revision': output(['git', 'rev-parse', 'HEAD']).strip(),
            'helix_revision': output(['git', 'rev-parse', 'HEAD'], work).strip(),
            'forge_revision': output(['git', 'rev-parse', 'HEAD'], state / 'forge-source').strip(),
            'rustc': output(['rustc', '-vV']), 'binary': binary, 'binary_sha256': sha(binary),
            'plugin_sha256': sha(state / 'home/backend/librustc_codegen_forge.so'),
            'variants': variants,
            'method': 'Unpublished diagnostic. Same Struo binary in all four routes. Three rotated variant orders; each cold seed clears .struo and isolated CAS, then no-op and two semantic executable edits. No other builds/profilers during timings. Same 8 CPU slots, 4GiB action budget, 2GiB state cap, dev debug=0, prefetch, live tracker and no remote cache as previous run. Unlike previous Forge stateless route, state is now disabled globally, including its one host state. Host CPU counters and child CPU use are diagnostic, not compiler-only measurements.'}
(out / 'metadata.json').write_text(json.dumps(metadata, indent=2))
(out / 'struo-source.patch').write_text(output(['git', 'diff', '--binary']))
(out / 'setup.patch').write_text(output(['git', 'diff', '--binary'], work))
for path in ('crates/struo-frontend/prelude/rust_codegen.star', 'crates/struo-frontend/tests/rust_codegen.rs'):
    shutil.copy(repo / path, out / Path(path).name)
shutil.copy(__file__, out / 'measure.py')
shutil.copy(work / 'struo.toml', out / 'struo.toml')
rows = []

def measure(name, scenario, number):
    backend, enabled = variants[name]
    command = [binary, '--cpu-limit', '8', '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx']
    if backend == 'forge':
        command.extend(['--config', 'token=forge'])
    directory = out / 'raw' / f'{number}-{name}-{scenario}'
    directory.mkdir()
    before = set((state / 'logs').rglob('*.log'))
    (directory / 'edit.patch').write_text(output(['git', 'diff', '--binary', '--', 'helix-term/src/main.rs'], work))
    host_before = [int(x) for x in Path('/proc/stat').read_text().splitlines()[0].split()[1:]]
    cpu_before = resource.getrusage(resource.RUSAGE_CHILDREN)
    started = time.perf_counter()
    with (directory / 'stdout').open('w') as stdout, (directory / 'stderr').open('w') as stderr:
        process = subprocess.run(command, cwd=work, env=env, stdout=stdout, stderr=stderr)
    elapsed = time.perf_counter() - started
    cpu_after = resource.getrusage(resource.RUSAGE_CHILDREN)
    host_after = [int(x) for x in Path('/proc/stat').read_text().splitlines()[0].split()[1:]]
    delta = [b-a for a,b in zip(host_before, host_after)]
    row = {'round': number, 'variant': name, 'scenario': scenario, 'seconds': elapsed,
           'exit': process.returncode, 'command': command,
           'child_user_seconds': cpu_after.ru_utime-cpu_before.ru_utime,
           'child_system_seconds': cpu_after.ru_stime-cpu_before.ru_stime,
           'host_cpu_jiffies': delta,
           'host_steal_fraction': delta[7]/sum(delta[:8]) if sum(delta[:8]) else 0}
    rows.append(row)
    (out / 'timings.json').write_text(json.dumps(rows, indent=2))
    print(json.dumps(row), flush=True)
    assert process.returncode == 0, (directory / 'stderr').read_text()[-4000:]
    result = json.loads((directory / 'stdout').read_text())
    artifact = work / result['outputs'][0]
    expected = ('helix-leaf1 ' if scenario == 'leaf-first' else 'helix-leaf2 ' if scenario == 'leaf-second' else 'helix ') + '25.07.1 (1a3fdfda)\n'
    actual = output([str(artifact), '--version'], work)
    assert actual == expected, (row, expected, actual)
    assert 'hx [FLAGS]' in output([str(artifact), '--help'], work)
    row.update(cache=result['cache'], validated_version=actual.strip())
    for path in set((state / 'logs').rglob('*.log')) - before:
        shutil.copy(path, directory / path.name)
    (directory / 'validation.json').write_text(json.dumps({'expected': expected, 'actual': actual, 'help': 'passed'}))
    (out / 'timings.json').write_text(json.dumps(rows, indent=2))

orders = [list(variants), list(reversed(variants)), ['forge-stateless', 'llvm-stateless', 'forge-managed', 'llvm-managed']]
try:
    for number, order in enumerate(orders, 1):
        for name in order:
            leaf.write_text(original)
            (work / 'struo.toml').write_text(manifest if variants[name][1] else manifest.replace('enabled = true', 'enabled = false'))
            for path in (work / '.struo', state / 'cache/struo/cas'):
                if path.exists():
                    shutil.rmtree(path)
            for scenario in ('cold', 'no-op', 'leaf-first', 'leaf-second'):
                if scenario.startswith('leaf'):
                    marker = 'helix-leaf1' if scenario == 'leaf-first' else 'helix-leaf2'
                    leaf.write_text(original.replace('println!("helix {}", VERSION_AND_GIT_HASH);', f'println!("{marker} {{}}", VERSION_AND_GIT_HASH);'))
                measure(name, scenario, number)
finally:
    leaf.write_text(original)
    (work / 'struo.toml').write_text(manifest)
    summary = []
    for name in variants:
        for scenario in ('cold', 'no-op', 'leaf-first', 'leaf-second'):
            values = [r['seconds'] for r in rows if r['variant'] == name and r['scenario'] == scenario and r.get('validated_version')]
            if values:
                summary.append({'variant': name, 'scenario': scenario, 'n': len(values), 'median': statistics.median(values), 'min': min(values), 'max': max(values)})
    (out / 'summary.json').write_text(json.dumps(summary, indent=2))
