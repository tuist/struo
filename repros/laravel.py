"""What a fresh checkout restores on Laravel Rust. Fill a shared store with BIN from one checkout, then build others. usage: laravel.py DIR LABEL=BIN ..."""
import os,pathlib,shutil,subprocess,sys,time,collections
P=pathlib.Path; D=P(sys.argv[1]); bins=dict(x.split('=') for x in sys.argv[2:]); B=P('/home/user/.cache/benchmain/benchmarks/head-start/laravel')
src=D/'src'
if not src.exists():
    D.mkdir(parents=True,exist_ok=True); subprocess.run(['git','clone','-q','--depth','1','https://github.com/laravel/rust-framework.git',str(src)],check=True)
    subprocess.run(['git','-C',str(src),'fetch','-q','--depth','1','origin','ae98a69b4e90fe634950b6e7e59cb7366fa7c67a'],check=True); subprocess.run(['git','-C',str(src),'checkout','-q','FETCH_HEAD'],check=True)
def checkout(n):
    w=D/'w'; h=D/'h'
    for d in (w,h): shutil.rmtree(d,ignore_errors=True)
    shutil.copytree(src,w,ignore=shutil.ignore_patterns('.git')); h.mkdir()
    (w/'struo.star').write_text((B/'fixture.star').read_text().replace('cargo_workspace(',f"use_infrastructure(cache = {{'provider': 'shared'}})\ninfrastructure(name = 'shared', kind = 'object_store', url = 'file://{D}/store')\ncargo_workspace(",1)+f'\n# {n}\n'); return w,h
def build(b,w,h):
    env=dict(os.environ,PATH='/home/user/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:/usr/local/bin:/usr/bin:/bin',XDG_CACHE_HOME=str(h/'c'),XDG_STATE_HOME=str(h/'s'),XDG_DATA_HOME=str(h/'d'),STRUO_CHANGE_TRACKER='0',STRUO_WARM_UP='0'); env.pop('STRUO_CACHE_PROVIDER',None); env.pop('TUIST_TOKEN',None); env.pop('RUSTFLAGS',None)
    t=time.time(); r=subprocess.run(['taskset','-c','0-7',b,'build','cargo_laravel_rust'],cwd=w,env=env,capture_output=True,text=True); return r.returncode,time.time()-t,r.stderr[-700:] if r.returncode else ''
def size(w):
    n=s=0; kinds=collections.Counter()
    for f in (w/'.struo/out').rglob('*'):
        if f.is_file() and not f.is_symlink(): n+=1; z=f.stat().st_size; s+=z; kinds[f.suffix]+=z
    return f'{n} files {s/1e6:.1f} MB '+str({k:round(v/1e6,1) for k,v in kinds.most_common(5)})
def edit(w,v):
    f=w/'src/lib.rs'; a='pub const VERSION: &str = env!("CARGO_PKG_VERSION");'; t=(src/'src/lib.rs').read_text(); assert a in t
    f.write_text(t.replace(a,f'pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-{v}");'))
if not (D/'store').exists():
    (D/'store').mkdir(); w,h=checkout(0); b=list(bins.values())[0]; print('fill',build(b,w,h),size(w),flush=True)
k=0
for l,b in bins.items():
    for how in ('same graph','resolved again'):
        k+=1; w,h=checkout(0 if how=='same graph' else f'{l}{k}'); edit(w,'leaf'+str(k)); r=build(b,w,h); print(l,how,'first edit %d %.1fs'%r[:2],r[2],size(w),flush=True)
        edit(w,'next'+str(k)); r=build(b,w,h); print(l,how,'next edit %d %.1fs'%r[:2],r[2],flush=True)
print('LVDONE')
