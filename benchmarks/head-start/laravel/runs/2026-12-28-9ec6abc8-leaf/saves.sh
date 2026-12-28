#!/bin/bash
set -euo pipefail
project=$PWD/benchmarks/head-start/helix
source "$project/project.sh"
isolate_env
bin=$PWD/target/graph-driver/struo
cd "$1"
test "$(git -C work rev-parse HEAD)" = ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
mkdir saves
export XDG_CONFIG_HOME=$PWD/empty XDG_CACHE_HOME=$PWD/cache XDG_STATE_HOME=$PWD/state
rm -rf work/.struo work/target cache state
git -C work restore src/lib.rs
n=0
for mode in seed prime inplace replace touch touch replace inplace replace inplace touch; do
  label=saves/$n-$mode
  stat -c '%n %i %s %y' work/src work/src/lib.rs >"$label.stat"
  case $mode in
    seed) suffix='' ;;
    prime) suffix=-leaf; sed -i 's/pub const VERSION: \&str = env!("CARGO_PKG_VERSION");/pub const VERSION: \&str = concat!(env!("CARGO_PKG_VERSION"), "-leaf");/' work/src/lib.rs ;;
    *)
      suffix=$(printf -- '-%04d' "$n")
      if [[ $mode == replace ]]; then
        sed -i "s/\"-....\");$/\"$suffix\");/" work/src/lib.rs
      else
        sed "s/\"-....\");$/\"$suffix\");/" work/src/lib.rs >edit
        cat edit >work/src/lib.rs
        if [[ $mode == touch ]]; then touch -m work/src; fi
      fi ;;
  esac
  stat -c '%n %i %s %y' work/src work/src/lib.rs >>"$label.stat"
  t=$(date +%s%N)
  (cd work && "$bin" build cargo_laravel_rust --format json) >"$label.json" 2>"$label.err"
  echo $((($(date +%s%N)-t)/1000000)) | tee "$label.ms"
  ar p work/.struo/out/cargo_laravel_rust/liblaravel-CARGO_LARAVEL_RUST.rlib lib.rmeta | strings | grep -Fx "0.7.0$suffix" | tee "$label.version"
  session=$(grep -l '"command":"build"' state/struo/logs/*.log | sort | tail -1)
  cp "$session" "$label.log"
  n=$((n+1))
done
