import os,sys,time,subprocess,statistics as st,collections
W='/workspace/'; R='/rust/examples/demo/src/lib.rs'; N=int(sys.argv[1]); SIZE=len(sys.argv)>2
orig=subprocess.check_output(['git','show','HEAD:'+R[1:]],cwd=W+'w').decode()
S=['fix','speed','main','ship']; V=['cargo']+S; k=0
def root(v): return W+('w' if v=='cargo' else 'w-'+v)
def idle():
    while subprocess.run(['pgrep','-f','__warm-up'],stdout=subprocess.DEVNULL).returncode==0: time.sleep(1)
def run(v,edit=True):
    global k
    if edit: k+=1; open(root(v)+R,'w').write(orig+'\npub fn bench_probe() -> u64 { %d }\n'%(k*7919))
    env=dict(os.environ); env.pop('CI',None)
    if v=='cargo': cmd,cwd=['cargo','build','--locked','-p','halogen-demo','--lib'],W+'w/rust'
    else:
        env['HOME']=W+'home-'+v; os.makedirs(env['HOME'],exist_ok=True); cmd,cwd=[W+'struo-'+v,'build','cargo_halogen_demo','--format','json'],root(v)
    t=time.time(); p=subprocess.run(['taskset','-c','0-3']+cmd,cwd=cwd,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True); d=time.time()-t
    if p.returncode: print('FAILED',v,p.stdout[-1500:],flush=True); sys.exit(1)
    return d
for v in V:
    c=run(v,False); t=time.time(); idle(); w=time.time()-t; f=run(v); idle(); print('cold',v,round(c,1),'warm-up',round(w),'first edit',round(f,2),flush=True); subprocess.run('df -h /workspace | tail -1',shell=True)
A={m:collections.defaultdict(list) for m in ('10 s','0 s')}
for v in V: run(v); time.sleep(10)
for r in range(N):
    o=V[r%5:]+V[:r%5]
    for v in o: A['10 s'][v].append(run(v)); time.sleep(10)
    for v in o: run(v); A['0 s'][v].append(run(v)); time.sleep(5)
    for m in A: print('round',r+1,m,{v:round(x[-1],2) for v,x in A[m].items()},flush=True)
for m in A: print('RESULT',m,{v:(round(st.median(x),2),round(min(x),2),round(max(x),2)) for v,x in A[m].items()},flush=True)
print('FOURDONE',flush=True)
