#shellcheck shell=bash

Describe 'bazel zero-bazel engine'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  setup_poison_bazel() {
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0
    unset STRUO_BAZEL_INSTALL_BASE STRUO_BAZEL_BRIDGE_CLASSPATH STRUO_BAZEL_DRIVER STRUO_BAZEL_PYTHON
    mkdir -p "$SPEC_ROOT/poison-bin"
    for cmd in bazel bazelisk; do
      printf '#!/bin/sh\necho BAZEL_BINARY_MUST_NOT_RUN >&2\nexit 97\n' > "$SPEC_ROOT/poison-bin/$cmd"
      chmod +x "$SPEC_ROOT/poison-bin/$cmd"
    done
    export PATH="$SPEC_ROOT/poison-bin:$PATH"
  }

  It 'loads, builds, runs, and tests a MODULE.bazel workspace with cc, genrule, sh, py, and custom bzl rules without bazel'
    setup_poison_bazel
    cat > "$WORKSPACE/MODULE.bazel" <<'MOD'
module(name = "zero_bazel_demo", version = "1.0.0")
MOD
    cat > "$WORKSPACE/defs.bzl" <<'BZL'
GreetingInfo = provider(fields = ["msg"])

def _banner_impl(ctx):
    out = ctx.actions.declare_file(ctx.label.name + ".txt")
    ctx.actions.write(output = out, content = "banner:" + ctx.attr.text + "\n")
    return [DefaultInfo(files = depset([out])), GreetingInfo(msg = ctx.attr.text)]

banner = rule(
    implementation = _banner_impl,
    attrs = {"text": attr.string(mandatory = True)},
)
BZL
    cat > "$WORKSPACE/add.h" <<'H'
int add_nums(int a, int b);
H
    cat > "$WORKSPACE/add.cc" <<'CC'
#include "add.h"
int add_nums(int a, int b) { return a + b; }
CC
    cat > "$WORKSPACE/main.cc" <<'CC'
#include <iostream>
#include "add.h"
int main() {
    std::cout << "sum=" << add_nums(20, 22) << "\n";
    return 0;
}
CC
    cat > "$WORKSPACE/add_test.cc" <<'CC'
#include "add.h"
int main() { return add_nums(2, 3) == 5 ? 0 : 1; }
CC
    cat > "$WORKSPACE/check.sh" <<'SH'
#!/bin/sh
set -eu
test -f "$1"
grep -q "banner:hello-struo" "$1"
SH
    chmod +x "$WORKSPACE/check.sh"
    cat > "$WORKSPACE/BUILD.bazel" <<'BZL'
load(":defs.bzl", "banner")

banner(
    name = "hello_banner",
    text = "hello-struo",
)

genrule(
    name = "shout",
    srcs = [":hello_banner"],
    outs = ["shout.txt"],
    cmd = "tr 'a-z' 'A-Z' < $< > $@",
)

cc_library(
    name = "add",
    srcs = ["add.cc"],
    hdrs = ["add.h"],
)

cc_binary(
    name = "calc",
    srcs = ["main.cc"],
    deps = [":add"],
)

cc_test(
    name = "add_test",
    srcs = ["add_test.cc"],
    deps = [":add"],
)

sh_test(
    name = "banner_test",
    srcs = ["check.sh"],
    data = [":hello_banner"],
    args = ["$(location :hello_banner)"],
)
BZL

    run_demo() {
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet bz_shout || return 1
      out_file=$(find "$WORKSPACE/.struo/out/bz_shout" -name shout.txt -type f | head -n 1)
      [ -n "$out_file" ] || return 1
      grep -q "BANNER:HELLO-STRUO" "$out_file" || return 1
      "$STRUO_BIN" -C "$WORKSPACE" run bz_calc || return 1
      grep -q "sum=42" "$WORKSPACE/.struo/out/bz_calc/run/stdout.log" || return 1
      "$STRUO_BIN" -C "$WORKSPACE" test --quiet bz_add_test || return 1
      "$STRUO_BIN" -C "$WORKSPACE" test --quiet bz_banner_test || return 1
    }
    When call run_demo
    The status should be success
    The stdout should include 'bz_calc'
  End

  It 'selects only the affected test again after restoring a deferred graph'
    setup_poison_bazel
    mkdir "$SPEC_ROOT/support"
    printf 'cc_library(name = "support", srcs = ["support.cc"])\n' > "$SPEC_ROOT/support/BUILD.bazel"
    printf 'int expected() { return 41; }\n' > "$SPEC_ROOT/support/support.cc"
    tar -czf "$SPEC_ROOT/support.tar.gz" -C "$SPEC_ROOT/support" BUILD.bazel support.cc
    sha=$(openssl dgst -sha256 -binary "$SPEC_ROOT/support.tar.gz" | openssl base64 -A)
    cat > "$WORKSPACE/MODULE.bazel" <<MOD
module(name = "affected", version = "0.1.0")
bazel_dep(name = "rules_cc", version = "0.2.14")
bazel_dep(name = "rules_python", version = "1.0.0")
bazel_dep(name = "support", version = "1.0.0")
archive_override(module_name = "support", urls = ["file://$SPEC_ROOT/support.tar.gz"], integrity = "sha256-$sha")
MOD
    cat > "$WORKSPACE/BUILD.bazel" <<'BZL'
load("@rules_cc//cc:cc_library.bzl", "cc_library")
load("@rules_cc//cc:cc_test.bzl", "cc_test")
load("@rules_python//python:py_test.bzl", "py_test")
cc_library(name = "product", srcs = ["product.cc"], hdrs = ["product.h"])
cc_test(name = "product_test", srcs = ["product_test.cc"], deps = [":product", "@support//:support"])
py_test(name = "smoke_test", srcs = ["smoke_test.py"])
BZL
    printf 'int product();\n' > "$WORKSPACE/product.h"
    printf '#include "product.h"\nint product() { return 41; }\n' > "$WORKSPACE/product.cc"
    printf '#include "product.h"\nint expected(); int main() { return product() != expected(); }\n' > "$WORKSPACE/product_test.cc"
    printf 'print("smoke")\n' > "$WORKSPACE/smoke_test.py"

    run_affected() {
      for state in cold warm; do
        "$STRUO_BIN" -C "$WORKSPACE" --format json test --changed-path product.cc > "$SPEC_ROOT/$state.json" || return 1
        "$SPEC_PYTHON3" - "$SPEC_ROOT/$state.json" <<'PY' || return 1
import json, sys
report = json.load(open(sys.argv[1]))
test, = report["plan"]["selection"]["tests"]
assert test["id"] == "bz_product_test"
assert "changed dependency `bz_product` input `product.cc`" in test["reasons"]
run, = report["runs"]
assert run["target"] == test["id"] and run["success"]
PY
      done
    }
    When call run_affected
    The status should be success
  End

  It 'loads and builds a WORKSPACE.bazel-only repo with .bazelrc try-import and --config without bazel'
    setup_poison_bazel
    printf 'workspace(name = "legacy_ws")\n' > "$WORKSPACE/WORKSPACE.bazel"
    printf 'build:extra --copt=-DLEGACY_VAL=77\n' > "$WORKSPACE/extra.bazelrc"
    cat > "$WORKSPACE/.bazelrc" <<'RC'
try-import %workspace%/extra.bazelrc
try-import %workspace%/nonexistent.bazelrc
build --config=extra
RC
    cat > "$WORKSPACE/app.cc" <<'CC'
#include <iostream>
int main() {
    std::cout << "val=" << LEGACY_VAL << "\n";
    return 0;
}
CC
    cat > "$WORKSPACE/BUILD.bazel" <<'BZL'
cc_binary(
    name = "app",
    srcs = ["app.cc"],
)
BZL

    run_legacy() {
      "$STRUO_BIN" -C "$WORKSPACE" run bz_app >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/bz_app/run/stdout.log"
    }
    When call run_legacy
    The status should be success
    The stdout should include 'val=77'
  End
End
