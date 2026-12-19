import json,glob,sys
def load(d):
    acts={}; outs={}
    for f in glob.glob(d+'/*.log'):
        for l in open(f):
            e=json.loads(l); fl=e['fields']; m=fl.get('message')
            if m=='completed cacheable declared graph action': acts[fl['identifier']]=fl['action_digest']
            if m and 'output' in m and fl.get('digest') and fl.get('path'): outs[fl['path']]=fl['digest']
    return acts,outs
a1,o1=load(sys.argv[1]); a2,o2=load(sys.argv[2])
da=[k for k in a1 if k in a2 and a1[k]!=a2[k]]; do=[k for k in o1 if k in o2 and o1[k]!=o2[k]]
print(sys.argv[1],'vs',sys.argv[2],': actions',len(a1),len(a2),'common',len(set(a1)&set(a2)),'differ',len(da),'| outputs',len(o1),len(o2),'common',len(set(o1)&set(o2)),'differ',len(do))
for k in (da+do)[:5]: print('  ',k)
