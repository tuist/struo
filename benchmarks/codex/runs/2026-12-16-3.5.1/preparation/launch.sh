#!/usr/bin/env bash
set -euo pipefail
root="$PWD"
binary="$(realpath "$1")"
source="$(realpath "$2")"
backup="$root/.amp/in/orb-backup"
state="$root/.struo/benchmarks/codex-final-state"
reference="$root/.struo/benchmarks/codex-reference"
rust="$HOME/.rustup/toolchains/1.99.1-x86_64-unknown-linux-gnu/bin"
preparation="$backup/codex-final-preparation"
test -f "$backup/codex-final-cold-cargo/completed.json"
test ! -e "$state/stateless/cache"
test ! -e "$state/stateless/cargo-home"
test ! -e "$state/stateless/checkout/codex-rs/.struo"
test ! -e "$preparation"
test -z "$(git -C "$source" status --porcelain --untracked-files=no)"
mkdir "$preparation"
cp "$0" "$preparation/launch.sh"
sha256sum "$binary" > "$preparation/executable.sha256"
git -C "$source" rev-parse HEAD > "$preparation/source-revision.txt"
df -B1 -T . > "$preparation/storage-before.txt"
cat /proc/self/cgroup > "$preparation/cgroup-membership.txt"
cat /sys/fs/cgroup/amp.slice/amp-workload.slice/memory.max > "$preparation/memory.max"
cat /sys/fs/cgroup/amp.slice/amp-workload.slice/cpu.max > "$preparation/cpu.max"
amp orb service list > "$preparation/services.txt"
ps -eo pid,ppid,pcpu,comm > "$preparation/processes-before.txt"
run() {
  local name="$1" rounds="$2" variant="$3" scope="$4"
  shift 4
  taskset -c 0-15 python3 benchmarks/codex/warm-edit.py \
    "$reference" "$state" "$backup/codex-final-$name" \
    --struo "$binary" --source "$source" --rust-bin "$rust" \
    --rounds "$rounds" --variants cargo "$variant" --edit-scope "$scope" \
    --cache-max-size 4GiB --state-max-size 2GiB \
    --rustflags='-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16' "$@"
  df -B1 -T . > "$preparation/storage-after-$name.txt"
}
run default-cli 6 stateless cli --reuse-scratch
run default-shared 6 stateless build-info --reuse-scratch
# Remove only the now-validated disposable route to make room for compiler state.
test -z "$(git -C "$state/stateless/checkout" status --porcelain --untracked-files=no)"
python3 - "$state/stateless/checkout/codex-rs" <<'PY' > "$preparation/stateless-tracker.txt"
import os
from pathlib import Path
import signal
import sys
for process in Path('/proc').iterdir():
    if not process.name.isdigit():
        continue
    try:
        args = (process / 'cmdline').read_bytes().rstrip(b'\0').split(b'\0')
        if args[-1] == b'__change-tracker' and sys.argv[1].encode() in args:
            print(process.name, flush=True)
            os.kill(int(process.name), signal.SIGTERM)
    except (OSError, IndexError):
        pass
PY
rm -rf "$state/stateless"
git clone --quiet --shared "$reference" "$state/incremental/checkout"
git -C "$state/incremental/checkout" checkout --quiet --detach 6837a0f91427b6e31a8b360befacdab0552bbc36
printf '[local_execution_state]\nenabled = true\nmax_size = "2GiB"\n' > "$state/incremental/checkout/codex-rs/struo.toml"
run incremental-cli 20 incremental cli --reuse-scratch
run incremental-shared 6 incremental build-info --reuse-scratch
test -z "$(git -C "$source" status --porcelain --untracked-files=no)"
df -B1 -T . > "$preparation/storage-after.txt"
printf 'All four final Codex comparison populations completed.\n'
