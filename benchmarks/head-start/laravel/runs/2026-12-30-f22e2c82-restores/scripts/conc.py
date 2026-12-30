"""How many HTTP cache requests at once. Usage: conc.py rounds"""
from lab import *
BIN.update(old=B+'/struo-relbase',exp=B+'/struo-exp')
def mk(b,n): seed(b); shutil.rmtree(f'{S}/{n}',ignore_errors=True); os.rename(S+'/data',f'{S}/{n}')
mk('exp','same'); mk('old','other'); K=[8,16,32,64]
for r in range(1,int(sys.argv[1])+1):
  for rtt in (50,10):
    k=(r-1)%4
    for n in K[k:]+K[:k]:
      o={'round':r,'rtt':rtt,'n':n}; Y=dict(X,STRUO_EXP_TRANSFERS=str(n))
      for sd in ('same','other'):
        shutil.rmtree(S+'/data',ignore_errors=True); shutil.copytree(f'{S}/{sd}',S+'/data'); lg=S+'/x.jsonl'
        if os.path.exists(lg): os.remove(lg)
        ps=serve(lg,rtt,200); w=fresh(); o[sd]=build('exp',w,**Y)
        if sd=='same': time.sleep(1); version(w,'a'); o['edit']=build('exp',w,**Y)
        q=rlog(lg); o[sd+'_conns']=len({x['conn'] for x in q}); o[sd+'_bad']=sum(x['status'] not in (200,204,404) for x in q); end(ps)
      print(json.dumps(o),flush=True)
wipe(); print('CONC DONE')
