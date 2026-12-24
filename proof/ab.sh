#!/bin/bash
# usage: ab.sh BEFORE_STRUO AFTER_STRUO: alternate two binaries over the same scenarios, then log and sample the second.
set -u
root="$PWD"; b="$root/benchmarks/xcode-large-app"; mkdir -p results/logs
export STRUO_CACHE_PROVIDER=local
for s in before after; do
  python3 -B "$b/generate.py" "$root/work-$s" --tier large || exit 1
  mkdir "$root/home-$s"
done
edit() { python3 -B - "$b" "$1" "$2" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
import generate as g
path, text = (g.LEAF_EDIT, g.leaf_source) if sys.argv[2] == 'leaf' else (g.CORE_EDIT, g.core_source)
open(path, 'w').write(text(int(sys.argv[3])))
PY
}
run() { # side scenario pair
  bin="$BEFORE"; [ "$1" = after ] && bin="$AFTER"
  python3 -B - "$bin" "$root/home-$1" "$root/results/$1-$2-$3.out" "$1" "$2" "$3" <<'PY'
import os, subprocess, sys, time
binary, home, out, side, scenario, pair = sys.argv[1:]
env = dict(PATH='/usr/bin:/bin:/usr/sbin:/sbin', HOME=home, STRUO_CACHE_PROVIDER='local')
if 'DEVELOPER_DIR' in os.environ: env['DEVELOPER_DIR'] = os.environ['DEVELOPER_DIR']
t = time.perf_counter()
code = subprocess.run([binary, 'build'], stdin=subprocess.DEVNULL, stdout=open(out, 'wb'), stderr=subprocess.STDOUT, env=env).returncode
line = f'AB {side} {scenario} {pair} {time.perf_counter() - t:.3f} exit={code}'
print(line, flush=True); open(os.path.dirname(out) + '/ab.txt', 'a').write(line + '\n')
PY
}
BEFORE="$1"; AFTER="$2"
both() { # scenario pair
  order="before after"; [ $(($2 % 2)) = 0 ] && order="after before"
  for s in $order; do cd "$root/work-$s"; [ "$1" = noop ] || edit "$1" "$2"; run "$s" "$1" "$2"; done
}
both noop 0; both noop 0
for i in 1 2 3 4 5; do both noop "$i"; both leaf "$i"; both core "$i"; done
# Both sides hold the same sources now, so their products must match.
for s in before after; do (cd "$root/work-$s"/.struo/out/BenchmarkApp/BenchmarkApp.app && find . -type f | sort | xargs shasum -a 256 > "$root/results/$s.sha"); codesign --verify --deep --strict "$root/work-$s/.struo/out/BenchmarkApp/BenchmarkApp.app"; echo "codesign $s $?"; done
diff "$root/results/before.sha" "$root/results/after.sha" > "$root/results/products.diff"; echo "products differ: $(grep -c '^<' "$root/results/products.diff") of $(wc -l < "$root/results/after.sha")"
export HOME="$root/home-after"; cd "$root/work-after"
rm -f "$HOME"/Library/Logs/Struo/*.log
for s in noop leaf core; do
  [ "$s" = noop ] || edit "$s" 9
  STRUO_LOG='struo=debug,struo_cli=debug,struo_core=debug,struo_cas=debug,struo_frontend=debug,warn' "$AFTER" build > "$root/results/$s.out" 2>&1 & pid=$!
  sample "$pid" 30 1 -mayDie -file "$root/results/$s.sample.txt" >/dev/null 2>&1
  wait "$pid"; echo "$s exit $?"
done
cp "$HOME"/Library/Logs/Struo/*.log "$root/results/logs/"
