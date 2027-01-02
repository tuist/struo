#!/usr/bin/env python3
"""Compare the code generation settings Cargo and Struo pass to rustc.

  flags.py CARGO_COMMANDS STRUO_COMMANDS

Each file has one JSON array of rustc arguments per line, as an execve trace
gives them. Prints every crate whose settings differ. Workspace crates are matched
by path, because they share one library name, and others by name and version.
Compilers that Struo runs in the background after the build are left out.
"""
import collections, json, re, sys

# Paths, names and hashes differ by design. These decide what is generated.
KEYS = ('opt-level', 'debuginfo', 'codegen-units', 'lto', 'embed-bitcode', 'debug-assertions', 'overflow-checks',
        'panic', 'strip', 'target-cpu', 'split-debuginfo', 'incremental', 'linker', 'link-arg', 'prefer-dynamic')
DEFAULTS = {'opt-level': '0', 'debuginfo': '0', 'panic': 'unwind', 'debug-assertions': 'yes'}
NAMES = {'line-tables-only': 'line-tables-only', 'none': '0', 'full': '2', 'limited': '1'}


def settings(argv):
    found, features = collections.defaultdict(list), set()
    pairs = list(zip(argv, argv[1:] + ['']))
    for arg, following in pairs:
        option = following if arg in ('-C', '--codegen') else arg[2:] if arg.startswith('-C') else arg[10:] if arg.startswith('--codegen=') else None
        if option:
            key, _, value = option.partition('=')
            if key in KEYS:
                found[key] = [NAMES.get(value, value)] if key != 'incremental' else ['yes']
        if arg == '--cfg' and following.startswith('feature='):
            features.add(following)
        if arg.startswith('--cfg=feature='):
            features.add(arg[6:])
    value = lambda flag: next((f for a, f in pairs if a == flag), None) or next((a.split('=', 1)[1] for a in argv if a.startswith(flag + '=')), None)
    result = {k: v[0] for k, v in found.items()}
    source = next((a for a in argv if a.endswith('.rs')), '')
    registry = re.search(r'registry/src/[^/]+/([^/]+)/', source)
    if registry:
        source = re.sub(r'[-.+]', '_', registry[1]).upper()
    elif '/cargo_resolve_' in source:
        metadata = next(a.split('metadata=')[1] for a in argv if re.match(r'(-C)?metadata=', a))
        source = re.sub(r'(_HOST)?(_BUILD)?(_HOST)?$', '', metadata)
    return source, 'lib' if value('--crate-type') in ('lib', 'rlib') else value('--crate-type') or 'bin', {**DEFAULTS, **result, 'edition': value('--edition'), 'features': ' '.join(sorted(features))}


def load(path):
    crates = collections.defaultdict(list)
    for line in open(path):
        argv = json.loads(line)
        name, kind, found = settings(argv)
        background = any('.struo/local-execution-state/links/' in a for a in argv if a.startswith('--emit'))
        if name and '--crate-name' in argv and not background:
            crates[name, kind].append(found)
    return crates


cargo, struo = load(sys.argv[1]), load(sys.argv[2])
print(f'{len(cargo)} crates and {sum(map(len, cargo.values()))} compilations with Cargo, {len(struo)} and {sum(map(len, struo.values()))} with Struo')
for side, a, b in (('Cargo', cargo, struo), ('Struo', struo, cargo)):
    print(f'only {side}:', sorted(set(a) - set(b)))
differences = collections.defaultdict(list)
for crate in sorted(set(cargo) & set(struo)):
    a, b = cargo[crate], struo[crate]
    if len(a) != len(b):
        print(f'{crate[0]} ({crate[1]}): compiled {len(a)} times with Cargo, {len(b)} with Struo')
    for key in sorted({k for x in a + b for k in x}):
        # Once per compilation, so a crate built twice with other settings shows.
        left, right = [collections.Counter(str(x.get(key)) for x in side) for side in (a, b)]
        if set(left) != set(right) or len(a) == len(b) and left != right:
            only = [sorted(set(x) - set(y)) or sorted(x.elements()) for x, y in ((left, right), (right, left))]
            differences[key, str(only[0]), str(only[1])].append(crate[0])
for (key, left, right), names in sorted(differences.items(), key=lambda item: -len(item[1])):
    print(f'{len(names)} crates: {key}: Cargo {left}, Struo {right}' + (f" ({', '.join(names)})" if len(names) < 10 else ''))
