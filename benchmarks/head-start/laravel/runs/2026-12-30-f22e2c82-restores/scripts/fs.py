import json,statistics as S,sys
from collections import defaultdict
R=[json.loads(l) for l in open(sys.argv[1]) if l[0]=='{']
g=defaultdict(dict)
for d in R:
    c,s=d['case'],d['step']; k=(c,'0' if s==0 else '1' if s==1 and c!='unchanged' else '2+')
    if c=='unchanged': k=(c,'all')
    g[k].setdefault(d['bin'],defaultdict(list))[d['round']].append(d)
for k,v in sorted(g.items()):
    print(k)
    for b,rs in v.items():
        a=[x for r in rs.values() for x in r]; med=[S.median(x['ms'] for x in rs[r]) for r in rs]
        line=f"  {b:6} n{len(a):3} med {S.median(x['ms'] for x in a):8.0f} [{min(x['ms'] for x in a)}-{max(x['ms'] for x in a)}] rss {max(x['rss_mb'] for x in a)} steal {S.median(x['steal'] for x in a)}/{max(x['steal'] for x in a)} req {a[0].get('requests')} mb {a[0].get('mb')}"
        for o in ('main','fix','cargo'):
            if o in v and o!=b:
                com=[r for r in rs if r in v[o]]; df=[S.median(x['ms'] for x in rs[r])-S.median(x['ms'] for x in v[o][r]) for r in com]
                if df: line+=f" | vs {o} {S.median(df):+.0f} ({sum(x<0 for x in df)}/{len(df)})"
        print(line)
