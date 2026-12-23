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
      cat >> "$WORKSPACE/struo.star" <<STAR
apple_resource_bundle(
    name = "$target",
    platform = "watchos",
    sdk_variant = "device",
    minimum_os = "10.0",
    resources = $resources,
    $actions
)
STAR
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
      perl -pi -e 's/"Base\.lproj\/Interface\.storyboard", "Base\.lproj\/Secondary\.storyboard", //' "$WORKSPACE/struo.star"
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

  watch_simulator_toolchain_unavailable() {
    watch_toolchain_unavailable || ! xcrun --sdk watchsimulator --show-sdk-path >/dev/null 2>&1
  }

  build_watch_app() {
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo --format json build ExampleWatch > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" </dev/null) || {
      cat "$WORKSPACE/build.err" >&2
      return 1
    }
    [ "$(cat "$app/Message.txt")" = 'ordinary resource' ] || return 1
    codesign --verify --strict "$app"
  }

  remove_watch_storyboard_from_project() {
    project="$WORKSPACE/Watch.xcodeproj/project.pbxproj"
    sed 's/files = (000000000000000000000009, /files = (/' "$project" > "$project.tmp" || return 1
    mv "$project.tmp" "$project"
  }

  check_watch_app() {
    cp -R "$REPO_ROOT/fixtures/xcode_watch_storyboard/." "$WORKSPACE/" || return 1
    app="$WORKSPACE/.struo/out/ExampleWatch/ExampleWatch.app"
    prefix=
    if [ "$1" = localized ]; then
      prefix=Base.lproj/
      mkdir "$WORKSPACE/Base.lproj" || return 1
      mv "$WORKSPACE/Interface.storyboard" "$WORKSPACE/Base.lproj/" || return 1
      project="$WORKSPACE/Watch.xcodeproj/project.pbxproj"
      sed '/000000000000000000000008 = /c\
  000000000000000000000008 = {isa = PBXVariantGroup; children = (000000000000000000000012); name = Interface.storyboard; sourceTree = "<group>"; };\
  000000000000000000000012 = {isa = PBXFileReference; lastKnownFileType = file.storyboard; name = Base; path = Base.lproj/Interface.storyboard; sourceTree = "<group>"; };' "$project" > "$project.tmp" || return 1
      mv "$project.tmp" "$project" || return 1
    fi

    for stage in cold restored; do
      if [ "$stage" = restored ]; then rm -rf "$WORKSPACE/.struo/out/ExampleWatch"; fi
      build_watch_app || return 1
      if [ "$stage" = restored ] && ! grep -q '"cache":"hit"' "$WORKSPACE/build.json"; then
        printf 'Expected a cache hit on the restored Watch app\n' >&2
        return 1
      fi
      if [ ! -f "$app/${prefix}Interface.plist" ] || [ ! -f "$app/${prefix}Interface-notification.plist" ] || [ -e "$app/${prefix}Interface.storyboardc" ]; then
        printf 'Unexpected storyboard layout (%s, %s):\n' "$1" "$stage" >&2
        (cd "$app" && find . -name 'Interface*' | sort) >&2
        return 1
      fi
      [ "$(plutil -extract root raw -o - "$app/${prefix}Interface.plist")" = controller-AAA-AA-AAA ] || return 1
      plutil -extract categories xml1 -o - "$app/${prefix}Interface-notification.plist" | grep -q '<key>example</key>' || return 1
    done

    storyboard="$WORKSPACE/${prefix}Interface.storyboard"
    sed 's/AAA-AA-AAA/HHH-HH-HHH/g' "$storyboard" > "$storyboard.tmp" || return 1
    mv "$storyboard.tmp" "$storyboard" || return 1
    build_watch_app || return 1
    [ "$(plutil -extract root raw -o - "$app/${prefix}Interface.plist")" = controller-HHH-HH-HHH ] || return 1

    sed '/<scene sceneID="CCC-CC-CCC">/,/<\/scene>/d' "$storyboard" > "$storyboard.tmp" || return 1
    mv "$storyboard.tmp" "$storyboard" || return 1
    build_watch_app || return 1
    [ -f "$app/${prefix}Interface.plist" ] && [ ! -e "$app/${prefix}Interface-notification.plist" ] || {
      printf 'Removing the notification scene must remove its plist, not the main plist\n' >&2
      return 1
    }

    remove_watch_storyboard_from_project || return 1
    build_watch_app || return 1
    [ ! -e "$app/${prefix}Interface.plist" ] && [ ! -e "$app/${prefix}Interface-notification.plist" ]
  }

  check_watch_app_without_storyboards() {
    cp -R "$REPO_ROOT/fixtures/xcode_watch_storyboard/." "$WORKSPACE/" || return 1
    app="$WORKSPACE/.struo/out/ExampleWatch/ExampleWatch.app"
    remove_watch_storyboard_from_project || return 1
    build_watch_app || return 1
    [ ! -e "$app/Interface.plist" ] && [ ! -e "$app/Interface-notification.plist" ] && [ ! -e "$app/Interface.storyboardc" ]
  }

  check_watch_app_keeps_undeclared_script_storyboard_plist() {
    fixture="$REPO_ROOT/fixtures/xcode_watch_storyboard"
    cp "$fixture/main.swift" "$fixture/Message.txt" "$WORKSPACE/" || return 1
    app="$WORKSPACE/.struo/out/ExampleWatch/ExampleWatch.app"
    cat > "$WORKSPACE/struo.star" <<'STAR'
apple_application(
    name = "ExampleWatch",
    srcs = ["main.swift"],
    platform = "watchos",
    sdk_variant = "simulator",
    minimum_os = "10.0",
    bundle_id = "com.example.demo.watchkitapp",
    resources = ["Message.txt"],
    prepackage_actions = ["{\"shell\":\"/bin/sh\",\"script\":\"echo generated > .struo/out/ExampleWatch/ExampleWatch.app/Interface.plist\"}"],
)
STAR
    build_watch_app || return 1
    [ "$(cat "$app/Interface.plist")" = generated ]
  }

  ios_simulator_toolchain_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1
  }

  check_ios_app_without_storyboards() {
    printf 'print("hello")\n' > "$WORKSPACE/main.swift"
    printf 'ordinary resource\n' > "$WORKSPACE/Message.txt"
    cat > "$WORKSPACE/struo.star" <<'STAR'
apple_application(
    name = "Phone",
    srcs = ["main.swift"],
    platform = "ios",
    sdk_variant = "simulator",
    minimum_os = "17.0",
    bundle_id = "com.example.demo.phone",
    resources = ["Message.txt"],
)
STAR
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo --format json build Phone > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" </dev/null) || {
      cat "$WORKSPACE/build.err" >&2
      return 1
    }
    app="$WORKSPACE/.struo/out/Phone/Phone.app"
    [ "$(cat "$app/Message.txt")" = 'ordinary resource' ] && codesign --verify --strict "$app"
  }

  It 'keeps undeclared Interface.plist written by a Watch app packaging script'
    Skip if 'requires the watchOS simulator toolchain' watch_simulator_toolchain_unavailable
    When call check_watch_app_keeps_undeclared_script_storyboard_plist
    The status should be success
    The stderr should be blank
  End

  It 'builds and signs an ordinary iOS app with resources'
    Skip if 'requires the iOS simulator toolchain' ios_simulator_toolchain_unavailable
    When call check_ios_app_without_storyboards
    The status should be success
    The stderr should be blank
  End

  It 'keeps ordinary Watch app resources unchanged without storyboards'
    Skip if 'requires the watchOS simulator toolchain' watch_simulator_toolchain_unavailable
    When call check_watch_app_without_storyboards
    The status should be success
    The stderr should be blank
  End

  It 'links flat storyboards in a signed Watch app and does not retain omitted plists'
    Skip if 'requires the watchOS simulator toolchain' watch_simulator_toolchain_unavailable
    When call check_watch_app flat
    The status should be success
    The stderr should be blank
  End

  It 'links localized storyboards in a signed Watch app at the localization path'
    Skip if 'requires the watchOS simulator toolchain' watch_simulator_toolchain_unavailable
    When call check_watch_app localized
    The status should be success
    The stderr should be blank
  End

  It 'rejects a resource that the WatchKit linker would overwrite'
    Skip if 'requires the watchOS Xcode toolchain' watch_toolchain_unavailable
    mkdir -p "$WORKSPACE/Resources/Base.lproj"
    write_storyboard "$WORKSPACE/Resources/Base.lproj/Renamed.storyboard" 'initialViewController="AgC-eL-Hgc"'
    printf 'ordinary resource\n' > "$WORKSPACE/Resources/Base.lproj/Interface.plist"
    cat > "$WORKSPACE/struo.star" <<'STAR'
apple_resource_bundle(
    name = "Collision",
    platform = "watchos",
    sdk_variant = "device",
    minimum_os = "10.0",
    resources = ["Resources"],
)
STAR
    When call struo build Collision
    The status should be failure
    The stderr should include 'resource output collision for `Base.lproj/Interface.plist` with the WatchKit storyboard linker'
  End

  It 'rejects an equivalent Unicode spelling of the bundle in script outputs'
    Skip if 'requires the watchOS Xcode toolchain' watch_toolchain_unavailable
    write_storyboard "$WORKSPACE/Interface.storyboard" 'initialViewController="AgC-eL-Hgc"'
    cat > "$WORKSPACE/struo.star" <<'STAR'
apple_resource_bundle(
    name = "Alias",
    platform = "watchos",
    sdk_variant = "device",
    minimum_os = "10.0",
    bundle_name = "Café",
    resources = ["Interface.storyboard"],
    prepackage_actions = ["{\"outputs\":[\".struo/out/Alias/Cafe\\u0301.bundle/Ge\\u0301nerated.txt\"],\"contents\":\"generated\"}"],
)
STAR
    When call struo build Alias
    The status should be failure
    The stderr should include "must use the bundle path spelling \`.struo/out/Alias/$(printf 'Caf\303\251.bundle/Ge\314\201nerated.txt')\`"
  End
End
