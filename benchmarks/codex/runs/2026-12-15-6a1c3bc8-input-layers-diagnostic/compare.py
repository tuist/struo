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
previous = repo / 'benchmarks/codex/runs/2026-12-15-6a1c3bc8-paired-stateless'
record = next(json.loads(line) for line in (previous / 'samples.jsonl').read_text().splitlines() if json.loads(line)['variant'] == 'stateless')
workspace = repo / '.struo/benchmarks/codex-warm-state/stateless/checkout/codex-rs'
binaries = {
    'baseline': repo / '.struo/benchmarks/bin/struo-socket-fixed',
    'patched': repo / '.struo/benchmarks/bin/struo-layers-fixed',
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
    'expected_artifact_sha256': expected_artifact,
    'expected_source_sha256': expected_source,
}
(destination / 'meta.json').write_text(json.dumps(meta, indent=2) + '\n')
(destination / 'source.patch').write_bytes(subprocess.check_output(['git', 'diff', 'HEAD', '--', 'crates'], cwd=repo))
samples = []

def run(name, label):
    receipts = list((workspace / '.struo/build-receipts').glob('*.json'))
    assert len(receipts) == 1, receipts
    receipt = receipts[0]
    backup = destination / f'{label}-{name}.receipt.json'
    shutil.copy2(receipt, backup)
    receipt.unlink()
    command = [str(binaries[name]), *record['command'][1:]]
    started = time.perf_counter()
    with (destination / f'{label}-{name}.stdout').open('w') as out, (destination / f'{label}-{name}.stderr').open('w') as err:
        result = subprocess.run(command, cwd=workspace, env=record['environment'], stdout=out, stderr=err)
    elapsed = time.perf_counter() - started
    if not receipt.exists():
        shutil.copy2(backup, receipt)
    sample = {'variant': name, 'label': label, 'command': command, 'exit': result.returncode, 'elapsed_seconds': elapsed}
    with (destination / 'samples.jsonl').open('a') as handle:
        handle.write(json.dumps(sample) + '\n')
    print(json.dumps(sample), flush=True)
    assert result.returncode == 0
    output = [json.loads(line) for line in (destination / f'{label}-{name}.stdout').read_text().splitlines()]
    assert any(event.get('target') == 'cargo_codex_cli_bin_codex' and event.get('status') == 'completed' and event.get('cache') == 'hit' for event in output), output
    assert digest(artifact) == expected_artifact
    assert digest(source) == expected_source
    assert subprocess.check_output([str(artifact), '--version'], cwd=workspace, env=record['environment'], text=True).strip() == 'codex-cli 0.0.0'
    return sample

for name in binaries:
    run(name, 'prepare')
for round in range(1, 7):
    order = ['baseline', 'patched'] if round % 2 else ['patched', 'baseline']
    for name in order:
        samples.append(run(name, str(round)))
summary = {}
for name in binaries:
    values = [sample['elapsed_seconds'] for sample in samples if sample['variant'] == name]
    summary[name] = {'n': len(values), 'median_seconds': statistics.median(values), 'min_seconds': min(values), 'max_seconds': max(values)}
(destination / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
print(json.dumps(summary), flush=True)
