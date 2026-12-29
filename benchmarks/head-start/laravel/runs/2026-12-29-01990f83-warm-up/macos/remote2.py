"""First edit after an unchanged fresh clone restored from a remote cache. 50 ms round trip, 200 Mbit/s. Each round starts from the seeded server and an empty client."""
from mac import *
P = 18093; S = LAB + '/srv'; subprocess.run(['pkill', '-f', 'cache serve']); shutil.rmtree(S, ignore_errors=True); os.makedirs(S + '/config/struo')
tok = os.urandom(24).hex(); open(S + '/cred.json', 'w').write(json.dumps({'token': tok}, separators=(',', ':')) + '\n'); os.chmod(S + '/cred.json', 0o600)
open(S + '/config/struo/config.toml', 'w').write(f'[infrastructures.benchmark]\nkind = "http_cache"\nurl = "http://127.0.0.1:{P+1}"\nauth = {{ kind = "bearer", token_env = "BENCHMARK_CACHE_TOKEN" }}\n\n[infrastructure.cache]\nprovider = "benchmark"\n')
X = dict(XDG_CONFIG_HOME=S + '/config', BENCHMARK_CACHE_TOKEN=tok)
def serve(log, rtt, mbit):
    a = subprocess.Popen([f'{B}/struo-new', '--memory-limit', '512MiB', 'cache', 'serve', '--listen', f'127.0.0.1:{P}', '--data-dir', S + '/data', '--token-file', S + '/cred.json', '--max-size', '16GiB'], stdout=open(S + '/log', 'a'), stderr=subprocess.STDOUT)
    b = subprocess.Popen(['node', B + '/struo/benchmarks/head-start/proxy.mjs', '--listen', str(P + 1), '--upstream', str(P), '--log', log, '--rtt-ms', str(rtt), '--mbit', str(mbit)]); time.sleep(2); return a, b
def end(ps):
    for p in ps: p.terminate(); p.wait()
def log(p): return [json.loads(l) for l in open(p)] if os.path.exists(p) else []
ps = serve(S + '/seed.jsonl', 0, 0); w = fresh(); say('remote2', seed=build('new', L, w, STRUO_WARM_UP='0', **X)); print(build.out[-200:]); time.sleep(3); end(ps); shutil.copytree(S + '/data', S + '/seed')
print('fields', log(S + '/seed.jsonl')[-1])
from collections import Counter
for r in range(1, 4):
  for b in order(r, ['base', 'new']):
    shutil.rmtree(S + '/data'); shutil.copytree(S + '/seed', S + '/data'); lg = f'{S}/v{r}{b}.jsonl'; ps = serve(lg, 50, 200); w = fresh(); marks = []; seen = 0
    def step(name, **x):
        global seen
        t = build(b, L, w, STRUO_WARM_UP='1', **x); time.sleep(1); n = log(lg); new = n[seen:]; seen = len(n)
        marks.append(dict(step=name, ms=t, requests=dict(Counter(f"{q['method']} {q['status']}" for q in new)), down_mb=round(sum(q['down'] for q in new) / 1e6, 1), up_mb=round(sum(q['up'] for q in new) / 1e6, 1))); idle(w)
    step('unchanged', **X)
    for k in range(5): version(w, f'm{r}{b}{k}'); step(f'edit {k+1}', **X)
    for k in range(2): version(w, f'n{r}{b}{k}'); step(f'edit {k+6}, no remote')
    say('remote2', round=r, binary=b, steps=marks); end(ps)
helpers('c1'); print('DONE')
