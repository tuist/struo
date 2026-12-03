#!/usr/bin/env python3
"""Independently check outputs and elapsed phases in the retained experiment."""
import collections
import datetime
import gzip
import json
from pathlib import Path
import statistics
import tarfile

OUT = Path(__file__).resolve().parent
archive = tarfile.open(OUT / 'raw.tar.gz') if (OUT / 'raw.tar.gz').exists() else None


def read(path):
    if path.exists():
        return path.read_bytes()
    return archive.extractfile(str(path.relative_to(OUT))).read()


original = [json.loads(line) for line in (OUT / 'samples.jsonl').read_text().splitlines()]
retry = [json.loads(line) for line in (OUT / 'after-retry/samples.jsonl').read_text().splitlines()]
assert len(original) == 298 and len(retry) == 74
for sample in original:
    sample['evidence'] = ''
    sample['accepted'] = (sample['variant'] == 'recovered'
        or sample['scenario'].startswith('before-')
        or (sample['scenario'] in ['unchanged', 'leaf', 'core'] and sample['round'] <= 10)
        or (sample['scenario'].startswith('semantic-') and sample['round'] <= 3))
for sample in retry:
    sample.update(evidence='after-retry', accepted=True)
samples = original + retry
assert all(row['status'] == 0 for row in samples)
assert sum(row['accepted'] for row in samples) == 298
pairs = collections.defaultdict(dict)
phases = []
noop_hits = collections.Counter()


def stamp(row):
    return datetime.datetime.fromisoformat(row['timestamp'].replace('Z', '+00:00')).timestamp()


for sample in samples:
    variant, scenario, round_, tool = (sample[k] for k in ['variant', 'scenario', 'round', 'tool'])
    stem = OUT / sample['evidence'] / 'raw' / f'{variant}-{scenario}-{round_}-{tool}'
    outputs = tuple(read(stem.with_suffix('.' + flag)) for flag in ['version', 'help'])
    if scenario == 'semantic-change':
        block = 'candidate' if variant == 'recovered' else 'before' if round_ <= 3 else 'after'
        if sample['evidence']:
            block = 'after-retry'
        assert outputs[0].startswith(f'helix-recovery-{block}-{round_} '.encode())
    else:
        assert outputs[0].startswith(b'helix ')
    pairs[sample['evidence'], variant, scenario, round_][tool] = outputs
    if tool != 'struo' or not sample['accepted']:
        continue
    rows = [json.loads(line) for line in gzip.decompress(read(stem.with_suffix('.log.gz'))).splitlines()]
    messages = collections.Counter(row['fields'].get('message') for row in rows)
    assert messages['filesystem change tracker snapshot failed; falling back to full validation'] == 0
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
assert len(pairs) == 186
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
result = dict(successful_builds_all_attempts=len(samples), matching_version_help_pairs_all_attempts=len(pairs),
              accepted_builds=298, excluded_original_after_builds=74,
              exclusion_reason='Tracker barrier timeouts after the original harness replaced the watched .struo directory; original measurements retained, final baseline block repeated after restarting the workspace tracker without replacing directories.',
              noop_receipt_hits=dict(noop_hits), settled_edit_logs=len(phases),
              semantic_changes_per_variant=5, semantic_reverts_per_variant=5,
              phase_summary=summary, phases=phases)
(OUT / 'check.json').write_text(json.dumps(result, indent=2) + '\n')
accepted_summary = {}
accepted = [row for row in samples if row['accepted']]
for variant, scenario, tool in sorted({(r['variant'], r['scenario'], r['tool']) for r in accepted}):
    values = [r['seconds'] for r in accepted
              if (r['variant'], r['scenario'], r['tool']) == (variant, scenario, tool)]
    cell = dict(n=len(values), median=statistics.median(values), minimum=min(values), maximum=max(values))
    if len(values) >= 20:
        cell['exploratory_nearest_rank_p95'] = sorted(values)[int(len(values) * .95 + .999999) - 1]
    accepted_summary.setdefault(variant, {}).setdefault(scenario, {})[tool] = cell
(OUT / 'accepted-summary.json').write_text(json.dumps(accepted_summary, indent=2) + '\n')
print('Verified all 372 builds and 186 output pairs; accepted 298 builds, 40 receipt hits, 80 settled edited graphs, 10 semantic changes and reverts; retained 74 invalidated control builds')
for key, row in summary.items():
    print(key, row['median'], row['median_buckets'])
