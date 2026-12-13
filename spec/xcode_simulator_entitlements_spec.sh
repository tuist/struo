#shellcheck shell=bash

Describe 'Xcode simulator entitlements'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  simulator_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1
  }

  # The executable's simulated entitlements are separate from its signed entitlements.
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

  signed_entitlements() {
    signed_plist="$SPEC_ROOT/signed-entitlements.plist"
    codesign -d --xml --entitlements - "$1" > "$signed_plist" 2>/dev/null || return
    if [ -s "$signed_plist" ]; then
      plutil -convert json -o - "$signed_plist" | jq -cS .
    else
      printf '%s\n' absent
    fi
  }

  bundle_signatures() {
    build_app "$1" || return
    signed_entitlements "$app" &&
      signed_entitlements "$app/PlugIns/Widget.appex"
  }

  It 'includes an empty signed dictionary only in the app when it alone has an entitlements file'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call bundle_signatures ''
    The status should be success
    The output should equal "$(printf '%s\n' '{}' absent)"
  End

  It 'includes an empty signed dictionary only in the extension when it alone has an entitlements file'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call bundle_signatures 's/CODE_SIGN_ENTITLEMENTS = App.entitlements; //;s/APPLICATION_EXTENSION_API_ONLY = YES;/& CODE_SIGN_ENTITLEMENTS = App.entitlements;/'
    The status should be success
    The output should equal "$(printf '%s\n' absent '{}')"
  End

  product_without_entitlements_file() {
    build_app 's/CODE_SIGN_ENTITLEMENTS = App.entitlements; //' || return
    embedded_entitlements "$app/$1" &&
      signed_entitlements "$app${2:+/$2}"
  }

  It 'embeds the application identifier but omits signed entitlements in an app without an entitlements file'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call product_without_entitlements_file App
    The status should be success
    The output should equal "$(repeated_line '{"application-identifier":"FAKETEAMID.dev.struo.Demo"}'; printf '%s\n' absent)"
  End

  It 'embeds the application identifier but omits signed entitlements in an extension without an entitlements file'
    Skip if 'requires Xcode with the iOS Simulator SDK' simulator_unavailable
    When call product_without_entitlements_file PlugIns/Widget.appex/Widget PlugIns/Widget.appex
    The status should be success
    The output should equal "$(repeated_line '{"application-identifier":"FAKETEAMID.dev.struo.Demo.Widget"}'; printf '%s\n' absent)"
  End
End
