import os,json,subprocess,time,re,sys,shutil,glob,statistics as st
R='/workspace/w/rust'; SRC=R+'/examples/demo/src/lib.rs'; os.sched_setaffinity(0,{0,1,2,3})
orig=subprocess.check_output(['git','show','HEAD:rust/examples/demo/src/lib.rs'],cwd='/workspace/w').decode(); k=int(time.time())%100000
C,E=json.load(open('/workspace/cmd.json')); S='/workspace/stg'; shutil.rmtree(S,ignore_errors=True); os.makedirs(S+'/cur'); os.makedirs(S+'/new')
C=list(C); C[C.index('--out-dir')+1]=S+'/new'
def vm():
    d=dict(l.split() for l in open('/proc/vmstat')); return [int(d[x]) for x in ('pgsteal_kswapd','pgsteal_direct','allocstall_movable','pgpgin','pgpgout')]
def mem(): d={l.split(':')[0]:int(l.split()[1])//1024 for l in open('/proc/meminfo')}; return d['MemFree'],d['Cached']
def go(mode):
    global k; k+=1; open(SRC,'w').write(orig+'\npub fn bench_probe() -> u64 { %d }\n'%(k*7919))
    old=glob.glob(S+'/cur/*.rlib'); t=time.time()
    if mode=='deleted': [os.remove(f) for f in old]
    if mode=='dontneed':
        for f in old: fd=os.open(f,os.O_RDONLY); os.posix_fadvise(fd,0,0,os.POSIX_FADV_DONTNEED); os.close(fd)
    pre=time.time()-t; m=mem(); a=vm(); t=time.time(); p=subprocess.Popen(C,cwd=R,env=E,stderr=subprocess.PIPE,stdout=subprocess.DEVNULL,text=True); ev={}
    for l in p.stderr:
        q=re.search('"emit":"([a-z-]+)"',l)
        if q: ev[q[1]]=time.time()-t
    assert p.wait()==0; d=time.time()-t; b=vm()
    for f in glob.glob(S+'/cur/*'): os.remove(f)
    for f in glob.glob(S+'/new/*'): os.rename(f,S+'/cur/'+os.path.basename(f)) if os.path.isfile(f) else None
    return [round(d+pre,2),round(ev['metadata'],2),round(ev['link']-ev['metadata'],2),round(pre,2)],m,[y-x for x,y in zip(a,b)]
V=['aside','dontneed','deleted']; res={v:[] for v in V}
go('deleted'); go('deleted')
for r in range(int(sys.argv[1])):
    for v in V[r%3:]+V[:r%3]:
        time.sleep(8); go('deleted'); x=go(v); res[v].append(x[0]); print(v,*x,flush=True)
print('MED',{v:[round(st.median(c),2) for c in zip(*x)] for v,x in res.items()}); print('MIN',{v:[min(c) for c in zip(*x)] for v,x in res.items()}); print('ASIDEDONE')
