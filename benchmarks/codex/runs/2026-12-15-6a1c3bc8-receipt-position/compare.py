import datetime
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys

repo = Path.cwd()
destination = Path(sys.argv[1]).resolve()
destination.mkdir(exist_ok=False)
shutil.copy2(__file__, destination / 'compare.py')
driver = repo / '.amp/in/orb-backup/reproduce-receipt-position.py'
shutil.copy2(driver, destination / 'reproduce.py')
binaries = {name: repo / '.struo/benchmarks/bin' / filename for name, filename in
            [('baseline', 'struo-local-stream'), ('patched', 'struo-receipt-position')]}
workspace = repo / '.struo/benchmarks/codex-warm-state/incremental/checkout/codex-rs'
files = ['deferred-graph.json', 'deferred-graph.position.json', 'deferred-graph.partial.json', 'deferred-graph.partial.position.json']
snapshots = destination / 'snapshots'
snapshots.mkdir()
active = None

def checksum(path):
    with path.open('rb') as handle:
        return hashlib.file_digest(handle, 'sha256').hexdigest()

cgroup = Path('/sys/fs/cgroup') / next(line.split(':', 2)[2].lstrip('/') for line in Path('/proc/self/cgroup').read_text().splitlines() if line.startswith('0::'))
limits = {}
while cgroup.is_relative_to('/sys/fs/cgroup'):
    for name in ['memory.max', 'cpu.max']:
        path = cgroup / name
        if path.exists():
            limits[str(path)] = path.read_text().strip()
    cgroup = cgroup.parent

meta = dict(utc=datetime.datetime.now(datetime.timezone.utc).isoformat(),
            scope='Unpublished controlled receipt-reconciliation -> missing-root-output diagnostic. No source edit, Cargo comparison or general warm-build claim.',
            binary_sha256={name: checksum(binary) for name, binary in binaries.items()},
            struo_revision=subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip(),
            codex_revision=subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=workspace, text=True).strip(),
            affinity=sorted(os.sched_getaffinity(0)), os=subprocess.check_output(['uname', '-a'], text=True).strip(),
            memory=Path('/proc/meminfo').read_text().splitlines()[0],
            cgroup_limits=limits,
            policy='Six alternating pairs; executable-specific deferred-graph snapshots. Each trial moves old receipts aside and primes outside timing, refreshes output stamps through its new receipt, then restores only the removed root. No builds/profiling in parallel.')
(destination / 'meta.json').write_text(json.dumps(meta, indent=2) + '\n')
for name, binary in binaries.items():
    shutil.copy2(binary.with_suffix('.source.patch'), destination / (name + '-source.patch'))

def switch(name):
    global active
    if active is not None:
        saved = snapshots / active
        saved.mkdir(exist_ok=True)
        for filename in files:
            path = workspace / '.struo' / filename
            if path.exists():
                shutil.copy2(path, saved / filename)
            else:
                (saved / filename).unlink(missing_ok=True)
    for filename in files:
        path = workspace / '.struo' / filename
        saved = snapshots / name / filename
        path.unlink(missing_ok=True)
        if saved.exists():
            shutil.copy2(saved, path)
    active = name

samples = []
for round in range(1, 7):
    for variant in (['baseline', 'patched'] if round % 2 else ['patched', 'baseline']):
        switch(variant)
        trial = destination / f'{round}-{variant}'
        subprocess.run([sys.executable, str(driver), str(trial), str(binaries[variant])], check=True)
        for row in map(json.loads, (trial / 'samples.jsonl').read_text().splitlines()):
            row.update(round=round, variant=variant)
            with (destination / 'samples.jsonl').open('a') as handle:
                handle.write(json.dumps(row) + '\n')
            if row['label'] == 'reconcile':
                assert row['position_before'] is not None
                assert row['receipt_reused'] and row['declared_actions'] == 0
                assert (row['position_after'] is None) == (variant == 'baseline')
                if variant == 'patched':
                    assert row['position_before'] == row['position_after']
            if row['label'] == 'restore':
                assert row['cache_misses'] == 0
                assert row['unknown_history'] == (variant == 'baseline')
                assert row['declared_actions'] == (3555 if variant == 'baseline' else 1)
                samples.append(row)

summary = {}
for variant in binaries:
    values = [row['seconds'] for row in samples if row['variant'] == variant]
    summary[variant] = dict(n=len(values), median_seconds=statistics.median(values),
                            min_seconds=min(values), max_seconds=max(values))
ratios = [next(row['seconds'] for row in samples if row['variant'] == 'patched' and row['round'] == i) /
          next(row['seconds'] for row in samples if row['variant'] == 'baseline' and row['round'] == i)
          for i in range(1, 7)]
summary['paired_patched_over_baseline'] = dict(values=ratios, median=statistics.median(ratios))
(destination / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
print(json.dumps(summary), flush=True)
