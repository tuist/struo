#shellcheck shell=bash

Describe 'Xcode framework asset catalog packaging'
  simulator_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1
  }

  inspect_framework() (
    setup_workspace || return
    trap cleanup_workspace EXIT
    cp -R "$REPO_ROOT/fixtures/xcode_framework_asset_partial/." "$WORKSPACE/" || return
    if [ "${2:-}" = authored ]; then
      project="$WORKSPACE/Demo.xcodeproj/project.pbxproj"
      sed \
        -e 's/children = (REF1,/children = (PARTIAL, REF1,/' \
        -e 's/files = (PALETTE_RESOURCES2_1)/files = (PALETTE_RESOURCES2_1, AUTHORED)/' \
        -e '/^  REF2 = /a\
  PARTIAL = {isa = PBXFileReference; lastKnownFileType = text.plist.xml; path = "assetcatalog-info.plist"; sourceTree = "<group>"; }; AUTHORED = {isa = PBXBuildFile; fileRef = PARTIAL; };
' \
        "$project" > "$SPEC_ROOT/project.pbxproj" || return
      mv "$SPEC_ROOT/project.pbxproj" "$project" || return
      plutil -create xml1 "$WORKSPACE/assetcatalog-info.plist" || return
      plutil -insert Origin -string Authored "$WORKSPACE/assetcatalog-info.plist" || return
    elif [ "${2:-}" = prepackage ]; then
      project="$WORKSPACE/Demo.xcodeproj/project.pbxproj"
      sed \
        -e 's/buildPhases = (PALETTE_SOURCES1, PALETTE_RESOURCES2)/buildPhases = (PALETTE_SOURCES1, CHECK, PALETTE_RESOURCES2)/' \
        -e '/^  REF2 = /a\
  CHECK = {isa = PBXShellScriptBuildPhase; name = "Check Framework"; shellPath = /bin/sh; shellScript = "sh CheckFramework.sh"; };
' \
        "$project" > "$SPEC_ROOT/project.pbxproj" || return
      mv "$SPEC_ROOT/project.pbxproj" "$project" || return
      cat > "$WORKSPACE/CheckFramework.sh" <<'SCRIPT' || return
set -eu
framework="$TARGET_BUILD_DIR/$PRODUCT_NAME.framework"
plist="$framework/Info.plist"
test "$(plutil -extract CFBundlePackageType raw "$plist")" = FMWK
test ! -e "$framework/assetcatalog-info.plist"
plutil -replace CFBundleName -string Checked "$plist"
cp "$plist" "$TARGET_BUILD_DIR/assetcatalog-info.plist"
SCRIPT
    fi
    target="$1"
    framework="$WORKSPACE/.struo/out/$1/$1.framework"
    if [ "$1" = Palette ]; then
      target=App
      app="$WORKSPACE/.struo/out/App/App.app"
      embedded="$app/Frameworks/Palette.framework"
      mkdir -p "$framework" || return
      printf '%s\n' 'stale catalog metadata' > "$framework/assetcatalog-info.plist" || return
    fi
    for build in cold warm; do
      STRUO_CHANGE_TRACKER=0 struo build "$target" --format json > "$SPEC_ROOT/$build.json" 2> "$SPEC_ROOT/$build.err" || {
        cat "$SPEC_ROOT/$build.err" >&2
        return 1
      }
      test -f "$framework/$1" || return
      codesign --verify --strict "$framework" || return
      test "$(plutil -extract CFBundlePackageType raw "$framework/Info.plist")" = FMWK || return
      test "$(plutil -extract CFBundleExecutable raw "$framework/Info.plist")" = "$1" || return
      if [ "${2:-}" = prepackage ]; then
        test "$(plutil -extract CFBundleName raw "$framework/Info.plist")" = Checked || return
        test "$(plutil -extract CFBundleName raw "$framework/../assetcatalog-info.plist")" = Checked || return
      fi
      if [ "$1" = Plain ]; then
        test ! -e "$framework/Assets.car" || return
        test ! -e "$framework/assetcatalog-info.plist" || return
        continue
      fi
      codesign --verify --strict "$app" || return
      codesign --verify --strict "$embedded" || return
      cmp "$framework/Assets.car" "$embedded/Assets.car" || return
      cmp "$framework/Info.plist" "$embedded/Info.plist" || return
      for bundle in "$embedded" "$framework"; do
        if [ "${2:-}" = authored ]; then
          cmp "$WORKSPACE/assetcatalog-info.plist" "$bundle/assetcatalog-info.plist" || return
        else
          test ! -e "$bundle/assetcatalog-info.plist" || return
        fi
      done
    done
  )

  It 'embeds the signed framework with its assets but no partial plist on cold and warm builds'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call inspect_framework Palette
    The status should be success
  End

  It 'preserves an authored resource with the old intermediate name'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call inspect_framework Palette authored
    The status should be success
  End

  It 'cleans the old intermediate before prepackage and preserves script edits'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call inspect_framework Palette prepackage
    The status should be success
  End

  It 'preserves signed mixed frameworks without an asset catalog'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call inspect_framework Plain
    The status should be success
  End
End
