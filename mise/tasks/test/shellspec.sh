#!/usr/bin/env bash
#MISE description="Run the ShellSpec files, or the ones named, side by side with one merged JUnit report"
set -euo pipefail

# One ShellSpec process per file. `shellspec --jobs` shares output capture
# between its workers and loses it under load, while every example already has
# its own HOME, XDG roots, and workspace.
report="${STRUO_SPEC_REPORT:-report/shellspec}"
jobs="${STRUO_SPEC_JOBS:-$(getconf _NPROCESSORS_ONLN)}"

files=("$@")
if ((${#files[@]} == 0)); then
  files=(spec/*_spec.sh)
fi

rm -rf "$report"
mkdir -p "$report/files"
export STRUO_SPEC_REPORT="$report"
export STRUO_SPEC_SEED="${STRUO_SPEC_SEED:-$RANDOM}"

run_file() {
  local file="$1" out status=0 start=$SECONDS
  out="$STRUO_SPEC_REPORT/files/$(basename "$file" .sh)"
  mkdir -p "$out"
  # `--random` hands the order over in `./file`, which concurrent processes
  # would overwrite for each other, so shuffle the examples here instead.
  shellspec --random none --list examples:id "$file" 2>"$out/output.log" |
    python3 -I -c 'import random, sys; ids = sys.stdin.read().splitlines(); random.Random(sys.argv[1]).shuffle(ids); print("\n".join(ids))' \
      "$STRUO_SPEC_SEED:$file" >"$out/order"
  if grep -q . "$out/order"; then
    xargs shellspec --random none --output junit --reportdir "$out" \
      <"$out/order" >"$out/output.log" 2>&1 || status=$?
  else
    status=1
  fi
  # A file that dies before it reports must not look like a file that passed.
  if [[ ! -s "$out/results_junit.xml" ]]; then
    ((status)) || status=1
  fi
  if ((status)); then
    # One write per file, so that concurrent files cannot interleave.
    printf '%s\n' "FAILED $file ($((SECONDS - start))s)" "$(cat "$out/output.log")"
    printf '%s\n' "$file" >"$out/failed"
  else
    printf '%s\n' "passed $file ($((SECONDS - start))s)"
  fi
}
export -f run_file

# The longest files are close to the largest ones. Starting them first keeps
# one of them from running alone at the end.
start=$SECONDS
# shellcheck disable=SC2012
ls -S -- "${files[@]}" | xargs -P "$jobs" -I{} bash -c 'run_file "$1"' _ {}

python3 -I - "$report" "${#files[@]}" <<'PY'
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

report, expected = Path(sys.argv[1]), int(sys.argv[2])
merged = ET.Element("testsuites", name="struo")
totals = dict.fromkeys(["tests", "errors", "failures"], 0)
paths = sorted(report.glob("files/*/results_junit.xml"))
for path in paths:
    root = ET.parse(path).getroot()
    for name in totals:
        totals[name] += int(root.get(name, "0"))
    merged.extend(root.findall("testsuite"))
for name, value in totals.items():
    merged.set(name, str(value))
ET.ElementTree(merged).write(report / "results_junit.xml", encoding="UTF-8", xml_declaration=True)
print(f"{totals['tests']} examples in {len(paths)} files, {totals['failures']} failures, {totals['errors']} errors")
if len(paths) != expected:
    sys.exit(f"{expected - len(paths)} spec files wrote no report")
# An example with parameters is listed once and reported once per parameter set.
for path in paths:
    listed = len((path.parent / "order").read_text().split())
    reported = int(ET.parse(path).getroot().get("tests", "0"))
    if reported < listed:
        sys.exit(f"{path.parent.name} listed {listed} examples but reported {reported}")
PY

echo "ShellSpec ran ${#files[@]} files with $jobs at a time in $((SECONDS - start))s (STRUO_SPEC_SEED=$STRUO_SPEC_SEED)"
failed=("$report"/files/*/failed)
if [[ -e "${failed[0]}" ]]; then
  echo "Failed files:" >&2
  cat "${failed[@]}" >&2
  exit 1
fi
