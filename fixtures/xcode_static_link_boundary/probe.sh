#!/bin/sh
set -eu

app=$1/Contents/MacOS/App
bridge=$1/Contents/Frameworks/Bridge.framework/Bridge
class_count() {
    symbols=$(xcrun nm -gU "$1") || return
    printf '%s\n' "$symbols" | awk '$NF == "_OBJC_CLASS_$_PayloadMarker" { count++ } END { print count+0 }'
}
app_count=$(class_count "$app")
bridge_count=$(class_count "$bridge")
printf 'App defines PayloadMarker: %s\nBridge defines PayloadMarker: %s\n' "$app_count" "$bridge_count"
