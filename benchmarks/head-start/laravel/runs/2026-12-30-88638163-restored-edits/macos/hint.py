"""Unchanged restore at 50 ms and 200 Mbit/s: 88638163 (base), index fix (new), index fix without waiting for the disk (hint)."""
src = open(__file__.replace('hint.py', 'edits.py')).read()
from mac import *
exec(src[src.index('P = 18093'):src.index('ps = serve(')].replace("shutil.rmtree(S, ignore_errors=True); ", "").replace("tok = os.urandom(24).hex()", "tok = json.load(open(S + '/cred.json'))['token']").replace("os.makedirs(S + '/config/struo')", "os.makedirs(S + '/config/struo', exist_ok=True)"))
for r in range(1, 10):
  for b in order(r, ['base', 'new', 'hint']):
    shutil.rmtree(S + '/data'); shutil.copytree(S + '/seed', S + '/data'); lg = f'{S}/h{r}{b}.jsonl'; ps = serve(lg, 50, 200); w = fresh()
    t = build(b, L, w, STRUO_WARM_UP='0', **X); ed = []
    if r <= 3:
        for k in range(3): version(w, f'h{r}{b}{k}'); ed.append(build(b, L, w, STRUO_WARM_UP='0', **X))
    say('hint', round=r, binary=b, unchanged=t, edits=ed); end(ps)
helpers('c1'); print('DONE')
