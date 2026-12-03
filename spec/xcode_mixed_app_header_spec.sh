#shellcheck shell=bash

Describe 'Xcode mixed Swift and Objective-C apps'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  build_app() {
    "$STRUO_BIN" -C "$1" --format json build App > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || {
      cat "$SPEC_ROOT/build.err"
      return 1
    }
  }

  reuse_app_header() {
    local other="$SPEC_ROOT/another-checkout" exit_code=0
    local executable="$other/.struo/out/App/App.app/Contents/MacOS/App"
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0
    cp -R "$REPO_ROOT/fixtures/xcode_mixed_app_header/." "$WORKSPACE/" || return
    cp -R "$WORKSPACE" "$other" || return

    build_app "$WORKSPACE" || return
    build_app "$other" || return
    jq -e '.cache == "hit"' "$SPEC_ROOT/build.json" >/dev/null || { echo 'the second checkout missed the cache'; return 1; }
    "$executable" || return

    rm -rf "$WORKSPACE" || return
    sed 's/return \[Widget new\] == nil;/return [Widget new] == nil ? 1 : 7;/' "$other/main.m" > "$SPEC_ROOT/main.m" || return
    mv "$SPEC_ROOT/main.m" "$other/main.m" || return
    build_app "$other" || return
    "$executable" || exit_code=$?
    printf '%s\n' "$exit_code"
  }

  It 'rebuilds an Objective-C edit using the cached Swift header after the original checkout is removed'
    Skip if 'requires Xcode' xcode_unavailable
    When call reuse_app_header
    The status should be success
    The output should equal '7'
  End
End
