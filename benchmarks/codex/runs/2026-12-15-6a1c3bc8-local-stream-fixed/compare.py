import datetime
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import time

repo = Path.cwd()
destination = Path(sys.argv[1]).resolve()
destination.mkdir(exist_ok=False)
shutil.copy2(__file__, destination / 'compare.py')
previous = repo / '.amp/in/orb-backup/codex-mold-incremental'
record = next(json.loads(line) for line in (previous / 'samples.jsonl').read_text().splitlines() if json.loads(line)['variant'] == 'incremental')
workspace = repo / '.struo/benchmarks/codex-warm-state/incremental/checkout/codex-rs'
binaries = {
    'baseline': repo / '.struo/benchmarks/bin/struo-scheduler-lookup',
    'patched': repo / '.struo/benchmarks/bin/struo-local-stream',
}

def digest(path):
    with path.open('rb') as handle:
        return hashlib.file_digest(handle, 'sha256').hexdigest()

artifact = workspace / '.struo/out/cargo_codex_cli_bin_codex/codex'
source = workspace / 'cli/src/main.rs'
expected_source = digest(source)
initial_artifact = digest(artifact)
meta = {
    'utc': datetime.datetime.now(datetime.timezone.utc).isoformat(),
    'scope': 'Unpublished Struo-only missing-root-output restore, not semantic edits or a Cargo comparison',
    'environment': record['environment'],
    'affinity': sorted(os.sched_getaffinity(0)),
    'binary_sha256': {name: digest(path) for name, path in binaries.items()},
    'initial_artifact_sha256': initial_artifact,
    'source_sha256': expected_source,
    'artifact_size_bytes': artifact.stat().st_size,
    'snapshot_policy': 'Seed and switch executable-specific graph/position snapshots outside timers. Clear build receipts before each untimed preparation so a no-op cannot bypass graph priming. Keep action/cache contents shared and root artifact absent only during measured restores.',
}
(destination / 'meta.json').write_text(json.dumps(meta, indent=2) + '\n')
for name, binary in binaries.items():
    shutil.copy2(binary.with_suffix('.source.patch'), destination / f'{name}-source.patch')
snapshot_names = ['deferred-graph.json', 'deferred-graph.position.json', 'deferred-graph.partial.json', 'deferred-graph.partial.position.json']
snapshot_root = destination / 'snapshots'
(snapshot_root / 'initial').mkdir(parents=True)
for filename in snapshot_names:
    path = workspace / '.struo' / filename
    if path.exists():
        shutil.copy2(path, snapshot_root / 'initial' / filename)
active = None
log_directory = Path(record['environment']['XDG_STATE_HOME']) / 'struo/logs'
prepared_hashes = {}
samples = []

def switch(name):
    global active
    if name == active:
        return
    if active is not None:
        stored = snapshot_root / active
        stored.mkdir(exist_ok=True)
        for filename in snapshot_names:
            path = workspace / '.struo' / filename
            if path.exists():
                shutil.copy2(path, stored / filename)
            else:
                (stored / filename).unlink(missing_ok=True)
    for filename in snapshot_names:
        path = workspace / '.struo' / filename
        path.unlink(missing_ok=True)
        stored = snapshot_root / name / filename
        if stored.exists():
            shutil.copy2(stored, path)
    active = name

def run(name, label, remove=False):
    switch(name)
    usage = destination / f'{label}-{name}.usage'
    command = ['/usr/bin/time', '-q', '-f', '%M %I %O', '-o', str(usage), str(binaries[name]), *record['command'][1:]]
    old_logs = set(log_directory.glob('*.log'))
    backup = destination / 'artifact-backup'
    if remove:
        artifact.rename(backup)
    try:
        started = time.perf_counter()
        with (destination / f'{label}-{name}.stdout').open('w') as out, (destination / f'{label}-{name}.stderr').open('w') as err:
            result = subprocess.run(command, cwd=workspace, env=record['environment'], stdout=out, stderr=err)
        elapsed = time.perf_counter() - started
        row = dict(variant=name, label=label, command=command, exit=result.returncode, elapsed_seconds=elapsed, output_removed=remove)
        row.update(zip(('max_rss_kib', 'input_blocks', 'output_blocks'), map(int, usage.read_text().split())))
        with (destination / 'samples.jsonl').open('a') as handle:
            handle.write(json.dumps(row) + '\n')
        print(json.dumps(row), flush=True)
        assert result.returncode == 0
        current = digest(artifact)
        events = [json.loads(line) for line in (destination / f'{label}-{name}.stdout').read_text().splitlines() if line.startswith('{')]
        if remove:
            assert current == prepared_hashes[name]
            assert any(event.get('target') == 'cargo_codex_cli_bin_codex' and event.get('cache') == 'hit' for event in events)
            assert not any(event.get('cache') == 'miss' for event in events), events
            logged = [json.loads(line)['fields'] for path in set(log_directory.glob('*.log')) - old_logs for line in path.read_text().splitlines()]
            actions = [event for event in logged if event.get('message') == 'completed cacheable declared graph action']
            assert len(actions) == 1 and actions[0]['target'] == 'cargo_codex_cli_bin_codex' and actions[0]['cache'] == 'hit', actions
            assert not any(event.get('message') == 'source history is unavailable; deriving the graph again' for event in logged)
        else:
            assert current == initial_artifact
            prepared_hashes[name] = current
            assert (workspace / '.struo/deferred-graph.partial.json').exists()
        assert digest(source) == expected_source
        version = subprocess.check_output([str(artifact), '--version'], cwd=workspace, env=record['environment'], text=True).strip()
        assert version == 'codex-cli 0.0.0'
        with (destination / 'validations.jsonl').open('a') as handle:
            handle.write(json.dumps(dict(variant=name, label=label, artifact_sha256=current, source_sha256=expected_source, version=version)) + '\n')
        return row
    finally:
        for path in set(log_directory.glob('*.log')) - old_logs:
            shutil.copy2(path, destination / f'{label}-{name}-{path.name}')
        if remove:
            artifact.unlink(missing_ok=True)
            backup.rename(artifact)

for name in binaries:
    run(name, 'prepare')
for round in range(1, 7):
    for name in (['baseline', 'patched'] if round % 2 else ['patched', 'baseline']):
        switch(name)
        receipts = list((workspace / '.struo/build-receipts').glob('*.json'))
        with (destination / 'preparation.jsonl').open('a') as handle:
            handle.write(json.dumps(dict(round=round, variant=name, cleared_receipts={path.name: digest(path) for path in receipts})) + '\n')
        for path in receipts:
            path.unlink()
        run(name, f'prepare-{round}')
        samples.append(run(name, str(round), remove=True))
summary = {}
for name in binaries:
    values = [row['elapsed_seconds'] for row in samples if row['variant'] == name]
    summary[name] = dict(n=len(values), median_seconds=statistics.median(values), min_seconds=min(values), max_seconds=max(values))
ratios = [next(row['elapsed_seconds'] for row in samples if row['variant'] == 'patched' and row['label'] == str(round)) / next(row['elapsed_seconds'] for row in samples if row['variant'] == 'baseline' and row['label'] == str(round)) for round in range(1, 7)]
summary['paired_patched_over_baseline'] = dict(values=ratios, median=statistics.median(ratios))
(destination / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
print(json.dumps(summary), flush=True)
