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

  It 'warns about attribute values that a custom target kind does not accept'
    write_custom_kind
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("custom.star", "custom")
custom(name = "good", other = [1], mode = "a", level = "x", count = 1, flags = select({"linux": ["x"], "default": []}))
custom(name = "bad", mode = "z", level = "none", count = "1", flags = select({"linux": [1], "default": []}))
STAR
    build_both() {
      struo build good && struo build bad
    }
    When call build_both
    The status should be success
    The output should include 'build bad (custom) cache miss, exit=0'
    The error should include 'warning: bad: attribute `mode` must be one of: a, b; got `z`'
    The error should include 'warning: bad: attribute `level` must not be `none`'
    The error should include 'warning: bad: attribute `count` expects type `int`'
    The error should include 'warning: bad: attribute `flags` expects type `list<string>`'
    The error should not include 'warning: good'
  End

  It 'counts a target with a warning once'
    write_custom_kind
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("custom.star", "custom")
custom(name = "bad", mode = "z")
STAR
    When call struo build bad
    The status should be success
    The stdout should be present
    The stderr should include 'warning: bad'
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
