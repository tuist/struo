"""Background compiler warm-up on macOS. Usage: mac.py pairs N | early N | other N | programs | restore"""
import glob, hashlib, json, os, re, shutil, signal, statistics, subprocess, sys, time
B = os.path.expanduser('~/bench'); H = os.path.expanduser('~'); LAB = B + '/lab'
TOOL = H + '/.rustup/toolchains/1.100.1-aarch64-apple-darwin/bin'
STATE = '.struo/local-execution-state'; W = STATE + '/warm-up'
def env(client, **extra):
    c = f'{LAB}/{client}'
    for d in ('tmp', 'rt', 'state', 'cache', 'empty'): os.makedirs(f'{c}/{d}', mode=0o700, exist_ok=True)
    e = dict(PATH=f'{TOOL}:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin', HOME=c, CARGO_HOME=c + '/.cargo', RUSTUP_HOME=H + '/.rustup', RUSTUP_TOOLCHAIN='1.100.1',
             XDG_CACHE_HOME=c + '/cache', XDG_STATE_HOME=c + '/state', XDG_RUNTIME_DIR=c + '/rt', XDG_CONFIG_HOME=c + '/empty', TMPDIR=c + '/tmp', LANG='en_US.UTF-8')
    e.update(extra); return e
def build(which, target, cwd, client='c1', **extra):
    s = time.monotonic(); r = subprocess.run([f'{B}/struo-{which}', 'build', target], cwd=cwd, env=env(client, **extra), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    t = round((time.monotonic() - s) * 1000)
    if r.returncode: print(r.stdout[-6000:]); raise SystemExit('BUILD FAILED')
    build.out = r.stdout; return t
def active(cwd): return os.path.exists(f'{cwd}/{W}/active')
def left(cwd):
    try: return len(os.listdir(f'{cwd}/{W}/requests'))
    except FileNotFoundError: return 0
def idle(cwd, limit=80):
    s = time.monotonic()
    while time.monotonic() - s < limit and (active(cwd) or left(cwd)): time.sleep(.05)
    return round((time.monotonic() - s) * 1000)
def stop(cwd):
    try: os.remove(f'{cwd}/{W}/active')
    except FileNotFoundError: pass
    time.sleep(.5)
def helpers(client): subprocess.run(['pkill', '-f', f'{LAB}/{client}/.*tracker'])
def clone(source, name, fixture=True):
    p = f'{LAB}/{name}'
    if os.path.exists(p): stop(p)
    for _ in range(20):
        shutil.rmtree(p, ignore_errors=True)
        if not os.path.exists(p): break
        time.sleep(.3)
    subprocess.run(['git', 'clone', '-q', '--no-hardlinks', source, p], check=True, stderr=subprocess.DEVNULL)
    if fixture: shutil.copy(B + '/fixture.star', p + '/struo.star')
    return p
def wipe(client): helpers(client); time.sleep(.2); subprocess.run(['rm', '-rf', f'{LAB}/{client}'])
def append(p, text):
    with open(p, 'a') as f: f.write(text)
def version(w, v):
    p = w + '/src/lib.rs'; s = open(p).read(); n = re.sub(r'pub const VERSION: &str = .*;', f'pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-{v}");', s); assert n != s; open(p, 'w').write(n)
def say(out, **k):
    print(json.dumps(k), flush=True); append(f'{B}/{out}.jsonl', json.dumps(k) + '\n')
L = 'cargo_laravel_rust'
def fresh(): wipe('c1'); return clone(B + '/source', 'w1')
def order(r, names): return names[(r - 1) % len(names):] + names[:(r - 1) % len(names)]

def pairs(n):
    for r in range(1, n + 1):
        for b in order(r, ['base', 'new']):
            w = fresh(); cold = build(b, L, w); settled = idle(w) if b == 'new' else (time.sleep(5), None)[1]
            un = [build(b, L, w) for _ in range(3)]; ed = []
            for k in range(4):
                version(w, f'r{r}k{k}'); ed.append(build(b, L, w))
                if b == 'new': idle(w)
            say('pairs', round=r, binary=b, cold=cold, settled=settled, unchanged=un, edits=ed)
def early(n):
    w = fresh(); build('new', L, w); idle(w); i = 0
    for r in range(1, n + 1):
        for d in (0, 1, 2, 4):
            for m in order(r, ['off', 'on']):
                i += 1; x = {'STRUO_WARM_UP': '0'} if m == 'off' else {}
                stop(w); shutil.rmtree(f'{w}/{STATE}', ignore_errors=True); version(w, f's{i}'); build('new', L, w, **x); time.sleep(d); a = active(w)
                version(w, f'q{i}'); say('early', round=r, delay=d, warm_up=m, active=a, edit=build('new', L, w, **x))
def rss():
    o = subprocess.run(['ps', '-axo', 'pid,ppid,rss,nice,pri,args'], capture_output=True, text=True).stdout.splitlines()[1:]
    rows = [l.split(None, 5) for l in o]; ids = {r[0] for r in rows if '__warm-up' in r[5]}
    for _ in range(4): ids |= {r[0] for r in rows if r[1] in ids}
    return sum(int(r[2]) for r in rows if r[0] in ids) // 1024
def other(n):
    w = fresh(); build('new', L, w); idle(w); T = 'cargo_laravel_rust_queue'; x = {'STRUO_WARM_UP': '0'}
    for r in range(1, n + 1):
        for m in order(r, ['off', 'on']):
            wipe('c2'); w2 = clone(B + '/source', 'w2'); stop(w); shutil.rmtree(f'{w}/{STATE}', ignore_errors=True); append(w + '/crates/core/src/lib.rs', f'// {r}{m}\n')
            build('new', L, w, **(x if m == 'off' else {})); time.sleep(2.5); a0 = active(w)
            cold = build('new', T, w2, 'c2', **x); a1 = active(w); ed = []
            for k in range(6): append(w2 + '/crates/queue/src/lib.rs', f'// {r}{m}{k}\n'); ed.append(build('new', T, w2, 'c2', **x))
            say('other', round=r, warm_up=m, active=[a0, a1, active(w)], left=left(w), cold=cold, edits=ed)
def memory():
    w = fresh(); build('new', L, w); peak = 0; s = time.monotonic()
    while (active(w) or left(w)) and time.monotonic() - s < 80: peak = max(peak, rss()); time.sleep(.1)
    say('memory', peak_rss_mib=peak, seconds=round(time.monotonic() - s, 1), left=left(w), state_mib=int(subprocess.run(['du', '-sm', f'{w}/{STATE}'], capture_output=True, text=True).stdout.split()[0]))
def sha(p): return hashlib.sha256(open(p, 'rb').read()).hexdigest()[:16]
def run(p, *a): r = subprocess.run([p, *a], capture_output=True, text=True, env=env('run', RUST_BACKTRACE='1')); return r.returncode, r.stdout + r.stderr
if __name__ == '__main__':
    a = sys.argv[1:]; {'pairs': pairs, 'early': early, 'other': other}[a[0]](int(a[1])) if len(a) > 1 else memory()
    helpers('c1'); helpers('c2'); print('DONE')
