import json
from pathlib import Path
import statistics
import sys

root = Path(sys.argv[1])
meta = json.loads((root / 'meta.json').read_text())
samples = [json.loads(line) for line in (root / 'samples.jsonl').read_text().splitlines()]
assert len(samples) == len(meta['variants']) * (2 * meta['rounds'] + 2)
assert all(row['exit'] == 0 for row in samples)
summary = []
for variant in meta['variants']:
    for scenario in ('noop', 'edit'):
        rows = [row for row in samples if row['variant'] == variant and row['scenario'].startswith(scenario + '-')]
        assert {row['scenario'] for row in rows} == {f'{scenario}-{i}' for i in range(1, meta['rounds'] + 1)}
        assert len(rows) == meta['rounds']
        values = [row['elapsed_seconds'] for row in rows]
        summary.append(dict(variant=variant, scenario=scenario, n=len(values), median_seconds=statistics.median(values), min_seconds=min(values), max_seconds=max(values)))
print(json.dumps(summary, indent=2))
