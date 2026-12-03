#!/bin/sh
set -eu

cd "$(dirname "$0")"
out=Payload.xcframework
slice=$out/macos-arm64
mode=${1:-library}
case "$mode" in
    library|library-autolink)
        library=libPayload.a
        binary=$slice/$library
        headers=$slice/Headers
        mkdir -p "$headers"
        link=
        if [ "$mode" = library-autolink ]; then link=' link "Payload"'; fi
        printf 'module Payload { header "Payload.h"%s export * }\n' "$link" > "$headers/module.modulemap"
        headers_field='<key>HeadersPath</key><string>Headers</string>'
        ;;
    framework)
        library=Payload.framework
        framework=$slice/$library
        binary=$framework/Payload
        headers=$framework/Headers
        mkdir -p "$headers" "$framework/Modules"
        cat > "$framework/Modules/module.modulemap" <<'MAP'
framework module Payload {
    umbrella header "Payload.h"
    link framework "Payload"
    export *
}
MAP
        headers_field=
        ;;
    *) exit 2 ;;
esac
cp Payload.h "$headers/"
cat > "$out/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundlePackageType</key><string>XFWK</string>
<key>XCFrameworkFormatVersion</key><string>1.0</string>
<key>AvailableLibraries</key><array><dict>
<key>LibraryIdentifier</key><string>macos-arm64</string>
<key>LibraryPath</key><string>$library</string>
$headers_field
<key>SupportedArchitectures</key><array><string>arm64</string></array>
<key>SupportedPlatform</key><string>macos</string>
</dict></array>
</dict></plist>
PLIST
xcrun --sdk macosx clang -arch arm64 -mmacosx-version-min=13.0 -c Payload.m -o "$out/Payload.o"
xcrun --sdk macosx clang -arch arm64 -mmacosx-version-min=13.0 -c PayloadTag.c -o "$out/PayloadTag.o"
xcrun --sdk macosx ar -rcs "$binary" "$out/Payload.o" "$out/PayloadTag.o"
rm "$out/Payload.o" "$out/PayloadTag.o"
