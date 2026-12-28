#!/bin/bash
set -euo pipefail
root=$(realpath "$(dirname "$0")")
root_target=cargo_laravel_rust
export RUSTUP_HOME=$(rustup show home) RUSTUP_TOOLCHAIN=1.100.1 STRUO_LOG=debug
cd "$1"
bin=$PWD/struo
test -f .laravel-bench
test "$(git -C source rev-parse HEAD)" = ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
export AWS_ACCESS_KEY_ID=leafbench AWS_SECRET_ACCESS_KEY=$(openssl rand -hex 24) AWS_REGION=us-east-1
export RUSTFS_ACCESS_KEY=$AWS_ACCESS_KEY_ID RUSTFS_SECRET_KEY=$AWS_SECRET_ACCESS_KEY
export HOME=$PWD/client CARGO_HOME=$PWD/client/.cargo XDG_STATE_HOME=$PWD/client/state XDG_CACHE_HOME=$PWD/client/local XDG_RUNTIME_DIR=$PWD/client/runtime TMPDIR=$PWD/client/tmp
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
  node "$root/proxy.mjs" --listen 18094 --upstream 18093 --log "results/$1.http" --rtt-ms "$2" --mbit "${3:-0}" & proxy=$!
  for i in {1..60}; do curl -sf http://127.0.0.1:18093/health/ready >/dev/null && break; sleep .25; done
  sleep .5
  if [[ $1 = seed ]]; then curl -fsS --aws-sigv4 aws:amz:us-east-1:s3 -u "$AWS_ACCESS_KEY_ID:$AWS_SECRET_ACCESS_KEY" -X PUT http://127.0.0.1:18093/leaf; fi
}
run() {
  echo "$(date -Is) $1"
  local cmd=("$bin" build "$root_target" --format json) lib=work/.struo/out/$root_target/liblaravel-CARGO_LARAVEL_RUST.rlib
  if [[ $1 = cargo* ]]; then cmd=(cargo build --locked -p laravel-rust --lib --features database-sqlite); lib=work/target/debug/liblaravel.rlib; fi
  test ! -e "results/$1.ms"
  for path in work/target work/.struo "$CARGO_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"; do test ! -e "$path"; echo "absent $path"; done >"results/$1.check"
  git -C work diff -- src/lib.rs >>"results/$1.check"
  python3 "$root/time_build.py" "results/$1" "${cmd[@]}"
  find "$CARGO_HOME/registry/cache" -name '*.crate' -printf '%s %f\n' 2>/dev/null | sort >"results/$1.crates" || :
  ar p "$lib" lib.rmeta | strings | grep -Fx "0.7.0$2" | tee "results/$1.version"
  sha256sum "$lib" >"results/$1.sha256"
  if [[ $1 != cargo* ]]; then cp "$(ls -S client/state/struo/logs/*.log | head -1)" "results/$1.log"; fi
}
reset_work() {
  rm -rf work client store
  mkdir -m700 -p client/{runtime,tmp}
  git clone -q --no-hardlinks source work
  cp "$root/fixture.star" work/struo.star
  export XDG_CONFIG_HOME=$PWD/empty
}
edit() { sed -i 's/pub const VERSION: \&str = env!("CARGO_PKG_VERSION");/pub const VERSION: \&str = concat!(env!("CARGO_PKG_VERSION"), "-leaf");/' work/src/lib.rs; }
if [[ ! -d snapshot ]]; then
  reset_work; start seed 0; run seed ''; stop; mv store snapshot
fi
for case in ${CASES:-unchanged}; do
  [[ $case == unchanged || $case =~ ^(cargo|cold|home|rtt[0-9]+)-[0-9]+$ ]] || exit 1
  reset_work
  case $case in
    unchanged|rtt*) cp -a snapshot store; delay=${case#rtt}; delay=${delay/unchanged/0}; start "$case" "${delay%%-*}" ;;
    home*) cp -a snapshot store; start "$case" 50 200 ;;
    cargo*|cold*) ;;
    *) exit 1 ;;
  esac
  if [[ $case = unchanged ]]; then run "$case" ''; else edit; run "$case" -leaf; fi
  stop
done
