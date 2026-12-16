from pathlib import Path
import collections
import datetime
import json
import re
import statistics

run = Path('/workspace/amp/repo/benchmarks/head-start/helix/runs/2026-12-15-942e3c4b-forge-overhead')
rows = json.loads((run / 'timings.json').read_text())
phases = []

def stamp(event):
    return datetime.datetime.fromisoformat(event['timestamp'].replace('Z', '+00:00')).timestamp()

for row in rows:
    if row['scenario'] == 'no-op':
        continue
    directory = run / 'raw' / f"{row['round']}-{row['variant']}-{row['scenario']}"
    events = [json.loads(line) for path in directory.glob('*.log') for line in path.read_text().splitlines()]
    events.sort(key=stamp)
    start, end = stamp(events[0]), stamp(events[-1])
    commands = [{'identifier': (e.get('span') or {}).get('identifier', ''),
                 'seconds': float(e['fields']['duration_ms']) / 1000,
                 'end': stamp(e) - start} for e in events if e['fields']['message'] == 'local command finished']
    root = next(c for c in commands if c['identifier'] == 'cargo_helix_term_bin_hx:rustc')
    prepared = next(e['fields'] for e in events if e['fields']['message'] == 'prepared declared action execution' and e['fields']['identifier'] == root['identifier'])
    states = [e for e in events if e['fields']['message'] == 'local execution state ready']
    root_done = next(e for e in events if e['fields']['message'] == 'completed cacheable declared graph action' and e['fields']['identifier'] == root['identifier'])
    phases.append({'round': row['round'], 'variant': row['variant'], 'scenario': row['scenario'],
                   'wall': row['seconds'], 'root_command': root['seconds'],
                   'outside_root_command': row['seconds'] - root['seconds'],
                   'before_root_command': root['end'] - root['seconds'],
                   'after_root_command': end - start - root['end'],
                   'root_state_prepare': float(prepared['state_ms']) / 1000,
                   'root_post_command_until_action_done': stamp(root_done) - start - root['end'],
                   'command_count': len(commands), 'state_count': len(states),
                   'host_steal_fraction': row['host_steal_fraction'], 'commands': commands})
(run / 'phases.json').write_text(json.dumps(phases, indent=2))
summary = []
for variant in ('llvm-managed', 'llvm-stateless', 'forge-stateless', 'forge-managed'):
    for scenario in ('cold', 'leaf-first', 'leaf-second'):
        selected = [r for r in phases if r['variant'] == variant and r['scenario'] == scenario]
        summary.append({'variant': variant, 'scenario': scenario, 'n': len(selected),
                        **{k: {'median': statistics.median(r[k] for r in selected),
                               'min': min(r[k] for r in selected), 'max': max(r[k] for r in selected)}
                           for k in selected[0] if k not in ('variant', 'scenario', 'round', 'commands')}})
(run / 'phase-summary.json').write_text(json.dumps(summary, indent=2))

diagnostics = []
for folder in (run / 'compiler-diagnostics', run / 'compiler-diagnostics-retry'):
    for row in json.loads((folder / 'observations.json').read_text()):
        path = folder / f"{row['backend']}-{row['crate']}-{row['step']}.stderr"
        times = {name: float(seconds) for seconds, name in re.findall(r'time:\s+([\d.]+);[^\n]*\t([^\n]+)', path.read_text())}
        diagnostics.append({k: v for k, v in row.items() if k != 'argv'} | {'log': str(path.relative_to(run)), 'phases': times})
(run / 'compiler-phase-summary.json').write_text(json.dumps(diagnostics, indent=2))
for r in summary:
    print(r['variant'], r['scenario'], {k: round(r[k]['median'], 3) for k in ('wall', 'root_command', 'outside_root_command', 'root_state_prepare', 'root_post_command_until_action_done', 'command_count')})
for r in diagnostics:
    print('diagnostic', r['backend'], r['crate'], r['step'], r['exit'], {k:v for k,v in r['phases'].items() if k in ('total','codegen_crate','LLVM_passes','run_linker','type_check_crate','MIR_borrow_checking')})
