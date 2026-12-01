#shellcheck shell=bash

Describe 'Xcode Watch app embedding'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  device_sdks_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1 || ! xcrun --sdk watchos --show-sdk-path >/dev/null 2>&1
  }

  build_phone() {
    STRUO_CHANGE_TRACKER=0 struo build Phone --format json > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" || { cat "$WORKSPACE/build.err"; return 1; }
    [ -x "$WORKSPACE/.struo/out/Phone/Phone.app/Phone" ] || { printf 'missing Phone executable\n'; return 1; }
    [ -x "$WORKSPACE/.struo/out/CompanionTarget/Companion.app/Companion" ] || { printf 'missing standalone Companion executable\n'; return 1; }
  }

  check_watch_embedding() {
    cp -R "$REPO_ROOT/fixtures/xcode_watch_embedding/." "$WORKSPACE/" || return 1
    build_phone || return 1
    standalone="$WORKSPACE/.struo/out/CompanionTarget/Companion.app"
    watch="$WORKSPACE/.struo/out/Phone/Phone.app/Watch"
    [ -x "$watch/Companion.app/Companion" ] || { printf 'missing Phone.app/Watch/Companion.app/Companion\n'; return 1; }
    [ ! -L "$watch/Companion.app" ] || { printf 'embedded Companion.app is a symlink\n'; return 1; }
    diff -qr "$standalone" "$watch/Companion.app" || return 1

    project="$WORKSPACE/Pair.xcodeproj/project.pbxproj"
    sed 's/, 000000000000000000000019); dependencies/); dependencies/' "$project" > "$project.tmp" || return 1
    mv "$project.tmp" "$project" || return 1
    build_phone || return 1
    [ ! -e "$watch" ] || { printf 'Watch directory remains without the copy phase\n'; return 1; }

    (
      original="$WORKSPACE"
      setup_workspace
      trap cleanup_workspace EXIT
      mkdir -p "$WORKSPACE/Pair.xcodeproj" || exit 1
      cp "$project" "$WORKSPACE/Pair.xcodeproj/project.pbxproj" || exit 1
      cp "$original/main.swift" "$original/struo.toml" "$WORKSPACE/" || exit 1
      build_phone || exit 1
      [ ! -e "$WORKSPACE/.struo/out/Phone/Phone.app/Watch" ] || { printf 'Watch directory built without the copy phase\n'; exit 1; }
    )
  }

  It 'copies the explicit companion product and removes it when only the dependency remains'
    Skip if 'requires the iOS and watchOS device SDKs' device_sdks_unavailable
    When call check_watch_embedding
    The status should be success
    The output should equal ''
  End
End
