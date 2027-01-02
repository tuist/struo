import os,sys,time,subprocess,statistics as st,collections,threading
W='/workspace/'; CONF='thp:always,metadata_thp:always,dirty_decay_ms:-1,muzzy_decay_ms:-1,narenas:2,lg_tcache_max:20'
V=['cargo','struo','cargo-hp','struo-hp']; k=int(time.time())%100000
P=dict(x.split('=') for x in sys.argv[1:]) # phase=rounds
src=lambda a:'/rust/examples/'+a+'/src/lib.rs'
orig={a:subprocess.check_output(['git','show','HEAD:'+src(a)[1:]],cwd=W+'w').decode() for a in ('demo','shop')}
apps=lambda ph:['demo','shop'] if ph=='both' else [ph]
def idle():
    while subprocess.run(['pgrep','-f','__warm-up'],stdout=subprocess.DEVNULL).returncode==0: time.sleep(0.5)
def avail(): return int(next(l for l in open('/proc/meminfo') if l.startswith('MemAvailable')).split()[1])/1048576
def run(v,ph,edit=True,pin=True):
    global k
    cargo=v.startswith('cargo'); root=W+('w' if cargo else 'w-nodec')
    if edit:
        k+=1
        for a in apps(ph): open(root+src(a),'w').write(orig[a]+'\npub fn bench_probe() -> u64 { %d }\n'%(k*7919))
    if v.endswith('-hp'): open(W+'hp-on','w').write(CONF)
    elif os.path.exists(W+'hp-on'): os.remove(W+'hp-on')
    c0=os.path.getsize(W+'hp-count') if os.path.exists(W+'hp-count') else 0
    env=dict(os.environ); env.pop('CI',None); env.pop('CARGO_INCREMENTAL',None)
    if cargo: cmd,cwd=['cargo','build','--locked']+sum([['-p','halogen-'+a] for a in apps(ph)],[])+['--lib'],W+'w/rust'
    else:
        env['HOME']=W+'home-nodec'; os.makedirs(env['HOME'],exist_ok=True); cmd,cwd=[W+'struo-nodec','build','both' if ph=='both' else 'cargo_halogen_'+ph]+['--format','json'],root
    base=avail(); low=[base]; stop=threading.Event()
    def watch():
        while not stop.wait(0.05): low[0]=min(low[0],avail())
    th=threading.Thread(target=watch); th.start()
    t=time.time(); m0=time.monotonic(); p=subprocess.run((['taskset','-c','0-3'] if pin else [])+cmd,cwd=cwd,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True); d=time.monotonic()-m0
    if time.time()-t-d>0.2: print('SUSPENDED during',v,ph,round(time.time()-t-d,1),flush=True)
    stop.set(); th.join()
    if p.returncode: print('FAILED',v,ph,p.stdout[-2500:],flush=True); sys.exit(1)
    c1=os.path.getsize(W+'hp-count') if os.path.exists(W+'hp-count') else 0
    if edit and (c1>c0)!=v.endswith('-hp'): print('SHIM MISMATCH',v,c0,c1,flush=True)
    return d,base-low[0]
for v in ('cargo','struo'):
    c=run(v,'both',False,False)[0]; idle(); f=run(v,'both')[0]; idle(); print('cold',v,round(c,1),'first',round(f,2),flush=True)
for ph,n in P.items():
    A={m:collections.defaultdict(list) for m in ('10 s','0 s')}; M=collections.defaultdict(list)
    for r in range(int(n)):
        i=r%4
        for v in V[i:]+V[:i]:
            idle(); run(v,ph)
            for j in range(3): time.sleep(10); d,m=run(v,ph); A['10 s'][v].append(d); M[v].append(m)
            for j in range(3): d,m=run(v,ph); A['0 s'][v].append(d); M[v].append(m)
            time.sleep(5)
        for m in A: print(ph,'round',r+1,m,{v:[round(y,2) for y in x[-3:]] for v,x in A[m].items()},flush=True)
    for m in A: print('RESULT',ph,m,{v:(round(st.median(x),2),round(min(x),2),round(max(x),2)) for v,x in A[m].items()},flush=True)
    print('MEMORY',ph,'GiB peak',{v:round(max(x),2) for v,x in M.items()},flush=True)
print('HPDONE',flush=True)
