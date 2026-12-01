#!/usr/bin/env bash
set -euo pipefail

root="$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
benchmark="$root/benchmarks/cache-comparison"
result="$(mktemp "${TMPDIR:-/tmp}/struo-autoresearch.XXXXXX.json")"
started_server=0

cleanup() {
  find "$result" -maxdepth 0 -type f -delete
  if [[ "$started_server" == 1 ]]; then
    "$benchmark/server.sh" stop
  fi
}
trap cleanup EXIT INT TERM

cd "$root"
mise exec -- cargo build --quiet --release -p struo-cli
"$benchmark/verify-fixtures.sh"

if ! "$benchmark/run-struo.sh" >/dev/null 2>&1; then
    "$benchmark/server.sh" start >/dev/null
    started_server=1
    "$benchmark/run-struo.sh" >/dev/null
fi

mise exec -- hyperfine \
  --shell=sh \
  --runs 40 \
  --warmup 5 \
  --export-json "$result" \
  './benchmarks/cache-comparison/run-struo.sh' \
  >/dev/null

mise exec -- jq -ers '
  select(length == 1) | .[0]
  | select(.schema_version == 2 and (.results | type == "array" and length == 1))
  | .results[0].summary.time_wall_clock
  | select(.unit == "second" and .count == 40)
  | [.median, .mean, .stddev]
  | select(all(type == "number" and (isnan | not) and . >= 0))
  | map(. * 1000) | select(all(isfinite))
  | "METRIC local_hit_ms=\(.[0])",
    "METRIC mean_ms=\(.[1])",
    "METRIC stddev_ms=\(.[2])"
' "$result"
