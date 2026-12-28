#!/bin/bash
set -euo pipefail
project=$PWD/benchmarks/head-start/helix
source "$project/project.sh"
isolate_env
cd "$(dirname "$0")"
r=$PWD
mkdir -m700 plainrun plainrun-runtime
export XDG_CONFIG_HOME=$r/empty XDG_RUNTIME_DIR=$r/plainrun-runtime XDG_CACHE_HOME=$r/fresh-cache XDG_STATE_HOME=$r/plainrun-state
cd plain
export STRUO_LOG=debug
export RUSTUP_TOOLCHAIN=1.100.1
for name in base prime warm switch older return current next last edit{a..i}; do
  dest=$r/plainrun/$name
  echo "$name"
  case $name in
    base) v=0.7.0;;
    switch) export RUSTUP_TOOLCHAIN=1.99.0;;
    return) export RUSTUP_TOOLCHAIN=1.100.1;;
    *) sed -i "s/^pub const VERSION:.*/pub const VERSION: \\&str = concat!(env!(\"CARGO_PKG_VERSION\"), \"-fresh-$name\");/" src/lib.rs
       v=0.7.0-fresh-$name;;
  esac
  head -1 /proc/stat >"$dest.cpu"
  TIMEFORMAT='%R %U %S'
  { time "$r/driver" build cargo_laravel_rust --format json >"$dest.out" 2>"$dest.err"; } 2>"$dest.time"
  head -1 /proc/stat >>"$dest.cpu"
  cat "$dest.time"
  cp "$(grep -l '"command":"build"' "$XDG_STATE_HOME"/struo/logs/*.log | sort | tail -1)" "$dest.log"
  sha256sum .struo/out/unicode-ident-1.0.27/{*.rlib,metadata/*.rmeta} > "$dest.hash"
  ar p .struo/out/unicode-ident-1.0.27/*.rlib lib.rmeta | strings | grep -F "rustc 1." >> "$dest.hash"
  strings .struo/out/unicode-ident-1.0.27/metadata/*.rmeta | grep -F "rustc 1." >> "$dest.hash"
  ar p .struo/out/cargo_laravel_rust/liblaravel-CARGO_LARAVEL_RUST.rlib lib.rmeta | strings | grep -F -e "$v" -e 'rustc 1.' > "$dest.version"
  grep -Fx "$v" "$dest.version"
  grep -F "rustc $RUSTUP_TOOLCHAIN " "$dest.version"
  jq -r '.fields|select(.message=="completed cacheable declared graph action")|.cache' "$dest.log" | sort | uniq -c
  rg -o '(reused|stored) root dependency snapshot' "$dest.log" || true
done
