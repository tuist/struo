import datetime
import json
from pathlib import Path
import statistics
import sys

root = Path(sys.argv[1])
meta = json.loads((root / 'meta.json').read_text())
samples = [json.loads(line) for line in (root / 'samples.jsonl').read_text().splitlines()]
validations = [json.loads(line) for line in (root / 'validations.jsonl').read_text().splitlines()]
assert len(validations) == len(meta['variants']) * (meta['rounds'] + 2)
assert all(v['version_exit'] == 0 for v in validations)
maintenance = [json.loads(line) for line in (root / 'maintenance.jsonl').read_text().splitlines()]
result = {'variants': {}, 'paired_edit_ratios': {}}
for variant in meta['variants']:
    by_scenario = {s['scenario']: s for s in samples if s['variant'] == variant}
    assert all(s['exit'] == 0 for s in by_scenario.values())
    compilers = {}
    configurations = []
    linkers = {}
    for round in range(1, meta['rounds'] + 1):
        name = f'edit-{round}'
        observations = [json.loads(line) for line in (root / variant / f'{name}.execs.jsonl').read_text().splitlines()]
        compilers[name] = []
        linkers[name] = []
        for observation in observations:
            args = []
            for arg in observation['argv'][1:]:
                args.extend(observation['response_files'][arg].splitlines() if arg in observation['response_files'] else [arg])
            if Path(observation['argv'][0]).name in {'mold', 'ld.mold'}:
                assert '--threads=16' in args
                linkers[name].append({'program': observation['argv'][0], 'thread_flag': '--threads=16'})
            if '--crate-name' not in args:
                continue
            crate = args[args.index('--crate-name') + 1]
            compilers[name].append(crate)
            if crate != 'codex':
                continue
            def values(option):
                found = []
                for i, arg in enumerate(args):
                    if arg == option:
                        found.append(args[i + 1])
                    elif option == '-C' and arg.startswith('-C'):
                        found.append(arg[2:])
                    elif arg.startswith(option + '='):
                        found.append(arg[len(option) + 1:])
                return found
            configurations.append({'round': round, 'codegen': values('-C'), 'cfg': sorted(values('--cfg')), 'externs': sorted(x.split('=', 1)[0] for x in values('--extern'))})
        assert 'codex' in compilers[name]
        assert linkers[name]
        # Retain extra compilation rather than excluding a slower observation.
        for configuration in configurations:
            if configuration['round'] == round:
                assert 'linker=/usr/bin/cc' in configuration['codegen']
                assert 'link-arg=-fuse-ld=mold' in configuration['codegen']
                assert 'link-arg=-Wl,--threads=16' in configuration['codegen']
    result['variants'][variant] = {'sampled_compilers': compilers, 'root_compiler': configurations, 'sampled_linkers': linkers}
    own_maintenance = [m['elapsed_seconds'] for m in maintenance if m['variant'] == variant]
    if own_maintenance:
        result['variants'][variant]['maintenance_seconds'] = {'total': sum(own_maintenance), 'median': statistics.median(own_maintenance), 'min': min(own_maintenance), 'max': max(own_maintenance)}
        combined = [by_scenario[f'edit-{m["round"]}']['elapsed_seconds'] + m['elapsed_seconds'] for m in maintenance if m['variant'] == variant]
        result['variants'][variant]['edit_plus_maintenance_median_seconds'] = statistics.median(combined)
    if variant != 'cargo':
        ratios = [by_scenario[f'edit-{i}']['elapsed_seconds'] / next(s['elapsed_seconds'] for s in samples if s['variant'] == 'cargo' and s['scenario'] == f'edit-{i}') for i in range(1, meta['rounds'] + 1)]
        result['paired_edit_ratios'][variant + '_over_cargo'] = {'values': ratios, 'median': statistics.median(ratios)}
cargo = result['variants']['cargo']['root_compiler']
for variant in meta['variants']:
    configurations = result['variants'][variant]['root_compiler']
    assert {c['round'] for c in configurations} == set(range(1, meta['rounds'] + 1))
    for configuration in configurations:
        reference = next(c for c in cargo if c['round'] == configuration['round'])
        assert reference['cfg'] == configuration['cfg']
        assert reference['externs'] == configuration['externs']
print(json.dumps(result, indent=2))
