#!/usr/bin/env bash
set -euo pipefail
root="$PWD"
backup="$root/.amp/in/orb-backup"
binary="$backup/codex-final-release/struo"
source="$root/.struo/benchmarks/final-release-source"
state="$root/.struo/benchmarks/codex-final-state"
reference="$root/.struo/benchmarks/codex-reference"
rust="$HOME/.rustup/toolchains/1.99.1-x86_64-unknown-linux-gnu/bin"
preparation="$backup/codex-final-incremental-rerun-preparation"
test ! -e "$preparation"
test -z "$(git -C "$source" status --porcelain --untracked-files=no)"
mkdir "$preparation"
cp "$0" "$preparation/launch.sh"
sha256sum "$binary" > "$preparation/executable.sha256"
df -B1 -T . > "$preparation/storage-before.txt"
cat /proc/meminfo > "$preparation/memory-before.txt"
ps -eo pid,ppid,pcpu,comm > "$preparation/processes-before.txt"
run() {
  local name="$1" rounds="$2" scope="$3"
  taskset -c 0-15 python3 benchmarks/codex/warm-edit.py \
    "$reference" "$state" "$backup/codex-final-$name" \
    --struo "$binary" --source "$source" --rust-bin "$rust" \
    --rounds "$rounds" --variants cargo incremental --edit-scope "$scope" \
    --cache-max-size 4GiB --state-max-size 2GiB --reuse-scratch \
    --rustflags='-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16'
  df -B1 -T . > "$preparation/storage-after-$name.txt"
}
run incremental-cli-rerun 20 cli
run incremental-shared 6 build-info
printf 'Both incremental populations completed.\n'
