# worktree 2 builds from nothing, then edits, while worktree 1: off, prev (never pauses), new (pauses)
. $HOME/.cache/warmup/lib.sh; OUT=$R/other3.tsv; W2=/dev/shm/w2
CORE=crates/core/src/lib.rs; LEAF=crates/queue/src/lib.rs; T=cargo_laravel_rust_queue; rm -rf $W2 $OUT; mkdir -p $W2
nice_s() { awk '/^cpu /{print int($3/100)}' /proc/stat; }
kw2() { for p in $(pgrep -f 'w2/rt/struo'); do kill $p 2>/dev/null; done; }
fresh; ms $R/struo-new build cargo_laravel_rust >/dev/null; idle >/dev/null
two() { env XDG_CACHE_HOME=$W2/cache XDG_RUNTIME_DIR=$W2/rt XDG_STATE_HOME=$W2/state STRUO_WARM_UP=0 $R/struo-new build $T; }
O=("off prev new" "new prev off" "prev new off" "off new prev" "new off prev" "prev off new")
for r in $(seq ${1:-6}); do for m in ${O[$(((r-1)%6))]}; do
  cd $L; kw2; sleep .3; rm -rf $W2/*; mkdir -m700 $W2/rt; git -c advice.detachedHead=false clone -q --no-hardlinks $L/source $W2/work; cp $RUN/fixture.star $W2/work/struo.star
  cd $L/work; rm -f $W/active; sleep .5; rm -rf .struo/local-execution-state; echo "// $r$m" >> $CORE
  case $m in off) STRUO_WARM_UP=0 ms $R/struo-new build cargo_laravel_rust;; *) ms $R/struo-$m build cargo_laravel_rust;; esac >/dev/null; sleep 2.5
  a0=$([ -e $W/active ] && echo active || echo -)
  cd $W2/work; e=; n=$(nice_s); s=$(steal); c=$(ms two); s=$(stealpct "$s" "$(steal)"); n1=$(nice_s); [ "$c" = FAIL ] && exit 1; for k in 1 2 3 4 5 6; do echo "// $r$m$k" >> $LEAF; e="$e $(ms two)"; done
  n2=$(nice_s); a=$([ -e $L/work/$W/active ] && echo active || echo -); echo "$r $m cold $c steal $s lowprio_cpu_s $((n1-n))/$((n2-n1)) warmup $a0/$a left $(ls $L/work/$W/requests 2>/dev/null | wc -l) edits$e" >> $OUT
done; done; cd $L; rm -f work/$W/active; kw2; stop; rm -rf $W2; echo done >>$OUT
