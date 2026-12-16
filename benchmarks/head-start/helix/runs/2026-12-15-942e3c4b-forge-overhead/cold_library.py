import json
import os
from pathlib import Path
import resource
import subprocess
import time

repo = Path('/workspace/amp/repo')
work = Path('/tmp/forge-overhead/helix')
run = repo / 'benchmarks/head-start/helix/runs/2026-12-15-942e3c4b-forge-overhead'
out = run / 'cold-library-modes'
out.mkdir()
os.sched_setaffinity(0, sorted(os.sched_getaffinity(0))[:8])
rows = []
for backend, enabled in (('llvm', False), ('llvm', True), ('forge', True), ('forge', False)):
    folder = 'compiler-diagnostics' if backend == 'llvm' else 'compiler-diagnostics-retry'
    selected = json.loads((run / folder / f'{backend}-commands.json').read_text())['helix_term']
    original = selected['argv']
    args = []
    i = 0
    while i < len(original):
        if original[i] == '-C' and original[i+1].startswith('incremental='):
            i += 2
        elif original[i].startswith('-Cincremental='):
            i += 1
        else:
            args.append(original[i])
            i += 1
    label = f'{backend}-' + ('incremental' if enabled else 'stateless')
    scratch = Path('/tmp/forge-overhead/cold-library') / label
    scratch.mkdir(parents=True)
    args = [a.replace('.struo/out/cargo_helix_term', str(scratch)) if a.startswith('--emit=') or (i and args[i-1] == '--out-dir') else a for i,a in enumerate(args)]
    if enabled:
        args.extend(['-C', 'incremental=' + str(scratch / 'incremental')])
    args.append('-Ztime-passes')
    for i, arg in enumerate(args):
        if arg == '--out-dir':
            Path(args[i+1]).mkdir(parents=True, exist_ok=True)
        elif arg.startswith('--emit='):
            for emit in arg[len('--emit='):].split(','):
                if '=' in emit:
                    Path(emit.split('=', 1)[1]).parent.mkdir(parents=True, exist_ok=True)
    env = selected['env'] | {'RUSTC_BOOTSTRAP': '1'}
    if backend == 'forge':
        env.update(FORGE_TIME='1', FORGE_TIMINGS_LOG=str(out / f'{label}.tsv'))
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    started = time.perf_counter()
    with (out / f'{label}.stdout').open('w') as stdout, (out / f'{label}.stderr').open('w') as stderr:
        result = subprocess.run(args, cwd=work, env=env, stdout=stdout, stderr=stderr)
    elapsed = time.perf_counter()-started
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    row = {'backend': backend, 'incremental': enabled, 'seconds': elapsed, 'exit': result.returncode,
           'user_seconds': after.ru_utime-before.ru_utime, 'system_seconds': after.ru_stime-before.ru_stime,
           'argv': args}
    rows.append(row)
    (out / 'observations.json').write_text(json.dumps(rows, indent=2))
    print(json.dumps({k:v for k,v in row.items() if k != 'argv'}), flush=True)
    assert result.returncode == 0, (out / f'{label}.stderr').read_text()[-3000:]
    assert any(scratch.rglob('*.rlib'))
