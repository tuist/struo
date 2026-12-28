#!/bin/bash
set -euo pipefail
project=$PWD/benchmarks/head-start/helix
source "$project/project.sh"
isolate_env
cd "$(dirname "$0")"
root=$PWD
mkdir pair empty
scratch=$(mktemp -d "$HOME/.cache/laravel.XXXXXXXX")
echo "$scratch" >scratch
for mode in before after cargo; do
  mkdir -m 700 "pair/$mode-runtime"
  cp -a work "$mode-work"
done
for suffix in base leaf leag leah leai leaj leak leal leam lean leao leap leaq lear trace; do
  v=0.7.0
  case $suffix in
    base|leag|leam) order='before after cargo';;
    leaf|leah|lean) order='after cargo before';;
    leai|leao) order='cargo before after';;
    leaj|leap) order='after before cargo';;
    leak|leaq) order='before cargo after';;
    leal|lear) order='cargo after before';;
    trace) order='before after';;
  esac
  for mode in $order; do
    cd "$root/$mode-work"
    export XDG_CONFIG_HOME=$root/empty XDG_RUNTIME_DIR=$root/pair/$mode-runtime XDG_CACHE_HOME=$scratch/$mode XDG_STATE_HOME=$root/$mode-state
    if [[ $suffix != base ]]; then
      sed -i "s/^pub const VERSION:.*/pub const VERSION: \\&str = concat!(env!(\"CARGO_PKG_VERSION\"), \"-$suffix\");/" src/lib.rs
      v=0.7.0-$suffix
    fi
    dest=$root/pair/$mode-$suffix
    if [[ $mode == cargo ]]; then
      cmd=(cargo build --locked --quiet -p laravel-rust --lib --features database-sqlite --target-dir "$scratch/cargo-output")
      lib=$scratch/cargo-output/debug/liblaravel.rlib
    else
      cmd=("$root/$mode" build cargo_laravel_rust --format json)
      if [[ $suffix == trace ]]; then cmd=(strace -f -s 300 -e trace=openat,rename -o "$dest.calls" "${cmd[@]}"); fi
      lib=.struo/out/cargo_laravel_rust/liblaravel-CARGO_LARAVEL_RUST.rlib
    fi
    echo "$mode $suffix"
    t=$(date +%s%N)
    "${cmd[@]}" >"$dest.json" 2>"$dest.err"
    echo $((($(date +%s%N)-t)/1000000)) | tee "$dest.ms"
    ar p "$lib" lib.rmeta | strings | grep -Fx "$v" >"$dest.version"
    if [[ $mode != cargo ]]; then
      session=$(grep -l '"command":"build"' "$XDG_STATE_HOME"/struo/logs/*.log | sort | tail -1)
      cp "$session" "$dest.log"
    fi
  done
done
