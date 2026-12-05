#shellcheck shell=bash

Describe 'Rolling target actions'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  rolling_unavailable() { [ "$(uname -s)" != Darwin ] && [ "$(uname -s)" != Linux ]; }
  rolling_baseline() { [ "${STRUO_ROLLING_BASELINE:-0}" = 1 ]; }

  run_scenario() {
    local target=$1 mode=$2 status=0
    cp -R "$REPO_ROOT/fixtures/rolling_target_actions/." "$WORKSPACE" || return
    (close_shellspec_fds
      exec "$SPEC_PYTHON3" "$WORKSPACE/observe.py" "$WORKSPACE" "$STRUO_BIN" "$target" "$mode"
    ) || status=$?
    if [ "$status" -ne 0 ] && [ -f "$SPEC_ROOT/build.err" ]; then
      cat "$SPEC_ROOT/build.err" >&2
    fi
    return "$status"
  }

  It 'refills a free slot without waiting for another command'
    Skip if 'requires rolling workspace path checks' rolling_unavailable
    When call run_scenario Rolling product
    The status should be success
    The output should equal 'overlapped'
    The contents of file "$WORKSPACE/.struo/out/Rolling/sample.txt" should equal 'slow
fast
next'
  End

  It 'keeps explicitly ordered commands behind earlier work'
    Skip if 'requires rolling workspace path checks' rolling_unavailable
    When call run_scenario Ordered product
    The status should be success
    The output should equal 'ordered'
    The contents of file "$WORKSPACE/.struo/out/Ordered/sample.txt" should equal 'slow
fast
next'
  End

  It 'reports a failed sibling command and does not assemble a product'
    Skip if 'requires rolling workspace path checks' rolling_unavailable
    expected_order=overlapped
    if rolling_baseline; then expected_order=ordered; fi
    When call run_scenario Rolling failure
    The status should be failure
    The output should equal "$expected_order"
    The stderr should include 'next (2) failed for Rolling with exit code 23'
    The stderr should include 'next.input: expected next'
    The path "$WORKSPACE/.struo/out/Rolling/sample.txt" should not be exist
  End

  It 'stops both active commands on Ctrl-C without assembling a product'
    Skip if 'requires rolling workspace path checks' rolling_unavailable
    Skip if 'requires rolling admission of the later command' rolling_baseline
    When call run_scenario Rolling cancel
    The status should be success
    The path "$WORKSPACE/.struo/out/Rolling/sample.txt" should not be exist
  End
End
