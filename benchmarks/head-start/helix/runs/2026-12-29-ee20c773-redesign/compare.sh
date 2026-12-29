#!/bin/bash
set -euo pipefail
repo_root=$(realpath "$(dirname "$0")/../../../../..")
fresh_laravel="$repo_root/benchmarks/head-start/laravel/runs/2026-12-28-9ec6abc8-fresh"
project="$repo_root/benchmarks/head-start/helix"
source "$project/project.sh"
isolate_env
export RUSTUP_HOME=$(rustup show home) RUSTUP_TOOLCHAIN=1.100.1 STRUO_LOG=debug

out=$(realpath -m "$1")
mkdir -p "$out/results" "$out/empty"
cp "$HOME/.cache/struo-bootstrap/bootstrap/struo" "$out/struo"
test -x "$out/struo"

git init -q "$out/source"
git -C "$out/source" fetch -q --depth=1 "$repository" "$revision"
git -C "$out/source" checkout -qb bench FETCH_HEAD
(
  cd "$out/source"
  setup
  sed -i 's/println!("helix {}", VERSION_AND_GIT_HASH)/println!("helix-leaf {}", VERSION_AND_GIT_HASH)/' helix-term/src/main.rs
  git add -A
  git -c user.name=bench -c user.email=bench@local commit -qm "bench setup + leaf edit"
)

PATH_CLEAN="$(dirname "$(command -v rustup)"):$(dirname "$(command -v node)"):/usr/bin:/bin"

run_case() {
  local c=$1
  echo "$(date -Is) $c"
  rm -rf "$out/work" "$out/client"
  mkdir -m700 -p "$out/client"/{runtime,tmp}
  git clone -q --no-hardlinks "$out/source" "$out/work"
  local cargo_home="$out/client/.cargo"
  local xdg_cache="$out/client/local"
  local xdg_state="$out/client/state"
  for path in "$out/work/target" "$out/work/.struo" "$cargo_home" "$xdg_cache" "$xdg_state"; do
    test ! -e "$path"
    echo "absent $path"
  done >"$out/results/$c.check"

  local hx
  local cmd=()
  if [[ $c = cargo* ]]; then
    cmd=(cargo build --locked --quiet -p helix-term --bin hx)
    hx="$out/work/target/debug/hx"
  else
    cmd=("$out/struo" build "$root_target" --format json)
    hx="$out/work/.struo/out/$root_target/hx"
  fi

  (
    cd "$out"
    env -i PATH="$PATH_CLEAN" \
      HOME="$out/client" CARGO_HOME="$cargo_home" \
      XDG_STATE_HOME="$xdg_state" XDG_CACHE_HOME="$xdg_cache" \
      XDG_CONFIG_HOME="$out/empty" XDG_RUNTIME_DIR="$out/client/runtime" \
      TMPDIR="$out/client/tmp" \
      RUSTUP_HOME="$RUSTUP_HOME" RUSTUP_TOOLCHAIN="$RUSTUP_TOOLCHAIN" STRUO_LOG="$STRUO_LOG" \
      taskset -c 0-3 python3 "$fresh_laravel/time_build.py" "$out/results/$c" "${cmd[@]}"
  )

  "$hx" --version | tee "$out/results/$c.version"
  grep -q "^helix-leaf " "$out/results/$c.version"
  "$hx" --health rust >/dev/null
  sha256sum "$hx" >"$out/results/$c.sha256"
  if [[ $c != cargo* ]]; then
    cp "$(ls -S "$xdg_state/struo/logs"/*.log | head -1)" "$out/results/$c.log"
  fi
}

for sample in cold-1 cargo-1 cargo-2 cold-2 \
              cold-3 cargo-3 cargo-4 cold-4 \
              cold-5 cargo-5 cargo-6 cold-6 \
              cold-7 cargo-7 cargo-8 cold-8; do
  run_case "$sample"
done

for file in "$out"/results/cold-*.sha256; do cmp "$out/results/cold-1.sha256" "$file"; done
echo "All 8 Struo Helix binaries matched byte for byte: $(cat "$out/results/cold-1.sha256")"
rm -rf "$out/work" "$out/client"
