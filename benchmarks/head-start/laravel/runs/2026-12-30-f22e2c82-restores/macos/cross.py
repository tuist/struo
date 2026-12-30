"""Restores at 50 ms and 200 Mbit/s. "same": cache filled by main. "other": cache filled by 01990f83, whose built-in rules differ."""
from mac import *
src = open(B + '/edits.py').read(); exec(src[src.index('P = 18093'):src.index('ps = serve(')])
def fill(b, n):
    shutil.rmtree(S + '/data', ignore_errors=True); ps = serve(S + '/seed.jsonl', 0, 0); w = fresh(); print(n, build(b, L, w, STRUO_WARM_UP='0', **X), flush=True); time.sleep(3); end(ps); os.rename(S + '/data', f'{S}/{n}')
fill('base', 'same'); fill('old', 'other')
for r in range(1, 6):
  for b in order(r, ['base', 'new']):
    for n in ('same', 'other'):
      shutil.rmtree(S + '/data', ignore_errors=True); shutil.copytree(f'{S}/{n}', S + '/data'); lg = f'{S}/c{r}{b}{n}.jsonl'; ps = serve(lg, 50, 200); w = fresh()
      t = build(b, L, w, STRUO_WARM_UP='0', **X); time.sleep(1); q = log(lg); ed = []
      for k in range(3): version(w, f'c{r}{b}{k}'); ed.append(build(b, L, w, STRUO_WARM_UP='0', **X))
      say('cross', round=r, binary=b, cache=n, restore=t, requests=len(q), down_mb=round(sum(x['down'] for x in q) / 1e6, 1), edits=ed); end(ps)
helpers('c1'); print('CROSS DONE')
