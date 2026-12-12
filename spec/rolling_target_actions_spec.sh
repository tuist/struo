#shellcheck shell=bash

Describe 'Rolling target actions'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  rolling_unavailable() { [ "$(uname -s)" != Darwin ] && [ "$(uname -s)" != Linux ]; }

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

  It 'reports a failed sibling promptly after draining active work without assembling a product'
    Skip if 'requires rolling workspace path checks' rolling_unavailable
    When call run_scenario Rolling failure
    The status should be failure
    The output should equal 'overlapped'
    The stderr should include 'next (2) failed for Rolling with exit code 23'
    The stderr should include 'next.input: expected next'
    The contents of file "$WORKSPACE/.struo/out/Rolling/slow.txt" should equal 'slow'
    The path "$WORKSPACE/.struo/out/Rolling/sample.txt" should not be exist
  End

  It 'repairs an evicted cache hit for a later consumer at one slot'
    Skip if 'requires rolling workspace path checks' rolling_unavailable
    When call run_scenario Recovering recovery-1
    The status should be success
    The output should equal 'repairs=1'
    The contents of file "$WORKSPACE/.struo/out/Recovering/sibling.txt" should equal 'new
new
2'
    The contents of file "$WORKSPACE/.struo/out/Recovering/consumer.txt" should equal 'derived-from-old
2'
  End

  It 'keeps a consumer that needs a producer repair out of the slot beside an active sibling'
    Skip if 'requires rolling workspace path checks' rolling_unavailable
    When call run_scenario Recovering recovery-2
    The status should be success
    The output should equal 'repairs=1'
    The contents of file "$WORKSPACE/.struo/out/Recovering/sibling.txt" should equal 'new
new
2'
    The contents of file "$WORKSPACE/.struo/out/Recovering/consumer.txt" should equal 'derived-from-old
2'
  End

  It 'stops both active commands on Ctrl-C without assembling a product'
    Skip if 'requires rolling workspace path checks' rolling_unavailable
    When call run_scenario Rolling cancel
    The status should be success
    The path "$WORKSPACE/.struo/out/Rolling/sample.txt" should not be exist
  End
End
