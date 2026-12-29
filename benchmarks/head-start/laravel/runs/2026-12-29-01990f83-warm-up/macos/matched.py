"""Which binary filled the remote cache, and which one restores from it. 50 ms round trip, 200 Mbit/s."""
src = open('remote2.py').read().split("ps = serve(S + '/seed.jsonl'")[0]
exec(src)
from collections import Counter
for seeder in ['base', 'new']:
    shutil.rmtree(S + '/data', ignore_errors=True); shutil.rmtree(S + '/seed', ignore_errors=True)
    ps = serve(f'{S}/seed-{seeder}.jsonl', 0, 0); w = fresh(); say('matched', seeder=seeder, seed=build(seeder, L, w, STRUO_WARM_UP='0', **X)); time.sleep(3); end(ps); shutil.copytree(S + '/data', S + '/seed')
    for r in range(1, 4):
        for b in order(r, ['base', 'new']):
            shutil.rmtree(S + '/data'); shutil.copytree(S + '/seed', S + '/data'); lg = f'{S}/m{seeder}{r}{b}.jsonl'; ps = serve(lg, 50, 200); w = fresh(); marks = []; seen = 0
            def step(name, **x):
                global seen
                t = build(b, L, w, STRUO_WARM_UP='1', **x); time.sleep(1); n = log(lg); new = n[seen:]; seen = len(n)
                marks.append(dict(step=name, ms=t, requests=dict(Counter(f"{q['method']} {q['status']}" for q in new)), down_mb=round(sum(q['down'] for q in new) / 1e6, 1), done=[l.strip() for l in build.out.splitlines() if 'Done' in l][-1:])); idle(w)
            step('unchanged', **X); version(w, f'p{seeder}{r}{b}0'); step('edit 1', **X); version(w, f'p{seeder}{r}{b}1'); step('edit 2, no remote')
            say('matched', seeder=seeder, round=r, binary=b, steps=marks); end(ps)
helpers('c1'); print('DONE')
