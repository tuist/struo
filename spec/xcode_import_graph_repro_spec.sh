#shellcheck shell=bash

Describe 'Xcode graph reproductions'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! command -v xcrun >/dev/null 2>&1
  }

  consumer_dependencies() {
    "$STRUO_BIN" -C "$1" --format json query 'MATCH (c:Target {id: "Consumer"})-[:DEPENDS_ON]->(d:Target) RETURN d.id' 2>> "$SPEC_ROOT/query.err"
  }

  export_import_edges() {
    cp -R "$REPO_ROOT/fixtures/xcode_import_graph_repro/." "$WORKSPACE/" || return 1
    consumer_dependencies "$WORKSPACE" || return 1
    struo query graph-repro --output "$WORKSPACE/.struo/export" > "$SPEC_ROOT/export.out" 2>&1 || { cat "$SPEC_ROOT/export.out"; return 1; }
    exported="$WORKSPACE/.struo/export/workspace"
    consumer_dependencies "$exported" || return 1
    cat "$exported/Consumer.swift" "$exported/Shared.swift"
  }

  It 'keeps dependencies inferred from Swift imports without the sources'
    Skip if 'requires Xcode' xcode_unavailable
    When call export_import_edges
    The status should be success
    The line 1 of output should equal '{"columns":["d.id"],"rows":[["Shared"]]}'
    The line 2 of output should equal '{"columns":["d.id"],"rows":[["Shared"]]}'
    The line 3 of output should equal 'import Shared'
    The lines of output should equal 3
  End
End
