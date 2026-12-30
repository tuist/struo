"""Does the background warm-up slow edits after an unchanged remote restore? Usage: warmcost.py rtt rounds.
base 01990f83, main 88638163, off 88638163 with STRUO_WARM_UP=0, fix 25c5145b. base has its own seed: its built-in rules differ."""
from lab import *
BIN.update(base=B+'/struo-relbase',main=B+'/struo-relold',off=B+'/struo-relold',fix=B+'/struo-relnew')
for b in ('base','main'): seed(b); shutil.rmtree(f'{S}/seed-{b}',ignore_errors=True); os.rename(S+'/data',f'{S}/seed-{b}')
rtt=int(sys.argv[1]); A=['base','main','off','fix']
def act(w): return os.path.exists(f'{w}/{WU}/active'), len(os.listdir(f'{w}/{WU}/requests')) if os.path.isdir(f'{w}/{WU}/requests') else 0
def span(q,m):
    q=[x for x in q if x['method']==m]; return round(max(x['t'] for x in q)-min(x['t']-x['ms'] for x in q)) if q else 0
for r in range(1,int(sys.argv[2])+1):
  k=(r-1)%4; o=A[k:]+A[:k]; o=o if (r-1)//4%2==0 else o[::-1]
  for b in o:
    shutil.rmtree(S+'/data',ignore_errors=True); shutil.copytree(f"{S}/seed-{'base' if b=='base' else 'main'}",S+'/data'); lg=f'{S}/w{r}{b}.jsonl'
    ps=serve(lg,rtt,200); w=fresh(); seen=0; steps=[]
    for i,name in enumerate(['unchanged','edit 1','edit 2 at once','edit 3 settled']):
        waited=idle(w) if i==3 else 0
        if i: version(w,f'{r}{b}{i}')
        a0=act(w); st=open('/proc/stat').readline().split(); t=build(b,w,**X,**({'STRUO_WARM_UP':'0'} if b=='off' else {})); en=open('/proc/stat').readline().split(); a1=act(w)
        d=[int(y)-int(x) for x,y in zip(st[1:],en[1:])]; time.sleep(1); n=rlog(lg); q=n[seen:]; seen=len(n); c,mb=show(q)
        steps.append(dict(step=name,ms=t,steal=round(100*d[7]/max(1,sum(d[:8])),1),busy=round(100*(sum(d[:3])+sum(d[5:7]))/max(1,sum(d[:8])),1),requests=c,get_ms=span(q,'GET'),head_ms=span(q,'HEAD'),down_mb=mb,warm_before=a0,warm_after=a1,waited=waited,out=build.out))
    print(json.dumps(dict(rtt=rtt,round=r,binary=b,steps=steps)),flush=True); end(ps)
wipe(); print('WARM DONE')
