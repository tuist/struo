import json
from pathlib import Path
import statistics
import sys

directory = Path(sys.argv[1])
rows = [json.loads(line) for line in (directory / 'samples.jsonl').read_text().splitlines()]
assert len(rows) == 36
assert all(row['exit'] == 0 and row['artifact_matches'] for row in rows)
samples = [row for row in rows if row['label'] == 'restore']
summary = {}
for variant in ['baseline', 'patched']:
    selected = [row for row in samples if row['variant'] == variant]
    assert len(selected) == 6
    assert all(row['cache_misses'] == 0 for row in selected)
    assert all(row['unknown_history'] == (variant == 'baseline') for row in selected)
    assert all(row['declared_actions'] == (3555 if variant == 'baseline' else 1) for row in selected)
    reconciled = [row for row in rows if row['variant'] == variant and row['label'] == 'reconcile']
    assert len(reconciled) == 6
    assert all(row['receipt_reused'] and row['declared_actions'] == 0 for row in reconciled)
    for row in reconciled:
        assert row['position_before'] is not None
        assert row['position_after'] == (None if variant == 'baseline' else row['position_before'])
    values = [row['seconds'] for row in selected]
    summary[variant] = dict(n=len(values), median_seconds=statistics.median(values),
                            min_seconds=min(values), max_seconds=max(values))
ratios = [next(row['seconds'] for row in samples if row['variant'] == 'patched' and row['round'] == i) /
          next(row['seconds'] for row in samples if row['variant'] == 'baseline' and row['round'] == i)
          for i in range(1, 7)]
summary['paired_patched_over_baseline'] = dict(values=ratios, median=statistics.median(ratios))
print(json.dumps(summary, indent=2))
