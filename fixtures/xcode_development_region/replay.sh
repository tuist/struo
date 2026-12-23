#!/bin/bash
set -eu

engine=$1
fixture=$(cd "$(dirname "$0")" && pwd)
root=$(mktemp -d -t development-region.XXXXXX)
trap 'rm -rf "$root"' EXIT

build_variant() {
  local name=$1 config=$2 workspace="$root/$1" plist
  mkdir -p "$workspace"
  cp -R "$fixture/App.xcodeproj" "$fixture/main.swift" "$fixture/"*.plist "$fixture/"*.xcconfig "$workspace/"
  if [[ $name == absent ]]; then
    sed -i '' 's/ developmentRegion = fr;//' "$workspace/App.xcodeproj/project.pbxproj"
  elif [[ $name == *-target-inherited ]]; then
    printf 'DEVELOPMENT_LANGUAGE = $(inherited)\n' > "$workspace/Override.xcconfig"
  elif [[ $name == *-inherited ]]; then
    printf 'DEVELOPMENT_LANGUAGE = $(inherited)\n' >> "$workspace/Project.xcconfig"
  fi
  if [[ $engine == xcode ]]; then
    xcodebuild -project "$workspace/App.xcodeproj" -target App -configuration "$config" \
      CONFIGURATION_BUILD_DIR="$workspace/out" OBJROOT="$workspace/obj" -quiet > "$workspace/build.log" 2>&1 || { cat "$workspace/build.log" >&2; return 1; }
    plist="$workspace/out/App.app/Contents/Info.plist"
  else
    cat > "$workspace/struo.star" <<STAR
xcode_workspace(
    name = "project",
    srcs = ["App.xcodeproj/project.pbxproj"],
    configuration = "$config",
    project = "App.xcodeproj",
)
STAR
    STRUO_CHANGE_TRACKER=0 "$engine" -C "$workspace" build App --format json > "$workspace/build.log" 2>&1 || { cat "$workspace/build.log" >&2; return 1; }
    plist="$workspace/.struo/out/App/App.app/Contents/Info.plist"
  fi
  local region identifier
  region=$(plutil -extract CFBundleDevelopmentRegion raw -o - "$plist")
  identifier=$(plutil -extract CFBundleIdentifier raw -o - "$plist")
  printf '%s: %s (%s)\n' "$name" "$region" "$identifier"
}

build_variant authored Debug
build_variant generated Generated
build_variant authored-override Override
build_variant generated-override GeneratedOverride
build_variant literal Control
build_variant absent Debug
build_variant authored-inherited Debug
build_variant generated-inherited Generated
build_variant authored-target-inherited Override
build_variant generated-target-inherited GeneratedOverride
