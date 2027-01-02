import os,sys,time,shutil,subprocess,statistics as st,collections
W='/workspace/'; R='rust/examples/demo/src/lib.rs'; N=int(sys.argv[1]); V=sys.argv[2].split(',')
orig=subprocess.check_output(['git','show','HEAD:'+R],cwd=W+'w').decode(); k=int(time.time())%100000
T=W+'first/'; A=collections.defaultdict(list)
def wipe(): subprocess.run(['pkill','-f','__warm-up']); time.sleep(1); shutil.rmtree(T,ignore_errors=True)
def build(v):
    global k; k+=1; open(T+'w/'+R,'w').write(orig+'\npub fn bench_probe() -> u64 { %d }\n'%(k*7919))
    env=dict(os.environ); env.pop('CI',None)
    if v=='cargo': cmd,cwd=['cargo','build','--locked','-p','halogen-demo','--lib'],T+'w/rust'
    else: env['HOME']=T+'home'; cmd,cwd=[W+'struo-'+v,'build','cargo_halogen_demo','--format','json'],T+'w'
    t=time.time(); p=subprocess.run(['taskset','-c','0-3']+cmd,cwd=cwd,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True); d=time.time()-t
    if p.returncode: print('FAILED',v,p.stdout[-1500:],flush=True); sys.exit(1)
    return d
for r in range(N):
    for v in (V[r%len(V):]+V[:r%len(V)]):
        wipe(); os.makedirs(T+'home'); os.makedirs(T+'w')
        subprocess.run("tar cf - --exclude=target --exclude=./.struo . | tar xf - -C "+T+"w",shell=True,cwd=W+'w',check=True); subprocess.run(['sync'])
        row=[build(v)]; time.sleep(60); row.append(build(v)); time.sleep(10); row.append(build(v)); A[v].append(row)
        print('round',r+1,v,[round(x,2) for x in row],'free GB',shutil.disk_usage(W).free>>30,flush=True)
wipe()
for v in V: print('RESULT',v,[(round(st.median(c),2),round(min(c),2),round(max(c),2)) for c in zip(*A[v])],flush=True)

