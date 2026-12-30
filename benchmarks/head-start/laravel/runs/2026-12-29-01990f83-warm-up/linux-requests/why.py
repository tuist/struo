from lab import *
for seeder in ('main',):
  seed(seeder)
  for b in ('main',):
    lg=f'{S}/why.jsonl'
    if os.path.exists(lg): os.remove(lg)
    ps=serve(lg,0,0); w=fresh(); build(b,w,**X)
    for i in (1,2):
        version(w,f'q{i}'); idle(w)
        if i==2: subprocess.run(f'rm -f {L}/c/state/struo/logs/*',shell=True)
        n=len(rlog(lg)); t=build(b,w,**X,**({'STRUO_LOG':'trace'} if i==2 else {})); time.sleep(.5); print(b,'edit',i,t,build.out,show(rlog(lg)[n:]),flush=True)
    subprocess.run(f'cat {L}/c/state/struo/logs/*.log > {B}/why-{b}.log',shell=True); end(ps)
print('done')
