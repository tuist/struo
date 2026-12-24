#!/bin/bash
# usage: cold.sh BEFORE AFTER: balanced clean builds, then launch the app the second binary built.
set -u
root="$PWD"; b="$root/benchmarks/xcode-large-app"; mkdir -p results
export STRUO_CACHE_PROVIDER=local; real="$HOME"; n=0
for s in warm before after after before before after after before; do
  n=$((n + 1)); bin="$1"; [ "$s" = after ] && bin="$2"
  rm -rf "$root/work" "$root/home"; mkdir "$root/home"; python3 -B "$b/generate.py" "$root/work" --tier large || exit 1
  cd "$root/work"; HOME="$root/home" python3 -B - "$bin" "$s" "$n" "$root/results/cold-$n.out" <<'PY' | tee -a "$root/results/cold.txt"
import subprocess, sys, time
t = time.perf_counter(); c = subprocess.run([sys.argv[1], 'build'], stdin=subprocess.DEVNULL, stdout=open(sys.argv[4], 'wb'), stderr=subprocess.STDOUT).returncode
print(f'COLD {sys.argv[2]} {sys.argv[3]} {time.perf_counter() - t:.3f} exit={c}')
PY
done
cd "$root/work"; HOME="$root/home" "$2" build >/dev/null 2>&1
find .struo/out -name '*.tbd' | wc -l; head -40 .struo/out/Module000/LinkStubs/Module000.framework/Module000.tbd | cut -c1-600
app="$root/work/.struo/out/BenchmarkApp/BenchmarkApp.app"
device="$(xcrun simctl list devices available -j | python3 -c 'import json,sys; print(next(d["udid"] for r,ds in json.load(sys.stdin)["devices"].items() if "iOS" in r for d in ds if "iPhone" in d["name"]))')"
xcrun simctl boot "$device"; xcrun simctl bootstatus "$device" >/dev/null
xcrun simctl install "$device" "$app" && xcrun simctl launch "$device" "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Info.plist")"
sleep 15; xcrun simctl spawn "$device" launchctl list | grep -i benchmark; xcrun simctl io "$device" screenshot "$root/results/launch.png"
