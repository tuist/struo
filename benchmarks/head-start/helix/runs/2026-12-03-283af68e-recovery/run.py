#!/usr/bin/env python3
"""Bracket a recovered candidate with published-baseline warm edit sequences."""
import datetime
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tarfile
import time

REPO = Path(__file__).resolve().parents[5]
OUT = Path(__file__).resolve().parent
STATE = Path('/home/user/helix-benchmark-state')
WORK = STATE / 'work'
BASE = '283af68e71f650f3ca83380ca096c5739f91a57d'
HELIX = '1a3fdfda6dfdda4567af6093a6249bb2bb422fc6'
BINARIES = {name: STATE / ('struo-' + name) for name in ['baseline', 'recovered']}
ENV = dict(os.environ)
for key in list(ENV):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'STRUO_')):
        ENV.pop(key)
for key in ['CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS',
            'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'LD_PRELOAD']:
    ENV.pop(key, None)
ENV.update(CARGO_HOME=str(STATE / 'cargo'), XDG_CONFIG_HOME=str(STATE / 'config'),
           XDG_CACHE_HOME=str(STATE / 'cache'), XDG_STATE_HOME=str(STATE / 'logs'),
           STRUO_CACHE_PROVIDER='local', STRUO_CACHE_MAX_SIZE='0',
           RUSTUP_TOOLCHAIN='1.100.1', HELIX_DISABLE_AUTO_GRAMMAR_BUILD='1')
NATIVE = ['taskset', '-c', '0-7', 'cargo', 'build', '--locked', '--quiet',
          '-p', 'helix-term', '--bin', 'hx', '-j', '8', '--offline',
          '--target-dir', str(STATE / 'native-isolated')]
SAMPLES = []


def digest(path):
    with path.open('rb') as file:
        return hashlib.file_digest(file, 'sha256').hexdigest()


def save(name, data):
    (OUT / name).write_text(json.dumps(data, indent=2) + '\n')


def execute(argv, cwd=WORK):
    return subprocess.check_output(argv, cwd=cwd, env=ENV, stderr=subprocess.STDOUT)


def capture(sample, stem):
    matches = []
    for path in (STATE / 'logs/struo/logs').glob('*.log'):
        with path.open() as file:
            row = next((r for r in map(json.loads, file)
                        if r['fields'].get('message') == 'session started'), None)
        if row and row['fields'].get('command') == 'build':
            stamp = datetime.datetime.fromisoformat(row['timestamp'].replace('Z', '+00:00')).timestamp()
            if sample['started'] <= stamp <= sample['started'] + sample['seconds']:
                matches.append(path)
    assert len(matches) == 1, matches
    stem.with_suffix('.log.gz').write_bytes(gzip.compress(matches[0].read_bytes()))


def measure(variant, scenario, round_, tool):
    assert shutil.disk_usage(STATE).free > 800 * 1024**2
    stem = OUT / 'raw' / f'{variant}-{scenario}-{round_}-{tool}'
    argv = NATIVE if tool == 'cargo' else [
        'taskset', '-c', '0-7', str(BINARIES[variant]), '--cpu-limit', '8',
        '--memory-limit', '6GiB', 'build', 'cargo_helix_term_bin_hx', '--quiet']
    with stem.with_suffix('.stdout').open('wb') as stdout, stem.with_suffix('.stderr').open('wb') as stderr:
        started = time.time()
        before = time.perf_counter()
        proc = subprocess.run(argv, cwd=WORK, env=ENV, stdout=stdout, stderr=stderr)
        elapsed = time.perf_counter() - before
    sample = dict(variant=variant, scenario=scenario, round=round_, tool=tool,
                  seconds=elapsed, status=proc.returncode, started=started, argv=argv)
    SAMPLES.append(sample)
    with (OUT / 'samples.jsonl').open('a') as file:
        file.write(json.dumps(sample) + '\n')
    print(f'{variant} {scenario} {round_} {tool}: {elapsed:.6f}s status={proc.returncode}', flush=True)
    if tool == 'struo':
        capture(sample, stem)
    assert proc.returncode == 0, stem
    artifact = STATE / 'native-isolated/debug/hx' if tool == 'cargo' else WORK / '.struo/out/cargo_helix_term_bin_hx/hx'
    outputs = []
    for flag in ['version', 'help']:
        data = execute([str(artifact), '--' + flag])
        stem.with_suffix('.' + flag).write_bytes(data)
        outputs.append(data)
    return outputs


def pair(variant, scenario, round_):
    order = ['cargo', 'struo'] if round_ % 2 else ['struo', 'cargo']
    outputs = [measure(variant, scenario, round_, tool) for tool in order]
    assert outputs[0] == outputs[1]
    return outputs[0]


def summarize():
    result = {}
    for variant, scenario, tool in sorted({(r['variant'], r['scenario'], r['tool']) for r in SAMPLES}):
        values = [r['seconds'] for r in SAMPLES
                  if (r['variant'], r['scenario'], r['tool']) == (variant, scenario, tool)]
        cell = dict(n=len(values), median=statistics.median(values), minimum=min(values), maximum=max(values))
        if len(values) >= 20:
            cell['exploratory_nearest_rank_p95'] = sorted(values)[int(len(values) * .95 + .999999) - 1]
        result.setdefault(variant, {}).setdefault(scenario, {})[tool] = cell
    save('summary.json', result)


def main():
    assert not (OUT / 'samples.jsonl').exists()
    assert execute(['git', 'rev-parse', 'HEAD']).decode().strip() == HELIX
    assert not execute(['git', 'diff', '--', 'helix-term/src', 'helix-core/src'])
    assert 'enabled = true' in (WORK / 'struo.toml').read_text()
    (OUT / 'raw').mkdir()
    shutil.copy2(WORK / 'struo.toml', OUT / 'struo.toml')
    (OUT / 'setup.patch').write_bytes(execute(['git', 'diff', 'HEAD', '--binary']))
    save('meta.json', dict(base_revision=BASE, helix_revision=HELIX,
        lock_sha256=digest(WORK / 'Cargo.lock'),
        binaries={name: dict(path=str(path), sha256=digest(path)) for name, path in BINARIES.items()},
        source_revision=execute(['git', 'rev-parse', 'HEAD'], REPO).decode().strip(),
        source_patch=execute(['git', 'diff', 'HEAD', '--binary'], REPO).decode(),
        method='baseline 10 pairs, recovered 20 pairs, baseline 10 pairs; source states novel within each block; tool order alternates',
        seeding='Existing independently built native/Struo states, excluded primes. Candidate starts from baseline warm state; baseline state restored before final block. No remote cache or cold-build claim.',
        rustc=execute(['rustc', '-Vv']).decode(), cargo=execute(['cargo', '-Vv']).decode(),
        host=execute(['uname', '-a']).decode(), cpu=execute(['lscpu']).decode(),
        memory=execute(['free', '-b']).decode(),
        scope='hx, dev debug=0, eight CPUs/jobs/slots, Struo6GiB, incremental state2GiB; no competing builds or profiling'))
    for path in [REPO / 'crates/struo-cli/src/commands/graph/analysis/scheduler/state/definition_inputs.rs']:
        shutil.copy2(path, OUT / path.name)
    paths = {name: WORK / path for name, path in [
        ('leaf', 'helix-term/src/commands.rs'), ('core', 'helix-core/src/lib.rs'),
        ('semantic', 'helix-term/src/main.rs')]}
    originals = {name: path.read_bytes() for name, path in paths.items()}
    snapshot = Path('/tmp/helix-recovery-baseline-state.tar.gz')
    assert not snapshot.exists()
    try:
        for block, variant, rounds in [('before', 'baseline', range(1, 11)),
                                        ('candidate', 'recovered', range(1, 21)),
                                        ('after', 'baseline', range(11, 21))]:
            if block == 'after':
                shutil.rmtree(WORK / '.struo')
                shutil.rmtree(STATE / 'cache')
                with tarfile.open(snapshot) as archive:
                    archive.extractall(STATE, filter='data')
            pair(variant, block + '-prime', 1)
            for round_ in rounds:
                pair(variant, 'unchanged', round_)
            for name in ['leaf', 'core']:
                for round_ in rounds:
                    with paths[name].open('ab') as file:
                        file.write(f'\n// recovery-{block}-{name}-novel-{round_:02}\n'.encode())
                    pair(variant, name, round_)
                paths[name].write_bytes(originals[name])
                pair(variant, block + '-' + name + '-revert', 1)
            original = originals['semantic'].decode()
            before = 'println!("helix {}", VERSION_AND_GIT_HASH);'
            assert original.count(before) == 1
            semantic_rounds = range(1, 4) if block == 'before' else range(4, 6) if block == 'after' else range(1, 6)
            for round_ in semantic_rounds:
                prefix = f'helix-recovery-{block}-{round_}'
                paths['semantic'].write_text(original.replace(before, f'println!("{prefix} {{}}", VERSION_AND_GIT_HASH);'))
                output = pair(variant, 'semantic-change', round_)
                assert output[0].startswith((prefix + ' ').encode())
                paths['semantic'].write_bytes(originals['semantic'])
                output = pair(variant, 'semantic-revert', round_)
                assert output[0].startswith(b'helix ')
            if block == 'before':
                with tarfile.open(snapshot, 'w:gz', compresslevel=1) as archive:
                    archive.add(WORK / '.struo', arcname='work/.struo')
                    archive.add(STATE / 'cache', arcname='cache')
    finally:
        for name, path in paths.items():
            path.write_bytes(originals[name])
        summarize()
    save('validation.json', dict(all_builds_successful=True, paired_version_help=True,
        baseline_semantic_changes=5, recovered_semantic_changes=5, both_semantic_reverts=5,
        sources_restored=True, snapshot_bytes=snapshot.stat().st_size))
    snapshot.unlink()


if __name__ == '__main__':
    main()
