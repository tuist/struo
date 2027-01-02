import re,collections
L=[l.rstrip().split(None,2) for l in open('/workspace/tail.st',errors='replace')]
t0=float(L[0][1]); W='/workspace/small/laravel/nodec/'
ex=[i for i,l in enumerate(L) if 'execve(' in l[2]]
print([(i,round((float(L[i][1])-t0)*1000),L[i][2][:110]) for i in ex][:12])
end=ex[1] if len(ex)>1 else len(L)
def cls(r):
    m=re.search(r'"(/[^"]*)"',r)
    if not m: return None
    p=m[1].replace(W,'W/').replace('/workspace/small/laravel/home-nodec','HOME')
    p=re.sub(r'[0-9a-f]{20,}','#',p); q=p.split('/')
    return '/'.join(q[:5] if 'target-outcomes' in p else q[:4])
step=50
b=collections.defaultdict(collections.Counter)
for p,t,r in L[:end]:
    k=int((float(t)-t0)*1000//step)*step
    c=cls(r); n=re.split(r'[( ]',r)[0]
    if c and n in('openat','statx','readlink','stat','access','unlink','rename','mkdir'): b[k][n+' '+c]+=1
for k in sorted(b): print(k,sum(b[k].values()),b[k].most_common(6))
