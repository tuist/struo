import json
from pathlib import Path
from statistics import median
import sys

def sample(folder, name):
    path = folder / name
    wall, user, system = map(float, path.with_suffix('.time').read_text().split())
    a, b = [list(map(int, line.split()[1:9])) for line in path.with_suffix('.cpu').read_text().splitlines()]
    steal = 100 * (b[7] - a[7]) / (sum(b) - sum(a))
    events = [json.loads(line)['fields'] for line in path.with_suffix('.log').open()]
    actions = [e for e in events if e.get('message') == 'completed cacheable declared graph action']
    misses = [a['identifier'] for a in actions if a['cache'] == 'miss']
    assert misses == ['cargo_laravel_rust:rustc'], (name, misses)
    assert '0.7.0-fresh-' + name in path.with_suffix('.version').read_text().splitlines()
    [command] = [float(e['duration_ms']) / 1000 for e in events if e.get('message') == 'local command finished']
    snapshot = sum(e.get('message') == 'reused root dependency snapshot' for e in events)
    return wall, user + system, command, wall - command, steal, len(actions)-1, snapshot

names = ['current', 'next', 'last'] + ['edit' + letter for letter in 'abcdefghi']
all_rows = []
for folder in map(Path, sys.argv[1:]):
    print(folder.name, 'wall, CPU, command, outside command (s), steal %, hits, snapshots')
    rows = [sample(folder, name) for name in names]
    all_rows.extend(rows)
    for label, values in zip(names, rows):
        print(label, *(round(x, 4) for x in values))
    for func in (median, min, max, sum):
        print(func.__name__, *(round(func(col), 4) for col in zip(*rows)))
    print('return wall, user, system:', (folder/'return.time').read_text().strip())
    print('return matches warm library and metadata:', (folder/'warm.hash').read_bytes() == (folder/'return.hash').read_bytes())
    print('return plus edits (s):', round(float((folder/'return.time').read_text().split()[0]) + sum(row[0] for row in rows), 3))
for func in (median, min, max, sum):
    print('combined', func.__name__, *(round(func(col), 4) for col in zip(*all_rows)))
