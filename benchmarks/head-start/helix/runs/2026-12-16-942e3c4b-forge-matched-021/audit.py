import ast
import collections
import json
from pathlib import Path
import re


run = Path(__file__).resolve().parent
metadata = json.loads((run / 'smoke-metadata.json').read_text())
host_target = re.search(r'^host: (.+)$', metadata['rustc'], re.MULTILINE)[1]
records = []
for trace in sorted((run / 'smoke').glob('*-cold/execve.log')):
    prefix = trace.parent.name.removeprefix('1-').removesuffix('-cold')
    profile, route = prefix.split('-', 1)
    for line in trace.read_text().splitlines():
        match = re.search(r'execve\("([^"]*/bin/rustc)", (\[.*\]), ', line)
        if not match:
            continue
        args = ast.literal_eval(match[2])
        if '--crate-name' not in args:
            continue
        flags = collections.defaultdict(list)
        index = 1
        sources = []
        while index < len(args):
            arg = args[index]
            if arg in ('-C', '-Z', '--cfg', '--crate-name', '--crate-type', '--edition', '--target'):
                flags[arg].append(args[index + 1])
                index += 2
                continue
            if arg.startswith(('-C', '-Z')):
                flags[arg[:2]].append(arg[2:])
            elif arg.startswith(('--crate-type=', '--edition=', '--target=', '--cfg=')):
                key, value = arg.split('=', 1)
                flags[key].append(value)
            elif arg.endswith('.rs'):
                sources.append(arg)
            index += 1
        codegen = dict(value.split('=', 1) if '=' in value else (value, True) for value in flags['-C'])
        unstable = dict(value.split('=', 1) if '=' in value else (value, True) for value in flags['-Z'])
        name = flags['--crate-name'][0]
        opt = str(codegen.get('opt-level', '0'))
        assertions = str(codegen.get('debug-assertions', 'on' if opt == '0' else 'off'))
        records.append(dict(profile=profile, route=route, crate=name, source=sources, compiler=match[1],
                            crate_types=['rlib' if value == 'lib' else value for value in flags['--crate-type']], edition=flags['--edition'],
                            target=flags['--target'][0] if flags['--target'] else host_target,
                            features=sorted(value for value in flags['--cfg'] if value.startswith('feature=')),
                            cfg=sorted(value for value in flags['--cfg'] if not value.startswith('feature=')),
                            opt_level=opt, debuginfo=str(codegen.get('debuginfo', '0')),
                            debug_assertions=assertions,
                            overflow_checks=str(codegen.get('overflow-checks', assertions)),
                            panic=codegen.get('panic', 'unwind'), lto=codegen.get('lto'),
                            codegen_units=codegen.get('codegen-units'), embed_bitcode=codegen.get('embed-bitcode'),
                            target_feature=codegen.get('target-feature'), target_cpu=codegen.get('target-cpu'),
                            incremental='incremental' in codegen, backend=unstable.get('codegen-backend', 'llvm'),
                            frontend_threads=unstable.get('threads', '1'), args=args))
assert {record['compiler'] for record in records} == {metadata['environment']['RUSTC']}
(run / 'compiler-invocations.json').write_text(json.dumps(records, indent=2) + '\n')
checks = []
fields = ('crate_types', 'edition', 'target', 'features', 'cfg', 'opt_level', 'debuginfo',
          'debug_assertions', 'overflow_checks', 'panic', 'lto', 'codegen_units',
          'embed_bitcode', 'target_feature', 'target_cpu', 'incremental')
for profile in ('dev', 'release'):
    for crate in ('hx', 'helix_term', 'helix_core', 'regex_automata'):
        selected = {route: [r for r in records if r['profile'] == profile and r['route'] == route and r['crate'] == crate]
                    for route in ('cargo', 'forge', 'struo-llvm', 'struo-forge')}
        if not all(len(values) == 1 for values in selected.values()):
            checks.append(dict(profile=profile, crate=crate, counts={k: len(v) for k, v in selected.items()}))
            continue
        baseline = selected['cargo'][0]
        differences = {route: {field: dict(cargo=baseline[field], actual=values[0][field])
                               for field in fields if baseline[field] != values[0][field]}
                       for route, values in selected.items()}
        for route, actual in differences.items():
            expected = {'incremental': dict(cargo=True, actual=False)} if profile == 'dev' and route == 'forge' else {}
            assert actual == expected, (profile, crate, route, actual)
        checks.append(dict(profile=profile, crate=crate, differences=differences))
(run / 'compiler-audit.json').write_text(json.dumps(checks, indent=2) + '\n')
for key, values in sorted({
    (profile, route): [r for r in records if r['profile'] == profile and r['route'] == route]
    for profile in ('dev', 'release') for route in ('cargo', 'forge', 'struo-llvm', 'struo-forge')
}.items()):
    print(key, 'invocations', len(values), 'backends', dict(collections.Counter('llvm' if r['backend'] == 'llvm' else 'forge' for r in values)),
          'frontend_threads', dict(collections.Counter(r['frontend_threads'] for r in values)))
for check in checks:
    print(json.dumps(check))
