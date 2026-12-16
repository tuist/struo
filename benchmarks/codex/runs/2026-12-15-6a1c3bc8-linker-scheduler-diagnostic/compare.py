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
assert not destination.exists()
destination.mkdir(parents=True)
shutil.copy2(__file__, destination / 'compare.py')
previous = repo / 'benchmarks/codex/runs/2026-12-15-6a1c3bc8-cargo-source-diagnostic'
record = next(json.loads(line) for line in (previous / 'samples.jsonl').read_text().splitlines() if json.loads(line)['variant'] == 'incremental')
workspace = repo / '.struo/benchmarks/codex-warm-state/incremental/checkout/codex-rs'
binaries = {
    'baseline': repo / '.struo/benchmarks/bin/struo-input-groups',
    'patched': repo / '.struo/benchmarks/bin/struo-scheduler-lookup',
}

def digest(path):
    with path.open('rb') as handle:
        return hashlib.file_digest(handle, 'sha256').hexdigest()

artifact = workspace / '.struo/out/cargo_codex_cli_bin_codex/codex'
expected_artifact = digest(artifact)
source = workspace / 'cli/src/main.rs'
expected_source = digest(source)
meta = {
    'utc': datetime.datetime.now(datetime.timezone.utc).isoformat(),
    'scope': 'Unpublished unchanged-source graph-validation diagnostic. Removes the root build receipt, retains graph/action caches. Not a semantic-edit or Cargo comparison.',
    'prior_experiment': str(previous.relative_to(repo)),
    'workspace': str(workspace),
    'environment': record['environment'],
    'affinity': sorted(os.sched_getaffinity(0)),
    'binary_sha256': {name: digest(binary) for name, binary in binaries.items()},
    'starting_artifact_sha256': expected_artifact,
    'expected_source_sha256': expected_source,
    'snapshot_policy': 'Keep each executable own graph and position snapshots. Archive initial workspace snapshots, seed both routes without them, and restore own snapshots outside timers when switching executable. Action/output caches stay shared.',
}
(destination / 'meta.json').write_text(json.dumps(meta, indent=2) + '\n')
(destination / 'source.patch').write_bytes(subprocess.check_output(['git', 'diff', 'HEAD', '--', 'crates'], cwd=repo))
samples = []
prepared_artifacts = {}
snapshot_names = ['deferred-graph.json', 'deferred-graph.position.json', 'deferred-graph.partial.json', 'deferred-graph.partial.position.json']
snapshot_root = destination / 'snapshots'
(snapshot_root / 'initial').mkdir(parents=True)
for filename in snapshot_names:
    path = workspace / '.struo' / filename
    if path.exists():
        shutil.copy2(path, snapshot_root / 'initial' / filename)
active = None
log_directory = Path(record['environment']['XDG_STATE_HOME']) / 'struo/logs'

def switch(name):
    global active
    if active == name:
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

def run(name, label):
    switch(name)
    old_logs = set(log_directory.glob('*.log'))
    receipts = list((workspace / '.struo/build-receipts').glob('*.json'))
    assert len(receipts) == 1, receipts
    receipt = receipts[0]
    backup = destination / f'{label}-{name}.receipt.json'
    shutil.copy2(receipt, backup)
    receipt.unlink()
    command = ['/usr/bin/time', '-f', '%M', '-o', str(destination / f'{label}-{name}.rss-kib'), str(binaries[name]), *record['command'][1:]]
    started = time.perf_counter()
    with (destination / f'{label}-{name}.stdout').open('w') as out, (destination / f'{label}-{name}.stderr').open('w') as err:
        result = subprocess.run(command, cwd=workspace, env=record['environment'], stdout=out, stderr=err)
    elapsed = time.perf_counter() - started
    if not receipt.exists():
        shutil.copy2(backup, receipt)
    for path in set(log_directory.glob('*.log')) - old_logs:
        shutil.copy2(path, destination / f'{label}-{name}-{path.name}')
    sample = {'variant': name, 'label': label, 'command': command, 'exit': result.returncode, 'elapsed_seconds': elapsed, 'max_rss_kib': int((destination / f'{label}-{name}.rss-kib').read_text())}
    with (destination / 'samples.jsonl').open('a') as handle:
        handle.write(json.dumps(sample) + '\n')
    print(json.dumps(sample), flush=True)
    assert result.returncode == 0
    output = [json.loads(line) for line in (destination / f'{label}-{name}.stdout').read_text().splitlines()]
    current_artifact = digest(artifact)
    if label.startswith('prepare'):
        prepared_artifacts[name] = current_artifact
        snapshot = workspace / '.struo/deferred-graph.partial.json'
        assert snapshot.exists(), 'Preparation must retain a reusable partial graph'
    else:
        assert any(event.get('target') == 'cargo_codex_cli_bin_codex' and event.get('status') == 'completed' and event.get('cache') == 'hit' for event in output), output
        assert current_artifact == prepared_artifacts[name]
    assert digest(source) == expected_source
    assert subprocess.check_output([str(artifact), '--version'], cwd=workspace, env=record['environment'], text=True).strip() == 'codex-cli 0.0.0'
    with (destination / 'validations.jsonl').open('a') as handle:
        handle.write(json.dumps({'variant': name, 'label': label, 'sha256': current_artifact, 'source_sha256': expected_source, 'version': 'codex-cli 0.0.0'}) + '\n')
    return sample

for name in binaries:
    run(name, 'prepare')
for round in range(1, 7):
    order = ['baseline', 'patched'] if round % 2 else ['patched', 'baseline']
    for name in order:
        # Revalidate the restored snapshot outside the measured population.
        run(name, f'prepare-{round}')
        samples.append(run(name, str(round)))
summary = {}
for name in binaries:
    values = [sample['elapsed_seconds'] for sample in samples if sample['variant'] == name]
    summary[name] = {'n': len(values), 'median_seconds': statistics.median(values), 'min_seconds': min(values), 'max_seconds': max(values)}
(destination / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
print(json.dumps(summary), flush=True)
