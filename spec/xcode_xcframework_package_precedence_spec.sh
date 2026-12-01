#shellcheck shell=bash

Describe 'Xcode XCFramework precedence over inferred package modules'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcodebuild -version >/dev/null 2>&1
  }

  prepare_project() {
    cp -R "$REPO_ROOT/fixtures/xcode_xcframework_package_precedence/." "$WORKSPACE/" || return 1
    (close_shellspec_fds; sh "$WORKSPACE/prepare.sh" "$WORKSPACE")
  }

  build_with_renamed_package_module() {
    prepare_project || return 1
    manifest="$WORKSPACE/Package/Package.swift"
    sed 's/let module = "Shared"/let module = "LocalShared"/' "$manifest" > "$manifest.new" &&
      mv "$manifest.new" "$manifest" || return 1
    build_consumer
  }

  build_consumer() {
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo --format json build Consumer --graph-inventory) \
      > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.log" || { cat "$SPEC_ROOT/build.log" >&2; return 1; }
    jq -e '
      .graph_inventory | .complete and (.targets as $targets |
        ($targets[] | select(.id == "Consumer") |
          [.deps[] as $dep | $targets[] | select(.id == $dep) | .kind] | sort) ==
        ["apple_xcframework_import", "swift_package_metadata"])
    ' "$SPEC_ROOT/build.json" >/dev/null || { cat "$SPEC_ROOT/build.json" >&2; return 1; }
    "$WORKSPACE/.struo/out/Consumer/Consumer"
  }

  build_with_colliding_package_module() {
    prepare_project || return 1
    build_consumer
  }

  It 'links the selected XCFramework instead of inferring the same-named package module'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_with_colliding_package_module
    The status should be success
    The output should equal '42'
  End

  It 'settles a non-colliding package without changing the executable'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_with_renamed_package_module
    The status should be success
    The output should equal '42'
  End
End
