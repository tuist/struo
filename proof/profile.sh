#!/bin/bash
# Phase table from the issue, then stack samples and session logs per scenario.
set -u
root="$PWD"; b="$root/benchmarks/xcode-large-app"; struo="$root/bin/struo"; mkdir -p results
python3 -B "$b/generate.py" "$root/profile-work" --tier large
PROFILE_CPU=1 python3 -B proof/profile.py "$b" "$struo"
export HOME="$root/profile-home"; cd profile-work
"$struo" build >/dev/null 2>&1
for s in noop leaf core; do
  [ "$s" = noop ] || python3 -B - "$b" "$s" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
import generate as g
path, text = (g.LEAF_EDIT, g.leaf_source) if sys.argv[2] == 'leaf' else (g.CORE_EDIT, g.core_source)
open(path, 'w').write(text(7))
PY
  export STRUO_LOG='struo=debug,struo_cli=debug,struo_core=debug,struo_cas=debug,struo_frontend=debug,warn'
  "$struo" build > "$root/results/$s.out" 2>&1 & pid=$!
  sample "$pid" 30 1 -mayDie -file "$root/results/$s.sample.txt" >/dev/null 2>&1
  wait "$pid"; echo "$s exit $?"
done
mkdir -p "$root/results/logs"; cp "$HOME"/Library/Logs/Struo/*.log "$root/results/logs/"
