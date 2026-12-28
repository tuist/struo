#!/bin/bash
set -euo pipefail
root=$PWD
project=$root/benchmarks/head-start/helix
source benchmarks/head-start/helix/project.sh
isolate_env
root_target=cargo_laravel_rust
native_build='cargo build --locked --quiet -p laravel-rust --lib --features database-sqlite'
bin=${STRUO_BINARY:-$root/target/graph-driver/struo}
test "$(cat target/graph-driver/revision)" = 9ec6abc8f21f2535ab9f9c6d560ee55e85a69920
cd "$1"
test "$(git -C work rev-parse HEAD)" = ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
export AWS_ACCESS_KEY_ID=leafbench AWS_SECRET_ACCESS_KEY=$(openssl rand -hex 24) AWS_REGION=us-east-1
export RUSTFS_ACCESS_KEY=$AWS_ACCESS_KEY_ID RUSTFS_SECRET_KEY=$AWS_SECRET_ACCESS_KEY
export XDG_STATE_HOME=$PWD/state XDG_CACHE_HOME=$PWD/local
mkdir -p results remote/struo empty
cat >remote/struo/config.toml <<'EOF'
[infrastructures.benchmark]
kind = "object_store"
url = "s3://leaf/cache"
options = { endpoint = "http://127.0.0.1:18094", region = "us-east-1", allow_http = "true" }
[infrastructure.cache]
provider = "benchmark"
EOF
stop() {
  for pid in ${proxy:-} ${server:-}; do kill "$pid" 2>/dev/null || :; wait "$pid" || :; done
  proxy= server=
}
trap stop EXIT
start() {
  export XDG_CONFIG_HOME=$PWD/remote
  mkdir -p store
  ./rustfs server --address 127.0.0.1:18093 "$PWD/store" >>rustfs.log 2>&1 & server=$!
  node "$root/benchmarks/head-start/proxy.mjs" --listen 18094 --upstream 18093 --log "results/$1.http" --rtt-ms "$2" --mbit 0 & proxy=$!
  for i in {1..60}; do curl -sf http://127.0.0.1:18093/health/ready >/dev/null && break; sleep .25; done
  sleep .5
  if [[ $1 = seed ]]; then curl -fsS --aws-sigv4 aws:amz:us-east-1:s3 -u "$AWS_ACCESS_KEY_ID:$AWS_SECRET_ACCESS_KEY" -X PUT http://127.0.0.1:18093/leaf; fi
}
run() {
  echo "$(date -Is) $1"
  rm -rf state
  local cmd=("$bin" -C work build "$root_target" --format json) lib=work/.struo/out/$root_target/liblaravel-CARGO_LARAVEL_RUST.rlib
  if [[ $1 = cargo* ]]; then cmd=(bash -c "cd work && $native_build"); lib=work/target/debug/liblaravel.rlib; fi
  test ! -e "results/$1.ms"
  local t=$(date +%s%N)
  "${cmd[@]}" >"results/$1.json" 2>"results/$1.err"
  echo $((($(date +%s%N)-t)/1000000)) | tee "results/$1.ms"
  ar p "$lib" lib.rmeta | strings | grep -Fx "0.7.0$2" | tee "results/$1.version"
  sha256sum "$lib" >"results/$1.sha256"
  if [[ $1 != cargo* ]]; then cp "$(ls -S state/struo/logs/*.log | head -1)" "results/$1.log"; fi
}
reset_work() {
  rm -rf work/.struo work/target local store
  git -C work restore src/lib.rs
  export XDG_CONFIG_HOME=$PWD/empty
}
edit() { sed -i 's/pub const VERSION: \&str = env!("CARGO_PKG_VERSION");/pub const VERSION: \&str = concat!(env!("CARGO_PKG_VERSION"), "-leaf");/' work/src/lib.rs; }
if [[ ! -d snapshot ]]; then
  reset_work; start seed 0; run seed ''; stop; mv store snapshot
fi
for case in ${CASES:-unchanged}; do
  reset_work
  case $case in
    unchanged|rtt*) cp -a snapshot store; delay=${case#rtt}; delay=${delay/unchanged/0}; start "$case" "${delay%%-*}" ;;
    warm*) run "base-$case" '' ;;
    cargo*) run "cargo-base-$case" '' ;;
  esac
  if [[ $case = unchanged || $case = revert ]]; then run "$case" ''; else edit; run "$case" -leaf; fi
  stop
done
