import json, os, subprocess, sys, time
from pathlib import Path

def ticks():
    with open('/proc/stat') as f:
        return [list(map(int, line.split()[1:9])) for line in f if line.startswith('cpu')]

path = Path(sys.argv[1])
cpus = sorted(os.sched_getaffinity(0))
with path.with_suffix('.err').open('w') as err, path.with_suffix('.json').open('w') as out:
    before = ticks()
    start = time.monotonic_ns()
    with subprocess.Popen(sys.argv[2:], cwd='work', stdout=out, stderr=subprocess.PIPE, text=True) as p:
        for line in p.stderr:
            print((time.monotonic_ns()-start)//1000000, line, file=err, end='')
        status = p.wait()
    ms = (time.monotonic_ns()-start)//1000000
    after = ticks()
path.with_suffix('.cpu').write_text(json.dumps(dict(cpus=cpus, before=before, after=after, status=status)))
if status:
    sys.exit(f'{path}: exit {status}, see {path}.err')
path.with_suffix('.ms').write_text(str(ms)+'\n')
print(ms)
