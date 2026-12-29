# paired cold / unchanged / edits, base against new, alternating order
. $HOME/.cache/warmup/lib.sh; OUT=$R/pairs.tsv
one() { B=$R/struo-$1; fresh; s=$(steal); c=$(ms $B build cargo_laravel_rust); s=$(stealpct "$s" "$(steal)")
  if [ $1 = new ]; then w=$(idle); else sleep 5; w=-; fi
  u="$(ms $B build cargo_laravel_rust) $(ms $B build cargo_laravel_rust) $(ms $B build cargo_laravel_rust)"; e=
  for k in 1 2 3 4; do edit r$2k$k; e="$e $(ms $B build cargo_laravel_rust)"; [ $1 = new ] && idle >/dev/null; done
  echo "$2 $1 cold $c steal $s settled $w unchanged $u edits$e" | tee -a $OUT; }
for i in $(seq ${1:-6}); do if [ $((i%2)) = 1 ]; then one base $i; one new $i; else one new $i; one base $i; fi; done; stop; echo done >>$OUT
