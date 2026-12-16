import collections
import json
from pathlib import Path
import re
import statistics


run = Path(__file__).resolve().parent
rows = json.loads((run / 'timings.json').read_text())
assert len(rows) == 144 and all(row.get('validated') and row['exit'] == 0 for row in rows)
assert len({(r['round'], r['profile'], r['route'], r['scenario']) for r in rows}) == 144
smoke = json.loads((run / 'smoke-timings.json').read_text())
assert len(smoke) == 48 and all(row.get('validated') and row['exit'] == 0 for row in smoke)
phases = []
for row in rows:
    folder = run / 'raw' / f"{row['round']}-{row['profile']}-{row['route']}-{row['scenario']}"
    validation = json.loads((folder / 'validation.json').read_text())
    assert validation['expected'] == validation['actual'] and validation['help'] == 'passed'
    events = [json.loads(line) for path in folder.glob('*.log') for line in path.read_text().splitlines()]
    counts = collections.Counter(event['fields']['message'] for event in events)
    root = [event for event in events if event['fields']['message'] == 'local command finished'
            and (event.get('span') or {}).get('identifier') == 'cargo_helix_term_bin_hx:rustc']
    root_seconds = float(root[0]['fields']['duration_ms']) / 1000 if root else None
    stderr = (folder / 'stderr').read_text()
    store = re.search(r'forge: (\d+) units? from the store(?: \([^\n]*?\))?, (\d+) compiled', stderr)
    if row['route'] == 'forge' and row['scenario'] == 'cold':
        assert store and int(store[1]) == 0, folder
    phases.append(dict(round=row['round'], profile=row['profile'], route=row['route'], scenario=row['scenario'],
                       wall=row['seconds'], user=row['child_user_seconds'], system=row['child_system_seconds'],
                       host_steal_fraction=row['host_steal_fraction'], root_command=root_seconds,
                       outside_root=row['seconds'] - root_seconds if root_seconds is not None else None,
                       command_count=counts['local command finished'] if row['route'].startswith('struo') else None,
                       cached_expansions=counts['reused remembered deferred graph'] if row['route'].startswith('struo') else None,
                       store_hits=int(store[1]) if store else None, forge_compiled=int(store[2]) if store else None,
                       warnings=[line for line in stderr.splitlines() if 'forge: warning:' in line], messages=dict(counts)))
(run / 'phases.json').write_text(json.dumps(phases, indent=2) + '\n')
summary = []
ratios = []
for profile in ('dev', 'release'):
    for scenario in ('cold', 'no-op', 'app-edit', 'app-second', 'library-edit', 'revert'):
        for route in ('cargo', 'forge', 'struo-llvm', 'struo-forge'):
            selected = [r for r in phases if r['profile'] == profile and r['scenario'] == scenario and r['route'] == route]
            assert len(selected) == 3
            result = dict(profile=profile, scenario=scenario, route=route, n=3)
            for field in ('wall', 'user', 'system', 'host_steal_fraction', 'root_command', 'outside_root',
                          'command_count', 'cached_expansions', 'store_hits', 'forge_compiled'):
                values = [r[field] for r in selected if r[field] is not None]
                result[field] = dict(n=len(values), median=statistics.median(values), min=min(values), max=max(values)) if values else None
            summary.append(result)
        for numerator, denominator in (('forge', 'cargo'), ('struo-forge', 'forge'), ('struo-forge', 'struo-llvm'), ('struo-llvm', 'cargo')):
            a = {r['round']: r['seconds'] for r in rows if r['profile'] == profile and r['scenario'] == scenario and r['route'] == numerator}
            b = {r['round']: r['seconds'] for r in rows if r['profile'] == profile and r['scenario'] == scenario and r['route'] == denominator}
            paired = [a[i] / b[i] for i in sorted(a)]
            ratios.append(dict(profile=profile, scenario=scenario, numerator=numerator, denominator=denominator,
                               paired_ratios=paired, median_paired_ratio=statistics.median(paired),
                               ratio_of_medians=statistics.median(a.values()) / statistics.median(b.values())))
(run / 'phase-summary.json').write_text(json.dumps(summary, indent=2) + '\n')
(run / 'paired-ratios.json').write_text(json.dumps(ratios, indent=2) + '\n')
for profile in ('dev', 'release'):
    for scenario in ('cold', 'no-op', 'app-edit', 'app-second', 'library-edit', 'revert'):
        print(profile, scenario, ' / '.join(f"{r['route']}: {r['wall']['median']:.3f} [{r['wall']['min']:.3f}–{r['wall']['max']:.3f}]" for r in summary if r['profile'] == profile and r['scenario'] == scenario))
