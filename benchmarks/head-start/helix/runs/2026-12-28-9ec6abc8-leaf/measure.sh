#!/bin/bash
set -euo pipefail
root=$PWD
project=$root/benchmarks/head-start/helix
source benchmarks/head-start/helix/project.sh
isolate_env
bin=$root/target/graph-driver/struo
cd "$1"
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
  local cmd=("$bin" -C work build "$root_target" --format json) hx=work/.struo/out/$root_target/hx
  if [[ $1 = cargo* ]]; then cmd=(bash -c "cd work && $native_build"); hx=work/target/debug/hx; fi
  local t=$(date +%s%N)
  "${cmd[@]}" >"results/$1.json" 2>"results/$1.err"
  echo $((($(date +%s%N)-t)/1000000)) | tee "results/$1.ms"
  "$hx" --version | tee "results/$1.version"
  grep -q "^helix$2 " "results/$1.version"
  if [[ $1 != cargo* ]]; then cp "$(ls -S state/struo/logs/*.log | head -1)" "results/$1.log"; fi
}
reset_work() {
  rm -rf work/.struo work/target local store
  git -C work restore helix-term/src/main.rs
  export XDG_CONFIG_HOME=$PWD/empty
}
edit() { sed -i 's/println!("helix {}", VERSION_AND_GIT_HASH)/println!("helix-leaf {}", VERSION_AND_GIT_HASH)/' work/helix-term/src/main.rs; }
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
  if [[ $case = unchanged ]]; then run "$case" ''; else edit; run "$case" -leaf; fi
  stop
done
