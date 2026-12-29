"""Fresh checkout with a full cache: edit, build, wait, edit again. Baseline against new."""
from mac import *
w = fresh(); build('base', L, w)
for r in range(0, 5):
    for b in order(r + 1, ['base', 'new']):
        helpers('c1'); w = clone(B + '/source', 'w1'); version(w, f'a{r}{b}'); f = build(b, L, w); (idle(w), time.sleep(4)); g = []
        for k in range(3): version(w, f'b{r}{b}{k}'); g.append(build(b, L, w)); (idle(w) if b == 'new' else 0)
        if r: say('second', round=r, binary=b, first_build_edited=f, next_edits=g)
helpers('c1'); print('DONE')
