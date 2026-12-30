"""Restore a cache another Struo version filled, before and after. Usage: mm2.py rounds"""
from lab import *
BIN.update(old=B+'/struo-relbase',cover=B+'/struo-cover',lazy=B+'/struo-lazy')
seed('old'); shutil.rmtree(S+'/seed',ignore_errors=True); os.rename(S+'/data',S+'/seed')
for r in range(1,int(sys.argv[1])+1):
    for b in (['cover','lazy'] if r%2 else ['lazy','cover']):
        shutil.rmtree(S+'/data',ignore_errors=True); shutil.copytree(S+'/seed',S+'/data'); lg=S+'/mm.jsonl'
        if os.path.exists(lg): os.remove(lg)
        ps=serve(lg,50,200); w=fresh(); out={'round':r,'bin':b}
        t0=time.time()*1000; out['restore']=build(b,w,**X); q=rlog(lg); out['requests']=show(q)
        out['hash']=subprocess.run("find .struo/out/cargo_laravel_rust -name '*.rlib' | xargs sha256sum | cut -c1-16",shell=True,cwd=w,capture_output=True,text=True).stdout.split()
        out['seconds']=[round(sum(x['down'] for x in q if (x['t']-t0)//1000==s)/1e6,1) for s in range(int(out['restore']//1000)+1)]
        time.sleep(1); idle(w); out['disk_mb']=int(subprocess.run(['du','-sm','.struo/out'],cwd=w,capture_output=True,text=True).stdout.split()[0]); out['edits']=[]
        for i in range(3):
            n=len(rlog(lg)); version(w,f'm{i}'); t=build(b,w,**X); out['edits'].append([t,len(rlog(lg))-n,round(sum(x['down'] for x in rlog(lg)[n:])/1e6,1)])
        print(json.dumps(out),flush=True); end(ps); wipe()
print('MM2 DONE',flush=True)
