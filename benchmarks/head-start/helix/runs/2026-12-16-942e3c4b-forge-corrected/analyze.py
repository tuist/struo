from pathlib import Path
import collections
import datetime
import json
import statistics


run = Path(__file__).resolve().parent
rows = json.loads((run / 'timings.json').read_text())
assert len(rows) == 72 and all(row['exit'] == 0 and row.get('validated_version') for row in rows)
phases = []
for row in rows:
    folder = run / 'raw' / f"{row['round']}-{row['variant']}-{row['scenario']}"
    events = [json.loads(line) for log in folder.glob('*.log') for line in log.read_text().splitlines()]
    events.sort(key=lambda event: event['timestamp'])
    counters = collections.Counter(event['fields']['message'] for event in events)
    root = [event for event in events if event['fields']['message'] == 'local command finished'
            and (event.get('span') or {}).get('identifier') == 'cargo_helix_term_bin_hx:rustc']
    compiler = float(root[0]['fields']['duration_ms']) / 1000 if root else None
    validation = json.loads((folder / 'validation.json').read_text())
    assert validation['actual'] == validation['expected'] and validation['help'] == 'passed'
    phases.append({
        'round': row['round'], 'variant': row['variant'], 'scenario': row['scenario'],
        'wall': row['seconds'], 'root_command': compiler,
        'outside_root_command': row['seconds'] - compiler if compiler is not None else None,
        'command_count': counters['local command finished'],
        'cached_expansions': counters['reused remembered deferred graph'],
        'graph_input_invalidations': counters['workspace manifests moved; deriving the graph again'],
        'messages': dict(counters),
        'host_steal_fraction': row['host_steal_fraction'],
    })
(run / 'phases.json').write_text(json.dumps(phases, indent=2) + '\n')
summary = []
for variant in sorted({row['variant'] for row in rows}):
    for scenario in ('cold', 'no-op', 'leaf-first', 'leaf-second', 'core', 'revert'):
        selected = [row for row in phases if row['variant'] == variant and row['scenario'] == scenario]
        fields = ('wall', 'root_command', 'outside_root_command', 'command_count', 'cached_expansions',
                  'graph_input_invalidations', 'host_steal_fraction')
        result = {'variant': variant, 'scenario': scenario, 'n': len(selected)}
        for field in fields:
            values = [row[field] for row in selected if row[field] is not None]
            result[field] = {'n': len(values), 'median': statistics.median(values), 'min': min(values), 'max': max(values)} if values else None
        summary.append(result)
(run / 'phase-summary.json').write_text(json.dumps(summary, indent=2) + '\n')
comparisons = []
for numerator, denominator in [('forge-narrow', 'llvm-narrow'), ('llvm-narrow', 'llvm-broad'), ('forge-narrow', 'forge-broad')]:
    for scenario in ('cold', 'no-op', 'leaf-first', 'leaf-second', 'core', 'revert'):
        a = {row['round']: row['seconds'] for row in rows if row['variant'] == numerator and row['scenario'] == scenario}
        b = {row['round']: row['seconds'] for row in rows if row['variant'] == denominator and row['scenario'] == scenario}
        paired = [a[i] / b[i] for i in sorted(a)]
        comparisons.append({'numerator': numerator, 'denominator': denominator, 'scenario': scenario,
                            'n': len(paired), 'paired_ratios': paired, 'median_paired_ratio': statistics.median(paired),
                            'ratio_of_medians': statistics.median(a.values()) / statistics.median(b.values())})
(run / 'paired-ratios.json').write_text(json.dumps(comparisons, indent=2) + '\n')
for row in summary:
    print(row['variant'], row['scenario'], 'wall', round(row['wall']['median'], 3),
          'compiler', round(row['root_command']['median'], 3) if row['root_command'] else None,
          'commands', row['command_count']['median'], 'expansions', row['cached_expansions']['median'])
