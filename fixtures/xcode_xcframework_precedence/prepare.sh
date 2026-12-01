#!/bin/sh
set -eu

workspace="$1"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/Headers"
printf '%s\n' 'int vendor_value(void);' > "$scratch/Headers/Shared.h"
printf '%s\n' 'extern module Shared "Shared.map"' > "$scratch/Headers/module.modulemap"
printf '%s\n' 'module Shared { header "Shared.h" export * }' > "$scratch/Headers/Shared.map"
printf '%s\n' 'int vendor_value(void) { return 42; }' > "$scratch/Shared.c"
xcrun --sdk macosx clang -mmacosx-version-min=13.0 -c "$scratch/Shared.c" -o "$scratch/Shared.o"
xcrun libtool -static -o "$scratch/libShared.a" "$scratch/Shared.o"
xcodebuild -create-xcframework -library "$scratch/libShared.a" -headers "$scratch/Headers" -output "$workspace/Shared.xcframework" >/dev/null
mkdir "$workspace/Shared.xcframework/Docs"
ln -s ../Docs "$workspace/Shared.xcframework/macos-$(uname -m)/Documentation"
