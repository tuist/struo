# restore a compiled checkout from the local cache, base against new; the first restore of each binary is a discarded warm-up run
. $HOME/.cache/warmup/lib.sh; OUT=$R/restore.tsv; rm -f $OUT
wipe() { cd $L; rm -f $L/work/$W/active; stop; sleep .5; rm -rf $L/work; git -c advice.detachedHead=false clone -q --no-hardlinks $L/source $L/work; cp $RUN/fixture.star $L/work/struo.star; cd $L/work; }
fresh; ms $R/struo-base build cargo_laravel_rust >/dev/null
for r in 0 0 $(seq ${1:-12}); do for b in $([ $((r%2)) = 1 ] && echo base new || echo new base); do wipe; t=$(ms $R/struo-$b build cargo_laravel_rust); q=$(ls $W/requests 2>/dev/null | wc -l); sleep 1.5; [ $r = 0 ] || echo "$r $b 0 $q $t $(grep -ac built $L/out.log)" >>$OUT; done; done
cd $L; stop; echo done >>$OUT
