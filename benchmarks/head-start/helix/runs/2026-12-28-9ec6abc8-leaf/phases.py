"""Wall seconds covered by cold-build intervals, counting concurrent work once."""
import csv
import json
import sys
from collections import Counter
from datetime import datetime
from pathlib import Path

writer = csv.writer(sys.stdout)
writer.writerow(['case', 'total', 'metadata', 'archives', 'fetch_union', 'rustc_union', 'overlap', 'other'])
for path in sorted(Path(sys.argv[1]).glob('cold-[0-9]*.log')):
    total = int(path.with_suffix('.ms').read_text()) / 1000
    events = []
    starts = {}
    for line in path.open():
        row = json.loads(line)
        fields = row['fields']
        message = fields['message']
        t = datetime.fromisoformat(row['timestamp'].replace('Z', '+00:00')).timestamp()
        if message == 'finished declared action phases':
            kind = fields['identifier'].split(':')[0]
            if kind not in ('fetch_response', 'download'):
                continue
            start = t - fields['execute_ms'] / 1000
        elif message in ('spawning local command', 'local command finished'):
            key = row['span']['identifier']
            if not key.endswith('rustc'):
                continue
            if message == 'spawning local command':
                starts[key] = t
                continue
            start = starts.pop(key)
            kind = 'rustc'
        else:
            continue
        events.extend([(start, kind, 1), (t, kind, -1)])
    assert not starts
    assert Counter(k for _, k, d in events if d == 1) == dict(fetch_response=297, download=218, rustc=296)
    active = Counter()
    elapsed = Counter()
    prev = min(events)[0]
    for t, kind, delta in sorted(events):
        dt = t - prev
        for name in active:
            if active[name]:
                elapsed[name] += dt
        if active['fetch_response'] or active['download']:
            elapsed['fetch'] += dt
            if active['rustc']:
                elapsed['overlap'] += dt
        active[kind] += delta
        prev = t
    other = total - elapsed['fetch'] - elapsed['rustc'] + elapsed['overlap']
    assert other >= 0
    writer.writerow([path.stem, total, *[round(elapsed[k], 3) for k in ('fetch_response', 'download', 'fetch', 'rustc', 'overlap')], round(other, 3)])
