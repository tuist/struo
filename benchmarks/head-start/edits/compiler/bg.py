import json,glob,os
from datetime import datetime
fs=sorted(glob.glob('/workspace/home-ship/.local/state/struo/logs/*.log'),key=os.path.getmtime)[-10:]
for f in fs:
    L=[json.loads(l) for l in open(f) if l.startswith('{')]
    if not L: continue
    T=lambda d: datetime.fromisoformat(d['timestamp'].replace('Z','+00:00'))
    a,b=T(L[0]),T(L[-1]); print(a.strftime('%H:%M:%S.%f')[:-4],b.strftime('%H:%M:%S.%f')[:-4],round((b-a).total_seconds(),2),len(L),{k:str(v)[:150] for k,v in L[0]['fields'].items()} )
    if not any('local command finished' in str(d['fields'].get('message')) for d in L):
        for d in L[1:]: print('    ',T(d).strftime('%S.%f')[:-4],str({k:v for k,v in d['fields'].items() if not k.startswith('log.')})[:230])
