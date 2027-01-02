import ast,os,re,shlex,subprocess,sys,time,statistics as st,collections,resource
L='/workspace/small/laravel/'; N=int(sys.argv[1]); orig=open(L+'orig').read(); k=int(time.time())%100000
l=[l for l in open('/tmp/s.3') if 'execve' in l and 'struo-rustc' not in l and '"--crate-name", "laravel"' in l and 'rustc' in l][-1]
a=l[l.index('['):]; S=ast.literal_eval(a[:a.index('], 0x')+1])
open(L+'cargo/src/lib.rs','w').write(orig+'\npub fn q() -> u64 { %d }\n'%k)
o=subprocess.run(['cargo','build','--locked','-p','laravel-rust','--lib','--features','database-sqlite','-vv'],cwd=L+'cargo',capture_output=True,text=True).stderr
c=[x for x in o.splitlines() if 'Running' in x and '--crate-name laravel ' in x][-1]; C=shlex.split(c[c.index(chr(96))+1:c.rindex(chr(96))]); E={}
while '=' in C[0]: n,v=C.pop(0).split('=',1); E[n]=v
i=S.index('--out-dir'); link=S[i+1]; X=L+'x'; os.makedirs(X+'/out/metadata',exist_ok=True)
def struo(tag,f=lambda a:a):
    a=[('incremental='+X+'/inc-'+tag if x.startswith('incremental=') else x).replace(link,X+'/out') for x in S]; return f(a),L+'new',{n:v for n,v in E.items() if n.startswith('CARGO_') and n!='CARGO_PRIMARY_PACKAGE'}
def drop(a,pred,n=1):
    r=[];i=0
    while i<len(a):
        if pred(a[i]): i+=n; continue
        r.append(a[i]); i+=1
    return r
def noL(a):
    r=[];i=0
    while i<len(a):
        if a[i]=='-L' and a[i+1].startswith('dependency='): i+=2; continue
        r.append(a[i]); i+=1
    d=X+'/meta'; os.makedirs(d,exist_ok=True)
    for j in range(len(a)):
        if a[j]=='-L' and a[j+1].startswith('dependency='):
            q=os.path.join(L+'new',a[j+1][11:])
            for f in os.listdir(q):
                if f.endswith(('.rmeta','.rlib','.so')) and not os.path.lexists(d+'/'+f): os.symlink(q+'/'+f,d+'/'+f)
    return r+['-L','dependency='+d]
V={'cargo':(C,L+'cargo',E),'struo':struo('a'),'noremap':struo('b',lambda a:drop(a,lambda x:x.startswith('--remap-path-prefix'))),'oneL':struo('c',noL)}
print('-L struo',sum(x.startswith('dependency=') for x in S),'cargo',sum(x.startswith('dependency=') for x in C)); short=lambda a,d:[x for x in a if not re.search(r'^(dependency=|\w+=/|\w+=\.struo|--extern|-L)',x)]
print('STRUO',' '.join(short(S,0))[:3000]); print('CARGO',' '.join(short(C,0))[:3000]); print(sorted(E)[:40])
def go(v):
    global k; k+=1; a,d,e=V[v]; open(d+'/src/lib.rs','w').write(orig+'\npub fn q() -> u64 { %d }\n'%(k*7919)); env=dict(os.environ,**e); t=time.time(); p=subprocess.run(['taskset','-c','0-3',*a],cwd=d,env=env,capture_output=True,text=True); t=time.time()-t; assert p.returncode==0,p.stderr[-2000:]; return t
A=collections.defaultdict(list)
for v in V: go(v)
for r in range(N):
    for v in list(V)[r%4:]+list(V)[:r%4]:
        go(v); A[v]+=[go(v) for _ in range(5)]
for v in V: print('RESULT',v,[round(f(A[v]),3) for f in (st.median,min,max)])
for v in ('cargo','struo'):
    a,d,e=V[v]; os.environ['RUSTC_BOOTSTRAP']='1'; V['t']=(a+['-Ztime-passes'],d,e); go('t'); k+=1; open(d+'/src/lib.rs','w').write(orig+'\npub fn q() -> u64 { %d }\n'%(k*7919)); p=subprocess.run(['taskset','-c','0-3',*a,'-Ztime-passes'],cwd=d,env=dict(os.environ,**e),capture_output=True,text=True); print('==',v); print('\n'.join(x for x in (p.stdout+p.stderr).splitlines() if x.startswith('time:') and float(re.search(r'time:\s+([\d.]+)',x)[1])>=.012))
