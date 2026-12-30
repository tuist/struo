"""Edits after an unchanged fresh clone was restored from a remote cache, at 50 ms and 200 Mbit/s."""

from lab import *
BIN.update(old=B+'/struo-relold',new=B+'/struo-relnew')
seed('old'); shutil.rmtree(S+'/seed',ignore_errors=True); shutil.copytree(S+'/data',S+'/seed')
rtt=int(sys.argv[1]); rounds=int(sys.argv[2])
for r in range(1,rounds+1):
  for b in (('old','new') if r%2 else ('new','old')):
    shutil.rmtree(S+'/data'); shutil.copytree(S+'/seed',S+'/data'); lg=f'{S}/e{r}{b}.jsonl'
    if os.path.exists(lg): os.remove(lg)
    ps=serve(lg,rtt,200); w=fresh(); seen=0; steps=[]
    for k,name in enumerate(['unchanged']+[f'edit {i}' for i in range(1,6)]+['edit 6, no remote','edit 7, no remote','unchanged again']):
        if name.startswith('edit'): version(w,f'{r}{b}{k}')
        st=open('/proc/stat').readline().split(); t=build(b,w,**({} if 'no remote' in name else X)); en=open('/proc/stat').readline().split()
        d=[int(y)-int(x) for x,y in zip(st[1:],en[1:])]; time.sleep(1); n=rlog(lg); q=n[seen:]; seen=len(n); c,mb=show(q)
        steps.append(dict(step=name,ms=t,steal=round(100*d[7]/max(1,sum(d[:8])),1),requests=c,down_mb=mb,out=build.out)); idle(w)
    print(json.dumps(dict(rtt=rtt,round=r,binary=b,steps=steps)),flush=True); end(ps)
wipe(); print('EDITS DONE')
