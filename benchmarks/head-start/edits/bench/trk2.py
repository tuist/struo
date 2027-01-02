import os,sys,time,subprocess,statistics as st,collections,glob,json
W='/workspace/'; R='/rust/examples/demo/src/lib.rs'; root=W+'w-ship'
orig=subprocess.check_output(['git','show','HEAD:'+R[1:]],cwd=W+'w').decode(); k=int(time.time())%100000
H=W+'home-ship'
def idle():
    while subprocess.run(['pgrep','-f','__warm-up'],stdout=subprocess.DEVNULL).returncode==0: time.sleep(.5)
def run(tr):
    global k; k+=1; open(root+R,'w').write(orig+'\npub fn bench_probe() -> u64 { %d }\n'%(k*7919))
    env=dict(os.environ,HOME=H); env.pop('CI',None)
    if not tr: env['STRUO_CHANGE_TRACKER']='0'
    t=time.time(); p=subprocess.run(['taskset','-c','0-3',W+'struo-ship','build','cargo_halogen_demo','--format','json'],cwd=root,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True); d=time.time()-t
    assert p.returncode==0,p.stdout[-900:]
    for f in sorted(glob.glob(H+'/.local/state/struo/logs/*.log'),key=os.path.getmtime)[-4:][::-1]:
        for l in open(f):
            if 'local command finished' in l: return round(d,2),json.loads(l)['fields']['duration_ms']
def killtracker():
    subprocess.run(['pkill','-f','struo-ship.*(track|watch|daemon)'])
def procs(): return subprocess.run("ps -eo pid,etimes,time,args | grep struo-ship | grep -v grep | cut -c1-140",shell=True,capture_output=True,text=True).stdout
print(procs(),flush=True)
run(True); idle(); run(True); idle(); print(procs())
for r in range(8):
    for tr in ((True,False) if r%2 else (False,True)):
        if not tr: subprocess.run(['pkill','-f','tracker-v2.*w-ship']); time.sleep(1)
        run(tr); idle(); time.sleep(5); x=run(tr); n=subprocess.run(['pgrep','-fc','tracker-v2.*w-ship'],capture_output=True,text=True).stdout.strip(); idle(); print('alive',n,'tracker' if tr else 'none',x,flush=True)
print('TRKDONE')
