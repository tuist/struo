#!/usr/bin/env bash
# Build each tool at the reverted source and compare hx behavior.
set -euo pipefail
ROOT=/home/user/hx
export PATH=$HOME/.rustup/toolchains/nightly-x86_64-unknown-linux-gnu/bin:$PATH STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=1 CARGO_NET_OFFLINE=true
unset RUSTFLAGS CARGO_INCREMENTAL CARGO_ENCODED_RUSTFLAGS RUSTC_BOOTSTRAP
out=$1; mkdir -p "$out"
for tool in cargo base patched; do
  w=$ROOT/state/$tool/work
  git -C "$w" status --porcelain | grep -v '^?? struo.toml$' && { echo "$tool dirty"; exit 1; } || true
  export XDG_CONFIG_HOME=$ROOT/state/$tool/config XDG_CACHE_HOME=$ROOT/state/$tool/cache XDG_STATE_HOME=$ROOT/state/$tool/logs
  if [[ $tool == cargo ]]; then
    (cd "$w" && cargo build --locked --quiet -p helix-term --bin hx --offline)
    hx=$w/target/debug/hx
  else
    "$ROOT/bin/struo-$tool" -C "$w" build cargo_helix_term_bin_hx --quiet
    hx=$(find "$w/.struo" -type f -name hx -perm -u+x -path '*bin*' -printf '%T@ %p\n' | sort -n | tail -1 | cut -d' ' -f2)
  fi
  echo "$tool $hx" >>"$out/hx-paths.txt"
  (cd /tmp && HOME=/tmp/hx-home-$tool "$hx" --version) >"$out/$tool-version.txt"
  (cd /tmp && HOME=/tmp/hx-home-$tool XDG_CONFIG_HOME=/tmp/hx-home-$tool "$hx" --health rust 2>&1 | sed "s#/tmp/hx-home-$tool#HOME#g") >"$out/$tool-health.txt"
done
cd "$out" && sha256sum *-version.txt *-health.txt
