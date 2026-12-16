import json
from pathlib import Path
import statistics
import sys

directory = Path(sys.argv[1])
rows = [json.loads(line) for line in (directory / 'samples.jsonl').read_text().splitlines()]
assert len(rows) == 36 and all(row['exit'] == 0 and row['artifact_matches'] for row in rows)
identities = [json.loads(path.read_text()) for path in directory.glob('[1-6]-*/meta.json')]
assert len(identities) == 12
assert len({meta['artifact_sha256'] for meta in identities}) == 1
assert len({meta['source_sha256'] for meta in identities}) == 1
report = dict(invocations=len(rows), matching_artifact_sha256=identities[0]['artifact_sha256'],
              matching_source_sha256=identities[0]['source_sha256'])
for variant in ['baseline', 'patched']:
    measured = [row for row in rows if row['label'] == 'restore' and row['variant'] == variant]
    assert len(measured) == 6
    action_counts = []
    validation_times = []
    for row in measured:
        trial = directory / f'{row["round"]}-{variant}'
        logs = list(trial.glob('restore-*.log'))
        build_logs = []
        for log in logs:
            entries = [json.loads(line)['fields'] for line in log.read_text().splitlines()]
            if any(item.get('message') == 'session started' and item.get('command') == 'build' for item in entries):
                build_logs.append(entries)
            else:
                assert any(item.get('message') == 'session started' and item.get('command') == '__cache-gc' for item in entries)
        assert len(build_logs) == 1
        fields = build_logs[0]
        actions = [item for item in fields if item.get('message') == 'completed cacheable declared graph action']
        assert len(actions) == row['declared_actions']
        assert all(item['cache'] == 'hit' for item in actions)
        assert len(actions) == (3555 if variant == 'baseline' else 1)
        action_counts.append(len(actions))
        validations = [int(item['validate_ms']) for item in fields if item.get('message') == 'read stored deferred graph']
        assert validations == row['graph_validation_ms']
        validation_times.extend(validations)
    reconciliations = [row for row in rows if row['label'] == 'reconcile' and row['variant'] == variant]
    assert len(reconciliations) == 6
    assert all(row['receipt_reused'] and row['declared_actions'] == 0 for row in reconciliations)
    for row in reconciliations:
        assert row['position_before'] is not None
        assert row['position_after'] == (None if variant == 'baseline' else row['position_before'])
    report[variant] = dict(restore_declared_action_counts=action_counts, declared_cache_misses=0,
                           graph_validation_ms=validation_times,
                           graph_validation_median_ms=statistics.median(validation_times),
                           reconciliation_median_seconds=statistics.median(row['seconds'] for row in reconciliations))
print(json.dumps(report, indent=2))
