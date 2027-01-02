import os,json,subprocess,time,re,sys,shutil,glob,statistics as st
src=open('/workspace/passes.py').read()
R='/workspace/w/rust'; SRC=R+'/examples/demo/src/lib.rs'
orig=subprocess.check_output(['git','show','HEAD:rust/examples/demo/src/lib.rs'],cwd='/workspace/w').decode(); k=int(time.time())%100000
C,E=json.load(open('/workspace/cmd.json')); O=C[C.index('--out-dir')+1]; LIB=glob.glob(O+'/libapp*.rlib')[0]
def edit():
    global k; k+=1; open(SRC,'w').write(orig+'\npub fn bench_probe() -> u64 { %d }\n'%(k*7919))
def vm():
    d=dict(l.split() for l in open('/proc/vmstat')); return {x:int(d[x]) for x in ('pgpgin','pgpgout','nr_dirty','nr_dirty_threshold','nr_dirty_background_threshold')}
def go(out=None,pre=None,extra=(),env={}):
    edit(); c=list(C); 
    if out: c[c.index('--out-dir')+1]=out
    if pre: pre()
    a=vm(); t=time.time(); p=subprocess.Popen(c+list(extra),cwd=R,env={**E,**env},stderr=subprocess.PIPE,stdout=subprocess.PIPE,text=True); ev={}
    L=[]
    for l in p.stderr:
        L.append(l); m=re.search('"emit":"([a-z-]+)"',l)
        if m: ev[m[1]]=time.time()-t
    rc=p.wait(); d=time.time()-t; b=vm(); ru=os.wait4
    assert rc==0,L[-3:]
    return d,ev['metadata'],ev['link']-ev['metadata'],(b['pgpgin']-a['pgpgin'])//1024,(b['pgpgout']-a['pgpgout'])//1024,a['nr_dirty']//256,b['nr_dirty']//256,a['nr_dirty_threshold']//256,L
SH='/dev/shm/out'; shutil.rmtree(SH,ignore_errors=True); os.makedirs(SH)
def rm(): os.path.exists(LIB) and os.remove(LIB)
V={'plain':(None,None),'deleted':(None,rm),'tmpfs':(SH,None),'tmpfs-deleted':(SH,lambda:[os.remove(f) for f in glob.glob(SH+'/*.rlib')])}
res={v:[] for v in V}
for gap in (10,0):
    res={v:[] for v in V}
    for r in range(4):
        for v,(o,p) in V.items():
            go(o,p); time.sleep(gap); x=go(o,p); res[v].append(x[:3]); print(gap,v,[round(y,2) for y in x[:3]],'MB in/out',x[3:5],'dirty MB',x[5:8],flush=True); time.sleep(10)
    print('MED',gap,{v:[round(st.median(c),2) for c in zip(*x)] for v,x in res.items()},flush=True)
for f,t in ((LIB,'/workspace/cp.tmp'),(LIB,'/dev/shm/cp.tmp')):
    shutil.copy(LIB,'/dev/null'); 
    for i in range(3):
        if os.path.exists(t): os.remove(t)
        os.sync(); time.sleep(2); s=time.time(); subprocess.run(['dd','if='+f,'of='+t,'bs=1M'],capture_output=True); print('cp',t,round(time.time()-s,2),flush=True)
    os.remove(t)
x=go(None,rm,['-Ztime-passes'],{'RUSTC_BOOTSTRAP':'1'})
for l in x[-1]:
    m=re.search(r'time:\s+([\d.]+)',l)
    if m and float(m[1])>=.03: print(re.sub(r'\s+',' ',l)[:130])
print('LINKDONE')
