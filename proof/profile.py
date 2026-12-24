import ctypes as C
from datetime import datetime
import json, os, re, subprocess, sys, time
from pathlib import Path

sys.path.insert(0, sys.argv[1])
from compare import validate
from generate import APP, LEAF_EDIT, leaf_source, modules

binary = sys.argv[2]
root, home, logs = (Path(s).resolve() for s in ('profile-work', 'profile-home', 'profile-logs'))
home.mkdir()
logs.mkdir()
log_dir = home / 'Library/Logs/Struo'
env = dict(PATH='/usr/bin:/bin:/usr/sbin:/sbin', HOME=str(home),
           STRUO_LOG='struo=debug,struo_cli=debug,struo_core=debug,struo_cas=debug,struo_frontend=debug,warn')
if 'DEVELOPER_DIR' in os.environ:
    env['DEVELOPER_DIR'] = os.environ['DEVELOPER_DIR']
sample = os.environ['PROFILE_CPU'] == '1'
if sample:
    usage = (C.c_uint64 * 12)()  # rusage_info_v0: UUID occupies the first two words
    timebase = (C.c_uint32 * 2)()
    assert C.CDLL(None).mach_timebase_info(C.byref(timebase)) == 0
    proc_usage = C.CDLL('/usr/lib/libproc.dylib').proc_pid_rusage
    proc_usage.argtypes = [C.c_int, C.c_int, C.c_void_p]


def build(label, revision, profile=False):
    previous, cpu = set(log_dir.glob('*.log')), []
    with (logs / (label + '.out')).open('wb') as out:
        proc = subprocess.Popen([binary, 'build'], cwd=root, env=env,
                                stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
        while profile and sample and proc.poll() is None:
            a = time.time()
            if proc_usage(proc.pid, 0, C.byref(usage)) == 0:
                cpu.append(((a + time.time()) / 2, (usage[2] + usage[3]) * timebase[0] / timebase[1] / 1e9))
            time.sleep(.01)
        if proc.wait():
            raise SystemExit(f'Build failed: {label}. See profile-logs.')
    validate(root / '.struo/out' / APP / f'{APP}.app', modules(300), label == 'cold', revision, 0)
    log, = set(log_dir.glob('*.log')) - previous
    return log, cpu


def phases(log, cpu):
    rows = [json.loads(line) for line in log.read_text().splitlines()]
    events = sorted((datetime.fromisoformat(r['timestamp']).timestamp(), i, r['fields']) for i, r in enumerate(rows))
    def first(message):
        return next(t for t, _, f in events if f.get('message') == message)
    start = first('session started')
    end = first('session finished')
    config = first('resolved invocation configuration')
    schedule = first('building graph roots through one Starlark analysis run')
    dep, app, misses, pending = [], [], [], set()
    for t, _, f in events:
        msg, target = f.get('message'), f.get('target', '')
        if msg == 'completed cacheable declared graph action' and target == APP and f['cache'] == 'miss':
            pending.add((f['action_index'], f['identifier']))
        if msg != 'finished declared action phases':
            continue
        if target == APP:
            app.append(t)
            if (f['action_index'], f['identifier']) in pending:
                misses.append((t - (int(f['prepare_ms']) + int(f['execute_ms'])) / 1000, t))
        elif re.fullmatch(r'Module[0-9]+|ShareExtension|NotificationExtension', target):
            dep.append(t)
    assert start <= config <= schedule <= max(dep) <= app[0] <= app[-1] <= end
    # Split the clock at each marker, then give app miss intervals precedence.
    cuts = sorted({start, config, schedule, max(dep), app[0], app[-1], end,
                   *(max(start, t) for interval in misses for t in interval)})
    elapsed, busy = [0.] * 6, [0.] * 6
    def cpu_at(t):
        for (x, y), (xx, yy) in zip(cpu, cpu[1:]):
            if t < xx:
                return y + (yy - y) * max(0., t - x) / (xx - x)
        return cpu[-1][1] if cpu else 0.
    for a, b in zip(cuts, cuts[1:]):
        middle = (a + b) / 2
        phase = (3 if any(x <= middle < y for x, y in misses) else
                 0 if config <= middle < schedule else
                 1 if schedule <= middle < max(dep) else
                 2 if app[0] <= middle < app[-1] else
                 4 if middle >= app[-1] else 5)
        elapsed[phase] += b - a
        busy[phase] += cpu_at(b) - cpu_at(a)
    return elapsed, busy


build('cold', 0)
build('prime', 0)
noop = phases(*build('no-op', 0, True))
(root / LEAF_EDIT).write_text(leaf_source(1))
edit = phases(*build('leaf-edit', 1, True))
print('| Phase | No-op s | No-op mean cores | App edit s | App edit mean cores |')
print('|---|---:|---:|---:|---:|')
for i, name in enumerate(('Graph derivation', 'Dependency cached-action traversal',
                          'App-target cached-action traversal', "Edit's own chain",
                          'After last app action', 'Other startup and handoff')):
    def cells(data):
        wall, cpu = data[0][i], data[1][i]
        return f'{wall:.3f} | ' + (f'{cpu / wall:.2f}' if wall and sample else '-')
    print(f'| {name} | {cells(noop)} | {cells(edit)} |')
print(f'| **Logged session** | **{sum(noop[0]):.3f}** | | **{sum(edit[0]):.3f}** | |')
