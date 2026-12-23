#shellcheck shell=bash

Describe 'Xcode runtime search paths'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find clang >/dev/null 2>&1
  }

  linked_runpaths() {
    local load_commands
    cp -R "$REPO_ROOT/fixtures/xcode_runtime_search_paths/." "$WORKSPACE/" || return
    cat > "$WORKSPACE/struo.star" <<STAR
xcode_workspace(
    name = "RuntimePathsProject",
    project = "RuntimePaths.xcodeproj",
    configuration = "$1",
)
STAR
    STRUO_CHANGE_TRACKER=0 struo --format json build RuntimePaths > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || {
      cat "$SPEC_ROOT/build.err" >&2
      return 1
    }
    load_commands=$(xcrun otool -arch arm64 -l "$WORKSPACE/.struo/out/RuntimePaths/RuntimePaths") || return
    awk '
      $1 == "cmd" { is_rpath = ($2 == "LC_RPATH") }
      is_rpath && $1 == "path" {
        sub(/^[[:space:]]*path[[:space:]]+/, "")
        sub(/[[:space:]]+\(offset [0-9]+\)$/, "")
        print
      }
    ' <<< "$load_commands"
  }

  It 'links inherited, expanded, and quoted runpaths in order without adding a default'
    Skip if 'requires Xcode' xcode_unavailable
    When call linked_runpaths Debug
    The status should be success
    The output should equal "$(printf '%s\n' '@loader_path/Inherited' '@loader_path/First' '@loader_path/Second' '@loader_path/With Spaces')"
  End

  It 'links only the configured custom runpath'
    Skip if 'requires Xcode' xcode_unavailable
    When call linked_runpaths CustomRunpath
    The status should be success
    The output should equal '@loader_path/Custom'
  End

  It 'does not add a framework runpath when the setting is unset'
    Skip if 'requires Xcode' xcode_unavailable
    When call linked_runpaths UnsetRunpath
    The status should be success
    The output should equal ''
  End
End
