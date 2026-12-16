import json
from pathlib import Path
import statistics
import sys

root = Path(sys.argv[1])
samples = [json.loads(line) for line in (root / 'samples.jsonl').read_text().splitlines()]
summary = []
for variant in ('cargo', 'incremental'):
    for scenario in ('noop', 'edit'):
        values = [row['elapsed_seconds'] for row in samples if row['variant'] == variant and row['scenario'].startswith(scenario + '-')]
        assert len(values) == 6
        assert all(row['exit'] == 0 for row in samples if row['variant'] == variant and row['scenario'].startswith(scenario + '-'))
        summary.append(dict(variant=variant, scenario=scenario, n=len(values), median_seconds=statistics.median(values), min_seconds=min(values), max_seconds=max(values)))
print(json.dumps(summary, indent=2))
