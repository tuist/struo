import re
L=[l.rstrip().split(None,2) for l in open('/workspace/tail.st',errors='replace')]
t0=float(L[0][1]); last=None
for i,(p,t,r) in enumerate(L):
    ms=(float(t)-t0)*1000
    if ms>460: break
    m=re.search(r'"(/[^"]*)"',r)
    if r.startswith('write(9') or ('openat' in r[:7] and m and ('O_DIRECTORY' in r)) :
        if r.startswith('write(9'):
            k='LOG '+(re.search(r'message.{5}([^"\\\\]*)',r) or [0,''])[1][:60]; print(round(ms,1),p,k); last=None
        else:
            k=p+' '+'/'.join(m[1].replace('/workspace/small/laravel/nodec','W').split('/')[:2])
            if k!=last: print(round(ms,1),k); last=k
