"""Random edits, waits and overlapping builds; every program must print what its sources say."""
import random,threading
from lab import *
random.seed(7); N=int(sys.argv[1]); APP='cargo_app_bin_app'
wipe(); w=L+'/w'
for d in('app/src','lib/src','macros/src'): os.makedirs(f'{w}/{d}')
heavy='\n'.join(f'#[inline(never)] pub fn f{i}(x: u64) -> String {{ let v: Vec<u64> = (0..x).map(|y| y ^ {i}).collect(); format!("{{:?}}{{}}", v, x.wrapping_mul({i})) }}' for i in range(6000))
F={'Cargo.toml':'[workspace]\nmembers = ["app","lib","macros"]\nresolver = "2"\n',
'app/Cargo.toml':'[package]\nname="app"\nversion="0.1.0"\nedition="2021"\n[dependencies]\nlib={path="../lib"}\nmacros={path="../macros"}\n',
'lib/Cargo.toml':'[package]\nname="lib"\nversion="0.1.0"\nedition="2021"\n','macros/Cargo.toml':'[package]\nname="macros"\nversion="0.1.0"\nedition="2021"\n[lib]\nproc-macro=true\n'}
v=dict(app=0,lib=0,macros=0,text=0)
def write(k):
    p,s={'app':('app/src/main.rs',f'fn main() {{ println!("{{}} {{}} {{}} {{}}", {v["app"]}, lib::value(), macros::n!(), lib::text()); }}\n'),
    'lib':('lib/src/lib.rs',heavy+f'\n#[inline] pub fn value() -> u32 {{ {v["lib"]} }}\npub fn text() -> &\'static str {{ include_str!("text").trim() }}\n'),
    'macros':('macros/src/lib.rs',f'use proc_macro::TokenStream;\n#[proc_macro] pub fn n(_: TokenStream) -> TokenStream {{ "{v["macros"]}".parse().unwrap() }}\n'),
    'text':('lib/src/text',f't{v["text"]}\n')}[k]
    open(f'{w}/{p}','w').write(s)
for p,s in F.items(): open(f'{w}/{p}','w').write(s)
for k in v: write(k)
subprocess.run(['cargo','generate-lockfile','--offline'],cwd=w,env=env(),check=True,stderr=subprocess.DEVNULL); subprocess.run('git init -q',shell=True,cwd=w)
def go(): return subprocess.run([BIN['new'],'build',APP],cwd=w,env=env(),stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=120)
act=lambda: os.path.exists(f'{w}/{WU}/active')
hit=bad=fail=over=0; slow=0
for i in range(N):
    for k in random.sample(list(v),random.randint(1,2)): v[k]+=random.choice([1,1,1,-1]) if v[k] else 1; write(k)
    if random.random()<.25: shutil.rmtree(w+'/.struo/local-execution-state',ignore_errors=True) if not act() else None
    hit+=act(); s=time.monotonic(); rs=[]
    if random.random()<.35:
        over+=1; ts=[threading.Thread(target=lambda: (time.sleep(random.random()*.5),rs.append(go()))) for _ in range(2)]; [t.start() for t in ts]; [t.join() for t in ts]
    else: rs=[go()]
    slow=max(slow,time.monotonic()-s)
    if any(r.returncode for r in rs): fail+=1; print('FAILED',i,[r.stdout[-700:] for r in rs if r.returncode])
    got=subprocess.run([f'{w}/.struo/out/{APP}/app'],capture_output=True,text=True).stdout.strip(); want=f'{v["app"]} {v["lib"]} {v["macros"]} t{v["text"]}'
    if got!=want: bad+=1; print('WRONG',i,got,'wanted',want)
    time.sleep(random.choice([0,.3,1.1,1.6,2.2,3.0]))
print(f'{N} rounds, {over} with two builds at once, {hit} started during a warm-up, wrong {bad}, failed {fail}, slowest {slow:.1f} s'); print('idle',idle(w))
