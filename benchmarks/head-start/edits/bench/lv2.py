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

import fcntl
def fifo(n):
    p='/tmp/js%d-%d'%(os.getpid(),n); os.mkfifo(p); f=os.open(p,os.O_RDWR); os.write(f,b'+'*n); return f
FD={n:fifo(n) for n in (3,15)}
def js(t,n):
    a,d,e=struo(t); e=dict(e); e['MAKEFLAGS']='--jobserver-fds=%d,%d --jobserver-auth=%d,%d'%((FD[n],)*4); return a,d,e
def bare(t):
    a,d,e=js(t,3); e['BARE']='1'; return a,d,e
V={'cargo':(C,L+'cargo',E),'struo':struo('a'),'js3':js('b',3),'js15':js('c',15),'bare-js3':bare('d')}
def go(v,idle):
    global k; k+=1; a,d,e=V[v]; open(d+'/src/lib.rs','w').write(orig+'\npub fn q() -> u64 { %d }\n'%(k*7919))
    e=dict(e); env=e if e.pop('BARE',0) else dict(os.environ,**e)
    if 'PATH' not in env: env['PATH']=os.environ['PATH']
    time.sleep(idle); t=time.time(); p=subprocess.run(['taskset','-c','0-3',*a],cwd=d,env=env,capture_output=True,text=True,pass_fds=list(FD.values())); t=time.time()-t; assert p.returncode==0,p.stderr[-2000:]; return t
A={i:collections.defaultdict(list) for i in (0,4)}
for v in V: go(v,0)
for r in range(N):
    for v in list(V)[r%5:]+list(V)[:r%5]:
        go(v,0); A[0][v]+=[go(v,0) for _ in range(4)]; A[4][v]+=[go(v,4) for _ in range(3)]
for i in A:
    for v in V: print('RESULT idle',i,v,[round(f(A[i][v]),3) for f in (st.median,min,max)],flush=True)
print('LV2DONE')
