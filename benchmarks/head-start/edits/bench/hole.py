"""Overwrite the start of a step's output at a set time after the command wrote it. How long can that go unnoticed and leave a wrong saved result?
usage: hole.py SHAPE REPS LABEL=BIN ..."""
import os,pathlib,shutil,subprocess,sys,time,collections
P=pathlib.Path; shape,reps=sys.argv[1],int(sys.argv[2]); bins=dict(x.split('=') for x in sys.argv[3:])
BODY=P('/workspace/hole/body'); R=P('/workspace/hole')
DEFS='''
def _make(ctx):
    dir = ctx["build_dir"]; state = None
    if local_execution_state_enabled(optional = True):
        state = local_execution_state("hole.v1", [ctx["label"]["name"]], "v1", 1024, output_dir = dir)
    run_action(argv = ["/bin/sh", "-c", """s=$(cat src); [ -z "$3" ] || echo $s > "$3/history"; { printf %s "$s"; BODYCMD; } > "$1"; [ SHAPE = one ] && echo x > "$2" || { printf %s "$s"; cat BODY; } > "$2"; : > MARK""", "sh", dir + "/a", dir + "/b"], inputs = ["src"], outputs = [dir + "/a", dir + "/b"], create_dirs = [dir], local_state = state, local_args = [state["path"]] if state else [])
    return {"lib": dir + "/a"}
def _use(ctx):
    dst = declare_output("answer"); lib = ctx["deps"][0]["lib"]
    run_action(argv = ["/bin/sh", "-c", 'head -c 5 "$1" > "$2"', "sh", lib, dst], inputs = [lib], outputs = [dst])
    return {}
make = target_kind(providers = ["lib"], verbs = [verb("build", ["default"])], impl = _make)
use = target_kind(deps = [dep("deps", ["lib"])], verbs = [verb("build", ["default"])], impl = _use)
'''
class W:
    def __init__(s,label,b):
        s.b=b; s.root=R/label; s.home=R/(label+'-h'); s.reset()
    def reset(s):
        for d in (s.root,s.home): shutil.rmtree(d,ignore_errors=True); d.mkdir(parents=True)
        s.mark=s.root.parent/(s.root.name+'-mark')
        body='head -c 70000000 '+str(BODY) if shape=='two' else 'cat '+str(BODY)
        (s.root/'defs.star').write_text(DEFS.replace('BODYCMD',body).replace('SHAPE',shape).replace('BODY',str(BODY)).replace('MARK',str(s.mark)))
        (s.root/'struo.star').write_text('load("defs.star","make","use")\nmodules(paths=["defs.star"])\nmake(name="lib")\nuse(name="app",deps=["./lib"])\n')
        s.lib=s.root/'.struo/out/lib/a'; s.out=s.root/'.struo/out/app/answer'; s.build('Zeros')
    def start(s):
        env={'PATH':os.environ['PATH'],'HOME':str(s.home),'STRUO_CACHE_PROVIDER':'local','STRUO_CHANGE_TRACKER':'0'}
        return subprocess.Popen(['taskset','-c','0-3',s.b,'--format','json','build','app'],cwd=s.root,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    def done(s,c):
        o,e=c.communicate(timeout=120); return s.out.read_text() if c.returncode==0 else ('NOTICED' if 'changed during' in e else 'ERR '+e[-200:])
    def build(s,v): (s.root/'src').write_text(v); return s.done(s.start())
    def trial(s,v,ms):
        (s.root/'src').write_text(v); s.mark.unlink(missing_ok=True); c=s.start()
        while not s.mark.exists() and c.poll() is None: time.sleep(.0005)
        t=time.time(); time.sleep(ms/1000); late=c.poll() is not None
        with open(s.lib,'r+b') as f: f.write(b'Other')
        first=s.done(c); s.out.unlink(missing_ok=True); s.done(s.start()); s.build('Zeros'); undo=s.build(v); head=open(s.lib,'rb').read(5).decode()
        if undo==v: k='noticed' if first=='NOTICED' else 'right'
        elif undo=='Other' and head=='Other': k='captured'      # replaced before Struo looked at it
        elif undo=='Other': k='WRONG'
        else: k='?'+undo
        return k+('*' if late else '')
ws={l:W(l,b) for l,b in bins.items()}; res={l:collections.defaultdict(collections.Counter) for l in bins}
T=[0,10,25,50,75,100,150,200,250,300,400,500,600,700,800,1000,1200,1500]; n=0
for r in range(reps):
    for i,ms in enumerate(T):
        for l in (list(ws) if (r+i)%2 else list(ws)[::-1]):
            n+=1; res[l][ms][ws[l].trial('T%04d'%n,ms)]+=1
            if n%12==0: ws[l].reset()
    for l in ws: print(shape,'rep',r+1,l,{ms:dict(c) for ms,c in res[l].items()},flush=True)
    for w in ws.values(): w.reset()
print('HOLEDONE',shape,flush=True)
