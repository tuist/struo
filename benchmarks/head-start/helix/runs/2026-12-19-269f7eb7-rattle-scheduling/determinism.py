"""Regenerate determinism.json from the per-build outputs.json files cold.py writes:
determinism.py RAW_DIR > determinism.json

The outputs.json files of the cold-size run (about 1 MB each) were summarized here and
not retained in raw.tar.gz.
"""
import glob, json, os, sys

os.chdir(sys.argv[1])
runs = {d: json.load(open(d + '/outputs.json')) for d in sorted(glob.glob('*')) if os.path.exists(d + '/outputs.json')}
keys = set.intersection(*[set(r) for r in runs.values()])
varying = {k: {n: r[k] for n, r in runs.items()} for k in sorted(keys) if len({r[k] for r in runs.values()}) > 1}
hx = '.struo/out/cargo_helix_term_bin_hx/hx'
print(json.dumps({'runs': list(runs), 'files_per_run': {n: len(r) for n, r in runs.items()},
                  'identical_files': len(keys) - len(varying), 'varying_files': varying,
                  'hx_sha256': {n: r.get(hx) for n, r in runs.items()}}, indent=1))
