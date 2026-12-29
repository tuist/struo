# an edit that arrives while the warm-up of a freshly compiled checkout runs
. $HOME/.cache/warmup/lib.sh; OUT=$R/early.tsv; n=0
for r in $(seq ${1:-5}); do for d in 0 2; do for b in $([ $((r%2)) = 1 ] && echo base new || echo new base); do
  n=$((n+1)); B=$R/struo-$b; fresh; ms $B build cargo_laravel_rust >/dev/null; sleep $d; a=$([ -e $W/active ] && echo active || echo -)
  edit q$n; s=$(steal); e=$(ms $B build cargo_laravel_rust); s=$(stealpct "$s" "$(steal)"); edit z$n; e2=$(ms $B build cargo_laravel_rust)
  echo "$r $b delay $d warmup $a edit $e steal $s next $e2" | tee -a $OUT; done; done; done; cd $L; stop; echo done >>$OUT
