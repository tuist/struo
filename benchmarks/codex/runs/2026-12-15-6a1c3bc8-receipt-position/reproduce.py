import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

repo = Path.cwd()
destination = Path(sys.argv[1]).resolve()
binary = Path(sys.argv[2]).resolve()
destination.mkdir(exist_ok=False)
shutil.copy2(__file__, destination / 'run.py')
record = next(json.loads(line) for line in (repo / '.amp/in/orb-backup/codex-mold-incremental/samples.jsonl').read_text().splitlines() if json.loads(line)['variant'] == 'incremental')
workspace = repo / '.struo/benchmarks/codex-warm-state/incremental/checkout/codex-rs'
artifact = workspace / '.struo/out/cargo_codex_cli_bin_codex/codex'
logs = Path(record['environment']['XDG_STATE_HOME']) / 'struo/logs'
cache = workspace / '.struo/source-digests.json'

def digest(path):
    with path.open('rb') as handle:
        return hashlib.file_digest(handle, 'sha256').hexdigest()

original_stat = artifact.stat()
expected = digest(artifact)
meta = dict(binary=str(binary), binary_sha256=digest(binary), artifact_sha256=expected,
            source_sha256=digest(workspace / 'cli/src/main.rs'),
            environment=record['environment'], command=[str(binary), *record['command'][1:]],
            intervention='Set root output mtime 60 seconds ahead, without changing its bytes. Receipt reconciliation must hash it; then remove only that output.')
(destination / 'meta.json').write_text(json.dumps(meta, indent=2) + '\n')

def run(label):
    before = json.loads(cache.read_text())['position'] if cache.exists() else None
    old_logs = set(logs.glob('*.log'))
    started = time.perf_counter()
    with (destination / (label + '.stdout')).open('w') as out, (destination / (label + '.stderr')).open('w') as err:
        result = subprocess.run(meta['command'], cwd=workspace, env=record['environment'], stdout=out, stderr=err)
    elapsed = time.perf_counter() - started
    new_logs = sorted(set(logs.glob('*.log')) - old_logs)
    messages = []
    graph_validation_ms = []
    for path in new_logs:
        shutil.copy2(path, destination / (label + '-' + path.name))
        for line in path.read_text().splitlines():
            fields = json.loads(line)['fields']
            messages.append(fields.get('message'))
            if fields.get('message') == 'read stored deferred graph':
                graph_validation_ms.append(int(fields['validate_ms']))
    after = json.loads(cache.read_text())['position']
    events = [json.loads(line) for line in (destination / (label + '.stdout')).read_text().splitlines() if line.startswith('{')]
    row = dict(label=label, exit=result.returncode, seconds=elapsed, position_before=before, position_after=after,
               unknown_history='source history is unavailable; deriving the graph again' in messages,
               declared_actions=messages.count('completed cacheable declared graph action'),
               receipt_reused='reused unchanged build receipt' in messages,
               graph_validation_ms=graph_validation_ms,
               cache_hits=sum(event.get('cache') == 'hit' for event in events),
               cache_misses=sum(event.get('cache') == 'miss' for event in events), artifact_matches=digest(artifact) == expected)
    with (destination / 'samples.jsonl').open('a') as file:
        file.write(json.dumps(row) + '\n')
    print(json.dumps(row), flush=True)
    assert result.returncode == 0 and row['artifact_matches']
    assert digest(workspace / 'cli/src/main.rs') == meta['source_sha256']

backup = destination / 'artifact-backup'
try:
    receipts = workspace / '.struo/build-receipts'
    if receipts.exists():
        receipts.rename(destination / 'seed-receipts')
    run('prime')
    # A future mtime forces the racy-clean safeguard without a sleep-dependent trigger.
    os.utime(artifact, ns=(original_stat.st_atime_ns, time.time_ns() + 60_000_000_000))
    time.sleep(0.25)
    run('reconcile')
    artifact.rename(backup)
    run('restore')
finally:
    if backup.exists():
        artifact.unlink(missing_ok=True)
        backup.rename(artifact)
    os.utime(artifact, ns=(original_stat.st_atime_ns, original_stat.st_mtime_ns))
