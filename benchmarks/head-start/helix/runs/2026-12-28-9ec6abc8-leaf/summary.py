import collections, json, re, statistics, sys
from pathlib import Path

samples = collections.defaultdict(list)
for path in sorted(Path(sys.argv[1]).glob('*.ms')):
    case = path.stem
    if not re.fullmatch(r'(rtt\d+|cold|warm|cargo)-\d+|unchanged', case):
        continue
    row = {'case': case, 'ms': int(path.read_text()), 'version': path.with_suffix('.version').read_text().strip()}
    assert row['version'].startswith('helix ' if case == 'unchanged' else 'helix-leaf ')
    if not case.startswith('cargo'):
        fields = [json.loads(line)['fields'] for line in path.with_suffix('.log').open()]
        actions = [f for f in fields if f['message'] == 'completed cacheable declared graph action']
        row['cache'] = collections.Counter(f['cache'] for f in actions)
        row['tiers'] = collections.Counter(f['tier'] for f in fields if f['message'] == 'action cache hit')
        if case.startswith('cold'):
            assert row['cache'] == {'miss': 859} and not row['tiers']
        else:
            row['misses'] = [f['identifier'] for f in actions if f['cache'] == 'miss']
        if case.startswith('rtt') or case == 'unchanged':
            assert any(f['message'] == 'reused the settled graph from the remote cache' for f in fields)
            assert row['tiers']['remote-bundle'] > 0
            traffic = [json.loads(line) for line in path.with_suffix('.http').open()]
            row.update(requests=len(traffic), connections=len(set(r['conn'] for r in traffic)),
                       down=sum(r['down'] for r in traffic), up=sum(r['up'] for r in traffic),
                       flush_ms=sum(int(f['duration_ms']) for f in fields if f['message'] == 'flushed queued cache publications'))
    samples[case.split('-')[0]].append(row)
summary = {}
for key, rows in samples.items():
    times = [r['ms'] for r in rows]
    summary[key] = dict(n=len(rows), median=statistics.median(times), low=min(times), high=max(times), samples=rows)
    if key.startswith('rtt') and 'cold' in samples:
        cold = {r['case'].split('-')[1]: r['ms'] for r in samples['cold']}
        summary[key]['paired_speedups'] = [cold[r['case'].split('-')[1]] / r['ms'] for r in rows if r['case'].split('-')[1] in cold]
print(json.dumps(summary, indent=2))
