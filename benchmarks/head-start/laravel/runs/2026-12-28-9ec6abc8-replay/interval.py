"""Time graph build entry through the first changed-input check, in ms."""
from datetime import datetime
import json
from math import ceil
from pathlib import Path
from statistics import median
import sys


def interval(path):
    with path.with_suffix('.log').open() as log:
        times = {}
        for line in log:
            event = json.loads(line)
            times.setdefault(event['fields']['message'], datetime.fromisoformat(event['timestamp']))
        assert 'reused the settled graph' in times
        elapsed = times['discovered input changed'] - times['building graph target through Starlark analysis']
        return elapsed.total_seconds() * 1000


def report(label, values):
    print(label, 'median, min, max, positive:',
          round(median(values), 2), round(min(values), 2), round(max(values), 2),
          sum(v > 0 for v in values), '/', len(values))


def difference(a, b):
    return [x - y for x, y in zip(a, b, strict=True)]


wall, graph = {}, {}
for tool in ('before', 'after', 'cargo'):
    paths = [Path(folder) / f'{tool}-{"lea" if Path(folder).name == "pair" else Path(folder).name}{edit}'
             for folder in sys.argv[1:] for edit in 'ghijklmnopqr']
    wall[tool] = [int(path.with_suffix('.ms').read_text()) for path in paths]
    report(tool, wall[tool])
    if len(paths) >= 20:
        print('exploratory build p95 (s)', sorted(wall[tool])[ceil(.95 * len(paths)) - 1] / 1000)
    if tool != 'cargo':
        graph[tool] = [interval(path) for path in paths]
        report(tool + ' graph', graph[tool])
report('wall saved', difference(wall['before'], wall['after']))
report('graph saved', difference(graph['before'], graph['after']))
report('Cargo advantage', difference(wall['after'], wall['cargo']))
for tool in ('before', 'cargo'):
    print(tool, '/ after median ratio', round(median(a / b for a, b in zip(wall[tool], wall['after'])), 3))
