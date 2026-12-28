import json
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path
from statistics import median

samples = defaultdict(list)
for path in sorted(Path(sys.argv[1]).glob('*.ms')):
    case = path.stem
    if not re.fullmatch(r'(rtt\d+|cold|warm|cargo)-\d+|unchanged', case):
        continue
    version = path.with_suffix('.version').read_text().splitlines()
    assert set(version) == {'0.7.0' if case == 'unchanged' else '0.7.0-leaf'}
    row = {'case': case, 'ms': int(path.read_text())}
    samples[case.split('-')[0]].append(row)
    if case.startswith('cargo'):
        continue
    fields = [json.loads(line)['fields'] for line in path.with_suffix('.log').open()]
    actions = [f for f in fields if f['message'] == 'completed cacheable declared graph action']
    row['cache'] = Counter(f['cache'] for f in actions)
    row['tiers'] = Counter(f['tier'] for f in fields if f['message'] == 'action cache hit')
    if case.startswith('cold'):
        assert row['cache'] == {'miss': 1196} and not row['tiers']
        continue
    row['misses'] = [f['identifier'] for f in actions if f['cache'] == 'miss']
    if case.startswith('warm'):
        continue
    assert any(f['message'] == 'reused the settled graph from the remote cache' for f in fields)
    assert row['tiers']['remote-bundle'] > 0 and len(actions) == 1196
    assert row['misses'] == ([] if case == 'unchanged' else ['cargo_laravel_rust:rustc'])
    traffic = [json.loads(line) for line in path.with_suffix('.http').open()]
    row.update(requests=len(traffic), connections=len(set(r['conn'] for r in traffic)),
               down=sum(r['down'] for r in traffic), up=sum(r['up'] for r in traffic),
               flush_ms=sum(int(f['duration_ms']) for f in fields if f['message'] == 'flushed queued cache publications'))

cold = {r['case'].split('-')[1]: r['ms'] for r in samples.get('cold', [])}
summary = {}
for key, rows in samples.items():
    times = [r['ms'] for r in rows]
    cell = dict(n=len(rows), median=median(times), low=min(times), high=max(times), samples=rows)
    if key.startswith('rtt') and cold:
        pairs = [(cold[r['case'].split('-')[1]], r['ms']) for r in rows]
        cell['median_saved_ms'] = median(a-b for a, b in pairs)
        cell['median_speedup'] = median(a/b for a, b in pairs)
        cell['wins'] = sum(a > b for a, b in pairs)
    summary[key] = cell
print(json.dumps(summary, indent=2))
