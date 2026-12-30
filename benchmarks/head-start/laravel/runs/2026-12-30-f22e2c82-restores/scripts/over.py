"""A server with fewer connections than one client asks for."""
from lab import *
BIN.update(exp=B+'/struo-exp'); shutil.rmtree(S+'/data',ignore_errors=True)
def srv(mem): p=subprocess.Popen([BIN['exp'],'--memory-limit',mem,'cache','serve','--listen',f'127.0.0.1:{PORT+1}','--data-dir',S+'/data','--token-file',S+'/cred.json','--max-size','16GiB'],stdout=open(S+'/log','a'),stderr=subprocess.STDOUT); time.sleep(2); return p
p=srv('512MiB'); w=fresh(); print('seed',build('exp',w,STRUO_WARM_UP='0',**X),flush=True); time.sleep(2); p.terminate(); p.wait()
for mem in ('512MiB','3MiB'):
    for n in (8,32,64):
        p=srv(mem); w=fresh(); s=time.monotonic(); r=subprocess.run([BIN['exp'],'build',T],cwd=w,env=env(STRUO_EXP_TRANSFERS=str(n),**X),stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True)
        print(mem,n,'exit',r.returncode,round((time.monotonic()-s)*1000),'alive',p.poll() is None,r.stdout.strip().splitlines()[-4:],flush=True); p.terminate(); p.wait()
wipe(); print('OVER DONE')
