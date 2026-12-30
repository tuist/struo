import json,sys
for l in open(sys.argv[1]):
    if l.startswith('{'):
        d=json.loads(l); print(d['round'],d['binary'],'|',' | '.join(f"{s['step']} {s['ms']} {sum(s['requests'].values())}r {s['down_mb']}MB st{s['steal']}" for s in d['steps']))
    elif 'DONE' in l or 'Error' in l or 'FAILED' in l: print(l.strip())
