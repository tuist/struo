"""Adversarial runs of the background process on Laravel Rust, local cache only."""
import random,signal,threading
from lab import *
b='new'; D=L+'/demand'
def demand(v): open(D,'w').write(str(v))
E=dict(STRUO_TEST_WARM_UP_DEMAND=D)
def procs(pat):
    r=[]
    for p in os.listdir('/proc'):
        if p.isdigit():
            try:
                a=open(f'/proc/{p}/cmdline').read().split('\0'); st=open(f'/proc/{p}/stat').read().rsplit(')',1)[1].split()[0]
                cwd=os.readlink(f'/proc/{p}/cwd')
            except OSError: continue
            if pat(a) and cwd.startswith(L): r.append((int(p),st))
    return r
warm=lambda: procs(lambda a:'__warm-up' in a)
rustc=lambda: procs(lambda a:any(x.endswith('/rustc') for x in a[:1]) and any('incremental=' in x for x in a))
def until(f,limit=60):
    s=time.monotonic()
    while time.monotonic()-s<limit:
        v=f()
        if v: return v
        time.sleep(.02)
    return None
def timed(w,limit=90,**x):
    s=time.monotonic()
    try: r=subprocess.run([BIN[b],'build',T],cwd=w,env=env(**E,**x),stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=limit)
    except subprocess.TimeoutExpired: return 'HUNG'
    return (round(time.monotonic()-s,1),r.returncode, r.stdout[-300:] if r.returncode else '')
def has(w,v):
    f=w+'/.struo/out/cargo_laravel_rust/liblaravel-CARGO_LARAVEL_RUST.rlib'; return ('-'+v).encode() in open(f,'rb').read()
def rewarm(w,n):
    "clear state so the next build asks for a new warm-up"
    try: os.remove(f'{w}/{WU}/active')
    except OSError: pass
    until(lambda: not warm(),10); shutil.rmtree(w+'/.struo/local-execution-state',ignore_errors=True); version(w,n)
if __name__=='__main__':
    demand(0); w=fresh(); print('cold',timed(w),flush=True)
    print('warm-up',bool(until(rustc,20)),flush=True)
    for case in ('running','paused'):
        rewarm(w,'k'+case); print(case,'build',timed(w)); until(rustc,20)
        if case=='paused': demand(4); until(lambda:[1 for _,s in rustc() if s=='T'],10)
        victim=warm(); kids=rustc(); print(case,'warm',victim,'rustc',kids)
        os.kill(victim[0][0],signal.SIGKILL); time.sleep(1.5); print(case,'after SIGKILL: warm',warm(),'rustc',rustc())
        version(w,'z'+case); print(case,'next edit',timed(w),'right version',has(w,'z'+case),flush=True); demand(0)
    bad=0
    for i in range(6):
        rewarm(w,f'd{i}'); timed(w); until(rustc,20); time.sleep(random.random()*3)
        shutil.copytree(w+'/.struo',L+'/keep',symlinks=True) if i==0 else None
        r=subprocess.run(['rm','-rf',w],capture_output=True,text=True); time.sleep(1); left=os.path.exists(w)
        print('rm',i,r.returncode,r.stderr[:200].strip(),'left behind',left,'warm',warm(),'rustc',rustc(),flush=True); bad+=r.returncode!=0 or left
        shutil.rmtree(w,ignore_errors=True)
        subprocess.run(['git','clone','-q',L+'/source',w],stderr=subprocess.DEVNULL); shutil.copy(B+'/fixture.star',w+'/struo.star'); shutil.copytree(L+'/keep',w+'/.struo',symlinks=True)
    print('rm failures',bad)
