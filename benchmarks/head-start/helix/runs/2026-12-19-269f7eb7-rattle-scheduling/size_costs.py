"""Regenerate size-costs.json: size_costs.py ORACLE_COSTS.json HELIX_CHECKOUT OUT.json

Reconstructed from the two inline steps that produced the retained file. Known flaws,
kept so the file reproduces: workspace host twins (`*-host`) do not match a crate
directory and fall back to 20 KB (cost 100), and build-script targets of registry
crates get the size of `build.rs` while workspace build scripts get the whole crate.
"""
import glob, json, math, os, re, sys

costs = json.load(open(sys.argv[1]))
checkout = sys.argv[2]
registries = glob.glob(os.path.expanduser('~/.cargo/registry/src/*'))


def size(directory):
    total = 0
    for root, _, files in os.walk(directory):
        total += sum(os.path.getsize(os.path.join(root, f)) for f in files if f.endswith('.rs'))
    return total


out = {}
for target in costs:
    found = None
    m = re.match(r'(.+?)-(\d+\.\d+\.\d+[^-]*?)(-host)?(-build-script)?$', target)
    if m:
        dirs = [os.path.join(r, f'{m.group(1)}-{m.group(2)}') for r in registries]
        dirs = [d for d in dirs if os.path.isdir(d)]
        if dirs:
            build = os.path.join(dirs[0], 'build.rs')
            found = os.path.getsize(build) if m.group(4) and os.path.exists(build) else size(dirs[0])
    elif target.startswith('cargo_helix_'):
        name = re.sub(r'(_host|_bin_hx|-build-script|_build_script)+$', '', target[len('cargo_'):]).replace('_', '-')
        directory = os.path.join(checkout, name)
        if os.path.isdir(directory):
            found = size(directory + '/src')
    kilobytes = max(1, (found or 20000) // 1000)
    out[target] = int(300 * math.log1p(kilobytes / 50))
json.dump(out, open(sys.argv[3], 'w'), indent=0, sort_keys=True)
