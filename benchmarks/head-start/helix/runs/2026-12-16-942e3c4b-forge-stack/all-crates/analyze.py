import collections
import json
from pathlib import Path
from statistics import median

run = Path(__file__).resolve().parent
rows = json.loads((run / 'timings.json').read_text())
smoke = json.loads((run / 'smoke-timings.json').read_text())
assert len(rows) == 72 and len(smoke) == 12
routes = ('struo-workers', 'struo-stack')
scenarios = ('cold', 'no-op', 'app-edit', 'app-second', 'library-edit', 'revert')
phases = []
for group, samples in [('smoke', smoke), ('raw', rows)]:
    for row in samples:
        assert row['validated'] and row['exit'] == 0
        folder = run / group / '{round}-{profile}-{route}-{scenario}'.format(**row)
        check = json.loads((folder / 'validation.json').read_text())
        assert check['expected'] == check['actual'] and check['help'] == 'passed'
        if group == 'smoke':
            continue
        messages = collections.Counter()
        commands = {}
        validation_ms = []
        for path in folder.glob('*.log'):
            with path.open() as stream:
                for line in stream:
                    event = json.loads(line)
                    fields = event['fields']
                    messages[fields['message']] += 1
                    if fields['message'] == 'read stored deferred graph':
                        validation_ms.append(int(fields['validate_ms']))
                    if fields['message'] == 'local command finished':
                        commands[event.get('span', {}).get('identifier')] = int(fields['duration_ms']) / 1000
        phases.append(dict(round=row['round'], profile=row['profile'], route=row['route'], scenario=row['scenario'],
                           seconds=row['seconds'], steal=row['host_steal_fraction'],
                           expansions=messages['reused remembered deferred graph'],
                           partial=messages["reused the workspace's partially settled graph"],
                           actions=messages['local command finished'],
                           validation_ms=validation_ms, host_crates=sum(k.endswith('-host:rustc') for k in commands if k),
                           library=commands.get('cargo_helix_term:rustc'), binary=commands.get('cargo_helix_term_bin_hx:rustc')))

(run / 'phases.json').write_text(json.dumps(phases, indent=2) + '\n')
ratios = []
for profile in ('dev', 'release'):
    print(profile)
    for scenario in scenarios:
        values = {}
        for route in routes:
            selected = [r for r in phases if (r['profile'], r['scenario'], r['route']) == (profile, scenario, route)]
            assert [r['round'] for r in selected] == [1, 2, 3]
            values[route] = [r['seconds'] for r in selected]
        for a, b in [routes]:
            paired = [x / y for x, y in zip(values[a], values[b])]
            ratios.append(dict(profile=profile, scenario=scenario, numerator=a, denominator=b,
                               paired=paired, paired_median=median(paired), ratio_of_medians=median(values[a]) / median(values[b])))
        print('|', scenario, '|', ' | '.join(f'{median(v):.3f} [{min(v):.3f}–{max(v):.3f}]' for v in values.values()), '|')
(run / 'ratios.json').write_text(json.dumps(ratios, indent=2) + '\n')
