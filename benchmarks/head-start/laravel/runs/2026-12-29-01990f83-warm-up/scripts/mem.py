# peak memory of the warm-up process tree, sampled every 50 ms
import os,sys,time
peak=0; peaks=[]; seen=0; end=time.time()+float(sys.argv[1])
def stat(p):
    f=open(f'/proc/{p}/stat').read(); return int(f[f.rindex(')')+2:].split()[1])
while time.time()<end:
    pids=[int(p) for p in os.listdir('/proc') if p.isdigit()]; par={}; root=[]
    for p in pids:
        try:
            par[p]=stat(p)
            if b'__warm-up' in open(f'/proc/{p}/cmdline','rb').read(): root.append(p)
        except OSError: pass
    tree=set(root)
    while True:
        n={p for p,q in par.items() if q in tree}-tree
        if not n: break
        tree|=n
    t=0
    for p in tree:
        try: t+=int(next(l for l in open(f'/proc/{p}/smaps_rollup') if l.startswith('Pss:')).split()[1])
        except (OSError,StopIteration): pass
    if tree: seen=1; peak=max(peak,t)
    elif seen: peaks.append(round(peak/1024)); print('warm-up peak PSS MiB',peaks[-1],flush=True); peak=0; seen=0
    time.sleep(.05)
