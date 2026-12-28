#!/bin/bash
set -euo pipefail
project=$PWD/benchmarks/head-start/helix
source "$project/project.sh"
isolate_env
bin=$PWD/target/graph-driver/struo
test "$(cat target/graph-driver/revision)" = 9ec6abc8f21f2535ab9f9c6d560ee55e85a69920
cases=(struo1 cargo1 cargo2 struo2 struo3 cargo3)
if [[ -n ${2:-} ]]; then
  patched=$(realpath "$2")
  test -x "$patched"
  cases=(struo1 fixed1 cargo1 fixed2 cargo2 struo2 cargo3 struo3 fixed3)
fi
cd "$1"
test "$(git -C work rev-parse HEAD)" = ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
mkdir sequence
export XDG_CONFIG_HOME=$PWD/empty XDG_CACHE_HOME=$PWD/cache XDG_STATE_HOME=$PWD/state
mkdir -p empty
for case in "${cases[@]}"; do
  export XDG_RUNTIME_DIR=$PWD/runtime-$case
  mkdir -m 700 "$XDG_RUNTIME_DIR"
  rm -rf work/.struo work/target cache state
  git -C work restore src/lib.rs
  if [[ $case == cargo* ]]; then
    cmd=(cargo build --locked --quiet -p laravel-rust --lib --features database-sqlite)
    lib=target/debug/liblaravel.rlib
    inc=target/debug/incremental
  else
    driver=$bin
    if [[ $case == fixed* ]]; then driver=$patched; fi
    cmd=("$driver" build cargo_laravel_rust --format json)
    lib=.struo/out/cargo_laravel_rust/liblaravel-CARGO_LARAVEL_RUST.rlib
    inc=.struo/local-execution-state
  fi
  for suffix in '' -leaf -leag -leah; do
    label=sequence/$case$suffix
    if [[ -n $suffix ]]; then
      sed -i "s/^pub const VERSION:.*/pub const VERSION: \\&str = concat!(env!(\"CARGO_PKG_VERSION\"), \"$suffix\");/" work/src/lib.rs
    fi
    echo "$(date -Is) $case$suffix"
    t=$(date +%s%N)
    (cd work && "${cmd[@]}") >"$label.json" 2>"$label.err"
    echo $((($(date +%s%N)-t)/1000000)) | tee "$label.ms"
    ar p "work/$lib" lib.rmeta | strings | grep -Fx "0.7.0$suffix" >"$label.version"
    find "work/$inc" -name dep-graph.bin -printf '%p %s\n' >"$label.state"
    if [[ $case != cargo* ]]; then
      session=$(grep -l '"command":"build"' state/struo/logs/*.log | sort | tail -1)
      cp "$session" "$label.log"
    fi
  done
done
