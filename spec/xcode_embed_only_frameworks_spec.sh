#shellcheck shell=bash

Describe 'Xcode frameworks an application embeds without linking'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --find swiftc >/dev/null 2>&1
  }

  app_load_entries() {
    cp -R "$REPO_ROOT/fixtures/xcode_embed_only_frameworks/." "$WORKSPACE/" || return 1
    [ "$1" != imports-leaf ] || printf '%s\n' 'import BridgeKit' 'import LeafKit' 'print(bridgeValue() + leafValue())' > "$WORKSPACE/main.swift"
    (
      close_shellspec_fds
      cd "$WORKSPACE" && STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0 struo build App --format json
    ) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" < /dev/null || { tail -20 "$SPEC_ROOT/build.err"; return 1; }
    app="$WORKSPACE/.struo/out/App/App.app"
    [ -f "$app/Frameworks/BridgeKit.framework/BridgeKit" ] && [ -f "$app/Frameworks/LeafKit.framework/LeafKit" ] || {
      printf '%s\n' 'App.app does not embed both frameworks'
      return 1
    }
    xcrun otool -L "$app/App" | sed -n 's|^[[:space:]]*\(@rpath/[^ ]*\).*|\1|p'
  }

  It 'links only the frameworks in the link phase'
    Skip if 'requires Xcode' xcode_unavailable
    When call app_load_entries
    The status should be success
    The output should equal '@rpath/BridgeKit.framework/BridgeKit'
  End

  It 'still links an embedded framework the application imports'
    Skip if 'requires Xcode' xcode_unavailable
    When call app_load_entries imports-leaf
    The status should be success
    The output should equal "$(printf '%s\n' @rpath/BridgeKit.framework/BridgeKit @rpath/LeafKit.framework/LeafKit)"
  End
End
