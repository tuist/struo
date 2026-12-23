#shellcheck shell=bash

Describe 'Xcode project selection without a manifest'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  # Graph discovery only reads native manifests, so off macOS stand-ins for
  # Xcode's tools let the check run on every host. The fixture stores its
  # projects as JSON, which the real `plutil` converts unchanged.
  install_xcode_stand_ins() {
    if [ "$(uname -s)" = Darwin ] && command -v xcrun >/dev/null 2>&1; then
      return 0
    fi
    mkdir -p "$SPEC_ROOT/bin"
    cat > "$SPEC_ROOT/bin/plutil" <<'SH'
#!/bin/sh
for path in "$@"; do :; done
exec cat "$path"
SH
    cat > "$SPEC_ROOT/bin/xcrun" <<'SH'
#!/bin/sh
case "$*" in
  *--show-sdk-path) printf '%s\n' "$SPEC_ROOT" ;;
  *--show-sdk-version) printf '15.0\n' ;;
esac
SH
    chmod +x "$SPEC_ROOT/bin/plutil" "$SPEC_ROOT/bin/xcrun"
    PATH="$SPEC_ROOT/bin:$PATH"
    export PATH
  }

  It 'resolves the root workspace instead of failing on several Xcode projects'
    cp -R "$REPO_ROOT/fixtures/xcode_workspace_selection/." "$WORKSPACE/"
    install_xcode_stand_ins

    When call struo --format json query targets
    The status should be success
    The stdout should include '"name":"App","kind":"apple_library"'
    The stdout should include '"name":"DesignSystem","kind":"apple_library"'
    The stdout should not include '"name":"Demo"'
    The stdout should not include '"name":"Playground"'
    The path "$WORKSPACE/struo.star" should not be exist
  End

  It 'resolves a root workspace whose projects all live in subdirectories'
    cp -R "$REPO_ROOT/fixtures/xcode_workspace_selection/." "$WORKSPACE/"
    mkdir -p "$WORKSPACE/Apps" "$WORKSPACE/Tools"
    mv "$WORKSPACE/App.xcodeproj" "$WORKSPACE/App.swift" "$WORKSPACE/Apps/"
    mv "$WORKSPACE/Playground.xcodeproj" "$WORKSPACE/Playground.swift" "$WORKSPACE/Tools/"
    sed 's|group:App.xcodeproj|group:Apps/App.xcodeproj|' "$WORKSPACE/App.xcworkspace/contents.xcworkspacedata" > "$SPEC_ROOT/contents"
    mv "$SPEC_ROOT/contents" "$WORKSPACE/App.xcworkspace/contents.xcworkspacedata"
    install_xcode_stand_ins

    When call struo --format json query targets
    The status should be success
    The stdout should include '"id":"xcode","package":"","name":"xcode","kind":"xcode_workspace","deps":["App","DesignSystem"]'
    The stdout should include '"name":"App","kind":"apple_library"'
    The stdout should include '"name":"DesignSystem","kind":"apple_library"'
    The stdout should not include '"name":"Demo"'
    The stdout should not include '"name":"Playground"'
  End

  tuist_package_edges() {
    struo query 'MATCH (a:Target)-[:DEPENDS_ON]->(d:Target) RETURN a.id, d.id' --format json > "$SPEC_ROOT/edges.json" || return
    jq -c '.rows | sort' "$SPEC_ROOT/edges.json"
  }

  It 'recovers cross-project product dependencies from install-only copy phases'
    cp -R "$REPO_ROOT/fixtures/native_graphs/tuist_packages/." "$WORKSPACE/"
    declare_projects app
    install_xcode_stand_ins

    When call tuist_package_edges
    The status should be success
    The stdout should equal '[["app/MidKit","app/BaseKit"],["app/ReproApp","app/BaseKit"],["app/ReproApp","app/MidKit"],["app/xcode","app/ReproApp"]]'
  End

  filtered_copy_edges() {
    project="$WORKSPACE/app/Tuist/.build/tuist-derived/Projects/Mid/Mid.xcodeproj/project.pbxproj"
    for filter in '{"platformFilter":"ios"}' '{"platformFilters":["macos"]}'; do
      jq --arg kind "$1" --argjson filter "$filter" '.objects.LIB.productType = $kind | .objects.BASE_BUILD = ({isa:"PBXBuildFile",fileRef:"BASE"} + $filter)' "$project" > "$SPEC_ROOT/project.json" || return
      cp "$SPEC_ROOT/project.json" "$project" || return
      tuist_package_edges || return
    done
  }

  Describe 'platform-filtered copy dependencies'
    Parameters
      'com.apple.product-type.framework'
      'com.apple.product-type.bundle.unit-test'
    End

    It 'honors copy-product platform filters for libraries and test dependency closures'
      cp -R "$REPO_ROOT/fixtures/native_graphs/tuist_packages/." "$WORKSPACE/"
    declare_projects app
      install_xcode_stand_ins

      When call filtered_copy_edges "$1"
      The status should be success
      The line 1 should equal '[["app/ReproApp","app/BaseKit"],["app/ReproApp","app/MidKit"],["app/xcode","app/ReproApp"]]'
      The line 2 should equal '[["app/MidKit","app/BaseKit"],["app/ReproApp","app/BaseKit"],["app/ReproApp","app/MidKit"],["app/xcode","app/ReproApp"]]'
    End
  End

  export_tuist_packages() {
    struo query graph-repro --format json > "$SPEC_ROOT/export.json" || return
    mkdir "$SPEC_ROOT/replay" || return
    tar -xzf "$WORKSPACE/.struo/graph-repro/graph-repro.tar.gz" -C "$SPEC_ROOT/replay" || return
    mirror="$SPEC_ROOT/replay/workspace"
    [ -f "$mirror/app/Tuist/.build/checkouts/Mid/Sources/MidKit/Mid.swift" ] || return 1
    [ "$(cat "$mirror/app/Tuist/.build/checkouts/Mid/Sources/MidKit/Mid.swift")" = "import BaseKit" ] || return 1
    [ ! -e "$mirror/app/Tuist/.build/repositories" ] || return 1
    [ ! -e "$mirror/app/Tuist/.build/artifacts" ] || return 1
    [ ! -e "$mirror/app/Tuist/.build/debug" ] || return 1
    WORKSPACE="$mirror"
    tuist_package_edges
  }

  It 'reloads generated package projects from a redacted export without unrelated caches'
    cp -R "$REPO_ROOT/fixtures/native_graphs/tuist_packages/." "$WORKSPACE/"
    declare_projects app
    install_xcode_stand_ins
    mkdir -p "$WORKSPACE/app/Tuist/.build/repositories" "$WORKSPACE/app/Tuist/.build/artifacts" "$WORKSPACE/app/Tuist/.build/debug"
    printf cache > "$WORKSPACE/app/Tuist/.build/repositories/cache"
    printf cache > "$WORKSPACE/app/Tuist/.build/artifacts/cache"
    printf cache > "$WORKSPACE/app/Tuist/.build/debug/cache"

    When call export_tuist_packages
    The status should be success
    The stdout should equal '[["app/MidKit","app/BaseKit"],["app/ReproApp","app/BaseKit"],["app/ReproApp","app/MidKit"],["app/xcode","app/ReproApp"]]'
  End

  It 'reports competing workspaces on the seed and accepts the suggested manifest'
    cp -R "$REPO_ROOT/fixtures/xcode_workspace_selection/." "$WORKSPACE/"
    cp -R "$WORKSPACE/App.xcworkspace" "$WORKSPACE/Tools.xcworkspace"
    install_xcode_stand_ins
    choose_suggested_workspace() {
      ! struo --format json query targets > /dev/null 2> "$SPEC_ROOT/ambiguous.err" || return 1
      diagnostic="$(grep '^{' "$SPEC_ROOT/ambiguous.err" | jq -c '.error.diagnostics[] | select(.code == "native_entry_point_ambiguous" and .target == "xcode" and .attribute == "project")')"
      [ -n "$diagnostic" ] || { cat "$SPEC_ROOT/ambiguous.err"; return 1; }
      printf '%s' "$diagnostic" | jq -r '.repairs[] | select(contains("`Tools.xcworkspace`"))' | sed 1,2d > "$WORKSPACE/struo.star"
      grep -q 'project = "Tools.xcworkspace"' "$WORKSPACE/struo.star" || { cat "$WORKSPACE/struo.star"; return 1; }
      struo --format json query targets
    }

    When call choose_suggested_workspace
    The status should be success
    The stdout should include '"name":"App","kind":"apple_library"'
    The stdout should include '"name":"DesignSystem","kind":"apple_library"'
    The stdout should not include 'native_entry_point_ambiguous'
  End
End
