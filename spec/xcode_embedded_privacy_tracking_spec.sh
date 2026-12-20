#shellcheck shell=bash

Describe 'Xcode embedded framework tracking domains'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --find clang >/dev/null 2>&1
  }

  app_tracking_domains() {
    (
      close_shellspec_fds
      cd "$WORKSPACE" && STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0 struo build App --format json
    ) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" < /dev/null || { tail -20 "$SPEC_ROOT/build.err"; return 1; }
    plutil -extract NSPrivacyTrackingDomains json -o - "$WORKSPACE/.struo/out/App/App.app/Info.plist"
    echo
  }

  merge_tracking_domains() {
    cp -R "$REPO_ROOT/fixtures/xcode_embedded_privacy_tracking/." "$WORKSPACE/" || return 1
    app_tracking_domains || return 1
    sed -i '' 's|<string>analytics.invalid</string>|<string>metrics.invalid</string>|' "$WORKSPACE/PrivacyInfo.xcprivacy" || return 1
    app_tracking_domains
  }

  It 'adds the domains of embedded framework manifests to the app Info.plist'
    Skip if 'requires Xcode' xcode_unavailable
    When call merge_tracking_domains
    The status should be success
    The line 1 of output should equal '["analytics.invalid","telemetry.invalid","zeta.invalid"]'
    The line 2 of output should equal '["metrics.invalid","telemetry.invalid","zeta.invalid"]'
  End
End
