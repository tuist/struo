#!/bin/sh
set -eu

arch=$(uname -m)
slice=Vendor/Shared.xcframework/ios-$arch-simulator
framework=$slice/Shared.framework
mkdir -p "$framework"
xcrun --sdk iphonesimulator clang -dynamiclib -target "$arch-apple-ios17.0-simulator" \
  -isysroot "$(xcrun --sdk iphonesimulator --show-sdk-path)" \
  -install_name '@rpath/Shared.framework/Shared' prebuilt.c -o "$framework/Shared"
cat > "$framework/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Shared</string>
<key>CFBundleIdentifier</key><string>com.example.Shared</string>
<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
<key>CFBundlePackageType</key><string>FMWK</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>CFBundleVersion</key><string>1</string>
</dict></plist>
PLIST
cat > Vendor/Shared.xcframework/Info.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>AvailableLibraries</key><array><dict>
<key>LibraryIdentifier</key><string>ios-$arch-simulator</string>
<key>LibraryPath</key><string>Shared.framework</string>
<key>SupportedArchitectures</key><array><string>$arch</string></array>
<key>SupportedPlatform</key><string>ios</string>
<key>SupportedPlatformVariant</key><string>simulator</string>
</dict></array>
<key>XCFrameworkFormatVersion</key><string>1.0</string>
</dict></plist>
PLIST
