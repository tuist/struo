#shellcheck shell=bash
# End-to-end specs for `struo run`.

Describe 'struo run'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'errors when the target id does not match any target'
    touch "$WORKSPACE/struo.star"
    When call struo run nope
    The status should not equal 0
    The stderr should include 'no target matches'
  End
End
