D=/dev/shm/small; H=/dev/shm/smallhome; sudo umount $D 2>/dev/null; rm -rf $D $H; mkdir -p $D $H; sudo mount -t tmpfs -o size=1g,uid=$(id -u) none $D; mkdir $D/w; cd $D/w
python3 -I - <<'P'
import re
s=open('/workspace/amp/repo/crates/struo-cli/tests/local_execution_state.rs').read()
open('fixture.star','w').write(re.search(r'const WARM_MODULE: &str = r#"(.*?)"#;',s,re.S)[1])
open('struo.star','w').write('load("fixture.star", "warm")\nmodules(paths = ["fixture.star"])\nwarm(name = "app")\n'); open('source','w').write('slow'); open('/dev/shm/smallhome/demand','w').write('0')
P
env -i PATH=$PATH HOME=$H XDG_CACHE_HOME=$H/c XDG_STATE_HOME=$H/s STRUO_TEST_WARM_UP_DEMAND=$H/demand STRUO_CHANGE_TRACKER=0 ~/.cache/warmup/struo-new build app | tail -1
for i in $(seq 100); do [ -e pid ] && break; sleep .1; done; p=$(cat pid); kill -0 $p && echo "warm-up compiler $p running, free $(df -m --output=avail $D | tail -1) MB"
fallocate -l $(( $(df -B1 --output=avail $D | tail -1) - 2000000 )) $D/fill; s=$(date +%s%N); for i in $(seq 100); do kill -0 $p 2>/dev/null || break; sleep .05; done; kill -0 $p 2>/dev/null && echo STILL RUNNING || echo "stopped $(( ($(date +%s%N)-s)/1000000 )) ms after the disk filled"
sleep .5; grep -rhao '"message":"state warm-up finished"[^}]*' $H/s | tail -1; ls .struo/local-execution-state/warm-up; cat .struo/out/app/value; echo; cd /; sudo umount $D; rm -rf $D $H
