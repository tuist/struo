#shellcheck shell=bash

Describe 'WatchKit storyboard resources'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  watch_toolchain_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk watchos --find ibtool >/dev/null 2>&1
  }

  write_storyboard() {
    cat > "$1" <<XML
<?xml version="1.0" encoding="UTF-8"?>
<document type="com.apple.InterfaceBuilder.WatchKit.Storyboard" version="3.0" toolsVersion="12120" targetRuntime="watchKit" $2>
    <device id="watch38" orientation="portrait"><adaptation id="fullscreen"/></device>
    <dependencies>
        <plugIn identifier="com.apple.InterfaceBuilder.IBCocoaTouchPlugin" version="12088"/>
        <plugIn identifier="com.apple.InterfaceBuilder.IBWatchKitPlugin" version="12029"/>
    </dependencies>
    <scenes>
        <scene sceneID="aou-V4-d1y">
            <objects><controller id="AgC-eL-Hgc"/></objects>
        </scene>
    </scenes>
</document>
XML
  }

  build_watch_resources() {
    mkdir -p "$WORKSPACE/Base.lproj"
    write_storyboard "$WORKSPACE/Interface.storyboard" 'initialViewController="AgC-eL-Hgc"'
    cp "$WORKSPACE/Interface.storyboard" "$WORKSPACE/Base.lproj/Interface.storyboard"
    write_storyboard "$WORKSPACE/Base.lproj/Secondary.storyboard" ''
    printf 'keep me\n' > "$WORKSPACE/Base.lproj/Message.txt"
    for target in Flat Localized; do
      case "$target" in
        Flat) resources='["Interface.storyboard"]'; actions='' ;;
        Localized)
          resources='["Base.lproj/Interface.storyboard", "Base.lproj/Secondary.storyboard", "Base.lproj/Message.txt"]'
          actions='prepackage_actions = ['"'"'{"outputs":[".struo/out/Localized/Localized.bundle/Generated.txt"],"contents":"generated"}'"'"']'
          ;;
      esac
      cat >> "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "$target"
kind = "apple_resource_bundle"
[target.attrs]
platform = "watchos"
sdk_variant = "device"
minimum_os = "10.0"
resources = $resources
$actions
TOML
    done
    failed=0
    for target in Flat Localized; do
      case "$target" in
        Flat) prefix= ;;
        Localized) prefix=Base.lproj/ ;;
      esac
      bundle="$WORKSPACE/.struo/out/$target/$target.bundle"
      for stage in cold restored; do
        if [ "$stage" = restored ]; then rm -rf "$WORKSPACE/.struo/out/$target"; fi
        (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo --format json build "$target" > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" </dev/null) || {
          cat "$WORKSPACE/build.err" >&2
          return 1
        }
        if [ "$stage" = restored ] && ! grep -q '"cache":"hit"' "$WORKSPACE/build.json"; then
          printf '%s: expected a cache hit restoring the bundle\n' "$target" >&2
          failed=1
        fi
        if [ "$(plutil -extract root raw -o - "$bundle/${prefix}Interface.plist")" != controller-AgC-eL-Hgc ]; then
          printf '%s: missing or invalid %sInterface.plist; actual bundle files:\n' "$target" "$prefix" >&2
          (cd "$bundle" && find . -type f | sort) >&2
          failed=1
        fi
        if [ -e "$bundle/${prefix}Interface.storyboardc" ] || [ -e "$bundle/${prefix}Secondary.storyboardc" ] || [ -e "$bundle/${prefix}Secondary.plist" ]; then
          printf '%s: unexpected intermediate storyboard or secondary plist\n' "$target" >&2
          failed=1
        fi
        if [ "$target" = Localized ] && [ "$(cat "$bundle/Base.lproj/Message.txt")" != 'keep me' ]; then
          printf '%s: missing unrelated localized resource\n' "$target" >&2
          failed=1
        fi
        if [ "$target" = Localized ] && [ "$(cat "$bundle/Generated.txt")" != generated ]; then
          printf '%s: missing generated resource\n' "$target" >&2
          failed=1
        fi
      done
    done
    if [ "$failed" = 0 ]; then
      mkdir "$SPEC_ROOT/shared"
      printf 'do not remove\n' > "$SPEC_ROOT/shared/Interface.plist"
      ln -s "$SPEC_ROOT/shared" "$bundle/Other.lproj"
      perl -pi -e 's/"Base\.lproj\/Interface\.storyboard", "Base\.lproj\/Secondary\.storyboard", //' "$WORKSPACE/struo.toml"
      (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo --format json build Localized > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" </dev/null) || {
        cat "$WORKSPACE/build.err" >&2
        return 1
      }
      [ ! -e "$bundle/Base.lproj/Interface.plist" ] && [ "$(cat "$bundle/Generated.txt")" = generated ] || {
        printf 'Removing the last storyboard must remove its linked plist and preserve generated resources\n' >&2
        failed=1
      }
      [ "$(cat "$SPEC_ROOT/shared/Interface.plist")" = 'do not remove' ] || failed=1
    fi
    return "$failed"
  }

  It 'packages only the linked WatchKit outputs at the flat and localized bundle paths'
    Skip if 'requires the watchOS Xcode toolchain' watch_toolchain_unavailable
    When call build_watch_resources
    The status should be success
    The stderr should be blank
  End

  It 'rejects a resource that the WatchKit linker would overwrite'
    Skip if 'requires the watchOS Xcode toolchain' watch_toolchain_unavailable
    mkdir -p "$WORKSPACE/Resources/Base.lproj"
    write_storyboard "$WORKSPACE/Resources/Base.lproj/Renamed.storyboard" 'initialViewController="AgC-eL-Hgc"'
    printf 'ordinary resource\n' > "$WORKSPACE/Resources/Base.lproj/Interface.plist"
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "Collision"
kind = "apple_resource_bundle"
[target.attrs]
platform = "watchos"
sdk_variant = "device"
minimum_os = "10.0"
resources = ["Resources"]
TOML
    When call struo build Collision
    The status should be failure
    The stderr should include 'resource output collision for `Base.lproj/Interface.plist` with the WatchKit storyboard linker'
  End

  It 'rejects an equivalent Unicode spelling of the bundle in script outputs'
    Skip if 'requires the watchOS Xcode toolchain' watch_toolchain_unavailable
    write_storyboard "$WORKSPACE/Interface.storyboard" 'initialViewController="AgC-eL-Hgc"'
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "Alias"
kind = "apple_resource_bundle"
[target.attrs]
platform = "watchos"
sdk_variant = "device"
minimum_os = "10.0"
bundle_name = "Caf\u00e9"
resources = ["Interface.storyboard"]
prepackage_actions = ['{"outputs":[".struo/out/Alias/Cafe\u0301.bundle/Ge\u0301nerated.txt"],"contents":"generated"}']
TOML
    When call struo build Alias
    The status should be failure
    The stderr should include "must use the bundle path spelling \`.struo/out/Alias/$(printf 'Caf\303\251.bundle/Ge\314\201nerated.txt')\`"
  End
End
