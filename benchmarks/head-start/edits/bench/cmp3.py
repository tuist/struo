import os,sys,time,subprocess,statistics as st,collections,glob,json
W='/workspace/'; R='/rust/examples/demo/src/lib.rs'; N=int(sys.argv[1]); V=sys.argv[2].split(',')
orig=subprocess.check_output(['git','show','HEAD:'+R[1:]],cwd=W+'w').decode(); k=int(time.time())%100000
def isc(v): return v.startswith('cargo')
def root(v): return W+('w' if isc(v) else 'w-'+v)
def idle():
    while subprocess.run(['pgrep','-f','__warm-up'],stdout=subprocess.DEVNULL).returncode==0: time.sleep(1)
def vm():
    d=dict(l.split() for l in open('/proc/vmstat')); return int(d['pgpgout'])//1024,int(d['nr_dirty'])//256
def comp(v):
    for f in sorted(glob.glob(W+'home-'+v+'/.local/state/struo/logs/*.log'),key=os.path.getmtime)[-4:][::-1]:
        for l in open(f):
            if 'local command finished' in l: return int(json.loads(l)['fields']['duration_ms'])/1000
def run(v):
    global k; k+=1; open(root(v)+R,'w').write(orig+'\npub fn bench_probe() -> u64 { %d }\n'%(k*7919))
    env=dict(os.environ); env.pop('CI',None)
    if v=='cargo-del':
        for f in glob.glob(W+'w/rust/target/debug/build/halogen-demo/*/out/libapp*.rlib')+glob.glob(W+'w/rust/target/debug/libapp.rlib'): os.remove(f)
    if isc(v): cmd,cwd=['cargo','build','--locked','-p','halogen-demo','--lib'],W+'w/rust'
    else: env['HOME']=W+'home-'+v; cmd,cwd=[W+'struo-'+v,'build','cargo_halogen_demo','--format','json'],root(v)
    a=vm(); t=time.time(); p=subprocess.run(['taskset','-c','0-3']+cmd,cwd=cwd,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True); d=time.time()-t; b=vm()
    if p.returncode: print('FAILED',v,p.stdout[-1500:],flush=True); sys.exit(1)
    return round(d,2),None if isc(v) else comp(v),b[0]-a[0],a[1],b[1]
for v in V: print('fill',v,run(v),flush=True); idle(); run(v); idle(); run(v)
for m,gap in (('10 s',10),('0 s',0)):
    A=collections.defaultdict(list)
    for r in range(N):
        for v in V[r%len(V):]+V[:r%len(V)]:
            run(v); time.sleep(gap); x=run(v); A[v].append(x); print(m,v,x,flush=True); time.sleep(8)
    print('RESULT',m,{v:(round(st.median(y[0] for y in x),2),round(min(y[0] for y in x),2),round(max(y[0] for y in x),2)) for v,x in A.items()},flush=True)
print('CMPDONE',flush=True)
