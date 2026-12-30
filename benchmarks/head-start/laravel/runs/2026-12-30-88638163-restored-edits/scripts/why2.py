"""What makes Linux's first edit after a restore slower than macOS? 88638163, warm-up on. Usage: why2.py rtt rounds."""
import lab
from lab import *
BIN.update(main=B+'/struo-relold',seedserver=BIN['490'])
A={'main':{}, 'no tracker':{'STRUO_CHANGE_TRACKER':'0'}, 'free HEAD':{}, 'main server':{}}
rtt=int(sys.argv[1]); names=list(A)
for r in range(1,int(sys.argv[2])+1):
  o=names[(r-1)%4:]+names[:(r-1)%4]
  for a in o:
    shutil.rmtree(S+'/data',ignore_errors=True); shutil.copytree(S+'/seed-main',S+'/data'); lg=f"{S}/y{r}{a.replace(' ','')}.jsonl"
    BIN['490']=B+'/struo-relold' if a=='main server' else BIN['seedserver']
    real=B+'/proxy.mjs'; keep=B+'/proxy.keep'; shutil.copy(real,keep)
    if a=='free HEAD': shutil.copy(B+'/proxy-freehead.mjs',real); os.environ['FREE_HEAD']='1'
    try: ps=serve(lg,rtt,200)
    finally: shutil.copy(keep,real); os.environ.pop('FREE_HEAD',None)
    w=fresh(); seen=0; steps=[]
    for i,name in enumerate(['unchanged','edit 1','edit 2']):
        if i: version(w,f'y{r}{i}')
        t=build('main',w,**X,**A[a]); time.sleep(1); n=rlog(lg); q=n[seen:]; seen=len(n); c,mb=show(q); steps.append(dict(step=name,ms=t,requests=c,down_mb=mb))
    print(json.dumps(dict(round=r,arm=a,steps=steps)),flush=True); end(ps)
wipe(); os.remove(B+'/proxy.keep'); print('WHY DONE')
