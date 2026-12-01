#!/bin/sh
#
# Read a hyperfine JSON result and enforce a catastrophic-regression
# ceiling on the median warm-loop time. The ceiling is intentionally
# loose (a warm build of the 15-action fixture should finish in well
# under a second on a healthy system); tighten once baseline data on
# main is available.

set -eu

file="${1:?path to hyperfine json required}"
expected_runs="${2:-}"
ceiling_seconds="${CEILING_SECONDS:-10}"

case "$ceiling_seconds" in
  ''|*[!0-9]*)
    printf 'FAIL: CEILING_SECONDS must be a nonnegative integer (got %s).\n' \
      "$ceiling_seconds" >&2
    exit 2
    ;;
esac

if ! stats="$(mise exec -- jq -ers --argjson ceiling "$ceiling_seconds" --arg runs "$expected_runs" '
    select(length == 1) | .[0]
    | select(.schema_version == 2 and (.results | type == "array" and length == 1))
    | .results[0].measurements
    | select(type == "array" and length > 0)
    | select($runs == "" or length == ($runs | tonumber))
    | select(all(.exit_code == 0 and .time_wall_clock.unit == "second" and
        (.time_wall_clock.value | type == "number" and isfinite and (isnan | not) and . >= 0)))
    | map(.time_wall_clock.value) | sort
    | (length / 2 | floor) as $mid
    | (if length % 2 == 1 then .[$mid] else .[$mid - 1] + (.[$mid] - .[$mid - 1]) / 2 end) as $median
    | [$median, .[0], .[-1], ($median > $ceiling)] | @tsv
  ' "$file")"; then
  printf 'FAIL: expected successful Hyperfine 2 wall-clock samples in seconds (%s).\n' "$file" >&2
  exit 2
fi
read -r median min max exceeded <<EOF
$stats
EOF

printf 'warm-loop median: %ss  min: %ss  max: %ss  ceiling: %ss\n' \
  "$median" "$min" "$max" "$ceiling_seconds"

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    printf '### Warm-loop bench\n\n'
    printf '| median | min | max | ceiling |\n'
    printf '| --- | --- | --- | --- |\n'
    printf '| %ss | %ss | %ss | %ss |\n\n' "$median" "$min" "$max" "$ceiling_seconds"
  } >> "$GITHUB_STEP_SUMMARY"
fi

if [ "$exceeded" = true ]; then
  printf 'FAIL: warm-loop median (%ss) exceeded catastrophic ceiling (%ss).\n' \
    "$median" "$ceiling_seconds" >&2
  exit 1
fi
