import json,sys,os,glob,datetime
for h in sys.argv[2:]:
    rows=[]
    for f in sorted(glob.glob('/workspace/home-%s/.local/state/struo/logs/*.log'%h),key=os.path.getmtime)[-int(sys.argv[1]):]:
        if os.path.getsize(f)>900000: continue
        r={};t=[];last=None
        for l in open(f):
            try:j=json.loads(l)
            except:continue
            m=j['fields'];t.append(datetime.datetime.fromisoformat(j['timestamp'].replace('Z','+00:00')));g=m.get('message','')
            if g.startswith('prepared declared'): r['setup']=m['setup_ms'];r['at']=round((t[-1]-t[0]).total_seconds(),2)
            if g=='local command finished': r['rustc']=m['duration_ms'];last=t[-1]
        if last: r['after']=round((t[-1]-last).total_seconds(),2); rows.append((t[0].strftime('%T'),round((t[-1]-t[0]).total_seconds(),2),r))
    print(h); [print(' ',*x) for x in rows]
