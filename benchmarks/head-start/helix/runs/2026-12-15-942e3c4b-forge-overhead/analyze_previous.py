from pathlib import Path
import collections
import datetime
import json
import statistics
import tarfile

source = Path('/workspace/amp/repo/benchmarks/head-start/helix/runs/2026-12-15-942e3c4b-forge-incremental')
rows = json.loads((source / 'timings.json').read_text())
result = []

def stamp(event):
    return datetime.datetime.fromisoformat(event['timestamp'].replace('Z', '+00:00')).timestamp()

with tarfile.open(source / 'raw.tar.gz') as archive:
    for row in rows:
        if row['scenario'] not in ('cold', 'leaf-first', 'leaf-second'):
            continue
        prefix = f"raw/{row['round']}-{row['variant']}-{row['scenario']}/"
        events = []
        for member in archive.getmembers():
            if member.name.startswith(prefix) and member.name.endswith('.log'):
                events.extend(json.loads(line) for line in archive.extractfile(member))
        events.sort(key=stamp)
        start, end = stamp(events[0]), stamp(events[-1])
        compiler = []
        phases = []
        prep = []
        for event in events:
            fields = event['fields']
            ident = (event.get('span') or {}).get('identifier', '')
            if fields['message'] == 'local command finished':
                compiler.append({'identifier': ident, 'seconds': float(fields['duration_ms']) / 1000,
                                 'end': stamp(event) - start})
            elif fields['message'] == 'finished declared action phases':
                phases.append(fields)
            elif fields['message'] == 'prepared declared action execution':
                prep.append(dict(fields, at=stamp(event) - start))
        root = next(x for x in compiler if x['identifier'] == 'cargo_helix_term_bin_hx:rustc')
        root_prep = next(x for x in prep if x['identifier'] == root['identifier'])
        root_phase = next(x for x in phases if x['identifier'] == root['identifier'])
        counters = collections.Counter(e['fields']['message'] for e in events)
        result.append({'round': row['round'], 'variant': row['variant'], 'scenario': row['scenario'],
                       'wall': row['seconds'], 'compiler_process': root['seconds'],
                       'before_root_process': root['end'] - root['seconds'],
                       'after_root_process': end - start - root['end'],
                       'root_state_prepare': float(root_prep['state_ms']) / 1000,
                       'root_action_execute': root_phase['execute_ms'] / 1000,
                       'sum_command_seconds_not_wall': sum(x['seconds'] for x in compiler),
                       'command_count': len(compiler),
                       'sum_state_prepare_not_wall': sum(float(x['state_ms']) / 1000 for x in prep),
                       'counters': dict(counters), 'commands': compiler})
Path('/tmp/forge-overhead/previous-phases.json').write_text(json.dumps(result, indent=2))
for scenario in ('cold', 'leaf-first', 'leaf-second'):
    for variant in ('llvm-managed', 'llvm-stateless', 'forge-stateless', 'forge-managed'):
        selected = [r for r in result if r['variant'] == variant and r['scenario'] == scenario]
        print(scenario, variant, {k: round(statistics.median(r[k] for r in selected), 3)
                                 for k in ('wall', 'before_root_process', 'compiler_process',
                                           'after_root_process', 'root_state_prepare',
                                           'sum_state_prepare_not_wall', 'sum_command_seconds_not_wall',
                                           'command_count')})
