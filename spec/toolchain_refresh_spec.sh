# shellcheck shell=bash
Describe 'refresh-toolchain-facts'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  prepare_family() {
    mkdir -p "$WORKSPACE/install"
    echo 1 > "$WORKSPACE/install/VERSION"
    echo before > "$WORKSPACE/install/ABOUT"
    cat > "$WORKSPACE/struo.star" <<STAR
modules(paths = ["compiler.star"])
toolchain(name = "compiler", family = "example", select = {"version": "1"}, platforms = ["linux-x86_64"], facts = "compiler.json")
STAR
    cat > "$WORKSPACE/compiler.star" <<STAR
def actions(selector, installation):
    return {"about": producer_action(["/bin/cat", installation["paths"]["install"] + "/ABOUT"])}

def produce(selector, installation):
    return {"record": {"about": installation["outputs"]["about"]}}

example = toolchain_family(
    name = "example",
    schema = "struo.example.facts.v1",
    roots = {"install": {"candidates": ["$WORKSPACE/install"]}},
    evidence = {"install": [{"kind": "file", "path": "VERSION"}]},
    actions = actions,
    producer = produce,
)
STAR
  }

  It 'bypasses cached producer actions when forced despite matching evidence'
    [ "$(uname -sm)" = 'Linux x86_64' ] || Skip 'fixture targets Linux x86_64'
    prepare_family
    refresh() {
      struo --format json edit refresh-toolchain-facts || return
      echo after > "$WORKSPACE/install/ABOUT"
      struo --format json edit refresh-toolchain-facts --force || return
      struo --format json edit refresh-toolchain-facts || return
      jq -r '.variants["linux-x86_64"].record.about' "$WORKSPACE/compiler.json"
    }
    When call refresh
    The status should be success
    The line 2 of stdout should include '"outcome":"committed"'
    The line 3 of stdout should include '"outcome":"unchanged"'
    The stdout should include 'after'
  End

  Parameters
    --add-set add_set
    --prune-sets prune_sets
  End
  It "rejects removed $1 before writing facts"
    prepare_family
    When call struo edit refresh-toolchain-facts "$1"
    The status should be failure
    The stderr should include "$1"
    The path "$WORKSPACE/compiler.json" should not be exist
  End

  removed_mcp_argument() {
    struo mcp --allow-run <<EOF
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"struo_refresh_toolchain_facts","arguments":{"$1":true}}}
EOF
  }

  It "names the removed MCP argument $2"
    prepare_family
    When call removed_mcp_argument "$2"
    The status should be success
    The stdout should include "unknown field \`$2\`"
    The path "$WORKSPACE/compiler.json" should not be exist
  End
End
