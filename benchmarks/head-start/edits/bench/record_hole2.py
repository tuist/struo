"""Replace a large output right after Struo hashed it, while the same step still handles a second one. Does a reader's result get kept under the old key?"""
import glob,json,os,pathlib,subprocess,sys,tempfile,time
P=pathlib.Path; B,label=sys.argv[1:3]
DEFS='''
def _make(ctx):
    dir = ctx["build_dir"]; state = None
    if local_execution_state_enabled(optional = True):
        state = local_execution_state("hole.v1", [ctx["label"]["name"]], "v1", 1024, output_dir = dir)
    run_action(argv = ["/bin/sh", "-c", "s=$(cat src); [ -z \\"$3\\" ] || echo $s > \\"$3/history\\"; yes $s | head -c 70000000 > \\"$1\\"; yes $s | head -c 400000000 > \\"$2\\"", "sh", dir + "/a", dir + "/b"], inputs = ["src"], outputs = [dir + "/a", dir + "/b"], create_dirs = [dir], local_state = state, local_args = [state["path"]] if state else [])
    return {"lib": dir + "/a"}
def _use(ctx):
    dst = declare_output("answer"); lib = ctx["deps"][0]["lib"]
    run_action(argv = ["/bin/sh", "-c", 'head -c 5 "$1" > "$2"', "sh", lib, dst], inputs = [lib], outputs = [dst])
    return {}
make = target_kind(providers = ["lib"], verbs = [verb("build", ["default"])], impl = _make)
use = target_kind(deps = [dep("deps", ["lib"])], verbs = [verb("build", ["default"])], impl = _use)
'''
for k in range(3):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True, dir='/dev/shm') as t:
        root=P(t)/'w'; home=P(t)/'h'; root.mkdir(); home.mkdir()
        env={'PATH':os.environ['PATH'],'HOME':str(home),'XDG_CACHE_HOME':str(home/'cache'),'XDG_STATE_HOME':str(home/'state'),'STRUO_CACHE_PROVIDER':'local','STRUO_CHANGE_TRACKER':'0'}
        (root/'defs.star').write_text(DEFS); (root/'struo.star').write_text('load("defs.star","make","use")\nmodules(paths=["defs.star"])\nmake(name="lib")\nuse(name="app",deps=["./lib"])\n')
        lib=root/'.struo/out/lib/a'; out=root/'.struo/out/app/answer'
        start=lambda: subprocess.Popen([B,'--format','json','build','app'],cwd=root,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        def done(c):
            o,e=c.communicate(timeout=120); return out.read_text() if c.returncode==0 else 'FAILED '+('input changed' if 'changed during' in e else e[-200:])
        (root/'src').write_text('Zeros'); done(start())
        (root/'src').write_text('First'); before=set(glob.glob(str(home/'state/struo/logs/*'))); c=start(); hit=None
        while c.poll() is None and not hit:
            for f in set(glob.glob(str(home/'state/struo/logs/*')))-before:
                for l in open(f,errors='replace'):
                    if 'left a local output to store later' in l or ('additional_reservations' in l and '"output_bytes":"400000000"' in l) or ('additional_reservations' in l and '"output_bytes":400000000' in l): hit=l[:40]
            time.sleep(.002)
        if hit:
            with open(lib,'r+b') as f: f.write(b'Other')
        log=[('replaced',bool(hit)),('build',done(c))]
        out.unlink(missing_ok=True); log.append(('next',done(start())))
        (root/'src').write_text('Zeros'); done(start()); (root/'src').write_text('First'); log.append(('undo',done(start())))
        print(label,log,'WRONG' if 'Other' in str(log) else 'ok',flush=True)
