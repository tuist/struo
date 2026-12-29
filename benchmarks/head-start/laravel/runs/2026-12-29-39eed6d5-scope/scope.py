"""Compare Struo compiler actions with Cargo's actual package builds."""
import json
import statistics
import sys
from pathlib import Path

results = Path(sys.argv[1])
durations = []
for i in range(1, 10):
    cargo = (results / f'cargo-{min(i, 8)}.err').read_text().splitlines()
    packages = {line.split()[2] + '-' + line.split()[3][1:] for line in cargo if ' Compiling ' in line}
    assert len(packages) == 312
    with (results / f'cold-{i}.log').open() as log:
        commands = {event['span']['identifier']: int(event['fields']['duration_ms'])
                    for event in map(json.loads, log) if event['fields'].get('message') == 'local command finished'}
    external = {name.removesuffix(':rustc').removesuffix('-host') for name in commands
                if name.endswith(':rustc') and not name.startswith('cargo_')}
    assert external >= {p for p in packages if not p.startswith('laravel-rust')}
    extra = external - packages
    if i == 1:
        expected = extra
        print('Struo only:', ', '.join(sorted(extra)))
    if i < 9:
        assert extra == expected and len(extra) == 16
        durations.append(sum(commands[name + ':rustc'] for name in extra))
        assert (results / f'cold-{i}.sha256').read_bytes() == (results / 'cold-1.sha256').read_bytes()
    else:
        assert not extra
        assert '/extract/ws.rs' in (results / 'axum-struo.txt').read_text()
        assert '/extract/ws.rs' not in (results / 'axum-probe.txt').read_text()
        assert 'ws' not in json.loads(json.loads((results / 'axum-features.txt').read_text()))
print('Summed extra compiler elapsed ms (overlapping):', durations, 'median', statistics.median(durations))
for group in (range(1, 9), range(3, 9), (10, 11)):
    cold, cargo = [[int((results / f'{tool}-{n}.ms').read_text()) for n in group] for tool in ('cold', 'cargo')]
    savings = [b - a for a, b in zip(cold, cargo)]
    print(group, 'Struo, Cargo, paired savings (median ms):', *map(statistics.median, [cold, cargo, savings]), savings)
