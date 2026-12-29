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
ps = serve(S + '/seed.jsonl', 0, 0); w = fresh(); say('remote', seed=build('new', L, w, STRUO_WARM_UP='0', **X)); print(build.out[-200:]); time.sleep(3); end(ps); shutil.copytree(S + '/data', S + '/seed')
print('fields', log(S + '/seed.jsonl')[-1])
for r in range(1, 6):
    shutil.rmtree(S + '/data'); shutil.copytree(S + '/seed', S + '/data'); lg = f'{S}/r{r}.jsonl'; ps = serve(lg, 50, 200); w = fresh(); marks = []
    def step(name):
        t = build('new', L, w, STRUO_WARM_UP='1', **X); time.sleep(1); n = log(lg); marks.append((name, t, len(n), round(sum(v for x in n for k, v in x.items() if k == 'down') / 1e6, 1), build.out.strip().splitlines()[-1][:80] if build.out.strip() else ''))
    step('unchanged'); time.sleep(3); q = left(w)
    for k in range(2): version(w, f'm{r}{k}'); step(f'edit {k+1}'); idle(w)
    say('remote', round=r, requests_after_unchanged=q, steps=marks); end(ps)
helpers('c1'); print('DONE')
