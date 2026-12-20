#!/bin/sh
set -e

slice=ios-arm64_x86_64-simulator
for name in Shared SupportKit; do
  bundle="Vendor/$name.xcframework"
  framework="$bundle/$slice/$name.framework"
  mkdir -p "$framework/Headers" "$framework/Modules"
  cat > "$bundle/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>AvailableLibraries</key>
  <array><dict>
    <key>LibraryIdentifier</key><string>ios-arm64_x86_64-simulator</string>
    <key>SupportedArchitectures</key><array><string>arm64</string><string>x86_64</string></array>
    <key>SupportedPlatform</key><string>ios</string>
    <key>SupportedPlatformVariant</key><string>simulator</string>
  </dict></array>
  <key>CFBundlePackageType</key><string>XFWK</string>
  <key>XCFrameworkFormatVersion</key><string>1.0</string>
</dict>
</plist>
EOF
  /usr/libexec/PlistBuddy -c "Add :AvailableLibraries:0:LibraryPath string $name.framework" "$bundle/Info.plist"
  cat > "$framework/Headers/Values.h" <<'EOF'
enum { demo_value = 1 };
EOF
  cat > "$framework/Modules/module.modulemap" <<'EOF'
framework module FrameworkName { umbrella header "Values.h" export * }
EOF
  sed -i '' "s/FrameworkName/$name/" "$framework/Modules/module.modulemap"
done

cat > value.c <<'EOF'
int demo_value = 1;
EOF
for arch in arm64 x86_64; do
  xcrun --sdk iphonesimulator clang -target "$arch-apple-ios15.0-simulator" -c value.c -o "value-$arch.o"
  xcrun libtool -static -o "value-$arch.a" "value-$arch.o"
done
xcrun lipo -create value-arm64.a value-x86_64.a -output "Vendor/Shared.xcframework/$slice/Shared.framework/Shared"
cp "Vendor/Shared.xcframework/$slice/Shared.framework/Shared" "Vendor/SupportKit.xcframework/$slice/SupportKit.framework/SupportKit"
rm value.c value-arm64.o value-x86_64.o value-arm64.a value-x86_64.a

interfaces="Vendor/Shared.xcframework/$slice/Shared.framework/Modules/Shared.swiftmodule"
mkdir "$interfaces"
cat > "$interfaces/arm64-apple-ios-simulator.swiftinterface" <<'EOF'
// swift-interface-format-version: 1.0
// swift-compiler-version: Apple Swift version 6.4.4
// swift-module-flags: -target arm64-apple-ios15.0-simulator -enable-library-evolution -module-name Shared
import Swift
EOF
cat > "$interfaces/x86_64-apple-ios-simulator.swiftinterface" <<'EOF'
// swift-interface-format-version: 1.0
// swift-compiler-version: Apple Swift version 6.4.4
// swift-module-flags: -target x86_64-apple-ios15.0-simulator -enable-library-evolution -module-name Shared
import SupportKit
EOF
