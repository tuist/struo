#!/bin/bash
# usage: launch.sh STRUO: build the benchmark app, install it, launch it, and check that it keeps running.
set -eu
root="$PWD"; b="$root/benchmarks/xcode-large-app"; mkdir -p results home
# The simulator refuses extensions without a display name; the benchmark project sets none.
sed -i '' 's/write_plist(root \/ plist, {"NSExtension": {/write_plist(root \/ plist, {"CFBundleDisplayName": name, "NSExtension": {/' "$b/generate.py"
grep -c '"CFBundleDisplayName": name, "NSExtension"' "$b/generate.py"
python3 -B "$b/generate.py" "$root/work" --tier large
cd "$root/work"; HOME="$root/home" STRUO_CACHE_PROVIDER=local "$1" build >"$root/results/build.out" 2>&1
find .struo/out -name '*.tbd' | wc -l
app="$root/work/.struo/out/BenchmarkApp/BenchmarkApp.app"
otool -L "$app/BenchmarkApp" | head -5
device="$(xcrun simctl list devices available -j | python3 -c 'import json,sys; print(next(d["udid"] for r,ds in json.load(sys.stdin)["devices"].items() if "iOS" in r for d in ds if "iPhone" in d["name"]))')"
xcrun simctl boot "$device"; xcrun simctl bootstatus "$device" >/dev/null
xcrun simctl install "$device" "$app"
xcrun simctl launch "$device" "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Info.plist")"
sleep 15; xcrun simctl io "$device" screenshot "$root/results/launch.png"
xcrun simctl spawn "$device" launchctl list | grep -i benchmark
echo LAUNCHED
