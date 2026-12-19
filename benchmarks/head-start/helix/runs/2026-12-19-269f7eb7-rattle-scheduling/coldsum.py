import json,sys,statistics as st
rows=json.load(open(sys.argv[1])); base=sys.argv[2]
routes=list(dict.fromkeys(r['route'] for r in rows))
by={rt:{r['round']:r['seconds'] for r in rows if r['route']==rt and r['exit']==0} for rt in routes}
for rt in routes:
    v=list(by[rt].values())
    pr=[by[rt][k]/by[base][k] for k in by[rt] if k in by[base]]
    print(f"{rt:8s} n={len(v)} med={st.median(v):.3f} [{min(v):.3f}-{max(v):.3f}] paired/{base}={st.median(pr):.3f} {[round(x,3) for x in pr]}")
print('versions', {r['version'] for r in rows}, 'max steal', max(r.get('steal',0) for r in rows))
