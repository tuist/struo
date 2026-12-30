"""Unchanged restores without network delay, to expose processor cost. Usage: unch.py rounds bins..."""
from lab import *
N=sys.argv[2:]; BIN.update({n:B+'/struo-'+n for n in N},main=B+'/struo-relold',fix=B+'/struo-relnew')
def cpu(): return [int(x) for x in open('/proc/stat').readline().split()[1:9]]
seed('main'); os.rename(S+'/data',S+'/useed'); shutil.copytree(S+'/useed',S+'/data')
for r in range(1,int(sys.argv[1])+1):
  k=(r-1)%len(N)
  for b in N[k:]+N[:k]:
    lg=S+'/u.jsonl'; ps=serve(lg,0,0); w=fresh(); a=cpu(); t=build(b,w,**X); d=[y-x for x,y in zip(a,cpu())]; end(ps)
    print(json.dumps(dict(round=r,bin=b,case='restore0',step=0,ms=t,rss_mb=0,steal=round(100*d[7]/sum(d),1),cpu=sum(d[:3])*10)),flush=True)
wipe(); print('UNCH DONE')
