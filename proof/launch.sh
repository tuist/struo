#!/bin/bash
# usage: launch.sh BEFORE AFTER: build the benchmark app three ways, launch each, and report whether it keeps running.
set -eu
root="$PWD"; b="$root/benchmarks/xcode-large-app"; mkdir -p results home
# The simulator refuses extensions without a display name; the benchmark project sets none.
sed -i '' 's/write_plist(root \/ plist, {"NSExtension": {/write_plist(root \/ plist, {"CFBundleDisplayName": name, "NSExtension": {/' "$b/generate.py"
grep -c '"CFBundleDisplayName": name, "NSExtension"' "$b/generate.py"
python3 -B "$b/generate.py" "$root/work" --tier large
cd "$root/work"; export STRUO_CACHE_PROVIDER=local
device="$(xcrun simctl list devices available -j | python3 -c 'import json,sys; print(next(d["udid"] for r,ds in json.load(sys.stdin)["devices"].items() if "iOS" in r for d in ds if "iPhone" in d["name"]))')"
xcrun simctl boot "$device"; xcrun simctl bootstatus "$device" >/dev/null
id=org.example.benchmark.BenchmarkApp
try() {
  name="$1" app="$2"
  xcrun simctl uninstall "$device" $id || true
  xcrun simctl install "$device" "$app"
  xcrun simctl launch "$device" $id || true
  sleep 15; xcrun simctl io "$device" screenshot "$root/results/$name.png" 2>/dev/null
  if xcrun simctl spawn "$device" launchctl list | grep -i benchmarkapp; then echo "LAUNCH $name running"; else echo "LAUNCH $name exited"; fi
  xcrun simctl terminate "$device" $id || true
  find "$HOME/Library/Logs/DiagnosticReports" -name 'BenchmarkApp*' -exec mv {} "$root/results/$name.ips" \; || true
}
for s in before after; do
  bin="$1"; [ $s = after ] && bin="$2"
  rm -rf .struo; mkdir -p "$root/home-$s"; HOME="$root/home-$s" "$bin" build >"$root/results/$s.out" 2>&1
  echo "STUBS $s $(find .struo/out -name '*.tbd' | wc -l)"
  try $s "$root/work/.struo/out/BenchmarkApp/BenchmarkApp.app"
done
ls; w="$(ls -d *.xcworkspace *.xcodeproj 2>/dev/null | head -1)"; flag=-project; case "$w" in *.xcworkspace) flag=-workspace;; esac
xcodebuild $flag "$w" -scheme BenchmarkApp -configuration Debug -sdk iphonesimulator -destination "id=$device" -derivedDataPath "$root/dd" build >"$root/results/xcode.out" 2>&1 || tail -30 "$root/results/xcode.out"
try xcode "$root/dd/Build/Products/Debug-iphonesimulator/BenchmarkApp.app"
