#shellcheck shell=bash

Describe 'Swift package resource catalogs'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  package_asset_toolchain_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find actool >/dev/null 2>&1
  }

  catalog=$(swift_package_catalog)

  check_package_resources() {
    local output line
    output="$("$app/Contents/MacOS/ResourceProbe" 2> "$WORKSPACE/runtime.err")" || return
    while IFS= read -r line || [ -n "$line" ]; do
      if [ "$line" != "sandbox_extension_issue_file_to_process failed for $app: 1 (Operation not permitted)" ]; then
        cat "$WORKSPACE/runtime.err" >&2
        return 1
      fi
    done < "$WORKSPACE/runtime.err"
    [ "$output" = 'package resources loaded' ]
  }

  exercise_package_resources() {
    cp -R "$REPO_ROOT/fixtures/swift_package_resources/." "$WORKSPACE/"
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build "${catalog}_ResourceFixtures_ResourceProbe" --format json) > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" || { cat "$WORKSPACE/build.err"; return 1; }
    app="$WORKSPACE/.struo/out/${catalog}_ResourceFixtures_ResourceProbe/ResourceProbe.app"
    check_package_resources || return 1
    [ "$(find "$app" -name Assets.car | wc -l | tr -d ' ')" = 2 ] || return 1
    mv "$WORKSPACE/.struo/out" "$SPEC_ROOT/saved-outputs"
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build "${catalog}_ResourceFixtures_ResourceProbe" --format json) > "$WORKSPACE/restored.json" 2> "$WORKSPACE/build.err" || { cat "$WORKSPACE/build.err"; return 1; }
    check_package_resources
  }

  It 'loads compiled colors, implicit localized strings, Objective-C resources, and copied resources through the package resource accessors after a build and cache restore'
    Skip if 'requires Xcode' package_asset_toolchain_unavailable
    When call exercise_package_resources
    The status should be success
    The output should equal ''
  End

  legacy_resource_paths() {
    cp -R "$REPO_ROOT/fixtures/swift_package_resources/." "$WORKSPACE/" || return
    sed -i '' -e '1s/6\.0/5.9/' \
      -e 's|\.process("Resources")|.process("../Shared/sibling.txt")|' "$WORKSPACE/Package.swift" || return
    # A read-only query never resolves the package, so read the lowered targets
    # from the build that settles the graph.
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build "${catalog}_ResourceFixtures_DeclaredAssets" --format json \
      --graph-inventory --graph-inventory-attr resources --graph-inventory-attr prebuild_actions) > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" || { cat "$WORKSPACE/build.err"; return 1; }
    jq -cer --arg id "${catalog}_ResourceFixtures_DeclaredAssets" '.graph_inventory.targets[] | select(.id == $id) |
      .attrs.resources | map(select(endswith("sibling.txt") or endswith("Declared.xcassets")))' "$WORKSPACE/build.json" || return
    jq -cer --arg id "${catalog}_ResourceFixtures_ObjCResources" '.graph_inventory.targets[] | select(.id == $id) |
      [.attrs.resources[]?, (.attrs.prebuild_actions[]? | fromjson | .name | select(contains("resource-accessor")))]' "$WORKSPACE/build.json"
  }

  It 'omits resources outside the target for Swift tools 5.9'
    Skip if 'requires Xcode' package_asset_toolchain_unavailable
    When call legacy_resource_paths
    The status should be success
    The output should equal '["Sources/DeclaredAssets/Resources/Declared.xcassets"]
[]'
  End
End
