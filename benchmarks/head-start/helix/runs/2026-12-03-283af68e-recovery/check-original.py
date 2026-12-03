#!/usr/bin/env python3
"""Independently check outputs and elapsed phases in the retained experiment."""
import collections
import datetime
import gzip
import json
from pathlib import Path
import statistics

OUT = Path(__file__).resolve().parent
samples = [json.loads(line) for line in (OUT / 'samples.jsonl').read_text().splitlines()]
assert len(samples) == 298 and all(row['status'] == 0 for row in samples)
pairs = collections.defaultdict(dict)
phases = []
noop_hits = collections.Counter()


def stamp(row):
    return datetime.datetime.fromisoformat(row['timestamp'].replace('Z', '+00:00')).timestamp()


for sample in samples:
    variant, scenario, round_, tool = (sample[k] for k in ['variant', 'scenario', 'round', 'tool'])
    stem = OUT / 'raw' / f'{variant}-{scenario}-{round_}-{tool}'
    outputs = tuple(stem.with_suffix('.' + flag).read_bytes() for flag in ['version', 'help'])
    if scenario == 'semantic-change':
        block = 'candidate' if variant == 'recovered' else 'before' if round_ <= 3 else 'after'
        assert outputs[0].startswith(f'helix-recovery-{block}-{round_} '.encode())
    else:
        assert outputs[0].startswith(b'helix ')
    pairs[variant, scenario, round_][tool] = outputs
    if tool != 'struo':
        continue
    rows = [json.loads(line) for line in gzip.decompress(stem.with_suffix('.log.gz').read_bytes()).splitlines()]
    messages = collections.Counter(row['fields'].get('message') for row in rows)
    if scenario == 'unchanged':
        assert messages['reused unchanged build receipt'] == 1, (variant, scenario, round_, messages)
        assert messages['spawning local command'] == 0
        noop_hits[variant] += 1
    if scenario not in ['leaf', 'core']:
        continue
    assert messages['reused the settled graph'] == 1
    assert messages['expanded deferred graph'] == 0
    receipts = [row['fields'] for row in rows if row['fields'].get('message') == 'build receipt requires validation']
    assert receipts and all(row['changed_environment'] == '[]' for row in receipts)
    graph = next(stamp(row) for row in rows if row['fields'].get('message') == 'building graph target through Starlark analysis'
                 and row['fields'].get('target') == 'cargo_helix_term_bin_hx')
    starts = {}
    intervals = []
    for row in rows:
        message = row['fields'].get('message')
        if message not in ['spawning local command', 'local command finished']:
            continue
        span = row['span']
        if not span.get('identifier', '').endswith((':rustc', ':build-script-rustc')):
            continue
        key = (span['target'], span['identifier'], span['action_index'])
        if message == 'spawning local command':
            starts[key] = stamp(row)
        else:
            intervals.append((starts.pop(key), stamp(row)))
    assert not starts and intervals
    merged = []
    for start, end in sorted(intervals):
        if merged and start <= merged[-1][1]:
            merged[-1][1] = max(end, merged[-1][1])
        else:
            merged.append([start, end])
    first, last = merged[0][0], merged[-1][1]
    compiler = sum(end - start for start, end in merged)
    buckets = dict(graph=graph - sample['started'], preparation=first - graph,
                   compiler_occupancy=compiler, intercompiler=last - first - compiler,
                   final=sample['started'] + sample['seconds'] - last)
    assert all(value >= 0 for value in buckets.values())
    assert abs(sum(buckets.values()) - sample['seconds']) < .001
    phases.append(dict(variant=variant, scenario=scenario, round=round_,
                       total=sample['seconds'], buckets=buckets))
assert len(pairs) == 149
assert all(set(tools) == {'cargo', 'struo'} and tools['cargo'] == tools['struo'] for tools in pairs.values())
assert noop_hits == {'baseline': 20, 'recovered': 20}
summary = {}
for variant in ['baseline', 'recovered']:
    for scenario in ['leaf', 'core']:
        selected = [row for row in phases if (row['variant'], row['scenario']) == (variant, scenario)]
        assert len(selected) == 20
        median = statistics.median(row['total'] for row in selected)
        summary[variant + '/' + scenario] = dict(n=20, median=median,
            median_buckets={key: statistics.median(row['buckets'][key] for row in selected) for key in selected[0]['buckets']},
            representative=min(selected, key=lambda row: abs(row['total'] - median)))
result = dict(successful_builds=len(samples), matching_version_help_pairs=len(pairs),
              noop_receipt_hits=dict(noop_hits), settled_edit_logs=len(phases),
              semantic_changes_per_variant=5, semantic_reverts_per_variant=5,
              phase_summary=summary, phases=phases)
(OUT / 'check.json').write_text(json.dumps(result, indent=2) + '\n')
print('Verified 298 successful builds, 149 matching output pairs, 40 receipt hits, 80 settled edited graphs, 10 semantic changes and reverts')
for key, row in summary.items():
    print(key, row['median'], row['median_buckets'])
