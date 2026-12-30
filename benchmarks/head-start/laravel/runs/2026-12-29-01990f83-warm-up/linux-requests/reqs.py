from lab import *
b=sys.argv[1]; seed(b); lg=f'{S}/reqs-{b}.jsonl'
if os.path.exists(lg): os.remove(lg)
ps=serve(lg,50,200); w=fresh(); seen=0; per={}
for k,name in enumerate(['unchanged','edit1','edit2','edit3','edit4','noop']):
    if name.startswith('edit'): version(w,name)
    t=build(b,w,**X,**({'STRUO_LOG':'debug'} if name=='edit4' else {})); time.sleep(1); n=rlog(lg); q=n[seen:]; seen=len(n); per[name]=[x['path'] for x in q]
    print(name,t,build.out,show(q),'idle',idle(w),flush=True)
end(ps); json.dump(per,open(f'{B}/reqs-{b}.json','w'))
a=per['edit2'];c=per['edit3']; print('edit2',len(a),'edit3',len(c),'same paths',len(set(a)&set(c)),'dups within',len(c)-len(set(c)))
print(Counter(re.sub(r'[0-9a-f]{16,}','#',p) for p in c)); print('done')
