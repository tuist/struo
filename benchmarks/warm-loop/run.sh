#!/bin/sh
#
# Measure Struo's warm-loop overhead: how long a no-op rebuild takes
# when every action already has a local cache hit. Guards against
# regressions like a change-tracker leak that adds seconds per build
# without changing any output.
#
# Reuses the deterministic 15-action fixture from
# benchmarks/cache-comparison/struo and forces the cache provider to
# local so no network or server is required.

set -eu

root="$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
repository="$(CDPATH= cd -- "$root/../.." && pwd)"
fixture="$repository/benchmarks/cache-comparison/struo"
raw_binary="${STRUO_BINARY:-$repository/target/release/struo}"
runs="${RUNS:-5}"
results="$root/results"
state="$root/.state"

# Resolve the binary before the timed command changes directory into
# the fixture. A relative STRUO_BINARY like `target/release/struo` would
# otherwise pass the existence check here (interpreted against the
# caller's cwd) and then fail during the run.
if ! binary="$(CDPATH= cd "$(dirname "$raw_binary")" 2>/dev/null && pwd)/$(basename "$raw_binary")"; then
  printf 'struo binary path %s could not be resolved\n' "$raw_binary" >&2
  exit 2
fi

if [ ! -x "$binary" ]; then
  printf 'struo binary not found at %s\n' "$binary" >&2
  printf 'build it with: mise exec -- cargo build --release --package struo-cli\n' >&2
  exit 2
fi

rm -rf "$state" "$results"
mkdir -p "$state/cache" "$state/config" "$results"

export BENCH_FIXTURE="$fixture" BENCH_STATE="$state" BENCH_BINARY="$binary"
build_cmd='cd "$BENCH_FIXTURE" && \
  STRUO_CACHE_PROVIDER=local \
  XDG_CACHE_HOME="$BENCH_STATE/cache" \
  XDG_CONFIG_HOME="$BENCH_STATE/config" \
  "$BENCH_BINARY" build distribution --format json --quiet'

cd "$repository"
sh -c "$build_cmd" >/dev/null

mise exec -- hyperfine \
  --shell=sh \
  --runs "$runs" \
  --warmup 0 \
  --export-json "$results/warm-loop.json" \
  --command-name struo-warm-loop \
  "$build_cmd"

"$root/check.sh" "$results/warm-loop.json" "$runs"
