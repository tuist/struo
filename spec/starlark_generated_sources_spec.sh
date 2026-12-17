#shellcheck shell=bash
# End-to-end specs for targets named in `srcs` and the genrule, filegroup,
# alias and test_suite kinds, declared in struo.star files.

Describe 'generated sources in struo.star'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  c_toolchain_unavailable() {
    command -v cc >/dev/null 2>&1 || return 0
    command -v ar >/dev/null 2>&1 || return 0
    return 1
  }

  rust_toolchain_unavailable() {
    command -v rustc >/dev/null 2>&1 || return 0
    command -v cc >/dev/null 2>&1 || return 0
    return 1
  }

  seed_generated_header() {
    mkdir -p "$WORKSPACE/tools" "$WORKSPACE/app/src"
    echo 'workspace()' > "$WORKSPACE/struo.star"
    cat > "$WORKSPACE/tools/struo.star" <<'EOF'
genrule(
    name = "stage1",
    srcs = ["template.txt"],
    outs = ["stage1.txt"],
    cmd = select({"release": "sed s/MODE/1/ $< > $@", "default": "sed s/MODE/0/ $< > $@"}),
)

genrule(
    name = "gen",
    srcs = ["./stage1"],
    outs = ["mode.h"],
    cmd = "printf '#define MODE %s\\n' \"$$(cat $(location ./stage1))\" > $@",
    visibility = ["public"],
)

filegroup(
    name = "headers",
    srcs = ["./gen"],
    visibility = ["public"],
)
EOF
    echo MODE > "$WORKSPACE/tools/template.txt"
    cat > "$WORKSPACE/app/struo.star" <<'EOF'
c_library(
    name = "lib",
    srcs = glob(["src/*.c"]) + ["../tools/headers"],
)
EOF
    printf '#include "mode.h"\nint mode(void) { return MODE; }\n' > "$WORKSPACE/app/src/lib.c"
  }

  # The immediate the compiled `mode()` returns.
  compiled_mode() {
    objdump -d "$1" | sed -n 's/.*mov *\$0x\([0-9a-f]*\),%eax.*/\1/p' | head -n 1
  }

  It 'compiles a header a genrule chain generates, in two configurations'
    Skip if 'C toolchain is unavailable' c_toolchain_unavailable
    command -v objdump >/dev/null 2>&1 || Skip 'objdump is unavailable'
    seed_generated_header
    build_both() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace || return 1
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet app/lib >/dev/null || return 1
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet app/lib --config token=release >/dev/null || return 1
      echo "default $(compiled_mode "$WORKSPACE/.struo/out/app/lib/objects/app/src/lib.c.o")"
      echo "release $(compiled_mode "$(find "$WORKSPACE/.struo/out/app/lib" -path '*cfg-*' -name lib.c.o)")"
    }
    When call build_both
    The status should be success
    The stdout should include 'workspace valid: 4 targets'
    The stdout should include 'default 0'
    The stdout should include 'release 1'
  End

  It 'rebuilds the consumer when a generator input changes'
    Skip if 'C toolchain is unavailable' c_toolchain_unavailable
    command -v objdump >/dev/null 2>&1 || Skip 'objdump is unavailable'
    seed_generated_header
    rebuild() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet app/lib >/dev/null || return 1
      echo "before $(compiled_mode "$WORKSPACE/.struo/out/app/lib/objects/app/src/lib.c.o")"
      echo 'MODE+2' > "$WORKSPACE/tools/template.txt"
      "$STRUO_BIN" -C "$WORKSPACE" build app/lib 2>&1 | grep 'cache'
      echo "after $(compiled_mode "$WORKSPACE/.struo/out/app/lib/objects/app/src/lib.c.o")"
      "$STRUO_BIN" -C "$WORKSPACE" query affected-tests --changed-path tools/template.txt >/dev/null || return 1
    }
    When call rebuild
    The status should be success
    The stdout should include 'before 0'
    The stdout should include 'cache miss'
    The stdout should include 'after 2'
  End

  It 'keeps a target in srcs as written when struo edit changes the package'
    seed_generated_header
    edit_package() {
      printf '{"package":"app","operations":[{"op":"create","target":{"name":"lib2","kind":"c_library","srcs":["src/lib.c","../tools/gen"]}},{"op":"update","target_name":"lib","set":{"visibility":["public"]}}]}' |
        "$STRUO_BIN" -C "$WORKSPACE" edit apply >/dev/null || return 1
      cat "$WORKSPACE/app/struo.star"
      "$STRUO_BIN" -C "$WORKSPACE" query target app/lib2
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace
    }
    When call edit_package
    The status should be success
    The stdout should include 'srcs = glob(["src/*.c"]) + ["../tools/headers"],'
    The stdout should include 'srcs = ["src/lib.c", "../tools/gen"],'
    The stdout should include 'dependencies.srcs: tools/gen'
    The stdout should include 'workspace valid: 5 targets'
  End

  It 'reports a name that is both a file and a target as ambiguous'
    mkdir -p "$WORKSPACE/app"
    echo 'workspace()' > "$WORKSPACE/struo.star"
    cat > "$WORKSPACE/app/struo.star" <<'EOF'
genrule(name = "gen", outs = ["gen.c"], cmd = "echo > $@")
c_library(name = "lib", srcs = ["./gen"])
EOF
    : > "$WORKSPACE/app/gen"
    When run "$STRUO_BIN" -C "$WORKSPACE" --format json query validate-workspace
    The status should be success
    The stdout should include '"code":"ambiguous_source"'
    The stdout should include 'To use the file, write `[g]en`'
  End

  It 'compiles a Rust module a genrule generates, in a library, a binary and the library test'
    Skip if 'rust toolchain is unavailable' rust_toolchain_unavailable
    mkdir -p "$WORKSPACE/app/src"
    echo 'workspace()' > "$WORKSPACE/struo.star"
    cat > "$WORKSPACE/app/struo.star" <<'EOF'
genrule(name = "gen", srcs = ["value.txt"], outs = ["src/generated.rs"], cmd = "echo \"pub fn value() -> i32 { $$(cat $<) }\" > $@")
filegroup(name = "generated", srcs = ["./gen"])
rust_library(name = "r", srcs = ["src/lib.rs", "src/util.rs", "./generated"], crate_root = "src/lib.rs", crate_name = "r", edition = "2021")
rust_test(name = "r_test", crate = "./r", edition = "2021")
rust_binary(name = "app", srcs = ["src/main.rs"], crate_root = "src/main.rs", deps = ["./r"], edition = "2021")
EOF
    echo 21 > "$WORKSPACE/app/value.txt"
    printf 'mod generated;\nmod util;\npub fn answer() -> i32 { util::double(generated::value()) }\n#[cfg(test)]\nmod tests { #[test] fn answers() { assert_eq!(super::answer(), 42); } }\n' > "$WORKSPACE/app/src/lib.rs"
    echo 'pub fn double(x: i32) -> i32 { x * 2 }' > "$WORKSPACE/app/src/util.rs"
    echo 'fn main() { println!("answer {}", r::answer()); }' > "$WORKSPACE/app/src/main.rs"
    build_run_test() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace || return 1
      "$STRUO_BIN" -C "$WORKSPACE" run --quiet app/app >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/app/app/run/stdout.log"
      "$STRUO_BIN" -C "$WORKSPACE" test --quiet app/r_test >/dev/null && echo 'test passed'
      echo 20 > "$WORKSPACE/app/value.txt"
      "$STRUO_BIN" -C "$WORKSPACE" test --quiet app/r_test >/dev/null 2>&1 || echo 'test failed after the generator input changed'
    }
    When call build_run_test
    The status should be success
    The stdout should include 'workspace valid: 5 targets'
    The stdout should include 'answer 42'
    The stdout should include 'test passed'
    The stdout should include 'test failed after the generator input changed'
  End

  It 'runs an executable genrule directly and restores it as a tool'
    cat > "$WORKSPACE/struo.star" <<'EOF'
genrule(name = "tool", outs = ["bin/tool.sh"], executable = True, cmd = "exit 1",
        cmd_bash = "words=(hello); printf '#!/bin/sh\\necho %s $$1\\n' $${words[0]} > $(location ./bin/tool.sh)")
genrule(name = "report", tools = ["./tool"], outs = ["report.txt"], cmd_bash = "$(location ./tool) consumer > $@")
EOF
    generated_tool() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace || return 1
      "$STRUO_BIN" -C "$WORKSPACE" query targets || return 1
      "$STRUO_BIN" -C "$WORKSPACE" run tool -- direct >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/tool/run/stdout.log"
      rm -rf "$WORKSPACE/.struo/out/tool"
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet report >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/report/report.txt"
    }
    When call generated_tool
    The status should be success
    The stdout should include 'tool (genrule) [build, run]'
    The stdout should include 'report (genrule) [build]'
    The stdout should include 'hello direct'
    The stdout should include 'hello consumer'
  End

  It 'explains how to enable run on a plain genrule'
    echo 'genrule(name = "plain", outs = ["out"], cmd = "echo hello > $@")' > "$WORKSPACE/struo.star"
    When run "$STRUO_BIN" -C "$WORKSPACE" run plain
    The status should be failure
    The stderr should include 'Set `executable` to true'
  End

  It 'requires a command even when cmd and cmd_bash are alternatives'
    echo 'genrule(name = "missing", outs = ["result"])' > "$WORKSPACE/struo.star"
    When run "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace --format json
    The status should be success
    The stdout should include '"valid":false'
    The stdout should include 'missing_required_attr'
    The stdout should include 'Set `cmd` or `cmd_bash`'
  End

  It 'rejects an executable genrule with two outputs'
    echo 'genrule(name = "many", outs = ["a", "b"], cmd = "touch $(OUTS)", executable = True)' > "$WORKSPACE/struo.star"
    When run "$STRUO_BIN" -C "$WORKSPACE" build --quiet many
    The status should be failure
    The stderr should include 'exactly one output'
  End

  It 'runs a tool target from a genrule, and builds and tests through alias and test_suite'
    Skip if 'rust toolchain is unavailable' rust_toolchain_unavailable
    mkdir -p "$WORKSPACE/app/src" "$WORKSPACE/app/tests"
    echo 'workspace()' > "$WORKSPACE/struo.star"
    cat > "$WORKSPACE/app/struo.star" <<'EOF'
rust_binary(name = "count", srcs = ["src/main.rs"], crate_name = "count", edition = "2021")

genrule(
    name = "report",
    srcs = ["input.txt"],
    outs = ["report.txt"],
    cmd = "$(location ./count) $< > $@",
    tools = ["./count"],
)

alias(name = "latest_report", actual = "./report")

rust_test(name = "a_test", srcs = ["tests/a.rs"], crate_name = "a_test", crate_root = "tests/a.rs", edition = "2021")
rust_test(name = "b_test", srcs = ["tests/b.rs"], crate_name = "b_test", crate_root = "tests/b.rs", edition = "2021")
test_suite(name = "all", tests = ["./a_test", "./b_test"])
EOF
    printf 'fn main() {\n    let path = std::env::args().nth(1).unwrap();\n    println!("{} lines", std::fs::read_to_string(path).unwrap().lines().count());\n}\n' > "$WORKSPACE/app/src/main.rs"
    printf 'one\ntwo\nthree\n' > "$WORKSPACE/app/input.txt"
    printf '#[test]\nfn a() {}\n' > "$WORKSPACE/app/tests/a.rs"
    printf '#[test]\nfn b() {}\n' > "$WORKSPACE/app/tests/b.rs"
    tool_alias_suite() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet app/latest_report >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/app/report/report.txt"
      "$STRUO_BIN" -C "$WORKSPACE" test app/all 2>&1
    }
    When call tool_alias_suite
    The status should be success
    The stdout should include '3 lines'
    The stdout should include 'app/a_test: 1 passed'
    The stdout should include 'app/b_test: 1 passed'
  End

  It 'resolves a bare name in srcs and $(location) to a target of the package'
    mkdir -p "$WORKSPACE/pkg"
    echo 'workspace()' > "$WORKSPACE/struo.star"
    cat > "$WORKSPACE/pkg/struo.star" <<'EOF'
genrule(name = "gen", outs = ["gen.txt"], cmd = "echo generated > $@")
genrule(name = "up", srcs = ["gen"], outs = ["up.txt"], cmd = "tr a-z A-Z < $(location gen) > $@")
EOF
    bare_name() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet pkg/up >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/pkg/up/up.txt"
    }
    When call bare_name
    The status should be success
    The stdout should equal 'GENERATED'
  End

  It 'keeps the order of srcs, with target outputs where they are named'
    mkdir -p "$WORKSPACE/pkg"
    echo 'workspace()' > "$WORKSPACE/struo.star"
    echo a > "$WORKSPACE/pkg/a.txt"
    echo z > "$WORKSPACE/pkg/z.txt"
    cat > "$WORKSPACE/pkg/struo.star" <<'EOF'
genrule(name = "gen", outs = ["m.txt"], cmd = "echo m > $@")
alias(name = "al", actual = "./gen")
genrule(name = "cat", srcs = ["z.txt", "./al", "a.txt"], outs = ["cat.txt"], cmd = "cat $(SRCS) | tr '\\n' ' ' > $@")
filegroup(name = "group", srcs = ["z.txt", "./gen", "*.txt"])
genrule(name = "grouped", srcs = ["./group"], outs = ["grouped.txt"], cmd = "cat $(SRCS) | tr '\\n' ' ' > $@")
EOF
    ordered() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet pkg/cat >/dev/null || return 1
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet pkg/grouped >/dev/null || return 1
      echo "$(cat "$WORKSPACE/.struo/out/pkg/cat/cat.txt")| $(cat "$WORKSPACE/.struo/out/pkg/grouped/grouped.txt")"
    }
    When call ordered
    The status should be success
    The stdout should equal 'z m a | z m a '
  End

  It 'refuses a genrule source path the shell would interpret'
    mkdir -p "$WORKSPACE/pkg"
    echo 'workspace()' > "$WORKSPACE/struo.star"
    : > "$WORKSPACE/pkg/a;touch pwned"
    cat > "$WORKSPACE/pkg/struo.star" <<'EOF'
genrule(name = "copy", srcs = glob(["a*"]), outs = ["out.txt"], cmd = "cat $(SRCS) > $@")
EOF
    When run "$STRUO_BIN" -C "$WORKSPACE" build --quiet pkg/copy
    The status should be failure
    The stderr should include 'which the shell running `cmd` would interpret'
    The path "$WORKSPACE/pwned" should not be exist
  End
End
