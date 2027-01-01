# shellcheck shell=bash
Describe 'Target attributes during execution'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'explains the built-in source field when a module redeclares it'
    echo 'custom = target_kind(attrs = [attr("srcs", "list<string>", required = True)])' > "$WORKSPACE/custom.star"
    When call struo --format json query validate-module custom.star
    The status should be success
    The stdout should include '"valid":false'
    The stdout should include 'ctx[\"srcs\"]'
  End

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

  It 'names the required attribute before the test implementation runs'
    touch "$WORKSPACE/a.test.mjs"
    cat > "$WORKSPACE/struo.star" <<'STAR'
node_test(name = "t", srcs = ["a.test.mjs"])
STAR
    When call struo test t
    The status should be failure
    The stderr should include 'target kind `node_test` requires attribute `entry`'
    The stderr should include 'target.attrs.entry'
    The stderr should not include 'Traceback'
  End

  It 'reports alternatives for a missing command as a structured build diagnostic'
    cat > "$WORKSPACE/struo.star" <<'STAR'
genrule(name = "a", outs = ["a.txt"])
STAR
    When call struo --format json build a
    The status should be failure
    The stderr should include '"code":"missing_required_attr"'
    The stderr should include '"target":"a"'
    The stderr should include '"attribute":"cmd"'
    The stderr should include 'Set `cmd` or `cmd_bash`'
  End

  It 'keeps the spelling repair alongside the required attribute when running a target'
    cat > "$WORKSPACE/struo.star" <<'STAR'
genrule(name = "a", executable = True, outz = ["tool"], cmd = "echo a > $@")
STAR
    When call struo --format json run a
    The status should be failure
    The stderr should include '"code":"missing_required_attr"'
    The stderr should include '"attribute":"outs"'
    The stderr should include 'Rename it to `outs`'
    The stderr should include 'target.attrs.outs'
  End
End
