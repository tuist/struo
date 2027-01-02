import os,sys,subprocess,shlex,time,json,re
R='/workspace/w/rust'; SRC=R+'/examples/demo/src/lib.rs'
orig=subprocess.check_output(['git','show','HEAD:rust/examples/demo/src/lib.rs'],cwd='/workspace/w').decode(); k=int(time.time())%100000
def edit():
    global k; k+=1; open(SRC,'w').write(orig+'\npub fn bench_probe() -> u64 { %d }\n'%(k*7919))
def cargo():
    edit(); t=time.time(); p=subprocess.run(['cargo','build','--locked','-p','halogen-demo','--lib','-vv'],cwd=R,capture_output=True,text=True); return time.time()-t,p.stderr
env=dict(os.environ); env.pop('CI',None); env.pop('CARGO_INCREMENTAL',None); os.environ.clear(); os.environ.update(env)
cargo(); d,o=cargo(); print('cargo',round(d,2))
c=[x for x in o.splitlines() if 'Running' in x and '--crate-name' in x][-1]
C=shlex.split(c[c.index(chr(96))+1:c.rindex(chr(96))]); E=dict(env)
while '=' in C[0]: n,v=C.pop(0).split('=',1); E[n]=v
print([a for a in C if not a.startswith('dependency=') and not a.startswith('-L') and 'extern' not in a and '.rlib' not in a and '.rmeta' not in a and '.so' not in a][:60])
json.dump([C,E],open('/workspace/cmd.json','w'))
cwd=E.get('CARGO_MANIFEST_DIR',R); cwd=R
E['LD_LIBRARY_PATH']=E.get('LD_LIBRARY_PATH','')
def go(extra=(),env={}):
    edit(); t=time.time(); p=subprocess.Popen(C+list(extra),cwd=cwd,env={**E,**env},stderr=subprocess.PIPE,stdout=subprocess.PIPE,text=True); ev=[]
    for l in p.stderr: ev.append((round(time.time()-t,3),l.rstrip()[:160]))
    rc=p.wait(); return round(time.time()-t,3),rc,ev
for i in range(3):
    time.sleep(10); d,rc,ev=go(); print('plain',d,rc,[(a,re.sub(r'.*?("emit":"[a-z-]+").*',r'\1',l)) for a,l in ev if 'emit' in l],flush=True)
time.sleep(10); d,rc,ev=go(['-Ztime-passes'],{'RUSTC_BOOTSTRAP':'1'}); print('passes',d,rc)
time.sleep(10); d,rc,ev=go(['-Ztime-passes'],{'RUSTC_BOOTSTRAP':'1'}); print('passes',d,rc)
for a,l in ev:
    m=re.search(r'time:\s+([\d.]+)',l)
    if m and float(m[1])>=.03: print(a,re.sub(r'\s+',' ',l)[:130])
print('PASSDONE')
