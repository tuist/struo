#shellcheck shell=bash
# End-to-end specs for generic test verb targets.

Describe 'test verb'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  create_shellspec_test_workspace() {
    shellspec_bin="shellspec"
    clean_path=""
    old_ifs="$IFS"
    IFS=:
    for path_entry in $PATH; do
      case "$path_entry" in
        /var/folders/*/T/shellspec.*|*/spec/support/bin)
          continue
          ;;
        */mise/installs/shellspec/*)
          shellspec_bin="$path_entry/shellspec"
          ;;
      esac
      if [ -z "$clean_path" ]; then
        clean_path="$path_entry"
      else
        clean_path="$clean_path:$path_entry"
      fi
    done
    IFS="$old_ifs"
    cp -R "$REPO_ROOT/fixtures/shellspec_test/." "$WORKSPACE/"
    sed -e "s|__SHELLSPEC_BIN__|$shellspec_bin|g" \
      -e "s|__CLEAN_PATH__|$clean_path|g" \
      -e "s|__STRUO_BIN__|$STRUO_BIN|g" \
      "$REPO_ROOT/fixtures/shellspec_test/struo.star" > "$WORKSPACE/struo.star"
  }

  create_parallel_shellspec_test_workspace() {
    create_shellspec_test_workspace
    cat >> "$WORKSPACE/struo.star" <<STAR
shellspec_test(
    name = "graph_e2e",
    srcs = ["spec/graph_query_spec.sh"],
    shellspec = "$shellspec_bin",
    data = ["spec/spec_helper.sh"],
    labels = ["e2e", "shell"],
    env = {"PATH": "$clean_path", "STRUO_BIN": "$STRUO_BIN"},
)
STAR
  }

  last_progress_line() {
    tail -n 1 "$STRUO_PROGRESS"
  }

  create_rust_test_workspace() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/rust-test-minimal/." "$WORKSPACE/"
  }

  create_multi_rust_test_workspace() {
    create_rust_test_workspace
    cat >> "$WORKSPACE/tests/greeting_test.rs" <<'RS'

#[test]
fn other_greeting() {
    assert_eq!(greeting(), "hello");
}
RS
  }

  create_minitest_workspace() {
    ruby_bin="$(command -v ruby)"
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/minitest-test-minimal/." "$WORKSPACE/"
    mkdir -p "$WORKSPACE/.ruby/bin"
    ln -s "$ruby_bin" "$WORKSPACE/.ruby/bin/ruby"
    add_arguments tests 'ruby = ".ruby/bin/ruby"'
  }

  create_pytest_workspace() {
    pytest_python="$(dirname "$(realpath "$(command -v pytest)")")/python"
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/pytest-test-minimal/." "$WORKSPACE/"
    mkdir -p "$WORKSPACE/.venv/bin"
    printf '#!/bin/sh\nexec "%s" "$@"\n' "$pytest_python" > "$WORKSPACE/.venv/bin/python"
    chmod +x "$WORKSPACE/.venv/bin/python"
  }

  create_rspec_workspace() {
    rspec_root="$(dirname "$(dirname "$(command -v rspec)")")"
    ruby_bin="$(command -v ruby)"
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/rspec-test-minimal/." "$WORKSPACE/"
    mkdir -p "$WORKSPACE/.ruby/bin"
    ln -s "$ruby_bin" "$WORKSPACE/.ruby/bin/ruby"
    add_arguments tests 'ruby = ".ruby/bin/ruby"'
    if [ -d "$rspec_root/libexec/specifications" ]; then
      add_arguments tests "env = {\"GEM_HOME\": \"$rspec_root/libexec\", \"GEM_PATH\": \"$rspec_root/libexec\"}"
    fi
  }

  create_javascript_test_workspace() {
    runner_name="$1"
    runner_entry="$(realpath "$(command -v "$runner_name")")"
    case "$runner_name" in
      jest)
        package_entry="jest/bin/jest.js"
        ;;
      vitest)
        package_entry="vitest/vitest.mjs"
        ;;
    esac
    node_modules_dir="$(dirname "$(dirname "$runner_entry")")"
    if [ -f "$node_modules_dir/$package_entry" ]; then
      runner_entry="$node_modules_dir/$package_entry"
    fi
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/$runner_name-test-minimal/." "$WORKSPACE/"
    mkdir -p "$WORKSPACE/tools"
    ln -s "$(command -v node)" "$WORKSPACE/tools/node"
    printf '#!/usr/bin/env node\nimport %s\n' "$(printf '%s' "$runner_entry" | jq -R .)" > "$WORKSPACE/tools/$runner_name.mjs"
    add_arguments tests "node = \"tools/node\", runner = \"tools/$runner_name.mjs\", attrs = {\"dependencies\": []}"
  }

  create_vitest_workspace() {
    create_javascript_test_workspace vitest
    for source in "$WORKSPACE"/tests/*.test.js; do
      sed '/^import { expect, test } from "vitest"$/d' "$source" > "$source.struo"
      mv "$source.struo" "$source"
    done
    add_arguments tests 'args = ["--globals"]'
  }

  create_jest_workspace() {
    create_javascript_test_workspace jest
  }

  java_toolchain_unavailable() {
    command -v java >/dev/null 2>&1 || return 0
    command -v javac >/dev/null 2>&1 || return 0
    command -v jar >/dev/null 2>&1 || return 0
    return 1
  }

  create_android_local_test_workspace() {
    javac_bin="$(command -v javac)"
    jar_bin="$(command -v jar)"
    mkdir -p \
      "$WORKSPACE/android-sdk/build-tools/35.0.0" \
      "$WORKSPACE/android-sdk/platforms/android-35" \
      "$WORKSPACE/bin" \
      "$WORKSPACE/empty" \
      "$WORKSPACE/libs/greeting/src/main/kotlin/dev/struo/greeting" \
      "$WORKSPACE/libs/greeting/src/test/kotlin/dev/struo/greeting"
    "$jar_bin" cf "$WORKSPACE/android-sdk/platforms/android-35/android.jar" -C "$WORKSPACE/empty" .
    "$jar_bin" cf "$WORKSPACE/kotlin-stdlib.jar" -C "$WORKSPACE/empty" .
    cat > "$WORKSPACE/android-sdk/build-tools/35.0.0/aapt2" <<'SH'
#!/bin/sh
set -eu
case "${1:-}" in
  version)
    printf '%s\n' 'aapt2 mock'
    ;;
  link)
    out=''
    while [ "$#" -gt 0 ]; do
      if [ "$1" = "-o" ]; then
        shift
        out="${1:-}"
      fi
      shift || break
    done
    [ -n "$out" ] || exit 2
    mkdir -p "$(dirname "$out")"
    : > "$out"
    ;;
  compile)
    out=''
    while [ "$#" -gt 0 ]; do
      if [ "$1" = "-o" ]; then
        shift
        out="${1:-}"
      fi
      shift || break
    done
    [ -n "$out" ] || exit 2
    mkdir -p "$(dirname "$out")"
    : > "$out"
    ;;
  *)
    printf '%s\n' "unexpected aapt2 invocation: $*" >&2
    exit 1
    ;;
esac
SH
    chmod +x "$WORKSPACE/android-sdk/build-tools/35.0.0/aapt2"
    cat > "$WORKSPACE/bin/kotlinc" <<SH
#!/bin/sh
set -eu
case "\${1:-}" in
  -version)
    printf '%s\n' 'kotlinc mock'
    exit 0
    ;;
esac
out=''
classpath=''
source_list=''
while [ "\$#" -gt 0 ]; do
  case "\$1" in
    -d)
      shift
      out="\${1:-}"
      ;;
    -classpath)
      shift
      classpath="\${1:-}"
      ;;
    @*)
      source_list="\${1#@}"
      ;;
  esac
  shift || break
done
[ -n "\$out" ] || exit 2
[ -n "\$source_list" ] || exit 2
tmp="\$(mktemp -d)"
mkdir -p "\$tmp/dev/struo/greeting"
if grep -q 'src/main' "\$source_list"; then
  cat > "\$tmp/dev/struo/greeting/Greeting.java" <<'JAVA'
package dev.struo.greeting;

public final class Greeting {
  private Greeting() {}

  public static String message() {
    return "hello";
  }
}
JAVA
  "$javac_bin" -classpath "\$classpath" -d "\$out" "\$tmp/dev/struo/greeting/Greeting.java"
else
  cat > "\$tmp/dev/struo/greeting/GreetingTest.java" <<'JAVA'
package dev.struo.greeting;

public final class GreetingTest {
  public void testMessage() {
    if (!Greeting.message().equals("hello")) {
      throw new AssertionError("unexpected greeting");
    }
  }
}
JAVA
  "$javac_bin" -classpath "\$classpath" -d "\$out" "\$tmp/dev/struo/greeting/GreetingTest.java"
fi
SH
    chmod +x "$WORKSPACE/bin/kotlinc"
    : > "$WORKSPACE/struo.star"
    cat > "$WORKSPACE/libs/greeting/AndroidManifest.xml" <<'XML'
<manifest xmlns:android="http://schemas.android.com/apk/res/android" />
XML
    cat >> "$WORKSPACE/struo.star" <<STAR

def libs_greeting():
    android_library(
        name = "Greeting",
        srcs = ["src/main/**/*.kt"],
        namespace = "dev.struo.greeting",
        manifest = "AndroidManifest.xml",
        resource_files = [],
        android_sdk = "$WORKSPACE/android-sdk",
        compile_sdk = 35,
        build_tools_version = "35.0.0",
        kotlinc = "$WORKSPACE/bin/kotlinc",
        kotlin_stdlib = "$WORKSPACE/kotlin-stdlib.jar",
    )

    android_local_test(
        name = "GreetingTests",
        srcs = ["src/test/**/*.kt"],
        deps = ["./Greeting"],
        android_sdk = "$WORKSPACE/android-sdk",
        compile_sdk = 35,
        build_tools_version = "35.0.0",
        kotlinc = "$WORKSPACE/bin/kotlinc",
        kotlin_stdlib = "$WORKSPACE/kotlin-stdlib.jar",
        labels = ["kotlin", "unit"],
    )

directory("libs/greeting", libs_greeting)
STAR
    cat > "$WORKSPACE/libs/greeting/src/main/kotlin/dev/struo/greeting/Greeting.kt" <<'KOTLIN'
package dev.struo.greeting

object Greeting {
    fun message(): String = "hello"
}
KOTLIN
    cat > "$WORKSPACE/libs/greeting/src/test/kotlin/dev/struo/greeting/GreetingTest.kt" <<'KOTLIN'
package dev.struo.greeting

class GreetingTest {
    fun testMessage() {
        check(Greeting.message() == "hello")
    }
}
KOTLIN
  }

  create_android_instrumentation_test_workspace() {
    javac_bin="$(command -v javac)"
    jar_bin="$(command -v jar)"
    mkdir -p \
      "$WORKSPACE/android-sdk/build-tools/35.0.0" \
      "$WORKSPACE/android-sdk/platforms/android-35" \
      "$WORKSPACE/android-sdk/platform-tools" \
      "$WORKSPACE/bin" \
      "$WORKSPACE/empty" \
      "$WORKSPACE/libs/greeting/src/main/kotlin/dev/struo/greeting" \
      "$WORKSPACE/libs/greeting/src/androidTest/kotlin/dev/struo/greeting"
    "$jar_bin" cf "$WORKSPACE/android-sdk/platforms/android-35/android.jar" -C "$WORKSPACE/empty" .
    "$jar_bin" cf "$WORKSPACE/kotlin-stdlib.jar" -C "$WORKSPACE/empty" .
    cat > "$WORKSPACE/android-sdk/build-tools/35.0.0/aapt2" <<SH
#!/bin/sh
set -eu
case "\${1:-}" in
  version)
    printf '%s\n' 'aapt2 mock'
    ;;
  link)
    out=''
    while [ "\$#" -gt 0 ]; do
      if [ "\$1" = "-o" ]; then
        shift
        out="\${1:-}"
      fi
      shift || break
    done
    [ -n "\$out" ] || exit 2
    mkdir -p "\$(dirname "\$out")"
    "$jar_bin" cf "\$out" -C "$WORKSPACE/empty" .
    ;;
  compile)
    out=''
    while [ "\$#" -gt 0 ]; do
      if [ "\$1" = "-o" ]; then
        shift
        out="\${1:-}"
      fi
      shift || break
    done
    [ -n "\$out" ] || exit 2
    mkdir -p "\$(dirname "\$out")"
    : > "\$out"
    ;;
  *)
    printf '%s\n' "unexpected aapt2 invocation: \$*" >&2
    exit 1
    ;;
esac
SH
    chmod +x "$WORKSPACE/android-sdk/build-tools/35.0.0/aapt2"
    cat > "$WORKSPACE/android-sdk/build-tools/35.0.0/d8" <<'SH'
#!/bin/sh
set -eu
case "${1:-}" in
  --version)
    printf '%s\n' 'd8 mock'
    exit 0
    ;;
esac
out=''
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--output" ]; then
    shift
    out="${1:-}"
  fi
  shift || break
done
[ -n "$out" ] || exit 2
mkdir -p "$out"
printf 'dex\n' > "$out/classes.dex"
SH
    chmod +x "$WORKSPACE/android-sdk/build-tools/35.0.0/d8"
    cat > "$WORKSPACE/android-sdk/build-tools/35.0.0/zipalign" <<'SH'
#!/bin/sh
set -eu
input="${3:-}"
output="${4:-}"
[ -n "$input" ] && [ -n "$output" ] || exit 2
cp "$input" "$output"
SH
    chmod +x "$WORKSPACE/android-sdk/build-tools/35.0.0/zipalign"
    cat > "$WORKSPACE/android-sdk/build-tools/35.0.0/apksigner" <<'SH'
#!/bin/sh
set -eu
printf '%s\n' 'unexpected apksigner invocation' >&2
exit 1
SH
    chmod +x "$WORKSPACE/android-sdk/build-tools/35.0.0/apksigner"
    cat > "$WORKSPACE/android-sdk/platform-tools/adb" <<'SH'
#!/bin/sh
set -eu
case "${1:-}" in
  version)
    printf '%s\n' 'Android Debug Bridge version mock'
    exit 0
    ;;
  -s)
    shift 2
    ;;
esac
case "${1:-}" in
  wait-for-device)
    exit 0
    ;;
  install)
    exit 0
    ;;
  shell)
    shift
    if [ "${1:-}" = "am" ] && [ "${2:-}" = "instrument" ]; then
      if [ "${STRUO_ANDROID_INSTRUMENTATION_CRASH:-}" = "1" ]; then
        cat <<'OUT'
INSTRUMENTATION_RESULT: shortMsg=Process crashed.
INSTRUMENTATION_CODE: 0
OUT
        exit 0
      fi
      cat <<'OUT'
INSTRUMENTATION_STATUS: class=dev.struo.greeting.GreetingInstrumentedTest
INSTRUMENTATION_STATUS: test=useAppContext
INSTRUMENTATION_STATUS_CODE: 1
INSTRUMENTATION_STATUS: class=dev.struo.greeting.GreetingInstrumentedTest
INSTRUMENTATION_STATUS: test=useAppContext
INSTRUMENTATION_STATUS_CODE: 0
INSTRUMENTATION_RESULT: stream=

OK (1 test)
INSTRUMENTATION_CODE: -1
OUT
      exit 0
    fi
    exit 0
    ;;
  *)
    printf '%s\n' "unexpected adb invocation: $*" >&2
    exit 1
    ;;
esac
SH
    chmod +x "$WORKSPACE/android-sdk/platform-tools/adb"
    cat > "$WORKSPACE/bin/kotlinc" <<SH
#!/bin/sh
set -eu
case "\${1:-}" in
  -version)
    printf '%s\n' 'kotlinc mock'
    exit 0
    ;;
esac
out=''
classpath=''
source_list=''
while [ "\$#" -gt 0 ]; do
  case "\$1" in
    -d)
      shift
      out="\${1:-}"
      ;;
    -classpath)
      shift
      classpath="\${1:-}"
      ;;
    @*)
      source_list="\${1#@}"
      ;;
  esac
  shift || break
done
[ -n "\$out" ] || exit 2
[ -n "\$source_list" ] || exit 2
tmp="\$(mktemp -d)"
mkdir -p "\$tmp/dev/struo/greeting"
if grep -q 'src/main' "\$source_list"; then
  cat > "\$tmp/dev/struo/greeting/Greeting.java" <<'JAVA'
package dev.struo.greeting;

public final class Greeting {
  private Greeting() {}

  public static String message() {
    return "hello";
  }
}
JAVA
  "$javac_bin" -classpath "\$classpath" -d "\$out" "\$tmp/dev/struo/greeting/Greeting.java"
else
  cat > "\$tmp/dev/struo/greeting/GreetingInstrumentedTest.java" <<'JAVA'
package dev.struo.greeting;

public final class GreetingInstrumentedTest {
  public void useAppContext() {}
}
JAVA
  "$javac_bin" -classpath "\$classpath" -d "\$out" "\$tmp/dev/struo/greeting/GreetingInstrumentedTest.java"
fi
SH
    chmod +x "$WORKSPACE/bin/kotlinc"
    : > "$WORKSPACE/struo.star"
    cat > "$WORKSPACE/libs/greeting/AndroidManifest.xml" <<'XML'
<manifest xmlns:android="http://schemas.android.com/apk/res/android" />
XML
    cat > "$WORKSPACE/libs/greeting/AndroidTestManifest.xml" <<'XML'
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <instrumentation
    android:name="androidx.test.runner.AndroidJUnitRunner"
    android:targetPackage="dev.struo.greeting" />
</manifest>
XML
    cat >> "$WORKSPACE/struo.star" <<STAR

def libs_greeting():
    android_binary(
        name = "GreetingApp",
        srcs = ["src/main/**/*.kt"],
        application_id = "dev.struo.greeting",
        namespace = "dev.struo.greeting",
        manifest = "AndroidManifest.xml",
        resource_files = [],
        android_sdk = "$WORKSPACE/android-sdk",
        compile_sdk = 35,
        build_tools_version = "35.0.0",
        kotlinc = "$WORKSPACE/bin/kotlinc",
        kotlin_stdlib = "$WORKSPACE/kotlin-stdlib.jar",
        signing = "none",
    )

    android_binary(
        name = "GreetingInstrumentationApk",
        srcs = ["src/androidTest/**/*.kt"],
        application_id = "dev.struo.greeting.test",
        namespace = "dev.struo.greeting.test",
        manifest = "AndroidTestManifest.xml",
        resource_files = [],
        android_sdk = "$WORKSPACE/android-sdk",
        compile_sdk = 35,
        build_tools_version = "35.0.0",
        kotlinc = "$WORKSPACE/bin/kotlinc",
        kotlin_stdlib = "$WORKSPACE/kotlin-stdlib.jar",
        signing = "none",
        instruments = "./GreetingApp",
    )

    android_instrumentation_test(
        name = "GreetingDeviceTests",
        deps = ["./GreetingApp", "./GreetingInstrumentationApk"],
        android_sdk = "$WORKSPACE/android-sdk",
        test_app = "./GreetingInstrumentationApk",
        instrumentation_runner = "androidx.test.runner.AndroidJUnitRunner",
        env_inherit = ["STRUO_ANDROID_INSTRUMENTATION_CRASH"],
        labels = ["android", "device"],
    )

directory("libs/greeting", libs_greeting)
STAR
    cat > "$WORKSPACE/libs/greeting/src/main/kotlin/dev/struo/greeting/Greeting.kt" <<'KOTLIN'
package dev.struo.greeting

object Greeting {
    fun message(): String = "hello"
}
KOTLIN
    cat > "$WORKSPACE/libs/greeting/src/androidTest/kotlin/dev/struo/greeting/GreetingInstrumentedTest.kt" <<'KOTLIN'
package dev.struo.greeting

class GreetingInstrumentedTest {
    fun useAppContext() {
        check(Greeting.message() == "hello")
    }
}
KOTLIN
  }

  It 'discovers shellspec test targets through the generic test query'
    create_shellspec_test_workspace

    When call struo --format json query tests
    The status should be success
    The stdout should include '"id":"cli_e2e"'
    The stdout should include '"kind":"shellspec_test"'
    The stdout should include '"runner":"shellspec"'
    The stdout should include '"results_path":".struo/out/cli_e2e/test/test_results.json"'
  End

  It 'selects affected shellspec tests from changed inputs'
    create_shellspec_test_workspace

    When call struo --format json query affected-tests --changed-path spec/cli_surface_spec.sh
    The status should be success
    The stdout should include '"id":"cli_e2e"'
    The stdout should include 'changed test input `spec/cli_surface_spec.sh`'
  End

  It 'runs declared tests by default alongside discovered workflows'
    create_shellspec_test_workspace
    mkdir -p "$WORKSPACE/.github/workflows"
    cat > "$WORKSPACE/.github/workflows/ci.yml" <<'YAML'
name: CI
on: push
jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - run: echo Hello
YAML

    When call /bin/sh -c '
      "$1" -C "$2" --format json query targets &&
      "$1" -C "$2" --format json test
    ' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include '"id":"ci.yml.check"'
    The stdout should include '"target":"cli_e2e"'
    The stdout should include '"status":"passed"'
  End

  It 'creates a stable test plan independently from runner placement'
    create_shellspec_test_workspace

    When call struo --format json query test-plan --changed-path spec/removed_spec.sh
    The status should be success
    The stdout should include '"schema":"struo.portable_test_plan.v1"'
    The stdout should include '"schema":"struo.test_plan.v1"'
    The stdout should include '"schema":"struo.test_selection.v1"'
    The stdout should include '"bindings":[{"target":"cli_e2e"'
    The stdout should include '"target":"cli_e2e"'
    The stdout should include '"test_filters":[]'
    The stdout should include 'changed test input `spec/removed_spec.sh`'
    The stdout should not include 'worker'
    The stdout should not include 'remote_provider'
  End

  It 'runs affected shellspec tests through MCP within the requested CPU limit'
    create_parallel_shellspec_test_workspace
    mcp_request='{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"struo_run_tests","arguments":{"changed_paths":["spec/graph_query_spec.sh"],"jobs":2}}}'

    When call /bin/sh -c '
      for limit in 1 2; do
        printf "%s\n" "$1" | "$2" -C "$3" --cpu-limit "$limit" --memory-limit 2GiB mcp --allow-run || exit
      done | jq -es '\''
        length == 2 and [.[].result.structuredContent.result.schedule.workers] == [1, 2] and
        all(.[].result.structuredContent.result;
          .plan.schema == "struo.test_plan.v1" and .schedule.schema == "struo.test_schedule.v1" and
          (.schedule.attempts | length == 2) and
          all(.schedule.attempts[]; .schema == "struo.test_batch_attempt.v1") and
          ([.runs[].target] | sort) == ["cli_e2e", "graph_e2e"] and
          all(.runs[]; .success == true and .results.schema == "struo.test_results.v1"))
      '\''
    ' sh "$mcp_request" "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should equal 'true'
  End

  It 'keeps MCP test batches within the requested memory limit'
    create_parallel_shellspec_test_workspace
    mcp_request='{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"struo_run_tests","arguments":{"changed_paths":["spec/graph_query_spec.sh"],"jobs":2}}}'

    When call /bin/sh -c '
      reply=$(printf "%s\n" "$1" | "$2" -C "$3" --cpu-limit 2 --memory-limit 512MiB mcp --allow-run) || exit
      printf "%s\n" "$reply" | jq -e '\''
        .result.structuredContent.result | .schedule.workers == 1 and (.runs | length == 2) and
        ([.runs[].target] | sort) == ["cli_e2e", "graph_e2e"] and
        all(.runs[]; .success == true) and
        (.schedule.attempts | sort_by(.started_at_unix_ms) |
          length == 2 and all(.[]; .status == "passed") and
          .[0].worker == .[1].worker and
          .[0].finished_at_unix_ms <= .[1].started_at_unix_ms)
      '\''
    ' sh "$mcp_request" "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should equal 'true'
  End

  It 'dynamically schedules affected test targets and records attempts'
    create_parallel_shellspec_test_workspace

    When call struo --format json test --changed-path spec/graph_query_spec.sh --jobs 2
    The status should be success
    The stdout should include 'struo.test_plan.v1'
    The stdout should include 'struo.test_schedule.v1'
    The stdout should include 'struo.test_batch_attempt.v1'
    The stdout should include '"strategy":"longest_estimated_duration_first_dynamic"'
    The stdout should include '"workers":2'
    The stdout should include '"target":"cli_e2e"'
    The stdout should include '"target":"graph_e2e"'
    The stdout should include '"placement":"local"'
    The path "$WORKSPACE/.struo/struo.sqlite" should be file
  End

  It 'queries persisted test batch attempts'
    create_parallel_shellspec_test_workspace
    "$STRUO_BIN" -C "$WORKSPACE" --format json test --all --jobs 2 >/dev/null

    When call struo --format json query test-attempts --target graph_e2e --limit 1
    The status should be success
    The stdout should include 'struo.test_batch_attempt.v1'
    The stdout should include '"target":"graph_e2e"'
    The stdout should include '"placement":"local"'
    The stdout should include '"duration_ms"'
  End

  It 'reports one progress snapshot for a whole test schedule'
    create_parallel_shellspec_test_workspace
    export STRUO_PROGRESS="$WORKSPACE/progress.jsonl"

    When call struo --format json test --all --jobs 2
    The status should be success
    The stdout should include 'struo.test_schedule.v1'
    The result of function last_progress_line should include '"command":"test","target":"","state":"succeeded","planned":2,"done":2'
  End

  It 'runs shellspec tests and exposes normalized test results'
    create_shellspec_test_workspace

    When call struo --format json test cli_e2e
    The status should be success
    The stdout should include '"target":"cli_e2e"'
    The stdout should include '"verb":"test"'
    The path "$WORKSPACE/.struo/out/cli_e2e/test/test_results.json" should be file
  End

  create_report_workspace() {
    cat > "$WORKSPACE/check.star" <<STAR
def _impl(ctx):
    report = declare_output("report.json")
    write_path(report, '$1')
    return {"test_info": {"outputs": {"results": ${2:-report}}}}

check = target_kind(attrs = [], verbs = [verb("test", ["default"])], impl = _impl)
STAR
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("check.star", "check")
check(name = "tests")
STAR
  }

  It 'rejects a malformed report declared by a successful test command'
    create_report_workspace 'not JSON'
    When call struo test tests
    The status should be failure
    The stderr should include 'invalid test result JSON'
  End

  It 'rejects a declared report the runner did not write'
    create_report_workspace 'unused' 'report + ".missing"'
    When call struo test tests
    The status should be failure
    The stderr should include 'test result file not found'
  End

  It 'does not treat a malformed result path as an absent report'
    create_report_workspace 'not JSON' '[report]'
    When call struo test tests
    The status should be failure
    The stderr should include 'test_info.outputs.results must be a path string'
  End

  It 'allows a passing suite to list unobserved cases alongside successful retries'
    create_report_workspace '{"schema":"struo.test_results.v1","target":"tests","runner":{"type":"custom","metadata":{}},"status":"passed","summary":{"total":2,"passed":1,"failed":0,"skipped":0,"flaky":1},"cases":[{"id":"unit","name":"unit","suite":"test","status":"flaky","runner_metadata":{},"attempts":[{"status":"failed"},{"status":"passed"}]},{"id":"other","name":"other","suite":"test","status":"unknown","runner_metadata":{},"attempts":[{"status":"unknown"}]}],"artifacts":{"logs":[],"native_results":[]}}'
    When call struo --format json test tests
    The status should be success
    The stdout should include '"status":"completed"'
  End

  Describe 'contradictory test reports'
    Parameters
      failed
      errored
    End

    It "fails when the final case is $1 but the summary says passed"
      create_report_workspace '{"schema":"struo.test_results.v1","target":"tests","runner":{"type":"custom","metadata":{}},"status":"passed","summary":{"total":1,"passed":1,"failed":0,"skipped":0,"flaky":0},"cases":[{"id":"unit","name":"unit","suite":"test","status":"'"$1"'","runner_metadata":{},"attempts":[{"status":"'"$1"'"}]}],"artifacts":{"logs":[],"native_results":[]}}'
      When call struo --format json test tests
      The status should equal 1
      The stdout should include '"status":"failed"'
    End
  End

  It 'invalidates cached ShellSpec results when workspace options appear or change'
    create_shellspec_test_workspace

    struo test cli_e2e >/dev/null 2>&1
    printf '%s\n' '--format tap' > "$WORKSPACE/.shellspec"
    struo test cli_e2e >/dev/null 2>&1
    cp "$WORKSPACE/.struo/out/cli_e2e/test/shellspec.log" "$WORKSPACE/tap.log"
    printf '%s\n' '--not-a-shellspec-option' > "$WORKSPACE/.shellspec"

    When call struo test cli_e2e
    The status should be failure
    The stderr should include 'cli_e2e'
    The contents of file "$WORKSPACE/tap.log" should include '1..2'
    The contents of file "$WORKSPACE/.struo/out/cli_e2e/test/shellspec.log" should include 'not-a-shellspec-option'
    The contents of file "$WORKSPACE/.struo/out/cli_e2e/test/test_results.json" should include '"status":"failed"'
  End

  It 'does not cache a ShellSpec result through a linked workspace options file'
    create_shellspec_test_workspace
    printf '%s\n' '--format tap' > "$WORKSPACE/.shellspec"
    local_options=local-options
    if [ "$(uname -s)" = Linux ]; then local_options=$(printf 'local-options-\377'); fi
    printf '%s\n' '--format documentation' > "$WORKSPACE/$local_options"
    cp "$WORKSPACE/$local_options" "$WORKSPACE/.shellspec-local"
    struo test cli_e2e >/dev/null 2>&1
    rm "$WORKSPACE/.shellspec-local"
    ln -s "$local_options" "$WORKSPACE/.shellspec-local"
    struo test cli_e2e >/dev/null 2>&1
    cp "$WORKSPACE/.struo/out/cli_e2e/test/shellspec.log" "$WORKSPACE/linked.log"
    printf '%s\n' '--not-a-shellspec-option' > "$WORKSPACE/$local_options"

    When call struo test cli_e2e
    The status should be failure
    The stderr should include 'cli_e2e'
    The contents of file "$WORKSPACE/linked.log" should include '2 examples, 0 failures'
    The contents of file "$WORKSPACE/.struo/out/cli_e2e/test/shellspec.log" should include 'not-a-shellspec-option'
  End

  It 'preserves linked ShellSpec options under the input sandbox'
    create_shellspec_test_workspace
    printf '%s\n' '--format tap' > "$WORKSPACE/.shellspec"
    printf '%s\n' '--not-a-shellspec-option' > "$WORKSPACE/local-options"
    ln -s local-options "$WORKSPACE/.shellspec-local"

    When call struo test --sandbox inputs cli_e2e
    The status should be failure
    The stderr should include 'shellspec_test:cli_e2e (1) failed for cli_e2e with exit code 1'
  End

  It 'runs Rust test targets end to end'
    create_rust_test_workspace

    When call struo --format json test hello_tests
    The status should be success
    The stdout should include '"target":"hello_tests"'
    The stdout should include '"verb":"test"'
    The path "$WORKSPACE/.struo/out/hello_tests/test/test_results.json" should be file
    The contents of file "$WORKSPACE/.struo/out/hello_tests/test/test_results.json" should include '"runner":{"type":"rust_libtest"'
    The contents of file "$WORKSPACE/.struo/out/hello_tests/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/.struo/out/hello_tests/test/test_results.json" should include 'returns_greeting'
  End

  It 'discovers and schedules Minitest files as parallel batches'
    create_minitest_workspace
    struo --format json test tests >/dev/null

    When call struo --format json test --jobs 2 tests
    The status should be success
    The stdout should include '"workers":2'
    The stdout should include 'tests::test/math_test.rb'
    The stdout should include 'tests::test/string_test.rb'
    The stdout should include '/test/batches/'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"total":2'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'test/math_test.rb'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'test/string_test.rb'
  End

  It 'discovers pytest from pyproject.toml and reuses equivalent Struo pins without Python or uv'
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/python-dependencies/." "$WORKSPACE/"
    rm "$WORKSPACE/struo.star"
    cat > "$WORKSPACE/pyproject.toml" <<'TOML'
[dependency-groups]
dev = [{include-group = "checks"}]
checks = ["pytest==8.4.2"]
TOML
    mkdir "$SPEC_ROOT/empty"
    When call bash -ec '
      export PATH="$3/empty"
      "$1" -C "$2" lock --check
      "$1" -C "$2" query targets
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The stdout should include 'python (python_dependencies)'
    The stdout should include 'tests (pytest_test)'
    The stderr should include 'Resolving dependencies'
  End

  It 'checks Python pins offline and rejects missing transitive pins before testing'
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/python-dependencies/." "$WORKSPACE/"
    mkdir "$SPEC_ROOT/bin"
    printf '#!/bin/sh\nexit 1\n' > "$SPEC_ROOT/bin/uv"
    chmod +x "$SPEC_ROOT/bin/uv"
    export PATH="$SPEC_ROOT/bin:$PATH"
    When call bash -ec '
      "$1" -C "$2" lock --check --format json > /dev/null
      test ! -e "$2/uv.lock"
      grep -q sys_platform "$2/struo.lock/pypi/colorama.toml"
      rm "$2/struo.lock/pypi/colorama.toml"
      if "$1" -C "$2" test tests > "$3/error" 2>&1; then exit 1; fi
      grep -q "Run .*struo lock" "$3/error"
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The contents of file "$WORKSPACE/struo.lock/pypi/pytest.toml" should include '["8.4.2"]'
  End

  It 'discovers test requirements and unconditional tox dependencies without installing Python packages'
    printf '[project]\nname = "money"\n' > "$WORKSPACE/pyproject.toml"
    When call bash -ec '
      for file in test-requirements.in test-requirements.txt dev-requirements.txt; do
        printf "file:.#egg=money\npytest\n" > "$2/$file"
        "$1" -C "$2" query targets | grep -F "tests (pytest_test)"
        rm "$2/$file"
      done
      printf "[testenv]\ndeps =\n    pytest\n    py39: unsupported @ file:other\n" > "$2/tox.ini"
      "$1" -C "$2" query targets | grep -F "tests (pytest_test)"
    ' bash "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'tests (pytest_test)'
  End

  It 'only discovers pytest when its marker selects the current interpreter'
    cat > "$WORKSPACE/pyproject.toml" <<'TOML'
[dependency-groups]
test = ["pytest; sys_platform == 'not-an-os'", "pytest; python_full_version == '3.99.*'", "pytest; python_version ~= '3.99'", "pytest; 'not-an-os' in sys_platform"]
TOML
    When call struo query targets
    The status should be success
    The stdout should include 'python (python_dependencies)'
    The stdout should not include 'tests (pytest_test)'
  End

  It 'builds without stale pins when only an excluded minor satisfies the conjunction'
    cat > "$WORKSPACE/pyproject.toml" <<'TOML'
[project]
name = "suite"
requires-python = "!=3.12.*"
dependencies = ["idna==3.8; python_version >= '3.12' and python_version < '3.13'"]
TOML
    When call bash -ec '
      "$1" -C "$2" lock --check --format json
      "$1" -C "$2" build python --format json
    ' bash "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'python'
  End

  It 'falls back to unittest when pytest is inactive'
    cat > "$WORKSPACE/pyproject.toml" <<'TOML'
[dependency-groups]
test = ["pytest; sys_platform == 'not-an-os'"]
TOML
    printf '[testenv]\ncommands = python -m unittest\n' > "$WORKSPACE/tox.ini"
    When call struo query target tests --format json
    The status should be success
    The stdout should include 'python -m unittest'
  End

  create_locked_pytest_workspace() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/python-dependencies/." "$WORKSPACE/"
    rm "$WORKSPACE/struo.star"
    printf '[dependency-groups]\ntest = ["pytest==8.4.2"]\n' > "$WORKSPACE/pyproject.toml"
    # Supply the suite's pytest installation without accessing the package index.
    pytest_python="$(dirname "$(realpath "$(command -v pytest)")")/python"
    site="$("$pytest_python" -c 'import pathlib, pytest; print(pathlib.Path(pytest.__file__).parents[1])')"
    mkdir "$SPEC_ROOT/bin"
    cat > "$SPEC_ROOT/bin/uv" <<SH
#!/bin/sh
if [ "\$1" = --version ]; then echo fixture; exit; fi
while [ "\$#" -gt 0 ] && [ "\$1" != --target ]; do shift; done
cp -R "$site" "\$2"
SH
    chmod +x "$SPEC_ROOT/bin/uv"
    export PATH="$SPEC_ROOT/bin:$PATH"
  }

  It 'excludes submodules when pytest falls back to implicit collection'
    create_locked_pytest_workspace
    git init -q "$WORKSPACE"
    git init -q "$SPEC_ROOT/upstream"
    printf 'test_bad.py\n' > "$SPEC_ROOT/upstream/.gitignore"
    printf 'def test_bad(): assert False\n' > "$SPEC_ROOT/upstream/test_bad.py"
    git -C "$SPEC_ROOT/upstream" add -f .gitignore test_bad.py
    git -C "$SPEC_ROOT/upstream" -c user.name=Test -c user.email=test@example.org commit -qm fixture
    git -C "$WORKSPACE" -c protocol.file.allow=always submodule add -q "$SPEC_ROOT/upstream" suite
    printf '[submodule "suite"]\n    path = "suite"\n    url = ../upstream\n' > "$WORKSPACE/.gitmodules"
    When call bash -ec '
      "$1" -C "$2" test tests --format json
      printf "[tool.pytest.ini_options]\ntestpaths = [\"../outside\"]\n" >> "$2/pyproject.toml"
      printf "[pytest]\ntestpaths = test_money.py\n" > "$2/pytest.ini"
      "$1" -C "$2" test tests --format json
      printf "[pytest]\ntestpaths = missing/*.py\n" > "$2/pytest.ini"
      "$1" -C "$2" test tests --format json
      printf "[pytest]\ntestpaths = .\n" > "$2/pytest.ini"
      printf "def test_bad(): pass\n" > "$2/suite/test_bad.py"
      "$1" -C "$2" test tests --format json
      git -C "$2" config submodule.suite.active false
      printf "def test_bad(): assert False\n" > "$2/suite/test_bad.py"
      if "$1" -C "$2" test tests > "$3/error" 2>&1; then exit 1; fi
      grep -q test_bad "$3/error"
      rm "$2/pytest.ini"
      if "$1" -C "$2" test tests > "$3/error" 2>&1; then exit 1; fi
      grep -q "outside staged project" "$3/error"
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The stdout should include '"status":"completed"'
  End

  It 'runs explicit tox unittest commands alongside pytest and selects either runner exactly'
    create_locked_pytest_workspace
    printf '[testenv]\ncommands = python -m unittest checks\n' > "$WORKSPACE/tox.ini"
    printf 'import unittest\nclass A(unittest.TestCase):\n    def test_check(self): self.fail("tox failed")\n' > "$WORKSPACE/checks.py"
    When call bash -ec '
      run() { "$cli" -C "$app" test tests --format json "$@"; }
      cli=$1 app=$2 results=$2/.struo/out/tests/test/test_results.json
      if run > "$3/error" 2>&1; then exit 1; fi
      jq -e ".summary.failed == 1 and .summary.passed == 2 and any(.cases[]; .id == \"tests::unittest::checks.A.test_check\" and .status == \"failed\")" "$results"
      printf "import unittest\nclass A(unittest.TestCase):\n    def test_check(self): pass\n" > "$app/checks.py"
      run
      jq -e ".summary.passed == 3" "$results"
      run | grep -q "\"cache\":\"hit\""
      for id in tests::unittest::checks.A.test_check tests::test_money.py::test_two; do
        run --test-unit "$id"
        jq -e ".summary.total == 1 and .cases[0].id == \"$id\"" "$results"
      done
      printf "import unittest, pathlib\nclass A(unittest.TestCase):\n    def test_check(self): pathlib.Path(\"test_money.py\").unlink(missing_ok=True)\n" > "$app/checks.py"
      printf "def test_bad(): assert False\n" > "$app/test_money.py"
      if run > "$3/error" 2>&1; then exit 1; fi
      jq -e ".summary.failed == 1 and .summary.passed == 1" "$results"
      rm "$app/test_money.py"
      run
      jq -e ".summary.total == 1 and .summary.passed == 1" "$results"
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The stdout should include '"status":"completed"'
  End

  It 'invalidates cached native tests when Git starts tracking an ignored test'
    git -C "$WORKSPACE" init -q
    printf '[project]\nname = "suite"\n' > "$WORKSPACE/pyproject.toml"
    printf '[testenv]\ncommands = python -m unittest\n' > "$WORKSPACE/tox.ini"
    printf 'test_hidden.py\nprivate.txt\n' > "$WORKSPACE/.gitignore"
    touch "$WORKSPACE/private.txt"
    printf 'import os, unittest\nclass Visible(unittest.TestCase):\n    def test_ok(self): self.assertFalse(os.path.exists("private.txt"))\n' > "$WORKSPACE/test_visible.py"
    printf 'import unittest\nclass Hidden(unittest.TestCase):\n    def test_bad(self): self.fail("tracked failure")\n' > "$WORKSPACE/test_hidden.py"
    When call bash -ec '
      run() { "$1" -C "$2" test tests --format json; }
      run "$1" "$2"
      git -C "$2" add -f test_hidden.py
      if run "$1" "$2" > "$3/error" 2>&1; then exit 1; fi
      grep -q "tracked failure" "$3/error"
      git -C "$2" rm -q --cached test_hidden.py
      run "$1" "$2"
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The stdout should include '"cache":"hit"'
  End

  It 'uses the nested project Git index for tracked ignored inputs'
    declare_projects pkg
    git -C "$WORKSPACE" init -q
    git init -q "$WORKSPACE/pkg"
    printf '[project]\nname="suite"\n' > "$WORKSPACE/pkg/pyproject.toml"
    printf '[testenv]\ncommands = python -m unittest\n' > "$WORKSPACE/pkg/tox.ini"
    printf 'test_hidden.py\n' > "$WORKSPACE/pkg/.gitignore"
    printf 'pkg/test_outer.py\n' > "$WORKSPACE/.gitignore"
    printf 'import unittest\nclass A(unittest.TestCase):\n    def test_ok(self): pass\n' > "$WORKSPACE/pkg/test_visible.py"
    printf 'import unittest\nclass B(unittest.TestCase):\n    def test_bad(self): self.fail("nested failure")\n' > "$WORKSPACE/pkg/test_hidden.py"
    printf 'import unittest\nclass C(unittest.TestCase):\n    def test_outer(self): self.fail("outer failure")\n' > "$WORKSPACE/pkg/test_outer.py"
    git -C "$WORKSPACE/pkg" add -f test_hidden.py test_outer.py
    When call struo test pkg/tests
    The status should be failure
    The stderr should include 'nested failure'
    The stderr should include 'outer failure'
  End

  It 'keeps the Python test home out of subsequent runs and cached results'
    mkdir "$SPEC_ROOT/bin"
    cat > "$SPEC_ROOT/bin/python3" <<SH
#!/bin/sh
if [ "\$HOME" != "$HOME" ]; then echo 'cannot resolve shim in private home' >&2; exit 1; fi
exec "$(python3 -I -S -c 'import sys; print(sys.executable)')" "\$@"
SH
    chmod +x "$SPEC_ROOT/bin/python3"
    export PATH="$SPEC_ROOT/bin:$PATH"
    printf '[project]\nname="suite"\n' > "$WORKSPACE/pyproject.toml"
    printf '[testenv]\ncommands = python -m unittest\n' > "$WORKSPACE/tox.ini"
    printf 'import unittest, pathlib\nclass A(unittest.TestCase):\n    def test_home(self): (pathlib.Path.home()/"flag").touch(exist_ok=False)\n' > "$WORKSPACE/test_home.py"
    When call bash -ec '
      "$1" -C "$2" test tests --format json
      echo change > "$2/data.txt"
      "$1" -C "$2" test tests --format json
      "$1" -C "$2" test tests --format json
    ' bash "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include '"cache":"hit"'
    The file "$WORKSPACE/.struo/out/tests/test/home/flag" should not be exist
  End

  It 'probes the managed interpreter without importing project modules'
    printf '[project]\nname="suite"\n' > "$WORKSPACE/pyproject.toml"
    printf '[testenv]\ncommands = python -m unittest\n' > "$WORKSPACE/tox.ini"
    printf 'raise RuntimeError("imported project platform")\n' > "$WORKSPACE/platform.py"
    When call bash -ec 'cd "$2"; "$1" build python --format json' bash "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'python'
  End

  It 'runs every unittest command and selects a single case across commands'
    printf '[project]\nname = "money"\n' > "$WORKSPACE/pyproject.toml"
    printf '[testenv]\ncommands =\n    python -m unittest first\n    python -m unittest second\n' > "$WORKSPACE/tox.ini"
    printf 'import unittest\nclass A(unittest.TestCase):\n    def test_bad(self): self.fail("first failed")\n' > "$WORKSPACE/first.py"
    printf 'import os, unittest\nclass B(unittest.TestCase):\n    def test_ok(self): self.assertIsNone(os.getenv("FIRST_RAN"))\n' > "$WORKSPACE/second.py"
    When call bash -ec '
      report="$2/.struo/out/tests/test/test_results.json"
      if "$1" -C "$2" test tests > "$3/failure" 2>&1; then exit 1; fi
      jq -e ".summary.failed == 1 and .summary.passed == 1" "$report"
      printf "import os, unittest\nclass A(unittest.TestCase):\n    def test_fixed(self): os.environ[\"FIRST_RAN\"] = \"yes\"\n" > "$2/first.py"
      "$1" -C "$2" test tests --format json
      jq -e ".summary.passed == 2" "$report"
      "$1" -C "$2" test tests --test-unit tests::second.B.test_ok --format json
      jq -e ".summary.total == 1 and .summary.passed == 1 and .cases[0].id == \"tests::second.B.test_ok\"" "$report"
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The stdout should include '"status":"completed"'
  End

  It 'honors unittest discovery arguments and class-level skips without staging ignored files'
    printf '[project]\nname = "suite"\n' > "$WORKSPACE/pyproject.toml"
    printf '[testenv]\ncommands = python -m unittest discover -s tests -p "check_*.py"\n' > "$WORKSPACE/tox.ini"
    mkdir "$WORKSPACE/tests"
    printf '/.env\nprivate.txt\n' > "$WORKSPACE/.gitignore"
    touch "$WORKSPACE/.env" "$WORKSPACE/tests/private.txt"
    printf 'fixture' > "$WORKSPACE/tests/.env"
    printf '42' > "$WORKSPACE/real.txt"
    ln -s real.txt "$WORKSPACE/fixture.txt"
    ln -s tests/private.txt "$WORKSPACE/alias.txt"
    cat > "$WORKSPACE/tests/check_money.py" <<'PY'
import unittest
from pathlib import Path

class Hardware(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        raise unittest.SkipTest('no hardware')

    def test_unrun(self):
        self.fail()

class Money(unittest.TestCase):
    def test_inputs(self):
        self.assertFalse(Path('.env').exists())
        self.assertEqual(Path('tests/.env').read_text(), 'fixture')
        self.assertFalse(Path('tests/private.txt').exists())
        self.assertFalse(Path('alias.txt').is_symlink())
        self.assertFalse(Path('alias.txt').exists())
        self.assertTrue(Path('fixture.txt').is_symlink())
        self.assertEqual(Path('fixture.txt').read_text(), '42')
PY
    When call bash -ec '
      "$1" -C "$2" test tests --format json
      jq -e ".summary.passed == 1 and .summary.skipped == 1 and any(.cases[]; .id == \"tests::check_money.Hardware.test_unrun\" and .status == \"skipped\")" "$2/.struo/out/tests/test/test_results.json"
      printf changed > "$2/tests/private.txt"
      "$1" -C "$2" test tests --format json
    ' bash "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include '"cache":"hit"'
  End

  It 'tracks native fixtures, isolates changes and reruns a load_tests case exactly'
    printf '[project]\nname = "suite"\n' > "$WORKSPACE/pyproject.toml"
    printf '[testenv]\ncommands = {envpython} -m unittest -v {posargs}\n' > "$WORKSPACE/tox.ini"
    mkdir "$WORKSPACE/src"
    printf 'value = 42\n' > "$WORKSPACE/src/money.py"
    printf '42' > "$WORKSPACE/page.html"
    cat > "$WORKSPACE/test_money.py" <<'PY'
import os, subprocess, sys, unittest
from pathlib import Path

class Money(unittest.TestCase):
    def test_default(self):
        pass

    def extra(self):
        subprocess.run([sys.executable, '-c', 'import money; assert money.value == 42'],
                       env=dict(os.environ, PYTHONPATH=''), check=True)
        page = Path('page.html')
        self.assertEqual(page.read_text(), '42')
        page.write_text('changed')

def load_tests(loader, tests, pattern):
    tests.addTest(Money('extra'))
    return tests
PY
    When call bash -ec '
      run() { "$1" -C "$2" test tests --format json; }
      run "$1" "$2"
      run "$1" "$2" | grep -q "\"cache\":\"hit\""
      test "$(cat "$2/page.html")" = 42
      printf broken > "$2/page.html"
      if run "$1" "$2" > "$3/failure" 2>&1; then exit 1; fi
      grep -q broken "$3/failure"
      jq -e ".summary.failed == 1 and any(.cases[]; .attempts[0].failure.message | strings | contains(\"broken\"))" "$2/.struo/out/tests/test/test_results.json"
      printf 42 > "$2/page.html"
      "$1" -C "$2" test tests --format json --test-unit tests::test_money.Money.extra
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'test_money.Money.extra'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should not include 'test_default'
  End

  It 'installs local metadata and generated modules from a staged build without fetching anything'
    printf '[testenv]\ncommands = python -m unittest\n' > "$WORKSPACE/tox.ini"
    printf 'describe-name: v1.0\n' > "$WORKSPACE/.git_archival.txt"
    cat > "$WORKSPACE/pyproject.toml" <<'TOML'
[project]
name = "money"
version = "1.0"
[build-system]
requires = []
build-backend = "backend"
backend-path = ["."]
TOML
    cat > "$WORKSPACE/backend.py" <<'PY'
import os
from pathlib import Path
from zipfile import ZipFile

def build_wheel(wheel_directory, config_settings=None, metadata_directory=None):
    Path('generated.py').write_text('version = ' + repr(os.environ['SETUPTOOLS_SCM_PRETEND_VERSION']))
    name = 'money-1.0-py3-none-any.whl'
    with ZipFile(Path(wheel_directory) / name, 'w') as wheel:
        wheel.write('generated.py')
        wheel.writestr('money-1.0.dist-info/METADATA', 'Metadata-Version: 2.1\nName: money\nVersion: 1.0\n')
        wheel.writestr('money-1.0.dist-info/WHEEL', 'Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: py3-none-any\n')
        wheel.writestr('money-1.0.dist-info/RECORD', ''.join(f'{path},,\n' for path in wheel.namelist()))
    return name
PY
    cat > "$WORKSPACE/test_metadata.py" <<'PY'
import unittest, subprocess, sys

class Metadata(unittest.TestCase):
    def test_installed(self):
        subprocess.run([sys.executable, '-I', '-c',
                        'import generated, importlib.metadata as m; assert generated.version == m.version("money")'], check=True)
PY
    When call struo test tests --format json
    The status should be success
    The stdout should include '"status":"completed"'
    The file "$WORKSPACE/generated.py" should not be exist
  End

  It 'discovers and schedules pytest files as parallel batches'
    create_pytest_workspace
    struo --format json test --jobs 2 tests > "$WORKSPACE/first-run.json"

    When call struo --format json test --jobs 2 tests
    The status should be success
    The contents of file "$WORKSPACE/first-run.json" should include '"next_plan"'
    The contents of file "$WORKSPACE/first-run.json" should include 'tests::tests/test_math.py'
    The contents of file "$WORKSPACE/first-run.json" should include 'tests::tests/test_string.py'
    The stdout should include '"workers":2'
    The stdout should include 'tests::tests/test_math.py'
    The stdout should include 'tests::tests/test_string.py'
    The stdout should include '/test/batches/'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"total":3'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'tests/test_math.py'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'tests/test_string.py'
  End

  It 'runs wide pytest suites within interpreter command-line limits'
    create_pytest_workspace
    printf '#!/bin/sh\nsize=0\nfor arg do size=$((size + ${#arg} + 1)); done\n[ "$size" -lt 32767 ] || { echo "command line exceeds interpreter limit" >&2; exit 126; }\nexec "%s" "$@"\n' "$pytest_python" > "$WORKSPACE/.venv/bin/python"
    padding=$(printf '%0180d' 0)
    i=0
    while [ "$i" -lt 170 ]; do
      printf 'def test_wide_%s(): pass\n' "$i" > "$WORKSPACE/tests/test_${i}_${padding}.py"
      i=$((i + 1))
    done
    printf 'def test_quoted_path(): pass\n' > "$WORKSPACE/tests/test_é quote's file.py"
    mkdir -p "$WORKSPACE/-0 suite" "$WORKSPACE/@suite"
    printf 'def test_dash_path(): pass\n' > "$WORKSPACE/-0 suite/test_dash.py"
    printf 'def test_at_path(): pass\n' > "$WORKSPACE/@suite/test_at.py"
    cat > "$WORKSPACE/struo.star" <<'STAR'
pytest_test(
    name = "tests",
    srcs = ["tests/**/*.py", "-0 suite/*.py", "@suite/*.py"],
)
STAR

    When call struo --format json test tests
    The status should be success
    The stdout should include '"cache":"miss"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"passed": 176'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'test_quoted_path'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'test_dash_path'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'test_at_path'
  End

  It 'invalidates explicit pytest results when an ancestor fixture changes'
    create_pytest_workspace
    printf 'pytest_test(name = "tests", srcs = ["tests/unit/test_value.py"])\n' > "$WORKSPACE/struo.star"
    mkdir "$WORKSPACE/tests/unit"
    printf 'def test_value(value): assert value == 1\n' > "$WORKSPACE/tests/unit/test_value.py"
    printf 'import pytest\n@pytest.fixture\ndef value(): return 1\n' > "$WORKSPACE/tests/conftest.py"
    When call bash -ec '
      "$1" -C "$2" test tests --format json > /dev/null
      "$1" -C "$2" test tests --format json | jq -e ".cache == \"hit\""
      printf "import pytest\n@pytest.fixture\ndef value(): return 2\n" > "$2/tests/conftest.py"
      if "$1" -C "$2" test tests > "$3/failure" 2>&1; then exit 1; fi
      jq -e ".summary.failed == 1" "$2/.struo/out/tests/test/test_results.json"
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The stdout should include 'true'
  End

  It 'reruns an observed failure by id without accepting it after a source edit'
    create_pytest_workspace
    printf 'def test_pass(): pass\ndef test_fail(): assert False\n' > "$WORKSPACE/tests/test_math.py"
    rerun_failure() {
      struo --format json test tests > "$SPEC_ROOT/full" 2>&1 && return 1
      unit=$(struo --format json query test-manifest tests | jq -er '.units[] | select(.name == "test_fail") | .id') || return
      struo --format json test tests --test-unit "$unit" > "$SPEC_ROOT/rerun" 2>&1 && return 1
      jq -e '.summary.total == 1 and .summary.failed == 1 and .cases[0].name == "test_fail"' "$WORKSPACE/.struo/out/tests/test/test_results.json" || return
      echo '# changed' >> "$WORKSPACE/tests/test_math.py"
      struo --format json test tests --test-unit "$unit" > "$SPEC_ROOT/stale" 2>&1 && return 1
      grep -q 'manifest for .* is stale' "$SPEC_ROOT/stale"
    }
    When call rerun_failure
    The status should be success
    The stdout should equal 'true'
  End

  It 'reports only the actual pytest failure when maxfail stops the run'
    create_pytest_workspace
    printf 'pytest_test(name = "tests", srcs = ["tests/test_math.py"], args = ["--maxfail=1"])\n' > "$WORKSPACE/struo.star"
    printf 'def test_first(): assert False\ndef test_second(): pass\n' > "$WORKSPACE/tests/test_math.py"
    When call bash -ec '
      if "$1" -C "$2" test tests > "$3/failure" 2>&1; then exit 1; fi
      jq -e ".summary.failed == 1 and .summary.skipped == 1 and any(.cases[]; .name == \"test_second\" and .status == \"skipped\")" "$2/.struo/out/tests/test/test_results.json"
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The stdout should equal 'true'
  End

  It 'restores pytest runner inputs when an edited suite must execute again'
    create_pytest_workspace
    struo --format json test tests > "$WORKSPACE/seed.json"
    rm -rf "$WORKSPACE/.struo/out/tests/test"
    printf '\ndef test_added_after_restore(): pass\n' >> "$WORKSPACE/tests/test_math.py"

    When call struo --format json test tests
    The status should be success
    The stdout should include '"cache":"miss"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'test_added_after_restore'
  End

  It 'keeps a portable pytest inventory on a 512 MiB cache hit'
    create_pytest_workspace
    manifest="$WORKSPACE/.struo/test-manifests/tests/manifest.json"
    struo --memory-limit 512MiB --format json test tests > "$SPEC_ROOT/seed.json"
    cp "$manifest" "$SPEC_ROOT/seed-manifest.json"
    rm "$manifest" "$WORKSPACE/.struo/out/tests/test/test_results.json"

    When call bash -ec '
      "$1" -C "$2" --memory-limit 512MiB --format json test tests > "$3/hit.json"
      jq -e ".cache == \"hit\"" "$3/hit.json" >/dev/null
      jq -e --slurpfile seed "$3/seed-manifest.json" '\''
        (.discovery_fingerprint | type == "string" and length > 0) and
        .discovery_fingerprint == $seed[0].discovery_fingerprint and
        .runner == "pytest" and .listing_supported and
        .case_filtering == "runner_args" and
        .sharding == {supported: true, granularity: "file"} and
        (.units | length == 3) and .units == $seed[0].units
      '\'' "$4"
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT" "$manifest"
    The status should be success
    The output should equal 'true'
  End

  It 'withholds the portable pytest inventory when the host import changes during execution'
    create_pytest_workspace
    mkdir "$SPEC_ROOT/host"
    manifest="$WORKSPACE/.struo/test-manifests/tests/manifest.json"
    cat >> "$WORKSPACE/tests/test_math.py" <<PYTHON

def test_change_host_pytest():
    from pathlib import Path
    root = Path("$SPEC_ROOT/host")
    if (root / "next.txt").exists():
        (root / "pytest.py").write_text((root / "next.txt").read_text())
PYTHON

    When call bash -ec '
      export PYTHONPATH="$3/host"
      "$1" -C "$2" --memory-limit 512MiB --format json test tests > "$3/unchanged.json"
      jq -e '\''(.discovery_fingerprint | type == "string") and (.units | length == 4)'\'' "$4" >/dev/null
      for state in changed broken; do
        rm -f "$PYTHONPATH/pytest.py"
        rm -rf "$PYTHONPATH/__pycache__"
        rm -f "$PYTHONPATH/probe"
        printf '\''%s\n'\'' '\''from pathlib import Path'\'' \
          '\''with Path(__file__).with_name("probe").open("a") as marker:'\'' \
          '\''    marker.write("imported\n")'\'' > "$PYTHONPATH/next.txt"
        case "$state" in
          changed) echo '\''__version__ = "99.1.0"'\'' >> "$PYTHONPATH/next.txt" ;;
          broken) echo '\''raise ImportError("broken probe")'\'' >> "$PYTHONPATH/next.txt" ;;
        esac
        printf "\n# %s\n" "$state" >> "$2/tests/test_math.py"
        "$1" -C "$2" --memory-limit 512MiB --format json test tests > "$3/$state.json"
        jq -e ".cache == \"miss\"" "$3/$state.json" >/dev/null
        cmp "$PYTHONPATH/next.txt" "$PYTHONPATH/pytest.py"
        test "$(grep -c "^imported$" "$PYTHONPATH/probe")" -ge 2
        jq -e --arg state "$state" '\''
          (.discovery_fingerprint == null) and (.units | length == 4) and
          (if $state == "changed" then .runner == "pytest" else .runner == null end)
        '\'' "$4"
      done
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT" "$manifest"
    The status should be success
    The line 1 of output should equal 'true'
    The line 2 of output should equal 'true'
  End

  It 'reports product coverage from deferred pytest observations'
    create_pytest_workspace
    add_arguments tests "coverage_per_test = True, coverage_sources = [\"product.py\"], env = {\"PYTHONPATH\": \"$WORKSPACE\"}"
    printf 'def value():\n    return 41\n' > "$WORKSPACE/product.py"
    printf '\ndef test_calls_product():\n    import product\n    assert product.value() == 41\n' >> "$WORKSPACE/tests/test_math.py"

    When call struo --format json test tests
    The status should be success
    The stdout should include '"cache":"bypass"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"paths":["product.py"]'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"partial":false'
  End

  # Coverage selection hands its workers units it just discovered, in a
  # checkout that may never have run the whole target.
  It 'runs freshly discovered units without a stored manifest'
    create_pytest_workspace
    printf '{"overrides":[],"execution":null,"path_suffix":""}' > "$SPEC_ROOT/listed.json"
    printf '{"overrides":[],"execution":null,"path_suffix":"","units_discovered":true}' > "$SPEC_ROOT/discovered.json"

    When call /bin/sh -c '
      run() {
        "$1" -C "$2" --format json test tests --batch-test-unit "tests::tests/test_string.py::test_uppercase" \
          --test-batch-id "$(printf "%064d" 1)" --internal-test-configuration "$3"
      }
      test ! -e "$2/.struo/test-manifests"
      ! run "$1" "$2" "$3/listed.json" 2> "$3/listed.err" >/dev/null
      grep -c "run the whole target to refresh discovery" "$3/listed.err"
      run "$1" "$2" "$3/discovered.json" | jq -r .status
    ' sh "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The output should include 'completed'
  End

  It 'replays one file batch without losing its fixture scope or complete manifest'
    create_pytest_workspace
    struo --format json test --jobs 2 tests > "$WORKSPACE/discovery.json"
    batch_id="$(jq -r '.next_plan.batches | max_by(.test_filters | length) | .id' "$WORKSPACE/discovery.json")"

    When call /bin/sh -c '
      "$1" -C "$2" --format json test tests --test-batch "$3" > "$2/replay-run.json" &&
      jq -e --arg id "$3" ".plan.batches | length == 1" "$2/replay-run.json" &&
      jq -e ".plan.batches[0].test_filters | length == 2" "$2/replay-run.json" &&
      "$1" -C "$2" --format json query test-manifest tests | jq -e ".units | length == 3"
    ' sh "$STRUO_BIN" "$WORKSPACE" "$batch_id"
    The status should be success
    The stdout should include 'true'
    The contents of file "$WORKSPACE/replay-run.json" should include 'requested_test_batch'
    The contents of file "$WORKSPACE/replay-run.json" should include "$batch_id"
    The contents of file "$WORKSPACE/replay-run.json" should not include 'tests/test_string.py'
  End

  It 'rejects an obsolete batch rather than executing a stale inventory'
    create_pytest_workspace
    struo --format json test --jobs 2 tests > "$WORKSPACE/discovery.json"
    batch_id="$(jq -r '.next_plan.batches[0].id' "$WORKSPACE/discovery.json")"
    printf '\ndef test_new_case():\n    assert True\n' >> "$WORKSPACE/tests/test_math.py"

    When call struo --format json test tests --test-batch "$batch_id"
    The status should be failure
    The stderr should include 'not in the current plan'
    The stderr should include 'struo query test-plan --target tests'
    The stderr should include 'whole target'
  End

  It 'executes portable file batches on a fresh relocated worker without discovery state'
    create_pytest_workspace
    struo --format json test tests >/dev/null
    struo --format json query test-plan --target tests > "$SPEC_ROOT/plan.json"
    printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"struo_query_test_plan","arguments":{"target":"tests"}}}' |
      struo mcp > "$SPEC_ROOT/mcp-plan.json"
    worker="$SPEC_ROOT/worker"
    mkdir -p "$worker/tools"
    cp -R "$WORKSPACE/tests" "$worker/"
    cp "$WORKSPACE/.venv/bin/python" "$worker/tools/interpreter"
    sed 's/name = "tests"/name = "tests", python = "tools\/interpreter"/' "$WORKSPACE/struo.star" > "$worker/struo.star"

    When call /bin/sh -eu -c '
      jq -e --slurpfile plan "$3" ".result.structuredContent.result == \$plan[0]" "$5"
      test ! -e "$2/.struo"
      "$1" -C "$2" --format json --cpu-limit 2 test --plan "$3" --jobs 2 > "$4"
      jq -e ".schema == \"struo.portable_test_execution.v1\" and .complete and .success and (.execution.runs | length == 2) and (.execution.runs | map(.results.summary.total) | add == 3)" "$4"
      test ! -e "$2/.struo/test-manifests"
      id=$(jq -r ".plan.batches | max_by(.test_filters | length) | .id" "$3")
      "$1" -C "$2" --format json test --plan "$3" --batch "$id" --jobs 1 > "$4"
      jq -e --arg id "$id" ".complete and .success and .selected_batch_ids == [\$id] and (.execution.runs | length == 1) and .execution.runs[0].results.summary.total == 2" "$4"
    ' sh "$STRUO_BIN" "$worker" "$SPEC_ROOT/plan.json" "$SPEC_ROOT/execution.json" "$SPEC_ROOT/mcp-plan.json"
    The status should be success
    The stdout should include 'true'
    The contents of file "$SPEC_ROOT/execution.json" should include '/test/batches/'
  End

  It 'rejects stale portable inputs and unknown or duplicate batch assignments before execution'
    create_pytest_workspace
    add_arguments tests 'env_inherit = ["STRUO_PORTABLE_DISCOVERY_TEST"]'
    struo --format json test tests >/dev/null
    struo --format json query test-plan --target tests > "$SPEC_ROOT/plan.json"
    batch_id="$(jq -r '.plan.batches[0].id' "$SPEC_ROOT/plan.json")"

    When call /bin/sh -eu -c '
      if "$1" -C "$2" --format json test --plan "$3" --batch unknown > "$4" 2>&1; then exit 1; fi
      grep -q "unknown portable test batch" "$4"
      if "$1" -C "$2" --format json test --plan "$3" --batch "$5" --batch "$5" > "$4" 2>&1; then exit 1; fi
      grep -q "duplicate selected test batch" "$4"
      if STRUO_PORTABLE_DISCOVERY_TEST=changed "$1" -C "$2" --format json test --plan "$3" > "$4" 2>&1; then exit 1; fi
      grep -q "portable test plan is stale" "$4"
      printf "\ndef test_added_after_planning():\n    assert True\n" >> "$2/tests/test_math.py"
      if "$1" -C "$2" --format json test --plan "$3" > "$4" 2>&1; then exit 1; fi
      grep -q "portable test plan is stale" "$4"
      unit=$(jq -r ".bindings[0].manifest.units[0].id" "$3")
      if "$1" -C "$2" --format json test tests --test-unit "$unit" > "$4" 2>&1; then exit 1; fi
      grep -q "test manifest for .* is stale" "$4"
      "$1" -C "$2" --format json query test-plan --target tests > "$4"
      jq -e ".plan.batches | length == 1 and .[0].test_filters == []" "$4"
    ' sh "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT/plan.json" "$SPEC_ROOT/rejection.json" "$batch_id"
    The status should be success
    The stdout should include 'true'
  End

  It 'returns every selected portable batch result when tests fail'
    create_pytest_workspace
    cat >> "$WORKSPACE/tests/test_math.py" <<'PY'

def test_failure():
    import os
    assert "/batches/" not in os.environ["HOME"], "expected partition failure"
PY
    struo --format json test tests > "$SPEC_ROOT/discovery.json"
    struo --format json query test-plan --target tests > "$SPEC_ROOT/plan.json"

    When call /bin/sh -eu -c '
      if "$1" -C "$2" --format json test --plan "$3" --jobs 1 > "$4"; then exit 1; fi
      jq -e ".schema == \"struo.portable_test_execution.v1\" and .complete and (.success | not) and (.execution.runs | length == 2) and (.execution.runs | map(.results.summary.total) | add == 4) and (.execution.runs | map(.results.summary.failed) | add == 1)" "$4"
    ' sh "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT/plan.json" "$SPEC_ROOT/failed-execution.json"
    The status should be success
    The stdout should include 'true'
    The contents of file "$SPEC_ROOT/failed-execution.json" should include 'expected partition failure'
  End

  It 'keeps plan and batch identity independent of worker capacity'
    create_pytest_workspace
    struo --format json test tests >/dev/null

    When call /bin/sh -c '
      "$1" -C "$2" --format json test tests --jobs 1 > "$2/one.json" &&
      "$1" -C "$2" --format json test tests --jobs 4 > "$2/four.json" &&
      jq -e -s ".[0].plan == .[1].plan and .[0].schedule.workers == 1 and .[1].schedule.workers == 2" "$2/one.json" "$2/four.json"
    ' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should equal 'true'
  End

  It 'fails a batch when runner collection adds unrequested cases'
    create_pytest_workspace
    cat > "$WORKSPACE/tests/conftest.py" <<'PY'
import os
import pytest


@pytest.hookimpl(trylast=True)
def pytest_collection_modifyitems(config, items):
    if items and "/batches/" in os.environ["HOME"]:
        items.append(pytest.Function.from_parent(
            items[0].parent,
            name="test_unrequested",
            callobj=lambda: None,
        ))
PY
    struo --format json test tests >/dev/null

    When call struo --format json test tests --jobs 2
    The status should be failure
    The stdout should include 'unrequested test unit'
    The stdout should include 'runner must honor exact filtering'
    The stdout should include '"success":false'
  End

  It 'requires an explicit target for batch selection'
    When call struo --format json test --test-batch invalid
    The status should be failure
    The stderr should include 'TARGET'
  End

  It 'discovers and schedules RSpec files as parallel batches'
    create_rspec_workspace
    struo --format json test tests >/dev/null

    When call struo --format json test --jobs 2 tests
    The status should be success
    The stdout should include '"workers":2'
    The stdout should include 'tests::./spec/math_spec.rb'
    The stdout should include 'tests::./spec/string_spec.rb'
    The stdout should include '/test/batches/'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"total":2'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'spec/math_spec.rb'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'spec/string_spec.rb'
  End

  It 'withholds RSpec discovery when a version probe changes a sibling input after reporting'
    create_rspec_workspace
    rspec_bin="$(command -v rspec)"
    manifest="$WORKSPACE/.struo/test-manifests/tests/manifest.json"
    add_arguments tests 'runner = "./rspec-probe", batching = "case", config = [".rspec", "rspec-probe"]'
    cat > "$WORKSPACE/.rspec" <<'RSPEC'
<% puts "marker: #{File.read('probe-marker').strip}" if ARGV.include?('--version') %>
RSPEC
    printf '%s\n' original > "$WORKSPACE/probe-marker"
    cat > "$WORKSPACE/rspec-probe" <<SH
#!/bin/sh
if [ "\$1" = --version ]; then
  cd "$WORKSPACE" || exit 1
  echo probe >> "$SPEC_ROOT/probes"
  if [ -e "$SPEC_ROOT/change" ] && [ "\$(wc -l < "$SPEC_ROOT/probes")" -eq 3 ]; then
    "$rspec_bin" "\$@" || exit \$?
    printf '%s\n' changed > "$WORKSPACE/probe-marker"
    exit 0
  fi
fi
exec "$rspec_bin" "\$@"
SH
    chmod +x "$WORKSPACE/rspec-probe"
    struo --format json test tests > "$SPEC_ROOT/seed.json"
    cp "$manifest" "$SPEC_ROOT/seed-manifest.json"

    When call bash -ec '
      jq -e ".cache == \"miss\"" "$3/seed.json" >/dev/null
      for state in stable change; do
        : > "$3/probes"
        if [ "$state" = change ]; then touch "$3/change"; fi
        "$1" -C "$2" --format json test tests > "$3/$state.json"
        jq -e ".cache == \"hit\"" "$3/$state.json" >/dev/null
        jq -e --arg state "$state" --slurpfile seed "$3/seed-manifest.json" '\''
          .runner == "rspec" and .listing_supported and .case_filtering == "runner_args" and
          .sharding == {supported: true, granularity: "case"} and
          (.units | length == 2) and .units == $seed[0].units and
          ($seed[0].discovery_fingerprint | type == "string") and
          ($state != "stable" or .discovery_fingerprint == $seed[0].discovery_fingerprint)
        '\'' "$4" >/dev/null
        jq -r --arg state "$state" '\''"\($state): discovery bound = \(.discovery_fingerprint != null)"'\'' "$4"
      done
      cat "$2/probe-marker"
    ' bash "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT" "$manifest"
    The status should be success
    The line 1 of output should equal 'stable: discovery bound = true'
    The line 2 of output should equal 'change: discovery bound = false'
    The line 3 of output should equal 'changed'
  End

  It 'keeps the native workspace and discovery inputs for direct RSpec inventory'
    create_rspec_workspace
    rspec_bin="$(command -v rspec)"
    rm -f "$WORKSPACE/spec/math_spec.rb" "$WORKSPACE/spec/string_spec.rb"
    add_arguments tests 'direct_inventory = True, runner = "./rspec-record", batching = "case", config = [".rspec", ".spec-boot.rb", ".original-cwd", "rspec-record"], coverage_per_test = True, coverage_sources = ["product.rb"]'
    printf '%s\n' 'def sample; 42; end' > "$WORKSPACE/product.rb"
    cat > "$WORKSPACE/rspec-record" <<SH
#!/bin/sh
case " \$* " in
  *' --dry-run '*)
    prev=
    for arg do
      if [ "\$prev" = --out ]; then
        printf '%s\n%s\n' "\$(pwd -P)" "\$arg" > .direct-report-path
        if [ -f .bad-inventory ]; then
          printf '%s' '{"schema":"struo.test_inventory.v1","target":"tests","units":["tests::./spec/cwd_spec.rb[1:1]","tests::./spec/cwd_spec.rb[1:1]"]}' > "\$arg"
          chmod 600 "\$arg"
          exit 0
        fi
        if [ -f .nested-inventory ]; then
          awk 'BEGIN { printf "{\"schema\":\"struo.test_inventory.v1\",\"target\":\"tests\",\"units\":["; for (i=0;i<100000;i++) printf "%s{\"a\":0}", i ? "," : ""; printf "]}" }' > "\$arg"
          chmod 600 "\$arg"
          exit 0
        fi
        if [ -f .single-object-inventory ]; then
          printf '%s' '{"schema":"struo.test_inventory.v1","target":"tests","units":[{"a":0}]}' > "\$arg"
          chmod 600 "\$arg"
          exit 0
        fi
        if [ -f .failed-discovery ]; then
          printf '%s\n' '{"schema":"struo.test_inventory.v1","target":"tests","units":["tests::./spec/cwd_spec.rb[1:1]"]}' > "\$arg"
          chmod 600 "\$arg"
          exit 17
        fi
      fi
      prev="\$arg"
    done ;;
esac
exec "$rspec_bin" "\$@"
SH
    chmod +x "$WORKSPACE/rspec-record"
    printf '%s\n' '--require ./.spec-boot.rb' > "$WORKSPACE/.rspec"
    (cd "$WORKSPACE" && pwd -P) > "$WORKSPACE/.original-cwd"
    cat > "$WORKSPACE/.spec-boot.rb" <<'RUBY'
WORKSPACE_DISCOVERY = Dir.pwd == File.read('.original-cwd').strip
require_relative "product"
RUBY
    cat > "$WORKSPACE/spec/cwd_spec.rb" <<'RUBY'
RSpec.describe 'workspace-sensitive registration' do
  it('common') { expect(sample).to eq(42) }
  it('workspace only') { expect(sample).to eq(42) } if WORKSPACE_DISCOVERY
end
RUBY
    mkdir -p "$SPEC_ROOT/relocated/spec"
    cp "$WORKSPACE/".rspec "$WORKSPACE/".spec-boot.rb "$WORKSPACE/".original-cwd "$SPEC_ROOT/relocated/"
    cp "$WORKSPACE/product.rb" "$WORKSPACE/rspec-record" "$SPEC_ROOT/relocated/"
    cp "$WORKSPACE/spec/cwd_spec.rb" "$SPEC_ROOT/relocated/spec/"

    When call bash -exc '
      umask 0002
      (cd "$2" && ./rspec-record --dry-run --format json spec/cwd_spec.rb) > "$3/native.json"
      (cd "$3/relocated" && ./rspec-record --dry-run --format json spec/cwd_spec.rb) > "$3/relocated.json"
      jq -e ".examples | length == 2" "$3/native.json" >/dev/null
      jq -e ".examples | length == 1" "$3/relocated.json" >/dev/null
      "$1" -C "$2" --format json test tests > "$3/struo.json"
      recorded_cwd=$(sed -n 1p "$2/.direct-report-path")
      report_path=$(sed -n 2p "$2/.direct-report-path")
      test "$recorded_cwd" = "$(cd "$2" && pwd -P)"
      case "$report_path" in
        "$recorded_cwd"/*) exit 1 ;;
        /*/rspec-results.json) ;;
        *) exit 1 ;;
      esac
      jq -e --slurpfile native "$3/native.json" '\''
        .schema == "struo.test_inventory.v1" and
        .units == ([$native[0].examples[].id | "tests::" + .] | sort)
      '\'' "$2/.struo/out/tests/test/inventory.json" >/dev/null
      cmp "$2/.struo/out/tests/test/inventory.json" "$2/.struo/out/tests/test/rspec-results.json"
      jq -e '\''
        .summary.passed == 2 and .coverage_evidence.status == "collected" and
        .coverage_evidence.paths == ["product.rb"] and
        (.coverage_evidence.scopes | length == 2 and all(.files == [0]))
      '\'' "$2/.struo/out/tests/test/test_results.json" >/dev/null
      printf "%s\n" "WORKSPACE_DISCOVERY = false" "require_relative %q(product)" > "$2/.spec-boot.rb"
      "$1" -C "$2" --format json test tests > "$3/after-edit.json"
      jq -e '\''.units == ["tests::./spec/cwd_spec.rb[1:1]"]'\'' "$2/.struo/out/tests/test/inventory.json" >/dev/null
      touch "$2/.failed-discovery"
      if "$1" -C "$2" test tests > "$3/failed.log" 2>&1; then exit 1; fi
      grep -q "17" "$3/failed.log"
      test ! -e "$2/.struo/out/tests/test/inventory.json"
      rm "$2/.failed-discovery"
      touch "$2/.bad-inventory"
      if "$1" -C "$2" test tests > "$3/bad.log" 2>&1; then exit 1; fi
      grep -q "invalid RSpec inventory formatter output" "$3/bad.log"
      test ! -e "$2/.struo/out/tests/test/inventory.json"
      rm "$2/.bad-inventory"
      touch "$2/.nested-inventory"
      if "$1" -C "$2" test tests > "$3/nested.log" 2>&1; then exit 1; fi
      grep -q "invalid RSpec inventory formatter output" "$3/nested.log"
      test ! -e "$2/.struo/out/tests/test/inventory.json"
      rm "$2/.nested-inventory"
      touch "$2/.single-object-inventory"
      if "$1" -C "$2" test tests > "$3/one-object.log" 2>&1; then exit 1; fi
      grep -q "invalid RSpec inventory formatter output: expected compact JSON framing" "$3/one-object.log"
      test ! -e "$2/.struo/out/tests/test/inventory.json"
      rm "$2/.single-object-inventory"
      escaped_name=$(printf "spec/quote\134\042_spec.rb")
      mv "$2/spec/cwd_spec.rb" "$2/$escaped_name"
      (cd "$2" && ./rspec-record --dry-run --format json "$escaped_name") > "$3/native-escaped.json"
      "$1" -C "$2" --format json test tests > "$3/escaped.json"
      jq -e --arg path "$escaped_name" --slurpfile native "$3/native-escaped.json" '\''
        [$native[0].examples[].id] == ["./" + $path + "[1:1]"] and
        .units == ["tests::./" + $path + "[1:1]"]
      '\'' "$2/.struo/out/tests/test/inventory.json" >/dev/null
      printf "%s\n" "module LongExampleID; def id; %q(a) * (1024 * 1024 - 16) + %q([1:1]); end; end" "RSpec::Core::Example.prepend(LongExampleID)" >> "$2/.spec-boot.rb"
      if "$1" -C "$2" test tests > "$3/oversize.log" 2>&1; then exit 1; fi
      grep -q "RSpec inventory exceeds 1 MiB" "$2/.struo/out/tests/test/rspec.log"
      test ! -e "$2/.struo/out/tests/test/inventory.json"
    ' -- "$STRUO_BIN" "$WORKSPACE" "$SPEC_ROOT"
    The status should be success
    The stderr should include 'umask 0002'
  End

  It 'selects literal Node test files as independent targets'
    mkdir -p "$WORKSPACE/pkg/cases[1]" "$WORKSPACE/pkg/cases1"
    printf '' > "$WORKSPACE/struo.star"
    cat >> "$WORKSPACE/struo.star" <<'STAR'

def pkg():
    node_test(
        name = "literal",
        entry = "cases[1]/entry.test.mjs",
        data = ["../shared/removed.json"],
    )

    node_test(name = "decoy", entry = "cases1/entry.test.mjs")

directory("pkg", pkg)
STAR
    printf '%s\n' '{"name":"literal"}' > "$WORKSPACE/pkg/cases[1]/package.json"
    cat > "$WORKSPACE/pkg/cases[1]/entry.test.mjs" <<'JS'
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { basename } from 'node:path';
test('same name', async t => {
  assert.equal(JSON.parse(readFileSync(new URL('package.json', import.meta.url))).name, 'literal');
  await t.test('literal child', () => assert.equal(basename(process.cwd()), 'pkg'));
});
JS
    printf '%s\n' 'throw new Error("decoy startup failed")' > "$WORKSPACE/pkg/cases1/entry.test.mjs"

    When call bash -ec '
      bin=$1 workspace=$2
      run() { "$bin" -C "$workspace" --format json "$@"; }
      run test pkg/literal > "$workspace/selected.json"
      reports="$workspace/.struo/out/pkg"
      jq -e '\'' .status == "passed" and .selection_supported == false and .summary.passed == 2 and .cases == [] '\'' "$reports/literal/test/test_results.json" >/dev/null
      grep -q "literal child" "$reports/literal/test/node.tap"
      test ! -e "$reports/decoy/test/node.tap"
      run query test-manifest pkg/literal | jq -e '\'' .listing_supported == false and .case_filtering == "unsupported" '\'' >/dev/null
      run query affected-tests --changed-path shared/removed.json | jq -e '\'' any(.[]; .id == "pkg/literal" and any(.reasons[]; contains("changed test input"))) '\'' >/dev/null
      if "$bin" -C "$workspace" test pkg/decoy --sandbox copied-inputs > "$workspace/decoy.txt" 2> "$workspace/decoy.err"; then exit 1; fi
      grep -q "exit=1" "$workspace/decoy.txt"
      grep -q "decoy startup failed" "$reports/decoy/test/node.tap"
      rm "$reports/decoy/test/node.tap"
      if run test --all --jobs 2 --sandbox copied-inputs > "$workspace/both.json" 2> "$workspace/both.err"; then exit 1; fi
      jq -e '\'' [.runs[] | {target, success, status: .record.status}] | sort_by(.target) == [
        {target: "pkg/decoy", success: false, status: "failed"},
        {target: "pkg/literal", success: true, status: "completed"}
      ] '\'' "$workspace/both.json" >/dev/null
      grep -q "decoy startup failed" "$reports/decoy/test/node.tap"
      jq -e '\'' .status == "failed" and .summary.failed == 1 and .cases == [] '\'' "$reports/decoy/test/test_results.json" >/dev/null
    ' -- "$STRUO_BIN" "$WORKSPACE"
    The status should be success
  End

  It 'discovers and schedules Vitest files as parallel batches'
    create_vitest_workspace
    struo --format json test tests >/dev/null
    struo --format json query test-manifest tests > "$SPEC_ROOT/manifest.json"
    struo --format json test --jobs 2 tests > "$SPEC_ROOT/first.json"
    rm -rf "$WORKSPACE/.struo/out/tests/test/batches"

    check_vitest_batches() {
      struo --format json test --jobs 2 tests > "$SPEC_ROOT/replay.json" || return
      jq -e '[.units[].id] | sort == [
        "tests::%5B%22tests%2Fmath.test.js%22%2C%22adds%20values%22%5D",
        "tests::%5B%22tests%2Fstring.test.js%22%2C%22converts%20text%20to%20uppercase%22%5D"
      ]' "$SPEC_ROOT/manifest.json" >/dev/null || return
      jq -es '.[0] as $first | .[1] as $replay |
        ($replay.schedule.workers == 2) and
        all($first.runs[]; .success and .record.cache == "miss") and
        all($replay.runs[]; .success and .record.cache == "hit" and (.results.cases | length) == 1) and
        ([$first.runs[] | [.batch_id, .record.action_digest]] | sort) ==
        ([$replay.runs[] | [.batch_id, .record.action_digest]] | sort) and
        ([$replay.runs[].results.cases[].id] | sort) == (.[2].units | map(.id) | sort)
      ' "$SPEC_ROOT/first.json" "$SPEC_ROOT/replay.json" "$SPEC_ROOT/manifest.json" >/dev/null || return
      jq -r '.runs[] | [.record.test_results, .results.artifacts.native_results[0], .results.cases[0].id, .results.cases[0].name] | @tsv' "$SPEC_ROOT/replay.json" |
        while IFS="$(printf '\t')" read -r result native id name; do
          jq -e --arg id "$id" '[.cases[] | [.id, .status]] == [[$id, "passed"]]' "$WORKSPACE/$result" >/dev/null || return
          jq -e --arg name "$name" '.success and .numPassedTests == 1 and .numTotalTests == 1 and
            [.testResults[].assertionResults[] | [.fullName, .status]] == [[$name, "passed"]]' "$WORKSPACE/$native" >/dev/null || return
        done
    }

    When call check_vitest_batches
    The status should be success
  End

  It 'discovers and schedules Jest files as parallel batches'
    create_jest_workspace
    struo --format json test tests >/dev/null
    struo --format json test --jobs 2 tests >/dev/null

    When call struo --format json test --jobs 2 tests
    The status should be success
    The stdout should include '"workers":2'
    The stdout should include '"cache":"hit"'
    The stdout should include 'tests%2Fmath.test.js'
    The stdout should include 'tests%2Fstring.test.js'
    The stdout should include '/test/batches/'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"total":2'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'tests/math.test.js'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'tests/string.test.js'
  End

  Describe 'JavaScript duplicate test names'
    Parameters
      vitest
      jest
    End

    It "keeps $1 as a cacheable whole target without exact selection"
      "create_$1_workspace"
      cat >> "$WORKSPACE/tests/math.test.js" <<'JS'
test("duplicate", () => expect(1).toBe(1));
test("duplicate", () => expect(2).toBe(2));
JS
      struo --format json test tests >/dev/null
      struo --format json query test-manifest tests > "$WORKSPACE/first-manifest.json"
      struo --format json test --jobs 2 tests > "$WORKSPACE/cached.json"
      struo --format json query test-manifest tests > "$WORKSPACE/manifest.json"

      When call /bin/sh -ec '
        cmp "$1/first-manifest.json" "$1/manifest.json"
        jq -e '\''.listing_supported == false and .case_filtering == "unsupported" and .sharding == {supported:false,granularity:"target"} and [.units[].id] == ["tests::suite"]'\'' "$1/manifest.json"
        jq -e '\''(.plan.batches | length == 1) and (.runs | length == 1) and all(.runs[]; .success and .record.cache == "hit")'\'' "$1/cached.json"
      ' sh "$WORKSPACE"
      The status should be success
      The stdout should include 'true'
      The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"selection_supported":false'
      The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include 'duplicate full test names cannot be filtered exactly'
      The contents of file "$WORKSPACE/.struo/out/tests/test/$1-results.json" should include '"numPassedTests":4'
    End
  End

  It 'discovers and runs one stable Rust test unit'
    create_multi_rust_test_workspace
    struo --format json test hello_tests >/dev/null

    When call /bin/sh -c '
      "$1" -C "$2" --format json query test-manifest hello_tests > "$2/manifest.json" &&
      "$1" -C "$2" --format json test hello_tests --test-unit "hello_tests::returns_greeting" &&
      "$1" -C "$2" --format json query test-manifest hello_tests > "$2/complete-manifest.json"
    ' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'struo.test_schedule.v1'
    The contents of file "$WORKSPACE/manifest.json" should include 'struo.test_manifest.v1'
    The contents of file "$WORKSPACE/manifest.json" should include '"case_filtering":"runner_args"'
    The contents of file "$WORKSPACE/manifest.json" should include 'hello_tests::returns_greeting'
    The contents of file "$WORKSPACE/manifest.json" should include 'hello_tests::other_greeting'
    The stdout should include '/test/batches/'
    The contents of file "$WORKSPACE/.struo/out/hello_tests/test/batches/"*/test_results.json should include '"total":1'
    The contents of file "$WORKSPACE/.struo/out/hello_tests/test/batches/"*/test_results.json should include 'hello_tests::returns_greeting'
    The contents of file "$WORKSPACE/.struo/out/hello_tests/test/batches/"*/test_results.json should not include 'hello_tests::other_greeting'
    The contents of file "$WORKSPACE/complete-manifest.json" should include 'hello_tests::returns_greeting'
    The contents of file "$WORKSPACE/complete-manifest.json" should include 'hello_tests::other_greeting'
  End

  It 'rejects an unknown Rust test unit before execution'
    create_multi_rust_test_workspace
    struo --format json test hello_tests >/dev/null

    When call struo --format json test hello_tests --test-unit 'hello_tests::missing'
    The status should be failure
    The stderr should include '"schema":"struo.error.v1"'
    The stderr should include 'is not present in the current manifest'
    The stderr should include 'run the whole target to refresh discovery'
  End

  It 'rejects a build-only target while planning tests'
    create_rust_test_workspace

    When call struo --format json query test-plan --target hello
    The status should be failure
    The stderr should include 'target `hello` does not expose the test verb'
  End

  It 'rejects unsupported test-unit filtering before execution'
    create_shellspec_test_workspace
    struo --format json test cli_e2e >/dev/null

    When call struo --format json test cli_e2e --test-unit 'spec/cli_surface_spec.sh:8'
    The status should be failure
    The stderr should include '"schema":"struo.error.v1"'
    The stderr should include 'does not support explicit test-unit filtering'
  End

  It 'runs Kotlin local test targets end to end'
    Skip if 'Java toolchain unavailable on this host' java_toolchain_unavailable
    create_android_local_test_workspace

    When call struo --format json test libs/greeting/GreetingTests
    The status should be success
    The stdout should include '"target":"libs/greeting/GreetingTests"'
    The stdout should include '"verb":"test"'
    The path "$WORKSPACE/.struo/out/libs/greeting/GreetingTests/test/test_results.json" should be file
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingTests/test/test_results.json" should include '"runner":{"type":"android_local"'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingTests/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingTests/test/test_results.json" should include 'GreetingTest.testMessage'
  End

  It 'discovers and runs one stable Kotlin local test unit'
    Skip if 'Java toolchain unavailable on this host' java_toolchain_unavailable
    create_android_local_test_workspace
    struo --format json test libs/greeting/GreetingTests >/dev/null

    When call /bin/sh -c '
      unit="libs/greeting/GreetingTests::dev.struo.greeting.GreetingTest.testMessage"
      "$1" -C "$2" --format json query test-manifest libs/greeting/GreetingTests > "$2/manifest.json" &&
      "$1" -C "$2" --format json test libs/greeting/GreetingTests --test-unit "$unit"
    ' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The contents of file "$WORKSPACE/manifest.json" should include 'struo.test_manifest.v1'
    The contents of file "$WORKSPACE/manifest.json" should include '"case_filtering":"runner_args"'
    The stdout should include 'struo.test_schedule.v1'
    The stdout should include '/test/batches/'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingTests/test/batches/"*/test_results.json should include 'GreetingTest.testMessage'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingTests/test/batches/"*/test_results.json should include '"total":1'
  End

  It 'runs Android instrumentation test targets end to end'
    Skip if 'Java toolchain unavailable on this host' java_toolchain_unavailable
    create_android_instrumentation_test_workspace

    When call struo --format json test libs/greeting/GreetingDeviceTests
    The status should be success
    The stdout should include '"target":"libs/greeting/GreetingDeviceTests"'
    The stdout should include '"verb":"test"'
    The path "$WORKSPACE/.struo/out/libs/greeting/GreetingDeviceTests/test/test_results.json" should be file
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingDeviceTests/test/test_results.json" should include '"runner":{"type":"android_instrumentation"'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingDeviceTests/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingDeviceTests/test/test_results.json" should include 'GreetingInstrumentedTest.useAppContext'
  End

  It 'runs one stable Android instrumentation test unit'
    Skip if 'Java toolchain unavailable on this host' java_toolchain_unavailable
    create_android_instrumentation_test_workspace
    struo --format json test libs/greeting/GreetingDeviceTests >/dev/null

    When call /bin/sh -c '
      unit="libs/greeting/GreetingDeviceTests::dev.struo.greeting.GreetingInstrumentedTest.useAppContext"
      "$1" -C "$2" --format json test libs/greeting/GreetingDeviceTests --test-unit "$unit"
    ' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'struo.test_schedule.v1'
    The stdout should include '/test/batches/'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingDeviceTests/test/batches/"*/native_results.txt should include '-e class dev.struo.greeting.GreetingInstrumentedTest#useAppContext'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingDeviceTests/test/batches/"*/test_results.json should include '"total":1'
  End

  It 'fails Android instrumentation when the device-side process crashes'
    Skip if 'Java toolchain unavailable on this host' java_toolchain_unavailable
    create_android_instrumentation_test_workspace

    When call /bin/sh -c 'STRUO_ANDROID_INSTRUMENTATION_CRASH=1 "$1" -C "$2" --format json test libs/greeting/GreetingDeviceTests' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be failure
    The stderr should include '"schema":"struo.error.v1"'
    The stderr should include 'android_instrumentation_test'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingDeviceTests/test/test_results.json" should include '"status":"failed"'
    The contents of file "$WORKSPACE/.struo/out/libs/greeting/GreetingDeviceTests/test/android-instrumentation-test.log" should include 'Process crashed'
  End

  It 'queries normalized shellspec test results'
    create_shellspec_test_workspace
    struo --format json test cli_e2e >/dev/null

    When call struo --format json query test-results cli_e2e
    The status should be success
    The stdout should include '"schema":"struo.test_results.v1"'
    The stdout should include '"target":"cli_e2e"'
    The stdout should include '"status":"passed"'
    The stdout should include '"id":"spec/cli_surface_spec.sh:8"'
    The stdout should include '"name":"lists commands"'
    The stdout should include '"id":"spec/graph_query_spec.sh:8"'
    The stdout should include '"name":"lists declared targets"'
  End

  It 'queries summarized shellspec test results without case records'
    create_shellspec_test_workspace
    struo --format json test cli_e2e >/dev/null

    When call struo --format json query test-results cli_e2e --summary-only
    The status should be success
    The stdout should include '"schema":"struo.test_results_summary.v1"'
    The stdout should include '"source_schema":"struo.test_results.v1"'
    The stdout should include '"target":"cli_e2e"'
    The stdout should include '"status":"passed"'
    The stdout should not include 'spec/cli_surface_spec.sh:8'
  End
End
