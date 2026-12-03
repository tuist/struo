#shellcheck shell=bash

Describe 'Xcode framework embedding'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --find swiftc >/dev/null 2>&1
  }

  embed_frameworks() {
    cp -R "$REPO_ROOT/fixtures/xcode_embed_framework_headers/." "$WORKSPACE/"
    (
      close_shellspec_fds
      export STRUO_CHANGE_TRACKER=0
      "$STRUO_BIN" -C "$WORKSPACE" build Embed --format json > "$WORKSPACE/build.json"
    ) 2> "$WORKSPACE/err" || { tail -20 "$WORKSPACE/err"; return 1; }
    frameworks="$WORKSPACE/.struo/out/Embed/Embed.app/Frameworks"
    source="$WORKSPACE/.struo/out/RuntimeProducer/RuntimeKit.framework"
    [ -f "$source/Headers/RuntimeKit-Swift.h" ] && [ -d "$source/Modules/RuntimeKit.swiftmodule" ] || return 1
    [ -f "$frameworks/DeveloperKit.framework/Headers/DeveloperKit-Swift.h" ] && [ -d "$frameworks/DeveloperKit.framework/Modules/DeveloperKit.swiftmodule" ] || return 1
    [ -f "$frameworks/RuntimeKit.framework/RuntimeKit" ] && [ -f "$frameworks/RuntimeKit.framework/marker.txt" ] || return 1
    [ ! -e "$frameworks/RuntimeKit.framework/Headers" ] && [ ! -e "$frameworks/RuntimeKit.framework/Modules" ] || {
      printf '%s\n' 'embedded RuntimeKit still contains build interfaces'
      return 1
    }
    codesign --verify --deep --strict "$WORKSPACE/.struo/out/Embed/Embed.app"
  }

  It 'omits only the requested embedded framework interfaces before signing'
    Skip if 'requires Xcode' xcode_unavailable
    When call embed_frameworks
    The status should be success
  End
End
