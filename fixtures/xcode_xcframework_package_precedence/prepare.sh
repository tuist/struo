#!/bin/sh
set -eu

workspace="$1"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
framework="$scratch/Shared.framework"
arch="$(uname -m)"
module="$framework/Modules/Shared.swiftmodule/$arch-apple-macos"
mkdir -p "$workspace/Vendor" "$(dirname "$module")"
cat > "$framework/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleExecutable</key><string>Shared</string>
    <key>CFBundleIdentifier</key><string>com.example.shared</string>
    <key>CFBundlePackageType</key><string>FMWK</string>
    <key>CFBundleVersion</key><string>1</string>
</dict></plist>
PLIST
xcrun --sdk macosx swiftc -language-mode 5 -target "$arch-apple-macos14.0" -parse-as-library \
    -module-name Shared -enable-library-evolution -emit-module -emit-module-path "$module.swiftmodule" \
    -emit-module-interface-path "$module.swiftinterface" -emit-library -static "$workspace/Vendor.swift" -o "$framework/Shared"
xcodebuild -create-xcframework -framework "$framework" -output "$workspace/Vendor/Shared.xcframework" >/dev/null
