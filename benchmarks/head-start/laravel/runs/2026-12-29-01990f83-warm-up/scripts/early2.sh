# Reset one compiled checkout to "built once, no state", then edit d seconds into the warm-up.
. $HOME/.cache/warmup/lib.sh; OUT=$R/early2.tsv; n=0
fresh; ms $R/struo-new build cargo_laravel_rust >/dev/null; idle >/dev/null
for r in $(seq ${1:-10}); do for d in 0 1 2 4; do for b in $([ $((r%2)) = 1 ] && echo base new || echo new base); do
  n=$((n+1)); B=$R/struo-new; [ $b = base ] && export STRUO_WARM_UP=0 || unset STRUO_WARM_UP; rm -f $W/active; sleep .3; rm -rf .struo/local-execution-state; edit s$n; ms $B build cargo_laravel_rust >/dev/null
  sleep $d; a=$([ -e $W/active ] && echo active || echo -); edit q$n; s=$(steal); e=$(ms $B build cargo_laravel_rust); s=$(stealpct "$s" "$(steal)")
  echo "$r $b $d $a $e $s" >>$OUT; done; done; done; cd $L; stop; echo done >>$OUT
