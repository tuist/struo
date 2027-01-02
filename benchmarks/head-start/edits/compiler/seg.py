import re,collections
L=[l.split(None,2) for l in open('/workspace/tail.st',errors='replace')]
t1=float(L[-1][1]); 
s=max(i for i,l in enumerate(L) if 'flushed queued cache' in l[2])
t0=float(L[s][1]); by=collections.defaultdict(list)
for p,t,r in L[s:]: by[p].append((float(t),r))
print('tail ms',(t1-t0)*1000)
for p,v in by.items():
    print(p,len(v),round((v[0][0]-t0)*1000,1),round((v[-1][0]-t0)*1000,1),collections.Counter(re.split(r'[( ]',r)[0] for _,r in v).most_common(5))
main=by[L[0][0]]; last=-9
for t,r in main:
    m=re.search(r'"(/[^"]*)"',r)
    if ('rename' in r or 'write(' in r or 'connect' in r or 'mkdir' in r) : print(round((t-t0)*1000,1),r[:150])
