from lab import *
D=L+'/demand'; seed('main'); lg=f'{S}/who.jsonl'; ps=serve(lg,0,0); w=fresh(); open(D,'w').write('4')
build('new',w,**X,STRUO_TEST_WARM_UP_DEMAND=D); r=f'{w}/{WU}/requests'
names=[]
for f in os.listdir(r):
    d=json.load(open(f'{r}/{f}')); names.append(d['outputs'][0])
print(len(names),'requests:',sorted(names)); ins=None
built=os.listdir(f'{w}/.struo/local-execution-state/built'); print('steps resolved',len(built))
end(ps); print('done')
