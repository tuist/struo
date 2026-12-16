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
work = Path('/tmp/forge-large/helix')
state = Path('/tmp/forge-large')
live = os.environ.get('FORGE_BENCH_LIVE') == '1'
reset_native = os.environ.get('FORGE_BENCH_NATIVE_RESET') == '1'
out = repo / ('benchmarks/head-start/helix/runs/2026-12-14-942e3c4b-forge-dev-native-cold' if reset_native else 'benchmarks/head-start/helix/runs/2026-12-14-942e3c4b-forge-dev-live' if live else 'benchmarks/head-start/helix/runs/2026-12-14-942e3c4b-forge-dev')
out.mkdir(parents=True, exist_ok=False)
(out / 'raw').mkdir()
struo = str(repo / 'target/release/struo')
forge = str(state / 'home/bin/forge')
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'FORGE_STORE_S3_')) or key in ('CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTC_BOOTSTRAP'):
        del env[key]
env.update(FORGE_HOME=str(state / 'home'), FORGE_STORE=str(state / 'store'),
           FORGE_MAX_MEMORY='4G', STRUO_CACHE_PROVIDER='local', STRUO_CARGO_CACHE='1',
           STRUO_CHANGE_TRACKER='1' if live else '0', XDG_CACHE_HOME=str(state / 'cache'),
           XDG_CONFIG_HOME=str(state / 'config'), CARGO_TARGET_DIR=str(work / 'target'),
           HELIX_RUNTIME=str(work / 'runtime'))
Path(env['XDG_CONFIG_HOME']).mkdir(exist_ok=True)
commands = {
    'cargo-llvm': ['cargo', 'build', '--locked', '--offline', '-j', '8', '-p', 'helix-term', '--bin', 'hx'],
    'forge': [forge, 'build', '--locked', '--offline', '-j', '8', '-p', 'helix-term', '--bin', 'hx'],
    'struo-llvm': [struo, '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx'],
    'struo-forge': [struo, '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx', '--config', 'token=forge'],
}
leaf = work / 'helix-term/src/main.rs'
core = work / 'helix-loader/src/lib.rs'
original_leaf, original_core = leaf.read_text(), core.read_text()
assert original_leaf.count('println!("helix {}", VERSION_AND_GIT_HASH);') == 1
assert original_core.count('pub const VERSION_AND_GIT_HASH: &str = env!("VERSION_AND_GIT_HASH");') == 1
def sha(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(block)
    return digest.hexdigest()
def output(argv, cwd=repo):
    return subprocess.check_output(argv, cwd=cwd, env=env, text=True)
metadata = {
    'utc': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
    'project': 'https://github.com/helix-editor/helix',
    'revision': output(['git', 'rev-parse', 'HEAD'], work).strip(),
    'struo_revision': output(['git', 'rev-parse', 'HEAD']).strip(),
    'struo_sha256': sha(struo), 'forge_sha256': sha(forge),
    'plugin_sha256': sha(state / 'home/backend/librustc_codegen_forge.so'),
    'rustc': output(['rustc', '-vV']), 'cargo': output(['cargo', '--version']),
    'forge': output([forge, '--forge-version']), 'host': platform.uname()._asdict(),
    'cpus': os.cpu_count(), 'meminfo': Path('/proc/meminfo').read_text(),
    'commands': commands,
    'overrides': {key: env[key] for key in ('FORGE_MAX_MEMORY', 'STRUO_CACHE_PROVIDER', 'STRUO_CARGO_CACHE', 'STRUO_CHANGE_TRACKER', 'CARGO_TARGET_DIR')},
    'setup': 'Grammar downloading disabled in Cargo config; dev debug=0 for all tools. Native project cfg flags retained. LLVM Struo local execution state enabled (2GiB); external backends stateless. 4GiB Struo memory reservations; native -j8, Forge -j8 and 4G memory budget. Default per-tool frontend settings.',
    'method': 'Unpublished. Three rotated cold-build rounds, each followed by no-op, two successive semantic executable edits, one semantic shared-library edit, and a revert. Source, output and local CAS/store resets outside cold timers. Fetched dependencies and compiler installations retained. No shared cache or page-cache flushing.',
}
metadata['tracking'] = 'Live filesystem tracking enabled and stable XDG_STATE_HOME; session logs copied after the timer.' if live else 'Tracking disabled; distinct XDG_STATE_HOME per measurement. Conservative diagnostic, not the default live developer workflow.'
if reset_native:
    metadata['method'] = 'Unpublished standalone Forge correction, three cold-to-edit sequences without tool-order interleaving. Reset Rust store, Forge home/native-cache, target, Struo outputs and CAS before each cold timer. Same live-run profile and semantic edits. Dependencies and compiler installations retained; no page-cache flushing.'
(out / 'metadata.json').write_text(json.dumps(metadata, indent=2))
(out / 'setup.patch').write_text(output(['git', 'diff', '--binary'], work))
(out / 'struo.toml').write_bytes((work / 'struo.toml').read_bytes())
(out / 'struo-source.patch').write_text(output(['git', 'diff', '--binary']))
for path in ('crates/struo-frontend/prelude/rust_codegen.star', 'crates/struo-frontend/tests/rust_codegen.rs'):
    (out / Path(path).name).write_bytes((repo / path).read_bytes())
shutil.copy(__file__, out / 'measure.py')
rows = []
def measure(tool, scenario, number):
    label = f'{number}-{tool}-{scenario}'
    logdir = out / 'raw' / label
    logdir.mkdir()
    env['XDG_STATE_HOME'] = str(state / 'live-logs') if live else str(logdir / 'state')
    before_logs = set(Path(env['XDG_STATE_HOME']).rglob('*.log')) if live else set()
    (logdir / 'edit.patch').write_text(output(['git', 'diff', '--binary', '--', 'helix-term/src/main.rs', 'helix-loader/src/lib.rs'], work))
    started = time.perf_counter()
    with (logdir / 'stdout').open('w') as stdout, (logdir / 'stderr').open('w') as stderr:
        process = subprocess.run(commands[tool], cwd=work, env=env, stdout=stdout, stderr=stderr)
    row = {'round': number, 'tool': tool, 'scenario': scenario, 'seconds': time.perf_counter() - started, 'exit': process.returncode}
    if live:
        (logdir / 'logs').mkdir()
        for log in set(Path(env['XDG_STATE_HOME']).rglob('*.log')) - before_logs:
            shutil.copy(log, logdir / 'logs' / log.name)
    rows.append(row)
    (out / 'timings.json').write_text(json.dumps(rows, indent=2))
    print(json.dumps(row), flush=True)
    if process.returncode:
        print((logdir / 'stderr').read_text()[-8000:], flush=True)
        print((logdir / 'stdout').read_text()[-4000:], flush=True)
        raise RuntimeError(f'{label} failed')
    if tool.startswith('struo'):
        result = json.loads((logdir / 'stdout').read_text())
        row['cache'] = result['cache']
        if scenario == 'cold':
            assert row['cache'] == 'miss', row
        binary = work / result['outputs'][0]
    else:
        binary = work / 'target/debug/hx'
    expected = ('helix-leaf1 ' if scenario == 'leaf-first' else 'helix-leaf2 ' if scenario in ('leaf-second', 'core') else 'helix ') + '25.07.1 (1a3fdfda)' + ('-forge-core' if scenario == 'core' else '') + '\n'
    version = output([str(binary), '--version'], work)
    assert version == expected, (row, version, expected)
    help_text = output([str(binary), '--help'], work)
    assert 'USAGE:' in help_text and 'hx [FLAGS]' in help_text, (row, help_text[:1000])
    row['version'] = version.strip()
    row['validation'] = 'version and help passed'
    (logdir / 'validation.json').write_text(json.dumps({'expected': expected, 'actual': version, 'help': 'passed'}, indent=2))
    (out / 'timings.json').write_text(json.dumps(rows, indent=2))
    if scenario == 'revert' and number == 1:
        destination = state / f'{tool}-hx'
        shutil.copy(binary, destination)
orders = [list(commands), list(reversed(commands)), ['forge', 'struo-forge', 'cargo-llvm', 'struo-llvm']]
if reset_native:
    orders = [['forge'], ['forge'], ['forge']]
try:
    for number, order in enumerate(orders, 1):
        for tool in order:
            leaf.write_text(original_leaf)
            core.write_text(original_core)
            for path in (work / 'target', work / '.struo', state / 'cache/struo/cas', state / 'store'):
                if path.exists():
                    shutil.rmtree(path)
            if reset_native and (state / 'home/native-cache').exists():
                shutil.rmtree(state / 'home/native-cache')
            measure(tool, 'cold', number)
            measure(tool, 'no-op', number)
            leaf.write_text(original_leaf.replace('println!("helix {}", VERSION_AND_GIT_HASH);', 'println!("helix-leaf1 {}", VERSION_AND_GIT_HASH);'))
            measure(tool, 'leaf-first', number)
            leaf.write_text(original_leaf.replace('println!("helix {}", VERSION_AND_GIT_HASH);', 'println!("helix-leaf2 {}", VERSION_AND_GIT_HASH);'))
            measure(tool, 'leaf-second', number)
            core.write_text(original_core.replace('pub const VERSION_AND_GIT_HASH: &str = env!("VERSION_AND_GIT_HASH");', 'pub const VERSION_AND_GIT_HASH: &str = concat!(env!("VERSION_AND_GIT_HASH"), "-forge-core");'))
            measure(tool, 'core', number)
            leaf.write_text(original_leaf)
            core.write_text(original_core)
            measure(tool, 'revert', number)
finally:
    leaf.write_text(original_leaf)
    core.write_text(original_core)
    summary = []
    for tool in commands:
        for scenario in dict.fromkeys(row['scenario'] for row in rows):
            values = [row['seconds'] for row in rows if row['tool'] == tool and row['scenario'] == scenario and row['exit'] == 0 and row.get('validation')]
            if values:
                summary.append({'tool': tool, 'scenario': scenario, 'n': len(values), 'median': statistics.median(values), 'min': min(values), 'max': max(values)})
    (out / 'summary.json').write_text(json.dumps(summary, indent=2))
print(str(out), flush=True)
