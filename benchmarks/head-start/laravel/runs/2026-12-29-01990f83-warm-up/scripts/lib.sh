export HOME_REAL=${HOME_REAL:-$HOME}; . $HOME_REAL/.cache/warmup/env.sh
R=$HOME_REAL/.cache/warmup; RUN=/workspace/amp/repo/benchmarks/head-start/laravel/runs/2026-12-28-9ec6abc8-fresh
ms() { local s=$(date +%s%N); "$@" >$L/out.log 2>&1 || { echo FAIL; grep -m1 ^struo: $L/out.log >&2; return 1; }; echo $(( ($(date +%s%N)-s)/1000000 )); }
fresh() { cd $L; rm -f $L/work/$W/active; stop; for t in 1 2 3 4 5 6 7 8 9 10; do rm -rf $L/work /workspace/amp/lab-cache/* $L/client/state $L/client/runtime 2>/dev/null && break; sleep 1; done; [ ! -e $L/work ] || { echo "reset failed"; exit 1; }; mkdir -m700 -p $L/client/runtime $L/client/state; git -c advice.detachedHead=false clone -q --no-hardlinks $L/source $L/work; cp $RUN/fixture.star $L/work/struo.star; cd $L/work; }
stop() { for p in $(pgrep -f 'lab/client/tmp/tracker-v2|lab/client/runtime/struo'); do kill $p 2>/dev/null; done; true; }
edit() { python3 -I - "$1" <<'P'
import re,sys
p='src/lib.rs'; s=open(p).read()
s2=re.sub(r'pub const VERSION: &str = .*;', 'pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-%s");'%sys.argv[1], s); assert s2!=s; open(p,'w').write(s2)
P
}
W=.struo/local-execution-state/warm-up
idle() { local s=$(date +%s%N); for i in $(seq 1500); do [ ! -e $W/active ] && [ -z "$(ls $W/requests 2>/dev/null)" ] && break; sleep .05; done; echo $(( ($(date +%s%N)-s)/1000000 )); }
steal() { awk '/^cpu /{t=0;for(i=2;i<=9;i++)t+=$i;print $9,t}' /proc/stat; }
stealpct() { python3 -I -c "import sys;a,b,c,d=map(int,sys.argv[1:]);print(round(100*(c-a)/max(d-b,1),1))" $1 $2; }
