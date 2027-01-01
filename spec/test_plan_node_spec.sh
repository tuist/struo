#shellcheck shell=bash

Describe 'test plan selection for Node test entries'
  BeforeEach 'setup_workspace; seed_tests'
  AfterEach 'cleanup_workspace'

  seed_tests() {
    mkdir "$WORKSPACE/test"
    touch "$WORKSPACE/test/local example.test.mjs" "$WORKSPACE/test/control.test.mjs"
    printf '%s\n' '{}' > "$WORKSPACE/package.json"
    cat > "$WORKSPACE/struo.star" <<'EOF'
node_test(name = "local", entry = "test/local example.test.mjs")
node_test(name = "control", entry = "test/control.test.mjs")
EOF
  }

  plan() {
    "$STRUO_BIN" -C "$WORKSPACE" --format json query test-plan "$@" > "$SPEC_ROOT/plan.json" || return
    jq -c '.plan | [.selection.unmatched_paths, [.batches[].target] | sort]' "$SPEC_ROOT/plan.json"
  }

  It 'selects only the test whose entry changed'
    When call plan '--changed-path=test/local example.test.mjs'
    The status should be success
    The output should equal '[[],["local"]]'
  End

  It 'keeps the whole test scope for an additional unknown path'
    When call plan '--changed-path=test/local example.test.mjs' --changed-path=test/unknown.mjs
    The status should be success
    The output should equal '[["test/unknown.mjs"],["control","local"]]'
  End

  It 'keeps the whole test scope when a deleted entry could have dropped out of a glob'
    rm "$WORKSPACE/test/local example.test.mjs"
    When call plan '--changed-path=test/local example.test.mjs'
    The status should be success
    The output should equal '[["test/local example.test.mjs"],["control","local"]]'
  End

  It 'does not treat an extra provider input as a test entry'
    touch "$WORKSPACE/test/input.txt"
    echo 'node_test(name = "reader", entry = "test/control.test.mjs", data = ["test/input.txt"])' >> "$WORKSPACE/struo.star"
    When call plan --changed-path=test/input.txt
    The status should be success
    The output should equal '[["test/input.txt"],["control","local","reader"]]'
  End

  Parameters
    'fixtures' 'fixtures/case.mjs'
    'fixtures/case[1].mjs' 'fixtures/case[1].mjs'
  End
  It 'selects both the entry and a provider consuming its directory or literal path'
    mkdir "$WORKSPACE/fixtures"
    touch "$WORKSPACE/$2"
    cat > "$WORKSPACE/consumer.star" <<EOF
def _consumer(ctx):
    return {"affected_inputs": ["$1"]}

consumer = target_kind(verbs = [verb("metadata", []), verb("test", [])], impl = _consumer)
EOF
    cat >> "$WORKSPACE/struo.star" <<EOF
load("consumer.star", "consumer")
consumer(name = "reader")
node_test(name = "case", entry = "$2")
EOF
    When call plan "--changed-path=$2"
    The status should be success
    The output should equal '[[],["case","reader"]]'
  End
End
