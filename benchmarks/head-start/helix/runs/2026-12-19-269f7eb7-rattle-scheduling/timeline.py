"""Print a Struo session log as an action timeline relative to session start."""
import json, sys
from datetime import datetime

events = [json.loads(line) for line in open(sys.argv[1])]
t = lambda e: datetime.fromisoformat(e['timestamp'].replace('Z', '+00:00')).timestamp()
t0 = t(events[0])
for e in events:
    f = e['fields']; m = f.get('message')
    span = (e.get('span') or {}).get('identifier') or ''
    keep = {
        'spawning local command': span,
        'published early action output': f.get('target'),
        'local command finished': f"{span} {f.get('duration_ms')}ms",
        'completed cacheable declared graph action': f"{f.get('target')} {f.get('cache')}",
        'prepared declared action execution': f"{f.get('target')} inputs={f.get('inputs_ms')} state={f.get('state_ms')}",
        'capturing local output with budgeted compression': f.get('output_bytes'),
        'revalidated workspace action inputs': f"{f.get('target')} gen={f.get('generated_ms')} fp={f.get('fingerprint_ms')}",
        'local execution state ready': f.get('retained_bytes'),
        'building graph target through Starlark analysis': '',
        'session finished': '',
    }
    if m in keep and not (m.startswith('completed') and f.get('cache') == 'hit'):
        print(f'{t(e) - t0:7.3f} {m}: {keep[m]}')
