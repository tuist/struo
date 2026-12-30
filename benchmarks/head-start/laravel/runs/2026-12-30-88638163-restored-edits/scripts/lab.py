import json,os,re,shutil,subprocess,sys,time
from collections import Counter
H=os.path.expanduser('~'); B=H+'/.cache/prof'; L='/dev/shm/lab'; PORT=18093
BIN={'490':B+'/rel/struo','new':B+'/struo-new','main':B+'/struo-main-debug'}
TOOL=H+'/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin'; WU='.struo/local-execution-state/warm-up'; T='cargo_laravel_rust'
def env(**x):
    c=L+'/c'
    for d in ('tmp','rt','state','cache','empty'): os.makedirs(f'{c}/{d}',mode=0o700,exist_ok=True)
    e=dict(PATH=TOOL+':/usr/bin:/bin',HOME=c,CARGO_HOME=c+'/.cargo',RUSTUP_HOME=H+'/.rustup',RUSTUP_TOOLCHAIN='1.100.1',XDG_CACHE_HOME=c+'/cache',XDG_STATE_HOME=c+'/state',XDG_RUNTIME_DIR=c+'/rt',XDG_CONFIG_HOME=c+'/empty',TMPDIR=c+'/tmp',LANG='C.UTF-8'); e.update(x); return e
def kill_helpers():
    for p in os.listdir('/proc'):
        if not p.isdigit() or int(p)==os.getpid(): continue
        try: a=open(f'/proc/{p}/cmdline').read(); en=open(f'/proc/{p}/environ').read()
        except OSError: continue
        if f'HOME={L}/c\0' in en and 'cache\0serve' not in a:
            try: os.kill(int(p),15)
            except OSError: pass
def wipe():
    kill_helpers(); time.sleep(.5)
    for d in ('c','w'): subprocess.run(['rm','-rf',f'{L}/{d}'])
def fresh():
    wipe(); subprocess.run(['git','clone','-q',L+'/source',L+'/w'],check=True); shutil.copy(B+'/fixture.star',L+'/w/struo.star'); return L+'/w'
def build(b,w,**x):
    s=time.monotonic(); r=subprocess.run([BIN[b],'build',T],cwd=w,env=env(**x),stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True); t=round((time.monotonic()-s)*1000)
    if r.returncode: print(r.stdout[-3000:]); raise SystemExit('BUILD FAILED')
    build.out=[l.strip() for l in r.stdout.splitlines() if 'Done' in l][-1:]; return t
def version(w,v):
    p=w+'/src/lib.rs'; s=open(p).read(); n=re.sub(r'pub const VERSION: &str = .*;',f'pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-{v}");',s); assert n!=s; open(p,'w').write(n)
def idle(w):
    s=time.monotonic()
    while time.monotonic()-s<80 and (os.path.exists(f'{w}/{WU}/active') or (os.path.isdir(f'{w}/{WU}/requests') and os.listdir(f'{w}/{WU}/requests'))): time.sleep(.05)
    return round(time.monotonic()-s,1)
S=L+'/srv'; os.makedirs(S+'/config/struo',exist_ok=True)
tok='0'*48; open(S+'/cred.json','w').write(json.dumps({'token':tok},separators=(',',':'))+'\n'); os.chmod(S+'/cred.json',0o600)
open(S+'/config/struo/config.toml','w').write(f'[infrastructures.benchmark]\nkind = "http_cache"\nurl = "http://127.0.0.1:{PORT+1}"\nauth = {{ kind = "bearer", token_env = "BENCHMARK_CACHE_TOKEN" }}\n\n[infrastructure.cache]\nprovider = "benchmark"\n')
X=dict(XDG_CONFIG_HOME=S+'/config',BENCHMARK_CACHE_TOKEN=tok)
def serve(log,rtt,mbit):
    a=subprocess.Popen([BIN['490'],'--memory-limit','512MiB','cache','serve','--listen',f'127.0.0.1:{PORT}','--data-dir',S+'/data','--token-file',S+'/cred.json','--max-size','16GiB'],stdout=open(S+'/log','a'),stderr=subprocess.STDOUT)
    b=subprocess.Popen(['node',B+'/proxy.mjs','--listen',str(PORT+1),'--upstream',str(PORT),'--log',log,'--rtt-ms',str(rtt),'--mbit',str(mbit)]); time.sleep(2); return a,b
def end(ps):
    for p in ps: p.terminate(); p.wait()
def rlog(p): return [json.loads(l) for l in open(p)] if os.path.exists(p) else []
def seed(b):
    shutil.rmtree(S+'/data',ignore_errors=True); ps=serve(S+'/seed.jsonl',0,0); w=fresh(); print('seed',b,build(b,w,STRUO_WARM_UP='0',**X),flush=True); time.sleep(2); end(ps)
def show(q): return dict(Counter(f"{x['method']} {x['status']}" for x in q)),round(sum(x['down'] for x in q)/1e6,2)
