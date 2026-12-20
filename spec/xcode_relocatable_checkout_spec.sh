#shellcheck shell=bash

Describe 'Xcode projects in different checkout paths'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  # Each checkout starts from an empty cache in the same cache location, so
  # the environment the build inherits differs only in the checkout path.
  build_checkout() {
    root="$WORKSPACE/$1"
    fixture="${2:-xcode_script_phases}"
    target="${3:-Script_App}"
    rm -rf "$WORKSPACE/xdg"
    mkdir -p "$root/checkout" "$WORKSPACE/xdg"
    cp -R "$REPO_ROOT/fixtures/$fixture/." "$root/checkout/"
    if [ "$target" = ThemeApp ]; then
      perl -pi -e 's/children = \(MAIN, THEMES, CREDITS\)/children = (MAIN, THEMES, CREDITS, MENU)/; s/files = \(GRAY_RESOURCE/files = (MENU_RESOURCE, GRAY_RESOURCE/; s/^  APP =/  MENU = {isa = PBXFileReference; path = Menu.xib; sourceTree = "<group>"; };\n  MENU_RESOURCE = {isa = PBXBuildFile; fileRef = MENU; };\n  APP =/' "$root/checkout/ThemeApp.xcodeproj/project.pbxproj"
      cat > "$root/checkout/Menu.xib" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<document type="com.apple.InterfaceBuilder3.Cocoa.XIB" version="3.0" toolsVersion="24765" targetRuntime="MacOSX.Cocoa" useAutolayout="YES">
  <dependencies>
    <deployment identifier="macosx"/>
    <plugIn identifier="com.apple.InterfaceBuilder.CocoaPlugin" version="24765"/>
    <verb name="documents saved in the Xcode 8 format" minToolsVersion="8.0"/>
  </dependencies>
  <objects>
    <customObject id="-2" userLabel="File's Owner" customClass="NSApplication"/>
    <customObject id="-1" userLabel="First Responder" customClass="FirstResponder"/>
    <customObject id="-3" userLabel="Application" customClass="NSObject"/>
  </objects>
</document>
EOF
    fi
    (
      close_shellspec_fds
      export XDG_CACHE_HOME="$WORKSPACE/xdg/cache" XDG_STATE_HOME="$WORKSPACE/xdg/state" XDG_DATA_HOME="$WORKSPACE/xdg/data" XDG_CONFIG_HOME="$WORKSPACE/xdg/config" STRUO_CHANGE_TRACKER=0
      cd "$root/checkout" &&
        "$STRUO_BIN" --format json query graph-fingerprint | jq -r '.digest' > "$root/fingerprint" &&
        "$STRUO_BIN" --format json build "$target" > /dev/null &&
        "$STRUO_BIN" --format json query evidence |
          jq -r '[.[] | select(.kind == "action_result") | .action_digest] | unique | .[]' > "$root/actions" &&
        find .struo/out -type f \( -name '*.o' -o -name '*.swiftmodule' \) -not -path '*/ModuleCache/*' -exec shasum {} + | sort -k2 > "$root/compiled"
    ) 2> "$root/err" || { cat "$root/err"; return 1; }
  }

  checkouts_share_keys() {
    build_checkout first "$@" || return
    build_checkout second-path "$@" || return
    cmp -s "$WORKSPACE/first/fingerprint" "$WORKSPACE/second-path/fingerprint" || { echo 'graph fingerprints differ'; return 1; }
    [ -s "$WORKSPACE/first/actions" ] || { echo 'no actions recorded'; return 1; }
    diff "$WORKSPACE/first/actions" "$WORKSPACE/second-path/actions" > /dev/null || { echo "$(diff "$WORKSPACE/first/actions" "$WORKSPACE/second-path/actions" | grep -c '^<') action keys differ"; return 1; }
  }

  It 'keys script phases and builds independently of the checkout path'
    Skip if 'requires Xcode' xcode_unavailable
    When call checkouts_share_keys
    The status should be success
    The output should equal ''
  End

  checkouts_share_interface_keys() {
    checkouts_share_keys xcode_wrapper_resources ThemeApp || return
    for root in first second-path; do
      [ -e "$WORKSPACE/$root/checkout/.struo/out/ThemeApp/ThemeApp.app/Contents/Resources/Menu.nib" ] || return 1
    done
  }

  It 'keys compiled interfaces independently of the checkout path'
    Skip if 'requires Xcode' xcode_unavailable
    When call checkouts_share_interface_keys
    The status should be success
    The output should equal ''
  End

  checkouts_compile_identically() {
    build_checkout first xcode_test_configuration ReaderTests || return
    build_checkout second-path xcode_test_configuration ReaderTests || return
    [ -s "$WORKSPACE/first/compiled" ] || { echo 'no compiled outputs recorded'; return 1; }
    diff "$WORKSPACE/first/compiled" "$WORKSPACE/second-path/compiled" > /dev/null || { echo "$(diff "$WORKSPACE/first/compiled" "$WORKSPACE/second-path/compiled" | grep -c '^<') compiled outputs differ"; return 1; }
  }

  # Debug info and the search paths a Swift module serializes name the
  # checkout unless they are mapped. The test bundle that imports the app's
  # module would then get a different key in every checkout.
  It 'compiles objects and Swift modules identically in every checkout'
    Skip if 'requires Xcode' xcode_unavailable
    When call checkouts_compile_identically
    The status should be success
    The output should equal ''
  End
End
