#shellcheck shell=bash

Describe 'Xcode simulator entitlements'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  simulator_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1
  }

  # Simulator products carry XML and DER entitlements in the executable, not in the signature.
  embedded_entitlements() {
    xcrun segedit "$1" -extract __TEXT __entitlements "$SPEC_ROOT/entitlements.plist" -extract __TEXT __ents_der "$SPEC_ROOT/entitlements.der" >/dev/null &&
      plutil -convert json -o - "$SPEC_ROOT/entitlements.plist" | jq -cS . &&
      xcrun derq query -x -i "$SPEC_ROOT/entitlements.der" -o "$SPEC_ROOT/decoded-entitlements.plist" &&
      plutil -convert json -o - "$SPEC_ROOT/decoded-entitlements.plist" | jq -cS .
  }

  repeated_line() {
    printf '%s\n' "$1" "$1"
  }

  build_app() {
    cp -R "$REPO_ROOT/fixtures/xcode_simulator_entitlements/." "$WORKSPACE/"
    sed -i '' "$1" "$WORKSPACE/Demo.xcodeproj/project.pbxproj" || return
    STRUO_CHANGE_TRACKER=0 struo build App --format json > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || { cat "$SPEC_ROOT/build.err"; return 1; }
    app="$WORKSPACE/.struo/out/App/App.app"
  }

  app_entitlements() {
    build_app "${1:+s/SDKROOT = iphoneos;/DEVELOPMENT_TEAM = $1; &/}" || return
    embedded_entitlements "$app/App"
  }

  It 'expands the signing prefixes like Xcode without a development team'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call app_entitlements ''
    The status should be success
    The output should equal "$(repeated_line '{"application-identifier":"FAKETEAMID.dev.struo.Demo","com.apple.security.application-groups":["dev.struo.Demo"],"keychain-access-groups":["FAKETEAMID.dev.struo.Demo.shared"]}')"
  End

  It 'expands both signing prefixes to the development team'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call app_entitlements TEAM123456
    The status should be success
    The output should equal "$(repeated_line '{"application-identifier":"TEAM123456.dev.struo.Demo","com.apple.security.application-groups":["TEAM123456.dev.struo.Demo"],"keychain-access-groups":["TEAM123456.dev.struo.Demo.shared"]}')"
  End

  product_without_entitlements_file() {
    build_app 's/CODE_SIGN_ENTITLEMENTS = App.entitlements; //' || return
    embedded_entitlements "$app/$1"
  }

  It 'embeds the application identifier in an app without an entitlements file'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call product_without_entitlements_file App
    The status should be success
    The output should equal "$(repeated_line '{"application-identifier":"FAKETEAMID.dev.struo.Demo"}')"
  End

  It 'embeds the application identifier in an extension without an entitlements file'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call product_without_entitlements_file PlugIns/Widget.appex/Widget
    The status should be success
    The output should equal "$(repeated_line '{"application-identifier":"FAKETEAMID.dev.struo.Demo.Widget"}')"
  End
End
