import json,sys,datetime,re
def ts(j): return datetime.datetime.fromisoformat(j['timestamp'].replace('Z','+00:00')).timestamp()
M={}
for l in open(sys.argv[1]):
    try: j=json.loads(l)
    except: continue
    m=j['fields'].get('message','')
    if m in('spawning local command','local command finished'): M[m]=ts(j)
a=M['spawning local command']; b=M['local command finished']; print('finished +%.3f'%(b-a))
pid=None
for l in open(sys.argv[2]):
    p=l.split(None,2)
    if 'execve' in l and '"/usr/bin/sh"' in l: pid=p[0]
    t=float(p[1])
    if a-.005<t<b+.01 and (p[0]==pid or 'wait' in l or 'kill' in l or 'exit' in l): print('  ','*' if p[0]==pid else ' ',p[0],'%.3f'%(t-a),p[2][:100].strip())
