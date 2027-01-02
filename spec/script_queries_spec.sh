# shellcheck shell=bash

Describe 'script target queries'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  prepare_script() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/script-minimal/." "$WORKSPACE/"
  }

  missing_input_validation() {
    struo mcp --allow-run <<'EOF'
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"struo_validate_actions","arguments":{"target":"bundle"}}}
EOF
  }

  It 'does not count a missing source as a successful action probe'
    prepare_script
    rm "$WORKSPACE/notes.txt"
    When call missing_input_validation
    The status should be success
    The stdout should include '"valid":false'
    The stdout should include '"actions_run":0'
    The stdout should include '"code":"missing_input"'
    The stdout should include 'notes.txt'
  End

  It 'exits 1 for an invalid script and keeps the report on stdout'
    printf '#!/bin/sh\n# struo ouput "out.txt"\n' > "$WORKSPACE/build.sh"
    When call struo --format json query script build.sh
    The status should equal 1
    The stdout should include '"valid":false'
    The stdout should include 'unknown struo directive'
    The stderr should equal ''
  End

  Context 'generated inputs'
    Parameters
      'write_path("generated.txt", "ok")' './generated.txt' true 'not validated in isolation'
      'write_path("generated.txt", "ok")' 'generated.txt/child' false 'missing_input'
      'prepare_path("generated", kind = "directory")' 'generated/missing.txt' false 'missing_input'
    End
    It "checks whether a prior action could produce $2"
      cat > "$WORKSPACE/kinds.star" <<EOF
def _impl(ctx):
    $1
    run_action(argv = ["cat", "$2"], inputs = ["$2"])
    return {}

pair = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
EOF
      cat > "$WORKSPACE/struo.star" <<'EOF'
load("kinds.star", "pair")
modules(paths = ["kinds.star"])
pair(name = "pair")
EOF
      When call struo --format json query validate-actions pair --action 1
      The status should equal "$([ "$3" = true ] && echo 0 || echo 1)"
      The stdout should include "\"valid\":$3"
      The stdout should include '"actions_run":0'
      The stdout should include "$4"
      The path "$WORKSPACE/generated.txt" should not be exist
    End
  End

  prepare_prerequisite() {
    prepare_script
    cat > "$WORKSPACE/scripts/generate.sh" <<'EOF'
#!/bin/sh
# struo output "generated.txt"
echo prerequisite > generated.txt
EOF
    cat > "$WORKSPACE/scripts/bundle.sh" <<'EOF'
#!/bin/sh
# struo needs "generate.sh"
# struo output "bundle.txt"
cat generated.txt > bundle.txt
EOF
  }

  It 'refuses validation before an invalid action index can trigger a dependency build'
    prepare_prerequisite
    When call struo --format json query validate-actions bundle --action 99
    The status should be failure
    The stderr should include 'scripts/generate.sh'
    The path "$WORKSPACE/scripts/generated.txt" should not be exist
  End

  It 'does not build prerequisites when validating the script by path'
    prepare_prerequisite
    When call struo --format json query validate-actions scripts/bundle.sh
    The status should be failure
    The stderr should include 'scripts/generate.sh'
    The path "$WORKSPACE/scripts/generated.txt" should not be exist
  End

  It 'validates the named script action without building it in the workspace'
    prepare_script
    When call struo --format json query validate-actions bundle
    The status should be success
    The stdout should include '"target":"bundle"'
    The stdout should include '"actions_run":1'
    The stdout should include '"identifier":"scripts/bundle.sh:script"'
    The path "$WORKSPACE/dist/bundle.txt" should not be exist
  End

  It 'selects the action by index through a forwarding alias'
    prepare_script
    echo 'alias(name = "release", actual = "./bundle")' >> "$WORKSPACE/struo.star"
    When call struo --format json query validate-actions release --action 0
    The status should be success
    The stdout should include '"identifier":"scripts/bundle.sh:script"'
  End

  It 'reports the artifact contract for a standalone script without building it'
    prepare_script
    rm "$WORKSPACE/struo.star"
    When call struo --format json query artifacts scripts/bundle.sh
    The status should be success
    The stdout should include '"target":"scripts/bundle.sh"'
    The stdout should include '"supported":false'
    The path "$WORKSPACE/dist/bundle.txt" should not be exist
  End

  It 'validates a standalone script by path'
    prepare_script
    rm "$WORKSPACE/struo.star"
    When call struo --format json query validate-actions scripts/bundle.sh
    The status should be success
    The stdout should include '"actions_run":1'
    The stdout should include '"identifier":"scripts/bundle.sh:script"'
  End

  prepare_collision() {
    echo 'genrule(name = "bundle", cmd = "echo ok > $@", outs = ["ok.txt"])' > "$WORKSPACE/struo.star"
    printf '#!/bin/sh\n# struo needs "missing.sh"\n' > "$WORKSPACE/bundle"
  }

  It 'validates the declared target despite a malformed script with the same name'
    prepare_collision
    When call struo --format json query validate-actions bundle
    The status should be success
    The stdout should include '"identifier":"bundle:genrule"'
  End

  It 'queries the declared target despite a malformed script with the same name'
    prepare_collision
    When call struo --format json query artifacts bundle
    The status should be success
    The stdout should include '"target":"bundle"'
  End

  It 'still reports malformed scripts when no target owns their name'
    prepare_collision
    rm "$WORKSPACE/struo.star"
    When call struo --format json query artifacts bundle
    The status should be failure
    The stderr should include 'missing.sh'
  End

  standalone_mcp_queries() {
    struo mcp --allow-run <<'EOF'
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"struo_query_artifacts","arguments":{"target":"scripts/bundle.sh"}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"struo_validate_actions","arguments":{"target":"scripts/bundle.sh"}}}
EOF
  }

  It 'resolves the same standalone script for both MCP queries'
    prepare_script
    rm "$WORKSPACE/struo.star"
    When call standalone_mcp_queries
    The status should be success
    The stdout should include '"supported":false'
    The stdout should include '"identifier":"scripts/bundle.sh:script"'
  End
End
