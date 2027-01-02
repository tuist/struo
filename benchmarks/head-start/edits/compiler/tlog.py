import json,glob,os,sys
from datetime import datetime
home,thr,n=sys.argv[1],float(sys.argv[2]),int(sys.argv[3])
fs=sorted(glob.glob(home+'/.local/state/struo/logs/*.log'),key=os.path.getmtime)
out=[]
for f in reversed(fs):
    L=[]
    for l in open(f):
        try: d=json.loads(l)
        except: continue
        L.append((datetime.fromisoformat(d['timestamp'].replace('Z','+00:00')).timestamp(),d))
    if any('local command finished'==d['fields'].get('message') for _,d in L) and any('session finished'==d['fields'].get('message') for _,d in L): out.append((f,L))
    if len(out)>=n: break
for f,L in out:
    t0=L[0][0]; prev=t0; print('=====',os.path.basename(f),round((L[-1][0]-t0)*1000))
    for t,d in L:
        g=(t-prev)*1000; m=d['fields'].get('message','')
        if g>thr or m in('local command finished','left a local output to store later'): print(round((t-t0)*1000,1),'+%.1f'%g,d['target'].split('::',1)[-1],str({k:v for k,v in d['fields'].items() if not k.startswith('log.') and k!='db.statement'})[:200])
        prev=t
