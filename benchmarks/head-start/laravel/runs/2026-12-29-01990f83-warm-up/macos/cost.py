"""What a warm-up would need after a cache restore, and what happens there today."""
from mac import *
def files(ps, w):
    n = {}
    for p in ps:
        q = f'{w}/{p}'
        if os.path.isdir(q):
            for d, _, fs in os.walk(q):
                for f in fs: n[os.path.join(d, f)] = os.path.getsize(os.path.join(d, f))
        elif os.path.exists(q): n[q] = os.path.getsize(q)
    return n
w = fresh(); build('new', L, w, STRUO_WARM_UP='0'); reqs = {}
for f in os.listdir(f'{w}/{W}/requests'):
    j = json.load(open(f'{w}/{W}/requests/{f}')); reqs[f] = (j['identifier'] if 'identifier' in j else f, [i for i in j['inputs'] if i.startswith('.struo/')])
allf = files({i for _, v in reqs.values() for i in v}, w); size = lambda d: round(sum(d.values()) / 1e6, 1)
leaf = max(reqs.values(), key=lambda v: len(v[1])); lf = files(leaf[1], w)
def z(d):
    lst = f'{LAB}/list'; open(lst, 'w').write('\n'.join(d)); t = 0
    for p in d: t += len(subprocess.run(['zstd', '-3', '-c', '-q', p], capture_output=True).stdout)
    return round(t / 1e6, 1)
hasz = shutil.which('zstd')
print('steps', len(reqs), 'files', len(allf), 'MB', size(allf), 'zstd MB', z(allf) if hasz else '-', '| last step', leaf[0], 'files', len(lf), 'MB', size(lf), 'zstd', z(lf) if hasz else '-')
def restored():
    helpers('c1'); return clone(B + '/source', 'w1')
for r in range(1, 5):
    w = restored(); u = build('new', L, w); have = files(set(leaf[1]), w); time.sleep(3); q = left(w); a = active(w); e = []
    for k in range(3): version(w, f'u{r}{k}'); e.append(build('new', L, w)); s = idle(w)
    w = restored(); version(w, f'd{r}'); d = build('new', L, w); s = idle(w); g = []
    for k in range(3): version(w, f'v{r}{k}'); g.append(build('new', L, w)); idle(w)
    say('restore', round=r, unchanged=u, on_disk_mb=size(have), active=a, requests=q, edits_after_unchanged=e, first_build_edited=d, warm_up_after_it=s, edits_after_edited=g)
w = fresh(); build('new', L, w); t = time.monotonic(); idle(w); print('state MB', [int(subprocess.run(['du', '-sm', f'{w}/{STATE}/data/{x}'], capture_output=True, text=True).stdout.split()[0]) for x in os.listdir(f'{w}/{STATE}/data')])
helpers('c1'); print('DONE')
