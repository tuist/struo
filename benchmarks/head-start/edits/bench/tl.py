import json,sys,datetime
t0=prev=None
for l in open(sys.argv[1]):
    try:j=json.loads(l)
    except: continue
    f=j['fields'];m=f.pop('message','')
    if 'names but does not declare' in m or 'discovered input' in m: continue
    t=datetime.datetime.fromisoformat(j['timestamp'].replace('Z','+00:00')).timestamp();t0=t0 or t;prev=prev or t
    if t-prev>.0025 or 'finished' in m or 'spawning' in m: print('%.3f +%.3f'%(t-t0,t-prev),m[:70],{k:str(v)[:60] for k,v in f.items() if k.endswith('_ms') or k in('reason','path','identifier')})
    prev=t
