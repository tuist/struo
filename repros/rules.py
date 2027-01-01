"""Built-in rules from a warm cache in a fresh checkout, and with an old build on disk. usage: rules.py LABEL=BIN..."""
from pathlib import Path
import tempfile, os, subprocess, sys, json, shutil
EX=Path('/dev/shm/fm/crates/struo-frontend/prelude/examples')
INFRA='''use_infrastructure(cache = {'provider': 'shared'})
infrastructure(name = 'shared', kind = 'object_store', url = 'file://%s/store')
'''
def run(b,root,home,*a):
    env=dict(os.environ,HOME=str(home),XDG_CACHE_HOME=str(home/'cache'),XDG_STATE_HOME=str(home/'state'),STRUO_CHANGE_TRACKER='0',MISE_DATA_DIR='/home/user/.local/share/mise',NX_DAEMON='false')
    for k in ('STRUO_CACHE_PROVIDER','TUIST_TOKEN'): env.pop(k,None)
    env['PATH']=NODE+':'+env['PATH']
    try: p=subprocess.run([b,'build',*a],cwd=root,env=env,capture_output=True,text=True,timeout=150)
    except subprocess.TimeoutExpired: return 'TIMEOUT'
    return 'ok' if p.returncode==0 else 'FAIL '+next((l.strip() for l in (p.stderr+p.stdout).splitlines() if 'ENOENT' in l or 'rror:' in l or l.startswith('struo:')),(p.stderr+p.stdout)[:300])[:260]
NODE=os.path.dirname(subprocess.run(['mise','which','node'],capture_output=True,text=True,cwd='/workspace/amp/repo').stdout.strip() or '/usr/bin/node')
def put(root,files):
    for k,v in files.items():
        (root/k).parent.mkdir(parents=True,exist_ok=True); (root/k).write_text(v)
def oci(root,d,label,ann):
    shutil.copy(EX/'oci-import/base.oci.tar',root/'base.oci.tar')
    put(root,{'data.txt':'hi\n','struo.star':INFRA%d+f'''
oci_import(name='base',archive='base.oci.tar')
oci_layer(name='layer',srcs=['data.txt'])
oci_image(name='plain',dependencies={{'layers':['layer']}},os='linux',architecture='amd64',labels={{'v':'{label}'}})
oci_image(name='image',os='linux',architecture='arm64',dependencies={{'base':['base'],'layers':['layer']}},labels={{'v':'{label}'}})
oci_index(name='index',dependencies={{'images':['image']}},annotations={{'v':'{ann}'}})
'''})
def task(i,dirn,cmd,outs,deps=[]):
    p,n=i.rsplit('#',1)
    return {"taskId":i,"package":p,"task":n,"directory":dirn,"command":cmd,"dependencies":deps,"resolvedTaskDefinition":{"outputs":outs,"cache":True,"persistent":False},"environmentVariables":{"specified":{"env":[],"passThroughEnv":None},"configured":[],"inferred":[],"passthrough":None}}
LIBJS="const fs=require('fs');fs.mkdirSync('dist',{recursive:true});fs.writeFileSync('dist/v.txt',fs.readFileSync('src.txt'))\n"
APPJS="const fs=require('fs');fs.mkdirSync('dist',{recursive:true});fs.writeFileSync('dist/o.txt',fs.readFileSync('../lib/dist/v.txt','utf8').trim()+' '+fs.readFileSync('src.txt','utf8').trim())\n"
def turbo(root,d,lib,app):
    g={"packages":[{"name":"app","path":"app","allDependencies":{"items":[{"name":"lib"}]}},{"name":"lib","path":"lib","allDependencies":{"items":[]}}],"dry":{"tasks":[task("app#build","app","node b.js",["dist/**"],["lib#build"]),task("lib#build","lib","node b.js",["dist/**"])]}}
    put(root,{'struo.star':INFRA%d+"turbo_workspace(name='turbo',graph_file='graph.json')\n",'graph.json':json.dumps(g),'package.json':'{"name":"root","private":true}','.gitignore':'dist\n','app/package.json':'{"name":"app"}','lib/package.json':'{"name":"lib"}','app/b.js':APPJS,'lib/b.js':LIBJS,'app/src.txt':app,'lib/src.txt':lib})
def nx(root,d,lib,app):
    def t(n,deps): return {"type":"lib","data":{"root":n,"targets":{"build":{"executor":"nx:run-commands","options":{"command":"node b.js","cwd":n},"outputs":["{projectRoot}/dist"],"dependsOn":deps}}}}
    g={"nodes":{"app":t("app",["^build"]),"lib":t("lib",[])},"dependencies":{"app":[{"source":"app","target":"lib","type":"static"}],"lib":[]}}
    put(root,{'struo.star':INFRA%d+"nx_workspace(name='nx',graph_file='graph.json')\n",'graph.json':json.dumps(g),'nx.json':'{}','package.json':'{"name":"root","private":true}','.gitignore':'dist\n','app/b.js':APPJS,'lib/b.js':LIBJS,'app/src.txt':app,'lib/src.txt':lib})
def show(*a): print(*a,flush=True)
only=os.environ.get('ONLY','oci turbo nx').split()
for spec in sys.argv[1:]:
    label,b=spec.split('=')
    if 'oci' in only:
      for target,args in [('plain',('2','1')),('image',('2','1')),('index',('1','2'))]:
        with tempfile.TemporaryDirectory(dir='/dev/shm') as t:
            d=Path(t); (d/'store').mkdir(); r=[]
            for n,a in enumerate([('1','1'),args]):
                root=d/f'c{n}'; root.mkdir(); home=d/f'h{n}'; home.mkdir(); oci(root,d,*a); r.append(run(b,root,home,target))
            show(f'{label:7} oci {target:6} first={r[0]} fresh={r[1]}')
    for name,make,t_ in [('turbo',turbo,'app__build'),('nx',nx,'app__build')]:
        if name not in only: continue
        for case in ('fresh','old build on disk'):
          with tempfile.TemporaryDirectory(dir='/dev/shm') as t:
            d=Path(t); (d/'store').mkdir(); r=[]
            c0,c1=d/'c0',d/'c1'; h0,h1=d/'h0',d/'h1'
            for p in (c0,c1,h0,h1): p.mkdir()
            if case!='fresh': make(c1,d,'lib1','app1'); r.append(run(b,c1,h1,t_))
            make(c0,d,'lib2','app1'); r.append(run(b,c0,h0,t_))
            make(c1,d,'lib2','app2'); r.append(run(b,c1,h1,t_))
            o=c1/'app/dist/o.txt'; got=o.read_text() if o.exists() else 'nothing'
            show(f'{label:7} {name:5} {case:18} {r} app={got!r} '+('RIGHT' if got=='lib2 app2' else 'WRONG'))
