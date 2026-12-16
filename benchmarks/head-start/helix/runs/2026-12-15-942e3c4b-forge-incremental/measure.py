import collections
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import time

repo = Path('/workspace/amp/repo')
state = Path('/tmp/forge-regression')
work = state / 'helix'
out = repo / 'benchmarks/head-start/helix/runs/2026-12-15-942e3c4b-forge-incremental'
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
baseline = str(state / 'struo-baseline')
patched = str(state / 'struo-patched')
variants = {
    'llvm-managed': (baseline, 'llvm', True),
    'llvm-stateless': (baseline, 'llvm', False),
    'forge-stateless': (baseline, 'forge', True),
    'forge-managed': (patched, 'forge', True),
}
manifest = (work / 'struo.toml').read_text()
leaf = work / 'helix-term/src/main.rs'
core = work / 'helix-loader/src/lib.rs'
original_leaf, original_core = leaf.read_text(), core.read_text()
assert original_leaf.count('println!("helix {}", VERSION_AND_GIT_HASH);') == 1
assert original_core.count('pub const VERSION_AND_GIT_HASH: &str = env!("VERSION_AND_GIT_HASH");') == 1

def sha(path):
    with open(path, 'rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()

def output(args, cwd=repo):
    return subprocess.check_output(args, cwd=cwd, env=env, text=True)

metadata = {
    'utc': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
    'host': platform.uname()._asdict(), 'cpus': os.cpu_count(),
    'meminfo': Path('/proc/meminfo').read_text(),
    'struo_revision': output(['git', 'rev-parse', 'HEAD']).strip(),
    'helix_revision': output(['git', 'rev-parse', 'HEAD'], work).strip(),
    'forge_revision': output(['git', 'rev-parse', 'HEAD'], state / 'forge-source').strip(),
    'rustc': output(['rustc', '-vV']),
    'binary_sha256': {name: sha(path) for name, path in [('baseline', baseline), ('patched', patched), ('plugin', state / 'home/backend/librustc_codegen_forge.so')]},
    'variants': variants,
    'command': ['STRUO', '--cpu-limit', '8', '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx', 'BACKEND_CONFIG'],
    'method': 'Unpublished causal diagnostic on a restored orb. Three rotated tool-order rounds; every variant starts from empty workspace outputs and isolated Struo CAS, then no-op, two semantic leaf edits, one semantic helix-loader edit, and revert. Dependencies/toolchains/page cache retained. Dev debug=0, grammar downloads disabled. Stable XDG_STATE_HOME; live tracker enabled. 2GiB state storage cap, 8 CPU slots, 4GiB action budget. Forge-stateless keeps the original enabled manifest but its product actions are stateless under the original guard; host actions remain unchanged. No Forge CLI or remote cache.',
}
(out / 'metadata.json').write_text(json.dumps(metadata, indent=2))
(out / 'setup.patch').write_text(output(['git', 'diff', '--binary'], work))
(out / 'struo-source.patch').write_text(output(['git', 'diff', '--binary']))
for path in ('crates/struo-frontend/prelude/rust_codegen.star', 'crates/struo-frontend/tests/rust_codegen.rs'):
    shutil.copy(repo / path, out / Path(path).name)
shutil.copy(__file__, out / 'measure.py')
rows = []

def measure(name, scenario, round_number):
    binary, backend, enabled = variants[name]
    command = [binary, '--cpu-limit', '8', '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx']
    if backend == 'forge':
        command.extend(['--config', 'token=forge'])
    directory = out / 'raw' / f'{round_number}-{name}-{scenario}'
    directory.mkdir()
    before = set((state / 'logs').rglob('*.log'))
    (directory / 'edit.patch').write_text(output(['git', 'diff', '--binary', '--', 'helix-term/src/main.rs', 'helix-loader/src/lib.rs'], work))
    started = time.perf_counter()
    with (directory / 'stdout').open('w') as stdout, (directory / 'stderr').open('w') as stderr:
        process = subprocess.run(command, cwd=work, env=env, stdout=stdout, stderr=stderr)
    row = {'round': round_number, 'variant': name, 'scenario': scenario, 'seconds': time.perf_counter() - started, 'exit': process.returncode}
    rows.append(row)
    (out / 'timings.json').write_text(json.dumps(rows, indent=2))
    print(json.dumps(row), flush=True)
    assert process.returncode == 0, (directory, (directory / 'stderr').read_text()[-4000:])
    result = json.loads((directory / 'stdout').read_text())
    row['cache'] = result['cache']
    if scenario == 'cold':
        assert row['cache'] == 'miss', row
    artifact = work / result['outputs'][0]
    expected = ('helix-leaf1 ' if scenario == 'leaf-first' else 'helix-leaf2 ' if scenario in ('leaf-second', 'core') else 'helix ') + '25.07.1 (1a3fdfda)' + ('-forge-core' if scenario == 'core' else '') + '\n'
    version = output([str(artifact), '--version'], work)
    assert version == expected, (row, version, expected)
    assert 'hx [FLAGS]' in output([str(artifact), '--help'], work)
    row['validated_version'] = version.strip()
    counters = collections.Counter()
    actions = []
    for path in set((state / 'logs').rglob('*.log')) - before:
        shutil.copy(path, directory / path.name)
        for line in path.read_text().splitlines():
            event = json.loads(line)
            message = event['fields'].get('message', '')
            counters[message] += 1
            if message in ('prepared declared action execution', 'completed cacheable declared graph action', 'local execution state ready'):
                actions.append(event)
    row['log_counters'] = dict(counters)
    (directory / 'actions.json').write_text(json.dumps(actions, indent=2))
    (directory / 'validation.json').write_text(json.dumps({'expected': expected, 'actual': version, 'help': 'passed'}, indent=2))
    if scenario == 'revert' and round_number == 1:
        shutil.copy(artifact, state / f'{name}-hx')
    (out / 'timings.json').write_text(json.dumps(rows, indent=2))

orders = [list(variants), list(reversed(variants)), ['forge-stateless', 'llvm-stateless', 'forge-managed', 'llvm-managed']]
try:
    for number, order in enumerate(orders, 1):
        for name in order:
            leaf.write_text(original_leaf)
            core.write_text(original_core)
            (work / 'struo.toml').write_text(manifest if variants[name][2] else manifest.replace('enabled = true', 'enabled = false'))
            for path in (work / '.struo', state / 'cache/struo/cas'):
                if path.exists():
                    shutil.rmtree(path)
            measure(name, 'cold', number)
            measure(name, 'no-op', number)
            leaf.write_text(original_leaf.replace('println!("helix {}", VERSION_AND_GIT_HASH);', 'println!("helix-leaf1 {}", VERSION_AND_GIT_HASH);'))
            measure(name, 'leaf-first', number)
            leaf.write_text(original_leaf.replace('println!("helix {}", VERSION_AND_GIT_HASH);', 'println!("helix-leaf2 {}", VERSION_AND_GIT_HASH);'))
            measure(name, 'leaf-second', number)
            core.write_text(original_core.replace('pub const VERSION_AND_GIT_HASH: &str = env!("VERSION_AND_GIT_HASH");', 'pub const VERSION_AND_GIT_HASH: &str = concat!(env!("VERSION_AND_GIT_HASH"), "-forge-core");'))
            measure(name, 'core', number)
            leaf.write_text(original_leaf)
            core.write_text(original_core)
            measure(name, 'revert', number)
finally:
    leaf.write_text(original_leaf)
    core.write_text(original_core)
    (work / 'struo.toml').write_text(manifest)
    summary = []
    for name in variants:
        for scenario in ('cold', 'no-op', 'leaf-first', 'leaf-second', 'core', 'revert'):
            values = [r['seconds'] for r in rows if r['variant'] == name and r['scenario'] == scenario and r.get('validated_version')]
            if values:
                summary.append({'variant': name, 'scenario': scenario, 'n': len(values), 'median': statistics.median(values), 'min': min(values), 'max': max(values)})
    (out / 'summary.json').write_text(json.dumps(summary, indent=2))
