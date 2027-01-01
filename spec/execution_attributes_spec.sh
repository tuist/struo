# shellcheck shell=bash
Describe 'Target attributes during execution'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'warns about undeclared attributes without rejecting a successful build'
    cat > "$WORKSPACE/struo.star" <<'STAR'
genrule(name = "a", outs = ["a.txt"], cmd = "echo a > $@", nonsense = 1)
STAR
    build_twice() {
      struo --quiet build a > /dev/null 2> "$SPEC_ROOT/first" || return
      grep -q 'does not declare attribute `nonsense`' "$SPEC_ROOT/first" || return
      struo --quiet build a
    }
    When call build_twice
    The status should be success
    The stdout should include 'cache hit'
    The stdout should include '.struo/out/a/a.txt'
    The stderr should include 'warning: a: target kind `genrule` does not declare attribute `nonsense`'
    The contents of file "$WORKSPACE/.struo/out/a/a.txt" should equal 'a'
  End
End
