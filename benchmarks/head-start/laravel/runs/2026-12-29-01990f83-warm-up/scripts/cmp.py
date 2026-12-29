import sys,statistics as S
from collections import defaultdict
c=defaultdict(dict)
for l in open(sys.argv[1]):
    f=l.split()
    if len(f)==6 and f[4].isdigit(): c[(f[2],f[0])][f[1]]=int(f[4]); c[(f[2],f[0])]['a'+f[1]]=f[3]
for d in sorted({k[0] for k in c}):
    p=[v for k,v in c.items() if k[0]==d and 'base' in v and 'new' in v]
    x=[v['new']-v['base'] for v in p]
    print('delay',d,'pairs',len(p),'base',S.median(v['base'] for v in p),'new',S.median(v['new'] for v in p),'paired median',S.median(x),'new slower in',sum(i>0 for i in x),'range',min(x),max(x),'active',sum(v['anew']=='active' for v in p))
