import json
from pathlib import Path
import statistics

directory = Path(__file__).resolve().parent


def rows(name):
    return [json.loads(line) for line in (directory / name).read_text().splitlines()]


def compare(samples, round_key):
    result = {}
    for variant in ['baseline', 'patched']:
        values = [row['elapsed_seconds'] for row in samples if row['variant'] == variant]
        assert len(values) == 6
        result[variant] = dict(n=len(values), median_seconds=statistics.median(values),
                               min_seconds=min(values), max_seconds=max(values))
    ratios = []
    for round in range(1, 7):
        pair = {row['variant']: row['elapsed_seconds'] for row in samples if str(row[round_key]) == str(round)}
        ratios.append(pair['patched'] / pair['baseline'])
    result['patched_to_baseline_ratio_of_medians'] = result['patched']['median_seconds'] / result['baseline']['median_seconds']
    result['median_paired_ratio'] = statistics.median(ratios)
    result['patched_wins'] = sum(value < 1 for value in ratios)
    return result


result = dict(
    graph_validation=compare([row for row in rows('samples.jsonl') if row['label'].isdigit()], 'label'),
    semantic_edits=compare(rows('edit-samples.jsonl'), 'round'),
    isolated_codec={},
)
codec = rows('codec-samples.jsonl')
for level in [-1, -3, -5, -10]:
    selected = [row for row in codec if row['level'] == level]
    assert len(selected) == 4
    result['isolated_codec'][str(level)] = dict(
        n=4,
        median_seconds=statistics.median(row['elapsed_seconds'] for row in selected),
        compressed_bytes=selected[0]['compressed_bytes'],
        first_round_bytes_verified=selected[0]['roundtrip_matches'],
    )
print(json.dumps(result, indent=2))
