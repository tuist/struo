#!/usr/bin/env bash
#MISE description="Run the ShellSpec files, or the ones named, side by side with one merged JUnit report"
set -euo pipefail

# One ShellSpec process per few examples. `shellspec --jobs` shares output
# capture between its workers and loses it under load, while every example
# already has its own HOME, XDG roots, and workspace. Whole files are too coarse:
# the longest one takes most of the run on its own.
report="${STRUO_SPEC_REPORT:-report/shellspec}"
jobs="${STRUO_SPEC_JOBS:-$(getconf _NPROCESSORS_ONLN)}"
examples_per_process=3

files=("$@")
if ((${#files[@]} == 0)); then
  files=(spec/*_spec.sh)
fi

rm -rf "$report"
mkdir -p "$report/files"
export STRUO_SPEC_REPORT="$report"
export STRUO_SPEC_SEED="${STRUO_SPEC_SEED:-$RANDOM}"

# `--random` hands the order over in `./file`, which concurrent processes would
# overwrite for each other, so shuffle the examples here instead.
list_file() {
  local file="$1" name
  name="$(basename "$file" .sh)"
  mkdir -p "$STRUO_SPEC_REPORT/files/$name"
  shellspec --random none --list examples:id "$file" 2>"$STRUO_SPEC_REPORT/files/$name/list.log" |
    python3 -I -c 'import random, sys; ids = sys.stdin.read().splitlines(); random.Random(sys.argv[1]).shuffle(ids); print("\n".join(ids))' \
      "$STRUO_SPEC_SEED:$file" >"$STRUO_SPEC_REPORT/files/$name/examples"
  if ! grep -q . "$STRUO_SPEC_REPORT/files/$name/examples"; then
    printf '%s\n' "FAILED $file lists no examples" "$(cat "$STRUO_SPEC_REPORT/files/$name/list.log")"
    return 1
  fi
  split -l "$2" -d -a 3 "$STRUO_SPEC_REPORT/files/$name/examples" "$STRUO_SPEC_REPORT/files/$name/order."
}
export -f list_file

run_examples() {
  local order="$1" out status=0 start=$SECONDS label
  out="${order/\/order./\/run.}"
  mkdir -p "$out"
  xargs shellspec --random none --output junit --reportdir "$out" \
    <"$order" >"$out/output.log" 2>&1 || status=$?
  # A process that dies before it reports must not look like one that passed.
  if [[ ! -s "$out/results_junit.xml" ]]; then
    ((status)) || status=1
  fi
  label="$(tr '\n' ' ' <"$order")($((SECONDS - start))s)"
  if ((status)); then
    # One write per process, so that concurrent ones cannot interleave.
    printf '%s\n' "FAILED $label" "$(cat "$out/output.log")"
    printf '%s\n' "$label" >"$out/failed"
  else
    printf '%s\n' "passed $label"
  fi
}
export -f run_examples

start=$SECONDS
# The report below fails the run when a file lists no examples.
printf '%s\n' "${files[@]}" | xargs -P "$jobs" -I{} bash -c 'list_file "$1" "$2"' _ {} "$examples_per_process" || true

# The longest files are close to the largest ones. Starting them first keeps
# a long example from running alone at the end.
# shellcheck disable=SC2012
ls -S -- "${files[@]}" | while IFS= read -r file; do
  printf '%s\n' "$report/files/$(basename "$file" .sh)"/order.*
done | xargs -P "$jobs" -I{} bash -c 'run_examples "$1"' _ {}

python3 -I - "$report" "${#files[@]}" <<'PY'
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

report, expected = Path(sys.argv[1]), int(sys.argv[2])
merged = ET.Element("testsuites", name="struo")
totals = dict.fromkeys(["tests", "errors", "failures"], 0)
orders = sorted(report.glob("files/*/order.*"))
paths = [order.with_name(order.name.replace("order.", "run.")) / "results_junit.xml" for order in orders]
missing = [str(path.parent) for path in paths if not path.exists()]
paths = [path for path in paths if path.exists()]
for path in paths:
    root = ET.parse(path).getroot()
    for name in totals:
        totals[name] += int(root.get(name, "0"))
    merged.extend(root.findall("testsuite"))
for name, value in totals.items():
    merged.set(name, str(value))
ET.ElementTree(merged).write(report / "results_junit.xml", encoding="UTF-8", xml_declaration=True)
files = len({order.parent for order in orders})
print(f"{totals['tests']} examples in {files} files, {totals['failures']} failures, {totals['errors']} errors")
if files != expected or missing:
    sys.exit(f"{expected - files} spec files listed no examples, no report from: {missing}")
# An example with parameters is listed once and reported once per parameter set.
for order in orders:
    path = order.with_name(order.name.replace("order.", "run.")) / "results_junit.xml"
    if not path.exists():
        continue
    listed = len(order.read_text().split())
    reported = int(ET.parse(path).getroot().get("tests", "0"))
    if reported < listed:
        sys.exit(f"{path.parent} listed {listed} examples but reported {reported}")
PY

echo "ShellSpec ran ${#files[@]} files with $jobs at a time in $((SECONDS - start))s (STRUO_SPEC_SEED=$STRUO_SPEC_SEED)"
failed=("$report"/files/*/run.*/failed)
if [[ -e "${failed[0]}" ]]; then
  echo "Failed examples:" >&2
  cat "${failed[@]}" >&2
  exit 1
fi
