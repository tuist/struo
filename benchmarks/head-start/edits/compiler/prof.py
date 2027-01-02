import re,collections
S=[];cur=None
for l in open('/workspace/p.txt',errors='replace'):
    m=re.match(r'(\S+)\s+(\d+)\s+([\d.]+):',l)
    if m: cur=(m[1],int(m[2]),float(m[3]),[]); S.append(cur)
    elif l.strip() and cur: cur[3].append(re.sub(r'::h[0-9a-f]{16}$','',l.split(None,1)[1].strip()))
t0=min(s[2] for s in S); b=collections.Counter(int((s[2]-t0)*1000//10)*10 for s in S)
print(len(S),'samples of 0.25ms; per 10ms:',dict(sorted(b.items())))
def split(lo,hi,name):
    X=[s for s in S if lo<=(s[2]-t0)*1000<hi]
    print('==',name,len(X)*.25,'cpu ms, threads',len({s[1] for s in X}))
    inc=collections.Counter()
    for s in X:
        for f in {f for f in s[3] if 'struo_' in f or f.startswith('struo')}: inc[f[:150]]+=1
    for f,c in inc.most_common(45): print('%6.1f'%(c*.25),f)
ks=sorted(b); gap=max(range(len(ks)-1),key=lambda i:ks[i+1]-ks[i]); print('gap',ks[gap],ks[gap+1])
split(0,ks[gap]+10,'before'); split(ks[gap+1],1e9,'after')
