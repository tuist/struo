"""Blocks of edits on smaller projects. usage: small.py ROUNDS PROJECT NAME=STRUO..."""
import os,sys,time,subprocess,statistics as st,collections,pathlib
N=int(sys.argv[1]); proj=sys.argv[2]; S=dict(x.split('=') for x in sys.argv[3:]); V=['cargo',*S]; B=pathlib.Path('/workspace/small')/proj; B.mkdir(parents=True,exist_ok=True)
sh=lambda *c,**k: subprocess.run(list(map(str,c)),check=True,**k)
P={'laravel':('src/lib.rs',['-p','laravel-rust','--lib','--features','database-sqlite'],'cargo_laravel_rust'),
   'laravel-core':('crates/core/src/lib.rs',['-p','laravel-rust','--lib','--features','database-sqlite'],'cargo_laravel_rust'),
   'tiny':('src/main.rs',['--bin','tiny'],'cargo_tiny_bin_tiny')}
F,args,target=P[proj]
FIX='cargo_workspace(\n    name = "cargo",\n    srcs = ["Cargo.toml"],\n    resolver_inputs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml", ".cargo/config.toml"],\n%s)\n'
def make(d):
    if d.exists(): return
    if proj.startswith('laravel'):
        sh('git','init','-q',d); sh('git','-C',d,'fetch','-q','--depth=1','https://github.com/laravel/rust-framework.git','ae98a69b4e90fe634950b6e7e59cb7366fa7c67a'); sh('git','-C',d,'checkout','-qb','bench','FETCH_HEAD')
        (d/'struo.star').write_text(FIX%'    features = ["laravel-rust/database-sqlite"],\n')
    else:
        (d/'src').mkdir(parents=True); (d/'Cargo.toml').write_text('[package]\nname = "tiny"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\nserde = { version = "1", features = ["derive"] }\nserde_json = "1"\n')
        (d/'src/main.rs').write_text('#[derive(serde::Serialize)]\nstruct A { a: u32 }\nfn main() { println!("{}", serde_json::to_string(&A { a: 1 }).unwrap()); }\n'); (d/'.gitignore').write_text('target\n.struo\n')
        sh('cargo','generate-lockfile',cwd=d); (d/'struo.star').write_text(FIX.replace(', ".cargo/config.toml"','')%''); sh('git','init','-q',d); sh('git','-C',d,'add','-A'); sh('git','-C',d,'-c','user.name=b','-c','user.email=b@b','commit','-qm','b')
for v in V: make(B/v)
orig=(B/'cargo'/F).read_text() if not (B/'orig').exists() else (B/'orig').read_text(); (B/'orig').write_text(orig); k=int(time.time())%100000
def idle():
    while subprocess.run(['pgrep','-f','__warm-up'],stdout=subprocess.DEVNULL).returncode==0: time.sleep(.5)
def run(v):
    global k; k+=1; (B/v/F).write_text(orig+'\npub fn bench_probe() -> u64 { %d }\n'%(k*7919)); env=dict(os.environ); env.pop('CI',None)
    if v=='cargo': cmd=['cargo','build','--locked',*args]
    else: h=B/('home-'+v); h.mkdir(exist_ok=True); env['HOME']=str(h); cmd=[S[v],'build',target,'--format','json']
    t=time.time(); p=subprocess.run(['taskset','-c','0-3',*cmd],cwd=B/v,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True); d=time.time()-t
    if p.returncode: print('FAILED',v,p.stdout[-2500:],flush=True); sys.exit(1)
    return d
for v in V: c=run(v); idle(); f=run(v); idle(); print('fill',v,round(c,2),round(f,2),flush=True)
A={m:collections.defaultdict(list) for m in ('5 s','0 s')}
for r in range(N):
    i=r%len(V)
    for v in V[i:]+V[:i]:
        run(v); time.sleep(5); run(v); time.sleep(5)
        for _ in range(4): A['5 s'][v].append(run(v)); time.sleep(5)
        run(v)
        for _ in range(4): A['0 s'][v].append(run(v))
        idle()
    print('round',r+1,flush=True)
for m in A: print('RESULT',proj,m,{v:(round(st.median(x),3),round(min(x),3),round(max(x),3)) for v,x in A[m].items()},flush=True)
print('SMALLDONE',proj,flush=True)
