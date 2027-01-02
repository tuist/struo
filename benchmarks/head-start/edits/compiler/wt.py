import os,time,subprocess,sys
D='/workspace/wtest'; os.makedirs(D,exist_ok=True); buf=os.urandom(1<<20)
def w(size,total=1700<<20):
    p=D+'/f'; 
    if os.path.exists(p): os.remove(p)
    os.sync(); time.sleep(1); b=buf[:size]; t=time.time(); f=os.open(p,os.O_CREAT|os.O_WRONLY)
    for _ in range(total//size): os.write(f,b)
    os.close(f); return round(time.time()-t,2)
import ctypes
libc=ctypes.CDLL(None)
for size in (8192,65536,1<<20):
    print(size,'no watch',[w(size) for _ in range(3)],flush=True)
    i=libc.inotify_init(); libc.inotify_add_watch(i,D.encode(),0x3ee)
    pid=os.fork()
    if pid==0:
        n=0
        while True: n+=len(os.read(i,1<<16))
    print(size,'watched ',[w(size) for _ in range(3)],flush=True)
    os.kill(pid,9); os.waitpid(pid,0); os.close(i)
