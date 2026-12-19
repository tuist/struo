import json,sys,statistics as st
rows=json.load(open(sys.argv[1]))
routes=sorted({r['route'] for r in rows}, key=lambda r:(r!='cargo',r))
scen=sorted({r.get('scenario') for r in rows if r.get('scenario')})
for s in scen:
    by={rt:{r['round']:r['seconds'] for r in rows if r.get('scenario')==s and r['route']==rt and r['exit']==0} for rt in routes}
    line=[f"{s}:"]
    for rt in routes:
        v=list(by[rt].values()); line.append(f"{rt} n={len(v)} med={st.median(v):.3f} [{min(v):.3f}-{max(v):.3f}]")
    for rt in routes[1:]:
        pr=[by[rt][k]/by['cargo'][k] for k in by[rt] if k in by['cargo']]
        line.append(f"{rt}/cargo paired-med={st.median(pr):.3f}")
    print('  '.join(line))
vers={r['version'] for r in rows}; print('versions', vers)
