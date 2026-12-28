"""Summarize the twelve primed edits, excluding seed, prime and strace."""
from datetime import datetime
import json
from pathlib import Path
from statistics import median
import sys

root = Path(sys.argv[1])
samples = {}
for tool in ('before', 'after', 'cargo'):
    wall, outside, post = [], [], []
    for suffix in 'ghijklmnopqr':
        path = root / f'{tool}-lea{suffix}'
        assert path.with_suffix('.version').read_text().strip() == f'0.7.0-lea{suffix}'
        wall.append(int(path.with_suffix('.ms').read_text()))
        if tool == 'cargo':
            continue
        events = [json.loads(line) for line in path.with_suffix('.log').open()]
        actions = [e['fields'] for e in events if e['fields']['message'] == 'completed cacheable declared graph action']
        assert [(a['identifier'], a['cache']) for a in actions] == [('cargo_laravel_rust:rustc', 'miss')]
        assert not any(e['fields']['message'] == 'resetting local execution state' for e in events)
        [command] = [e for e in events if e['fields']['message'] == 'local command finished']
        [end] = [e for e in events if e['fields']['message'] == 'session finished']
        outside.append(wall[-1] - int(command['fields']['duration_ms']))
        post.append(round((datetime.fromisoformat(end['timestamp']) - datetime.fromisoformat(command['timestamp'])).total_seconds() * 1000, 1))
    samples[tool] = wall
    for name, values in [('wall', wall), ('outside', outside), ('post', post)]:
        if values:
            print(tool, name, median(values), min(values), max(values), values)
for a,b in [('before', 'after'), ('after', 'cargo')]:
    diff = [x-y for x,y in zip(samples[a], samples[b])]
    print(a, 'minus', b, median(diff), min(diff), max(diff), diff)
