#!/usr/bin/env bash
set -euo pipefail
root="$PWD"
backup="$root/.amp/in/orb-backup"
preparation="$backup/codex-mold-receipt-preparation"
results="$backup/codex-mold-receipt"
binary="$root/.struo/benchmarks/bin/struo-receipt-position"
workspace="$root/.struo/benchmarks/codex-warm-state/incremental/checkout/codex-rs"
saved="$backup/codex-receipt-position-comparison/snapshots/patched"
test ! -e "$preparation"
test ! -e "$results"
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$binary.source.patch" -
mkdir -p "$preparation/before" "$preparation/selected"
cp "$0" "$preparation/launch.sh"
cp "$binary.source.patch" "$preparation/source.patch"
sha256sum "$binary" "$binary.source.patch" > "$preparation/executable.sha256"
for filename in deferred-graph.json deferred-graph.position.json deferred-graph.partial.json deferred-graph.partial.position.json; do
  if test -f "$workspace/.struo/$filename"; then
    mv "$workspace/.struo/$filename" "$preparation/before/$filename"
  fi
  if test -f "$saved/$filename"; then
    cp "$saved/$filename" "$workspace/.struo/$filename"
    cp "$saved/$filename" "$preparation/selected/$filename"
  fi
done
python3 - <<'PY' > "$preparation/resources.json"
import json
import os
from pathlib import Path
path = Path('/sys/fs/cgroup') / next(line.split(':', 2)[2].lstrip('/') for line in Path('/proc/self/cgroup').read_text().splitlines() if line.startswith('0::'))
limits = {}
while path.is_relative_to('/sys/fs/cgroup'):
    for name in ['memory.max', 'cpu.max', 'cpuset.cpus.effective']:
        file = path / name
        if file.exists():
            limits[str(file)] = file.read_text().strip()
    path = path.parent
print(json.dumps(dict(cgroup=limits, affinity=sorted(os.sched_getaffinity(0))), indent=2))
PY
df -B1 -T "$workspace" > "$preparation/storage-before.txt"
MISE_AUTO_INSTALL=0 "$HOME/.local/bin/mise" exec rust@1.100.1 -- taskset -c 0-15 \
  python3 benchmarks/codex/warm-edit.py \
  "$root/.struo/benchmarks/codex-reference" \
  "$root/.struo/benchmarks/codex-warm-state" \
  "$results" \
  --struo "$binary" --source "$root" \
  --rust-bin "$HOME/.rustup/toolchains/1.99.1-x86_64-unknown-linux-gnu/bin" \
  --rounds 6 --variants cargo incremental --reuse-scratch \
  --cache-max-size 4GiB --state-max-size 2GiB \
  --rustflags='-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16'
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$binary.source.patch" -
df -B1 -T "$workspace" > "$preparation/storage-after.txt"
