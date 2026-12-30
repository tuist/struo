"""Release candidate against main and Cargo. Usage: final.py rounds"""
from lab import *
import resource
BIN.update(main=B+'/struo-relold',fix=B+'/struo-relnew',final=B+'/struo-final')
def ticks():
    f=[int(x) for x in open('/proc/stat').readline().split()[1:9]]; return f
def timed(cmd,w,e):
    a=ticks(); s=time.monotonic(); p=subprocess.Popen(cmd,cwd=w,env=e,stdout=open(S+'/out','w'),stderr=subprocess.STDOUT); _,st,ru=os.wait4(p.pid,0); t=round((time.monotonic()-s)*1000); d=[y-x for x,y in zip(a,ticks())]
    if st: print(open(S+'/out').read()[-3000:]); raise SystemExit('BUILD FAILED')
    p.returncode=0; return dict(ms=t,rss_mb=round(ru.ru_maxrss/1024),steal=round(100*d[7]/max(1,sum(d)),1))
def step(b,w,**x):
    if b=='cargo': return timed([TOOL+'/cargo','build','--locked','-p','laravel-rust','--lib','--features','database-sqlite'],w,env(**x))
    return timed([BIN[b],'build',T],w,env(**x))
def save(**k): print(json.dumps(k),flush=True)
N=['main','fix','final','cargo']
seed('main'); shutil.rmtree(S+'/seed',ignore_errors=True); os.rename(S+'/data',S+'/seed')
for r in range(1,int(sys.argv[1])+1):
  k=(r-1)%4
  for b in N[k:]+N[:k]:
    if b!='cargo':
        shutil.rmtree(S+'/data',ignore_errors=True); shutil.copytree(S+'/seed',S+'/data'); lg=S+'/f.jsonl'
        if os.path.exists(lg): os.remove(lg)
        ps=serve(lg,50,200); w=fresh(); n=0
        for i in range(5):
            if i: version(w,f'r{r}{i}')
            o=step(b,w,**X); time.sleep(1); q=rlog(lg)[n:]; n+=len(q); save(round=r,bin=b,case='remote',step=i,requests=len(q),mb=show(q)[1],**o)
            if i==1: idle(w)
        end(ps)
    w=fresh()
    for i in range(8):
        if i: version(w,f'l{r}{i}')
        save(round=r,bin=b,case='local',step=i,**step(b,w))
        if i==0 and b!='cargo': idle(w)
    for i in range(3): save(round=r,bin=b,case='unchanged',step=i,**step(b,w))
wipe(); print('FINAL DONE')
