# results one binary shares must be hits for the other, and restoring them must cost the same
. $HOME/.cache/warmup/lib.sh; OUT=$R/keys.tsv; rm -f $OUT
wipe() { cd $L; rm -f $L/work/$W/active; stop; sleep .5; rm -rf $L/work; git -c advice.detachedHead=false clone -q --no-hardlinks $L/source $L/work; cp $RUN/fixture.star $L/work/struo.star; cd $L/work; }
sum() { grep -aoE '(built|cached|hit|restored)' $L/out.log | sort | uniq -c | tr -s ' \n' ' '; tail -2 $L/out.log | tr '\n' ' '; }
for w in base new; do o=new; [ $w = new ] && o=base; fresh; c=$(ms $R/struo-$w build cargo_laravel_rust); echo "writer $w cold $c: $(sum)" >>$OUT; rm -f $W/active
  for k in 1 2 3; do for b in $o $w; do wipe; t=$(ms $R/struo-$b build cargo_laravel_rust); x=$(sum); sleep 2.5; echo "written by $w, restored by $b: $t ms: $x state $(ls .struo/local-execution-state/data 2>/dev/null | wc -l)" >>$OUT; done; done; done
cd $L; stop; echo done >>$OUT
