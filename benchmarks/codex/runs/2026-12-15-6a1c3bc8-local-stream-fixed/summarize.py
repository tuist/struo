import json
from pathlib import Path
import statistics
import sys

directory = Path(sys.argv[1])
samples = [json.loads(line) for line in (directory / 'samples.jsonl').read_text().splitlines()]
samples = [row for row in samples if row['output_removed']]
assert len(samples) == 12 and all(row['exit'] == 0 for row in samples)
summary = {}
for name in ('baseline', 'patched'):
    values = [row['elapsed_seconds'] for row in samples if row['variant'] == name]
    assert len(values) == 6
    summary[name] = dict(n=len(values), median_seconds=statistics.median(values), min_seconds=min(values), max_seconds=max(values))
ratios = [next(row['elapsed_seconds'] for row in samples if row['variant'] == 'patched' and row['label'] == str(round)) / next(row['elapsed_seconds'] for row in samples if row['variant'] == 'baseline' and row['label'] == str(round)) for round in range(1, 7)]
summary['paired_patched_over_baseline'] = dict(values=ratios, median=statistics.median(ratios))
print(json.dumps(summary, indent=2))
