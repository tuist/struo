"""usage: probe4.py LABEL=BIN... How the folder reaches the step: argv, env, argfile, or a response file another step wrote. A step gets -I of a dependency's folder but never declares the header in it. Warm cache, fresh checkout. usage: probe2.py BIN"""
from pathlib import Path
import tempfile, time, os, subprocess, sys
BODY='''
def make(ctx):
    header = declare_output("value.h")
    write_path(header, "#define VALUE 42\\n")
    return {"dir":ctx["build_dir"],"name":ctx["label"]["name"],"header":header}
def compile(ctx):
    lib = ctx["deps"][0]
    out = declare_output("value.txt")
STEP    return {}
lib = target_kind(providers = ["lib"], verbs = [verb("build", ["default"])], impl = make)
client = target_kind(deps = [dep("deps", ["lib"])], providers = ["product"], verbs = [verb("build", ["default"])], impl = compile)
'''
DEFER='''
def seed(ctx):
    return {"roots": ["./app"], "deferred": [defer_graph(key = "discover", after = [], implementation = "define", promises = {"app": "client"})]}
def define(ctx):
    return {"targets": [{"name": "lib", "kind": "lib"}, {"name": "app", "kind": "client", "deps": ["./lib"]}]}
project = target_kind(deps = [dep("deps", ["product"])], verbs = [verb("build", ["default"])], resolver = seed)
'''
CC='["/usr/bin/cc", "-E", "-P", '
TAIL='outputs = [out], stdout = out, sandbox = "off")\n'
STEP={
'argv': '    run_action(argv = '+CC+'"-I", lib["dir"], "main.c"], inputs = ["main.c"], '+TAIL,
'env': '    run_action(argv = '+CC+'"main.c"], env = {"CPATH": lib["dir"]}, inputs = ["main.c"], '+TAIL,
'argfile': '    run_action(argv = '+CC+'cmd_args(["-I" + lib["dir"]], use_arg_file = {"path": ctx["build_dir"] + "/args.rsp", "arg_format": "@{}"}), "main.c"], inputs = ["main.c"], '+TAIL,
'hidden': '    rsp = declare_output("flags.rsp")\n    run_action(argv = ["/bin/sh", "-c", "printf %s-I%s/%s \\"\\" .struo out/$1 > $2", "sh", ctx["deps"][0]["name"], rsp], outputs = [rsp])\n    run_action(argv = '+CC+'"@" + rsp, "main.c"], inputs = ["main.c", rsp], '+TAIL,
}
for spec in sys.argv[1:]:
 label,BIN=spec.split('=')
 for mode in os.environ.get('MODES','argv env argfile hidden').split():
  for graph in ['static','deferred, same rules','deferred, rules changed']:
   for declared in [False]:
    with tempfile.TemporaryDirectory(dir='/dev/shm') as temp:
      d=Path(temp); (d/'store').mkdir(); res=[]
      for n in range(2):
          root=d/str(n); root.mkdir(); defer=graph!='static'
          (root/'rules.star').write_text(BODY.replace('STEP',STEP[mode])+(DEFER if defer else '')+('\n# '+str(n) if 'changed' in graph else ''))
          (root/'main.c').write_text('#include <value.h>\nVALUE + '+str(n)+'\n')
          (root/'struo.star').write_text(f'''load('rules.star', {"'project'" if defer else "'lib','client'"})
use_infrastructure(cache = {{'provider': 'shared'}})
infrastructure(name = 'shared', kind = 'object_store', url = 'file://{d}/store')
modules(paths = ['rules.star'])
'''+("project(name = 'root')\n" if defer else "lib(name='lib')\nclient(name='app',deps=['./lib'])\n"))
          env=dict(os.environ,HOME=str(root),XDG_CACHE_HOME=str(root/'cache'),STRUO_CHANGE_TRACKER='0');env.pop('STRUO_CACHE_PROVIDER',None);env.pop('TUIST_TOKEN',None)
          p=subprocess.run([BIN,'build','app'],cwd=root,env=env,stdin=subprocess.DEVNULL,capture_output=True,text=True,timeout=40)
          if p.returncode and os.environ.get('SHOW'): print(p.stderr[-1800:])
          res.append('ok' if p.returncode==0 and '+ '+str(n) in (root/'.struo/out/app/value.txt').read_text() else 'FAIL '+('missing header' if 'value.h' in p.stderr else p.stderr[-300:]))
      print(f'{label:5} {mode:8} {graph:24} first={res[0]:4} fresh checkout={res[1]}',flush=True)
