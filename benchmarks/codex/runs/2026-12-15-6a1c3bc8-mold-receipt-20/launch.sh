#!/usr/bin/env bash
set -euo pipefail
root="$PWD"
backup="$root/.amp/in/orb-backup"
preparation="$backup/codex-mold-receipt-20-preparation"
results="$backup/codex-mold-receipt-20"
binary="$root/.struo/benchmarks/bin/struo-receipt-position"
test ! -e "$results"
test ! -e "$preparation"
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$binary.source.patch" -
mkdir "$preparation"
cp "$0" "$preparation/launch.sh"
sha256sum "$binary" "$binary.source.patch" > "$preparation/executable.sha256"
df -B1 -T . > "$preparation/storage-before.txt"
cat /proc/self/cgroup > "$preparation/cgroup-membership.txt"
cat /sys/fs/cgroup/amp.slice/amp-workload.slice/memory.max > "$preparation/memory.max"
cat /sys/fs/cgroup/amp.slice/amp-workload.slice/cpu.max > "$preparation/cpu.max"
cat /sys/fs/cgroup/amp.slice/cpuset.cpus.effective > "$preparation/cpuset.cpus.effective"
MISE_AUTO_INSTALL=0 "$HOME/.local/bin/mise" exec rust@1.100.1 -- taskset -c 0-15 \
  python3 benchmarks/codex/warm-edit.py \
  "$root/.struo/benchmarks/codex-reference" \
  "$root/.struo/benchmarks/codex-warm-state" \
  "$results" \
  --struo "$binary" --source "$root" \
  --rust-bin "$HOME/.rustup/toolchains/1.99.1-x86_64-unknown-linux-gnu/bin" \
  --rounds 20 --variants cargo incremental --reuse-scratch \
  --cache-max-size 4GiB --state-max-size 2GiB \
  --rustflags='-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16'
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$binary.source.patch" -
df -B1 -T . > "$preparation/storage-after.txt"
