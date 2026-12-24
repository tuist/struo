#!/bin/bash
# usage: 626.sh FIXED_STRUO
set -u
fixed="$1"; work="$(mktemp -d)"; cd "$work"
for v in 3.4.0 4.4.0; do
  mkdir "$v"; (cd "$v" && curl -fsSL "https://github.com/tuist/struo/releases/download/$v/struo-$v-aarch64-apple-darwin.tar.gz" | tar xz)
done
mkdir -p app/Sources app/Frameworks src fw
echo 'public struct A { public init() {}; public var value: Int { 1 } }' > src/CoreA.swift
echo 'public struct B { public init() {}; public var value: Int { 2 } }' > src/CoreB.swift
printf 'import CoreA\nimport CoreB\npublic struct Top { public init() {}; public var a: A { A() }; public var b: B { B() } }\n' > src/Top.swift
for m in CoreA CoreB Top; do
  f="fw/$m.framework"; mkdir -p "$f/Modules/$m.swiftmodule"
  extra=(); [ "$m" = Top ] && extra=(-F fw -framework CoreA -framework CoreB)
  xcrun --sdk iphonesimulator swiftc -target arm64-apple-ios17.0-simulator -module-name "$m" -swift-version 5 -enable-library-evolution \
    -emit-library -emit-module -emit-module-path "$f/Modules/$m.swiftmodule/arm64-apple-ios-simulator.swiftmodule" \
    -emit-module-interface-path "$f/Modules/$m.swiftmodule/arm64-apple-ios-simulator.swiftinterface" \
    -Xlinker -install_name -Xlinker "@rpath/$m.framework/$m" ${extra[@]+"${extra[@]}"} -o "$f/$m" "src/$m.swift" || exit 1
  cat > "$f/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>CFBundleExecutable</key><string>$m</string><key>CFBundleIdentifier</key><string>dev.example.$m</string><key>CFBundleName</key><string>$m</string><key>CFBundlePackageType</key><string>FMWK</string><key>CFBundleShortVersionString</key><string>1.0</string><key>CFBundleVersion</key><string>1</string><key>MinimumOSVersion</key><string>17.0</string></dict></plist>
P
done
for m in CoreA CoreB Top; do
  xcodebuild -create-xcframework -framework "fw/$m.framework" -output "app/Frameworks/$m.xcframework" || exit 1
done
grep -h '^import' app/Frameworks/Top.xcframework/*/Top.framework/Modules/Top.swiftmodule/*.swiftinterface
cat > app/Project.swift <<'P'
import ProjectDescription
let project = Project(name: "Repro", targets: [
  .target(name: "ReproApp", destinations: .iOS, product: .app, bundleId: "dev.example.repro",
    deploymentTargets: .iOS("17.0"), infoPlist: .default, sources: ["Sources/**"],
    dependencies: [.xcframework(path: "Frameworks/CoreA.xcframework"), .xcframework(path: "Frameworks/CoreB.xcframework"), .xcframework(path: "Frameworks/Top.xcframework")]),
])
P
cat > app/Sources/App.swift <<'P'
import SwiftUI
import Top
@main struct ReproApp: App {
    init() { print("PROOF value", Top().a.value + Top().b.value) }
    var body: some Scene { WindowGroup { Text("\(Top().a.value + Top().b.value)") } }
}
P
printf 'import ProjectDescription\nlet tuist = Tuist()\n' > app/Tuist.swift
(cd app && mise x tuist@4.200.5 -- tuist generate --no-open) || exit 1
echo "== xcodebuild"
(cd app && xcodebuild -workspace Repro.xcworkspace -scheme ReproApp -destination 'generic/platform=iOS Simulator' ARCHS=arm64 -derivedDataPath "$work/dd" build 2>&1 | tail -3)
xapp="$(find "$work/dd/Build/Products" -maxdepth 3 -name ReproApp.app)"
export STRUO_CACHE_PROVIDER=local
real_home="$HOME"; status=0
for bin in "$work/3.4.0/struo" "$work/4.4.0/struo" "$fixed"; do
  export HOME="$work/home-$RANDOM"; mkdir -p "$HOME"
  echo "== $("$bin" --version) ($bin)"
  rm -rf app/.struo
  (cd app && "$bin" build ReproApp) > build.log 2>&1; status=$?; tail -15 build.log; echo "exit $status"
done
echo "== validate"; (cd app && "$fixed" query --help | head -40; "$fixed" query targets --format json | grep -c kind)
export HOME="$real_home"
sapp="$(find app/.struo/out -name ReproApp.app -type d | head -1)"
for a in "$xapp" "$sapp"; do echo "-- $a"; ls "$a/Frameworks"; otool -L "$a/ReproApp" | grep rpath | awk '{print $1}' | sort; done
echo "== launch"
device="$(xcrun simctl list devices available -j | python3 -c 'import json,sys; print(next(d["udid"] for r,ds in json.load(sys.stdin)["devices"].items() if "iOS" in r for d in ds if "iPhone" in d["name"]))')"
xcrun simctl boot "$device"; xcrun simctl bootstatus "$device" >/dev/null
xcrun simctl install "$device" "$sapp"
xcrun simctl launch --console-pty "$device" dev.example.repro > launch.log 2>&1 & p=$!; sleep 25; kill $p; cat launch.log
exit "$status"
