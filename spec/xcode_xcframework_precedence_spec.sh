#shellcheck shell=bash

Describe 'Xcode XCFramework dependency precedence'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcodebuild -version >/dev/null 2>&1
  }

  prepare_project() {
    cp -R "$REPO_ROOT/fixtures/xcode_xcframework_precedence/." "$WORKSPACE/" || return 1
    (close_shellspec_fds; sh "$WORKSPACE/prepare.sh" "$WORKSPACE")
  }

  build_consumers() {
    prepare_project || return 1
    for consumer in VendorConsumer LocalConsumer Downstream; do
      (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build "$consumer") > "$SPEC_ROOT/build.log" 2>&1 || {
        cat "$SPEC_ROOT/build.log" >&2
        return 1
      }
      DYLD_FRAMEWORK_PATH="$WORKSPACE/.struo/out/Facade" "$WORKSPACE/.struo/out/$consumer/$consumer" || return 1
    done
    deps=$(struo --format json query 'MATCH (t:Target)-[:DEPENDS_ON]->(d:Target) RETURN t.id, d.id') || return 1
    jq -e '
      ([.rows[] | select(.[0] == "VendorConsumer") | .[1]] == ["XCFramework_Shared.xcframework"]) and
      ([.rows[] | select(.[0] == "LocalConsumer") | .[1]] == ["Shared"]) and
      ([.rows[] | select(.[0] == "Facade") | .[1]] == ["XCFramework_Shared.xcframework"]) and
      ([.rows[] | select(.[0] == "Downstream") | .[1]] == ["Facade"])
    ' >/dev/null <<< "$deps" || { printf '%s\n' "$deps" >&2; return 1; }
  }

  It 'uses the explicitly linked XCFramework without shadowing source-only imports'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_consumers
    The status should be success
    The line 1 of stdout should equal '42'
    The line 2 of stdout should equal '17'
    The line 3 of stdout should equal '42'
  End

  vendor_edges_after_slice_switch() {
    prepare_project || return 1
    bundle="$WORKSPACE/Shared.xcframework"
    slice="$(plutil -extract AvailableLibraries.0.LibraryIdentifier raw "$bundle/Info.plist")" || return 1
    cp -R "$bundle/$slice" "$bundle/alternate" || return 1
    printf '%s\n' 'module Other { header "Shared.h" export * }' > "$bundle/alternate/Headers/module.modulemap"
    mv "$bundle/$slice/Headers/module.modulemap" "$bundle/Docs/" || return 1
    mv "$bundle/$slice/Headers/Shared.map" "$bundle/Docs/" || return 1
    ln -s ../../Docs "$bundle/$slice/Headers/Generated" || return 1
    query='MATCH (t:Target {id: "VendorConsumer"})-[:DEPENDS_ON]->(d:Target) RETURN d.id'
    struo --format json query "$query" | jq -ce '[.rows[][0]] | sort' || return 1
    plutil -replace AvailableLibraries.0.LibraryIdentifier -string alternate "$bundle/Info.plist" || return 1
    struo --format json query "$query" | jq -ce '[.rows[][0]] | sort'
  }

  It 'keeps source inference when the selected slice no longer provides the module'
    Skip if 'requires Xcode' xcode_unavailable
    When call vendor_edges_after_slice_switch
    The status should be success
    The line 1 of stdout should equal '["XCFramework_Shared.xcframework"]'
    The line 2 of stdout should equal '["Shared","XCFramework_Shared.xcframework"]'
  End
End
