#shellcheck shell=bash

Describe 'struo graph query'
  Include './spec/spec_helper.sh'
  BeforeEach 'setup_nested_workspace'
  AfterEach 'cleanup_nested_workspace'

  It 'lists declared targets'
    printf '%s\n' 'shellspec_test(name = "smoke", srcs = ["spec/**/*_spec.sh"])' > "$NESTED_WORKSPACE/struo.star"

    When call struo_under_test query targets
    The status should be success
    The stdout should include 'smoke (shellspec_test) [test, test-discovery]'
  End
End
