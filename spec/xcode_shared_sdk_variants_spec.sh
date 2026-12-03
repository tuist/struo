#shellcheck shell=bash

Describe 'Xcode shared framework SDK inheritance'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  simulator_sdks_unavailable() {
    [ "$(uname -s)" != Darwin ] ||
      ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1 ||
      ! xcrun --sdk watchsimulator --show-sdk-path >/dev/null 2>&1
  }

  macho_platform() {
    xcrun vtool -arch "$(uname -m)" -show-build "$1" | awk '$1 == "platform" { print $2 }'
  }

  check_link() {
    local app="$1" framework="$2" platform="$3" symbol="$4" imports exports
    [ "$(macho_platform "$app")" = "$platform" ] || return 1
    imports=$(xcrun nm -m -u "$app") || return 1
    exports=$(xcrun nm -gjU "$framework") || return 1
    if [[ "$imports" != *"$symbol (from Shared)"* ]] || ! grep -Fxq "$symbol" <<< "$exports"; then
      printf 'Expected %s to import %s from %s\n' "$app" "$symbol" "$framework" >&2
      return 1
    fi
    printf '%s links Shared.framework: %s\n' "${app##*/}" "$platform"
  }

  build_sdk_variants() {
    local out="$WORKSPACE/.struo/out" framework phone='' watch=''
    cp -R "$REPO_ROOT/fixtures/xcode_shared_sdk_variants/." "$WORKSPACE/" || return 1
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build) > "$SPEC_ROOT/build.log" 2>&1 || {
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    }
    for framework in "$out"/*/Shared.framework/Shared; do
      [ -f "$framework" ] || return 1
      case $(macho_platform "$framework") in
        IOSSIMULATOR) [ -z "$phone" ] || return 1; phone="$framework" ;;
        WATCHOSSIMULATOR) [ -z "$watch" ] || return 1; watch="$framework" ;;
        *) return 1 ;;
      esac
    done
    [ -n "$phone" ] && [ -n "$watch" ] || return 1
    check_link "$out/App/App.app/App" "$phone" IOSSIMULATOR '_$s6Shared10phoneValueSiyF' || return 1
    check_link "$out/Watch/Watch.app/Watch" "$watch" WATCHOSSIMULATOR '_$s6Shared10watchValueSiyF'
  }

  It 'links the framework for the watchOS SDK inherited from the project'
    Skip if 'requires the iOS and watchOS Simulator SDKs' simulator_sdks_unavailable
    When call build_sdk_variants
    The status should be success
    The line 1 of stdout should equal 'App links Shared.framework: IOSSIMULATOR'
    The line 2 of stdout should equal 'Watch links Shared.framework: WATCHOSSIMULATOR'
  End
End
