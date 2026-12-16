import json
from pathlib import Path
import statistics
import sys

directory = Path(sys.argv[1])
meta = json.loads((directory / 'meta.json').read_text())
samples = [json.loads(line) for line in (directory / 'samples.jsonl').read_text().splitlines()]
validations = [json.loads(line) for line in (directory / 'validations.jsonl').read_text().splitlines()]
assert len(samples) == len(validations) == 26
assert all(row['exit'] == 0 for row in samples)
assert all(row['artifact_sha256'] == meta['initial_artifact_sha256'] for row in validations)
assert all(row['source_sha256'] == meta['source_sha256'] for row in validations)
assert all(row['version'] == 'codex-cli 0.0.0' for row in validations)
measured = [row for row in samples if row['output_removed']]
assert len(measured) == 12
graph_checks = []
for row in measured:
    logs = list(directory.glob(f"{row['label']}-{row['variant']}-*.log"))
    assert len(logs) == 1
    events = [json.loads(line)['fields'] for line in logs[0].read_text().splitlines()]
    actions = [event for event in events if event.get('message') == 'completed cacheable declared graph action']
    assert len(actions) == 1
    assert actions[0]['target'] == 'cargo_codex_cli_bin_codex'
    assert actions[0]['cache'] == 'hit'
    assert not any(event.get('message') == 'source history is unavailable; deriving the graph again' for event in events)
    reads = [event for event in events if event.get('message') == 'read stored deferred graph']
    assert len(reads) == 1 and reads[0]['ok']
    graph_checks.append(dict(variant=row['variant'], round=row['label'], declared_actions=1, graph_validation_ms=int(reads[0]['validate_ms'])))
statistics_by_variant = {}
for name in ('baseline', 'patched'):
    rows = [row for row in measured if row['variant'] == name]
    assert len(rows) == 6
    statistics_by_variant[name] = {
        key: dict(median=statistics.median(row[key] for row in rows), minimum=min(row[key] for row in rows), maximum=max(row[key] for row in rows))
        for key in ('elapsed_seconds', 'input_blocks', 'output_blocks', 'max_rss_kib')
    }
before = statistics_by_variant['baseline']
after = statistics_by_variant['patched']
report = dict(
    invocations=26,
    validated_invocations=26,
    measured_invocations=12,
    statistics=statistics_by_variant,
    elapsed_reduction_percent=100 * (1 - after['elapsed_seconds']['median'] / before['elapsed_seconds']['median']),
    filesystem_output_reduction_percent=100 * (1 - after['output_blocks']['median'] / before['output_blocks']['median']),
    graph_checks=graph_checks,
)
print(json.dumps(report, indent=2))
