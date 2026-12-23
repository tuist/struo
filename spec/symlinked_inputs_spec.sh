#shellcheck shell=bash

Describe 'symlinked build inputs'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  create_checkout() {
    mkdir -p "$SPEC_ROOT/$1/checkout/Resources" "$SPEC_ROOT/$1/external" || return
    cat > "$SPEC_ROOT/$1/checkout/struo.star" <<'STAR'
load("defs.star", "copy_resource")

modules(paths = ["defs.star"])

copy_resource(name = "Demo")
STAR
    cat > "$SPEC_ROOT/$1/checkout/defs.star" <<'STAR'
def _copy_resource(ctx):
    src = "Resources/Demo.txt"
    out = declare_output("Demo.txt")
    run_action(
        argv = ["/bin/cp", "-L", execution_path(src), execution_path(out)],
        inputs = [src], outputs = [out], identifier = "copy_demo",
    )
    return {}

copy_resource = target_kind(attrs = [], verbs = [verb("build", ["default"])], impl = _copy_resource)
STAR
    ln -s ../../external/Demo.txt "$SPEC_ROOT/$1/checkout/Resources/Demo.txt" || return
    printf '%s\n' "$2" > "$SPEC_ROOT/$1/external/Demo.txt"
  }

  build_and_show() {
    checkout="$SPEC_ROOT/$1/checkout"
    (cd "$checkout" && "$STRUO_BIN" --color never build ./Demo) > /dev/null 2> "$SPEC_ROOT/build.log" || {
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    }
    printf '%s: input=%s output=%s\n' "$1" "$(cat "$checkout/Resources/Demo.txt")" \
      "$(cat "$checkout/.struo/out/Demo/Demo.txt")"
  }

  exercise_linked_inputs() (
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER="$1"
    create_checkout a red || return
    create_checkout b green || return
    build_and_show a || return
    build_and_show b || return
    build_and_show a || return
    printf 'blue\n' > "$SPEC_ROOT/a/external/Demo.txt" || return
    build_and_show a
  )

  Parameters
    0
    1
  End

  It "builds what each link resolves to with the change tracker set to $1"
    When call exercise_linked_inputs "$1"
    The status should be success
    The output should equal 'a: input=red output=red
b: input=green output=green
a: input=red output=red
a: input=blue output=blue'
  End
End
