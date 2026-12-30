from lab import *
seed('main')
for b in ('new',):
    lg=f'{S}/mism3.jsonl'
    if os.path.exists(lg): os.remove(lg)
    ps=serve(lg,50,200); w=fresh(); n=0
    disk=lambda: len([f for r,_,fs in os.walk(w+'/.struo/out') for f in fs if f.endswith(('.rlib','.rmeta'))])
    def step(name,**x):
        global n
        t=build(b,w,**X,**x); r=f'{w}/{WU}/requests'; k=len(os.listdir(r)) if os.path.isdir(r) else 0; a=os.path.exists(f'{w}/{WU}/active'); time.sleep(.5); q=rlog(lg); print(name,t,build.out,show(q[n:]),'libs',disk(),'requests',k,'active',a,'idle',idle(w),flush=True); n=len(q)
    step('unchanged',STRUO_LOG='debug'); subprocess.run(f'cat {L}/c/state/struo/logs/*.log > {B}/mism3.log',shell=True)
    for i in (1,2,3): version(w,f'q{i}'); step(f'edit {i}',**({'STRUO_LOG':'debug'} if i==1 else {}))
    end(ps)
print('done')
