# shellcheck shell=bash
Describe 'Target attributes during execution'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'explains the built-in source field when a module redeclares it'
    echo 'custom = target_kind(attrs = [attr("srcs", "list<string>", required = True)])' > "$WORKSPACE/custom.star"
    When call struo --format json query validate-module custom.star
    The status should equal 1
    The stdout should include '"valid":false'
    The stdout should include 'ctx[\"srcs\"]'
  End

  It 'rejects an undeclared attribute and names the nearest one'
    cat > "$WORKSPACE/struo.star" <<'STAR'
genrule(name = "a", outs = ["a.txt"], cmd = "echo a > $@", executible = True)
STAR
    When call struo --format json build a
    The status should be failure
    The stderr should include '"code":"unknown_attr"'
    The stderr should include '"target":"a"'
    The stderr should include '"attribute":"executible"'
    The stderr should include 'Rename `executible` to `executable`'
    The stderr should not include 'Rename it to'
    The path "$WORKSPACE/.struo/out/a/a.txt" should not be exist
  End

  It 'rejects an attribute added to a target that is already built'
    echo 'genrule(name = "a", outs = ["a.txt"], cmd = "echo a > $@")' > "$WORKSPACE/struo.star"
    rebuild() {
      struo --quiet build a > /dev/null || return 9
      echo 'genrule(name = "a", outs = ["a.txt"], cmd = "echo a > $@", nonsense = 1)' > "$WORKSPACE/struo.star"
      struo --quiet build a > /dev/null 2>&1 && return 8
      struo --quiet build a
    }
    When call rebuild
    The status should equal 2
    The stderr should include 'target kind `genrule` does not declare attribute `nonsense`'
  End

  write_custom_kind() {
    cat > "$WORKSPACE/custom.star" <<'STAR'
def _impl(ctx):
    out = declare_output("out.txt")
    run_action(argv = ["cat", "in.txt"], inputs = ["in.txt"], stdout = out)
    return {"files": [out]}

custom = target_kind(
    attrs = [
        attr("mode", "string", allowed_values = ["a", "b"]),
        attr("level", "string", disallowed_values = ["none"]),
        attr("count", "int"),
        attr("flags", "list<string>"),
        attr("other", "list<str>"),
    ],
    providers = ["files"],
    verbs = [verb("build", ["default"])],
    impl = _impl,
)
STAR
    echo text > "$WORKSPACE/in.txt"
  }

  It 'rejects an undeclared attribute on a target kind without an implementation'
    echo 'plain = target_kind(attrs = [attr("mode", "string")], verbs = [verb("build", ["default"])])' > "$WORKSPACE/custom.star"
    printf 'load("custom.star", "plain")\nplain(name = "p", nonsense = 1)\nplain(name = "q")\n' > "$WORKSPACE/struo.star"
    build_alone_and_together() {
      struo build p > /dev/null 2>&1 && return 9
      struo build --all
    }
    When call build_alone_and_together
    The status should equal 2
    The stderr should include 'does not declare attribute `nonsense`'
  End

  It 'builds a custom target kind whose values it accepts'
    write_custom_kind
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("custom.star", "custom")
custom(name = "good", other = [1], mode = "a", level = "x", count = 1, flags = select({"linux": ["x"], "default": []}))
STAR
    When call struo build good
    The status should be success
    The output should include 'build good (custom) cache miss, exit=0'
    The error should not include 'attribute'
  End

  Describe 'values that a custom target kind does not accept'
    Parameters
      'mode = "z"' 'attribute `mode` must be one of: a, b; got `z`'
      'level = "none"' 'attribute `level` must not be `none`'
      'count = "1"' 'attribute `count` expects type `int`'
      'flags = select({"linux": [1], "default": []})' 'attribute `flags` expects type `list<string>`'
    End

    It "rejects $1"
      write_custom_kind
      printf 'load("custom.star", "custom")\ncustom(name = "bad", %s)\n' "$1" > "$WORKSPACE/struo.star"
      When call struo build bad
      The status should be failure
      The stderr should include "$2"
      The path "$WORKSPACE/.struo/out/bad/out.txt" should not be exist
    End
  End

  It 'counts a target that cannot be cached once'
    cat > "$WORKSPACE/custom.star" <<'STAR'
def _impl(ctx):
    out = declare_output("out.txt")
    run_action(argv = ["echo", "text"], stdout = out, cacheable = False)
    return {"files": [out]}

custom = target_kind(providers = ["files"], verbs = [verb("build", ["default"])], impl = _impl)
STAR
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("custom.star", "custom")
custom(name = "t")
STAR
    When call struo build t
    The status should be success
    The stdout should be present
    The stderr should include '1 built'
  End

  It 'restores a captured stream that the action does not list as an output'
    write_custom_kind
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("custom.star", "custom")
custom(name = "t")
STAR
    restore() {
      struo --quiet build t > /dev/null || return
      rm "$WORKSPACE/.struo/out/t/out.txt"
      struo --quiet build t > "$SPEC_ROOT/second" || return
      grep -q 'cache hit' "$SPEC_ROOT/second" && cat "$WORKSPACE/.struo/out/t/out.txt"
    }
    When call restore
    The status should be success
    The stdout should equal 'text'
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
