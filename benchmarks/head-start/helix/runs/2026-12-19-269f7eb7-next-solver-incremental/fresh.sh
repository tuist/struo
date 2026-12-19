#!/usr/bin/env bash
# fresh.sh TOOL LABEL OUT: cold build from an empty cache; record output hashes and time.
set -euo pipefail
ROOT=/home/user/hx; tool=$1; label=$2; out=$3; mkdir -p "$out"
export PATH=$HOME/.rustup/toolchains/nightly-x86_64-unknown-linux-gnu/bin:$PATH STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=1 CARGO_NET_OFFLINE=true
unset RUSTFLAGS CARGO_INCREMENTAL CARGO_ENCODED_RUSTFLAGS RUSTC_BOOTSTRAP
s=$ROOT/fresh/$label; rm -rf "$s"; mkdir -p "$s"
git clone -q --no-hardlinks "$ROOT/prepared" "$s/work" 2>/dev/null
printf '[local_execution_state]\nenabled = true\nmax_size = "2GiB"\n' >"$s/work/struo.toml"
export XDG_CONFIG_HOME=$s/config XDG_CACHE_HOME=$s/cache XDG_STATE_HOME=$s/logs
start=$(date +%s%N)
taskset -c 0-7 "$ROOT/bin/struo-$tool" --cpu-limit 8 --memory-limit 6GiB -C "$s/work" build cargo_helix_term_bin_hx --quiet >"$out/$label.log" 2>&1
end=$(date +%s%N)
echo "$label $(( (end - start) / 1000000 ))ms" >>"$out/fresh-times.txt"
(cd "$s/work/.struo/out" && find . -type f ! -name '*.d' ! -name '*.struo-inputs' -print0 | sort -z | xargs -0 sha256sum) >"$out/$label.sha"
rm -rf "$s"
