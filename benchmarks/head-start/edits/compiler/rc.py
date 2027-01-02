import json,glob,re,time
f=max(glob.glob('/workspace/small/laravel/nodec/.struo/build-receipts/*.json'),key=lambda p:__import__('os').path.getmtime(p))
d=json.load(open(f)); h=d['host_paths']
print(len(h),{k:len(json.dumps(v)) for k,v in d.items()})
for k,v in h.items():
    t=v and (v.get('tree'));
    if t: print('TREE',k,t[:60])
print([k for k,v in h.items() if not(v and v.get('tree'))][:25])
L=[l.split(None,2) for l in open('/workspace/tail.st',errors='replace')]
s=max(i for i,l in enumerate(L) if 'flushed queued cache' in l[2]); t0=float(L[s][1]); m=L[0][0]
# top-level directories opened, runs compressed
last=None
for p,t,r in L[s:]:
    if p!=m: continue
    if r.startswith('openat') and 'O_DIRECTORY' in r:
        q=re.search(r'"([^"]*)"',r)[1].replace('/workspace/small/laravel/nodec','W'); k='/'.join(q.split('/')[:2])
        if k!=last: print(round((float(t)-t0)*1000,1),q); last=k
