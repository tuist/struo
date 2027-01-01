#shellcheck shell=bash

Describe 'Kotlin JVM tests'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'appends CLI arguments after declared Kotlin arguments'
    cat > "$WORKSPACE/struo.star" <<'EOF'
kotlin_jvm_binary(name = "App", srcs = ["Main.kt"], main_class = "MainKt", args = ["declared"])
EOF
    cat > "$WORKSPACE/Main.kt" <<'EOF'
fun main(args: Array<String>) = println(args.joinToString("|"))
EOF

    When call struo --format json run App -- --flag 'two words'
    The status should be success
    The stdout should be present
    The contents of file "$WORKSPACE/.struo/out/App/run/stdout.log" should equal 'declared|--flag|two words'
  End

  java_test_result() {
    struo --quiet test Tests >/dev/null || return
    jq -r '[.summary.total, .summary.passed, .cases[0].id] | @tsv' \
      "$WORKSPACE/.struo/out/Tests/test/test_results.json" || return
    struo --quiet --format json test Tests | jq -er 'select(.target == "Tests") | .cache'
  }

  It 'runs a Java-only test source set against a Kotlin library'
    cat > "$WORKSPACE/struo.star" <<'EOF'
kotlin_jvm_library(name = "Library", srcs = ["src/main/java/**/*.kt"])

kotlin_jvm_test(
    name = "Tests",
    srcs = ["src/test/java/**/*.java"],
    deps = ["./Library"],
)
EOF
    mkdir -p "$WORKSPACE/src/main/java/example" "$WORKSPACE/src/test/java/example"
    cat > "$WORKSPACE/src/main/java/example/Adapter.kt" <<'EOF'
package example

class Adapter {
    fun encode(value: Int) = "number:$value"
}
EOF
    cat > "$WORKSPACE/src/test/java/example/AdapterTest.java" <<'EOF'
package example;

public class AdapterTest {
  public void testEncodesNumber() {
    if (!new Adapter().encode(42).equals("number:42")) {
      throw new AssertionError("wrong encoding");
    }
  }
}
EOF

    When call java_test_result
    The status should be success
    The stdout should equal "$(printf '1\t1\tTests::example.AdapterTest.testEncodesNumber\nhit')"
  End

  invalid_module_provider() {
    mkdir -p "$WORKSPACE/java9"
    cat > "$WORKSPACE/struo.star" <<'EOF'
load("provider.star", "untracked_jars")

modules(paths = ["provider.star"])

untracked_jars(name = "Untracked")

kotlin_jvm_library(
    name = "Library",
    srcs = ["Library.java"],
    dependencies = {"java_module_deps": ["./Untracked"]},
    jvm_target = "1.8",
    java_module_name = "example.lib",
    versioned_java_sources = {"9": ["java9/module-info.java"]},
)
EOF
    cat > "$WORKSPACE/provider.star" <<'EOF'
def _impl(ctx):
    return {"label_id": ctx["label"]["id"], "jars": ["untracked.jar"]}

untracked_jars = target_kind(providers = ["java_library"], verbs = [verb("build", [])], impl = _impl)
EOF
    printf '%s\n' 'package example.lib; public class Library {}' > "$WORKSPACE/Library.java"
    printf '%s\n' 'module example.lib { exports example.lib; }' > "$WORKSPACE/java9/module-info.java"
    if [ "${1:-}" = ambiguous ]; then
      cat > "$WORKSPACE/provider.star" <<'EOF'
def _ambiguous(ctx):
    jars = ["empty:named.jar"]
    return {"jars": jars, "transitive_compile_jars": jars}

untracked_jars = target_kind(providers = ["java_library"], verbs = [verb("build", [])], impl = _ambiguous)
EOF
      touch "$WORKSPACE/empty:named.jar"
    fi
    struo --quiet build Library >/dev/null
  }

  It 'rejects a Java module provider that omits its archive from its compile inputs'
    When call invalid_module_provider
    The status should be failure
    The stderr should include 'Java module dependency `Untracked` must publish its own tracked compile JARs'
  End

  It 'rejects archive names that javac would split into multiple paths'
    Skip if 'Windows uses a different path separator' test "${OS:-}" = Windows_NT
    When call invalid_module_provider ambiguous
    The status should be failure
    The stderr should include 'Java module compilation paths must not contain the platform path separator'
  End
End
