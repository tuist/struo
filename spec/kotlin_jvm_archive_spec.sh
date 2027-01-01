# shellcheck shell=bash

Describe 'Kotlin JVM targets'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'accepts resource directories on binaries that package them'
    echo 'kotlin_jvm_binary(name = "App", main_class = "App", resource_dirs = ["res"])' > "$WORKSPACE/struo.star"
    When call struo --format json query validate-workspace
    The status should be success
    The stdout should include '"valid":true'
  End

  java_only_test() {
    cat > "$WORKSPACE/struo.star" <<'EOF'
kotlin_jvm_library(name = "test-helpers", srcs = ["helpers/*.java"])

kotlin_jvm_test(
    name = "java-tests",
    srcs = ["tests/*.java"],
    deps = ["./test-helpers"],
)
EOF
    mkdir -p "$WORKSPACE/helpers" "$WORKSPACE/tests"
    cat > "$WORKSPACE/helpers/ExampleWithoutParameterNames.java" <<'EOF'
package helpers;

public interface ExampleWithoutParameterNames {
  String method(String firstParameter);
}
EOF
    cat > "$WORKSPACE/tests/MethodParameterReflectionTest.java" <<'EOF'
import helpers.ExampleWithoutParameterNames;

public class MethodParameterReflectionTest {
  public void testNoParameterNames() throws Exception {
    if (ExampleWithoutParameterNames.class.getMethod("method", String.class)
        .getParameters()[0].isNamePresent()) {
      throw new AssertionError("unexpected parameter name");
    }
  }
}
EOF
    struo test java-tests >/dev/null || return
    jq -c '[.cases[] | {id, status}]' "$WORKSPACE/.struo/out/java-tests/test/test_results.json"
  }

  It 'builds a Java-only library and runs a Java-only suite without Kotlin stubs'
    When call java_only_test
    The status should be success
    The stdout should equal '[{"id":"java-tests::MethodParameterReflectionTest.testNoParameterNames","status":"passed"}]'
    The stderr should include 'java-tests'
  End

  setup_multi_release() {
    mkdir -p "$WORKSPACE/src/main/java" "$WORKSPACE/src/main/java16" \
      "$WORKSPACE/src/main/resources/META-INF/proguard" "$WORKSPACE/src/test/java"
    cat > "$WORKSPACE/struo.star" <<'EOF'
kotlin_jvm_library(
    name = "Library",
    srcs = ["src/main/java/*.java"],
    jvm_target = "1.8",
    versioned_java_sources = {"16": ["src/main/java16/*.java"]},
    resource_dirs = ["src/main/resources"],
)

kotlin_jvm_test(
    name = "Tests",
    srcs = ["src/test/java/*.java"],
    deps = ["./Library"],
)
EOF
    printf '%s\n' 'package library; final class DefaultMethodSupport {' \
      '  static boolean available() { return false; }' '}' > "$WORKSPACE/src/main/java/DefaultMethodSupport.java"
    printf '%s\n' 'package library; public class Library {' \
      '  public static boolean available() { return DefaultMethodSupport.available(); }' '}' > "$WORKSPACE/src/main/java/Library.java"
    printf '%s\n' 'package library; final class DefaultMethodSupport {' \
      '  static boolean available() { return Runtime.version().feature() >= 16; }' '}' > "$WORKSPACE/src/main/java16/DefaultMethodSupport.java"
    printf '%s\n' '-keep class library.Library' > "$WORKSPACE/src/main/resources/META-INF/proguard/library.pro"
    cat > "$WORKSPACE/src/test/java/DefaultMethodsTest.java" <<'EOF'
public class DefaultMethodsTest {
  public void testRuntimeUsesVersionedClassAndFindsResource() {
    if (!library.Library.available()) throw new AssertionError("base class used at runtime");
    if (library.Library.class.getResource("/META-INF/proguard/library.pro") == null) {
      throw new AssertionError("missing packaged resource");
    }
  }
}
EOF
  }

  java_library_without_kotlinc() {
    setup_multi_release
    cp "$REPO_ROOT/crates/struo-frontend/prelude/examples/java-import-minimal/libs/quotes.jar" "$WORKSPACE/stdlib.jar"
    add_arguments Library "kotlinc = \"/missing/unused/kotlinc\", kotlin_stdlib = \"$WORKSPACE/stdlib.jar\""
    unset JAVACMD
    export STRUO_CHANGE_TRACKER=0 STRUO_RESOLUTION_CACHE=0
    mkdir -p "$SPEC_ROOT/jdk/bin"
    for tool in javac jar; do
      if [ -n "${JAVA_HOME:-}" ]; then
        tool_path="$JAVA_HOME/bin/$tool"
      else
        tool_path="$(command -v "$tool")" || return
        if [ -L "$tool_path" ] && [ "$(basename "$(readlink "$tool_path")")" = mise ]; then
          tool_path="$(HOME="$SPEC_ORIGINAL_HOME" mise which "$tool")" || return
        fi
      fi
      ln -s "$tool_path" "$SPEC_ROOT/jdk/bin/$tool" || return
    done
    printf '#!/bin/sh\nprintf "runtime build %%s\\n" "$(cat \"$JAVA_BUILD_FILE\")" >&2\n' > "$SPEC_ROOT/jdk/bin/java"
    chmod +x "$SPEC_ROOT/jdk/bin/java"
    export JAVA_HOME="$SPEC_ROOT/jdk" JAVA_BUILD_FILE="$SPEC_ROOT/java-build"
    printf 'one\n' > "$JAVA_BUILD_FILE"
    struo --quiet build Library >/dev/null || return
    struo --quiet build Library >/dev/null || return
    printf 'two\n' > "$JAVA_BUILD_FILE"
    struo --quiet build Library >/dev/null || return
    unzip -Z1 "$WORKSPACE/.struo/out/Library/Library.jar" | grep -Fx 'META-INF/versions/16/library/DefaultMethodSupport.class' || return
    struo --format json query evidence Library:build --limit 100 | jq -e '
      map(select(.kind == "action_result" and (.outputs | keys == [".struo/out/Library/classes"]))) |
      (map(.cache) | sort == ["hit", "miss", "miss"]) and (map(.action_digest) | unique | length == 2)'
  }

  It 'keys Java-only libraries on the Java runtime without probing kotlinc'
    When call java_library_without_kotlinc
    The status should be success
    The line 1 of stdout should equal 'META-INF/versions/16/library/DefaultMethodSupport.class'
    The line 2 of stdout should equal 'true'
  End

  multi_release_test() {
    setup_multi_release
    struo test Tests >/dev/null || return
    jq -c '{total: .summary.total, passed: .summary.passed}' \
      "$WORKSPACE/.struo/out/Tests/test/test_results.json" || return
    struo --format json query test-plan --target Tests > "$SPEC_ROOT/plan.json" || return
    printf '%s\n' '-keep class library.DefaultMethodSupport' > "$WORKSPACE/src/main/resources/META-INF/proguard/library.pro"
    if struo --format json test --plan "$SPEC_ROOT/plan.json" > "$SPEC_ROOT/replay.json" 2> "$SPEC_ROOT/replay.err"; then return 1; fi
    grep -q 'portable test plan is stale' "$SPEC_ROOT/replay.err"
  }

  It 'uses the JVM release-specific Java class and packages resources in the jar'
    When call multi_release_test
    The status should be success
    The stdout should equal '{"total":1,"passed":1}'
    The stderr should include 'Tests'
  End

  modular_multi_release_jar() {
    mkdir -p "$WORKSPACE/base/example/lib" "$WORKSPACE/java9" "$WORKSPACE/dependency/shared/pkg" \
      "$WORKSPACE/legacy/shared/pkg" "$WORKSPACE/META-INF/services"
    cat > "$WORKSPACE/struo.star" <<'EOF'
kotlin_jvm_library(
    name = "Dependency",
    srcs = ["dependency/**/*.java"],
    jvm_target = "1.8",
    manifest = "dependency/MANIFEST.MF",
)

kotlin_jvm_library(
    name = "Legacy",
    srcs = ["legacy/**/*.java"],
    jvm_target = "1.8",
)

kotlin_jvm_library(
    name = "Library",
    srcs = ["base/**/*.java"],
    deps = ["./Legacy"],
    dependencies = {"java_module_deps": ["./Dependency"]},
    jvm_target = "1.8",
    versioned_java_sources = {"9": ["java9/*.java"]},
    java_module_name = "example.lib",
)
EOF
    printf 'Manifest-Version: 1.0\r\nAutomatic-Module-Name: example.dep\r\n\r\n' > "$WORKSPACE/dependency/MANIFEST.MF"
    printf '%s\n' 'not.a.RealProcessor' > "$WORKSPACE/META-INF/services/javax.annotation.processing.Processor"
    printf '%s\n' 'package shared.pkg; public class Dependency {}' > "$WORKSPACE/dependency/shared/pkg/Dependency.java"
    printf '%s\n' 'package shared.pkg; public class Legacy {}' > "$WORKSPACE/legacy/shared/pkg/Legacy.java"
    printf '%s\n' 'package example.lib; public class Library extends shared.pkg.Dependency {}' > "$WORKSPACE/base/example/lib/Library.java"
    printf '%s\n' 'module example.lib { requires example.dep; exports example.lib; }' > "$WORKSPACE/java9/module-info.java"
    struo --quiet build Library >/dev/null || return
    jar --describe-module --file "$WORKSPACE/.struo/out/Library/Library.jar" --release 9 | \
      grep -E '^(exports example.lib|requires example.dep)$'
  }

  It 'packages a versioned module descriptor that exports base classes and requires a dependency'
    When call modular_multi_release_jar
    The status should be success
    The line 1 of stdout should equal 'exports example.lib'
    The line 2 of stdout should equal 'requires example.dep'
  End

  symlinked_resource() {
    setup_multi_release
    export STRUO_CHANGE_TRACKER=1 STRUO_RESOLUTION_CACHE=1
    struo --quiet build Library >/dev/null || return
    printf '%s\n' 'outside the declared resource tree' > "$WORKSPACE/data.pro"
    rm "$WORKSPACE/src/main/resources/META-INF/proguard/library.pro"
    ln -s ../../../../../data.pro "$WORKSPACE/src/main/resources/META-INF/proguard/library.pro"
    rm -rf "$WORKSPACE/.struo/build-receipts"
    struo --quiet build Library >/dev/null
  }

  It 'rejects a symlink whose resource bytes would escape the archive key'
    When call symlinked_resource
    The status should be failure
    The stderr should include 'resource_dirs does not support symlinks'
  End

  deleted_archive_input() {
    setup_multi_release
    mkdir -p "$WORKSPACE/assets[v1]"
    perl -pi -e 's|src/main/resources|assets[v1]|' "$WORKSPACE/struo.star"
    add_arguments Library 'jar = "/missing/selection-only/jar"'
    cat >> "$WORKSPACE/struo.star" <<'EOF'
kotlin_jvm_test(
    name = "Other",
    srcs = ["Other.java", "src/main/java16/*.java", "assets[[]v1]/*.txt"],
)
EOF
    printf '%s\n' 'public class Other { public void testOther() {} }' > "$WORKSPACE/Other.java"
    changed=src/main/java16/DefaultMethodSupport.java
    rm "$WORKSPACE/$changed"
    mkdir "$WORKSPACE/lib[v1]"
    mv "$WORKSPACE/src" "$WORKSPACE/Other.java" "$WORKSPACE/assets[v1]" "$WORKSPACE/lib[v1]/"
    declare_in 'lib[v1]'
    printf '%s\n' 'kotlin_jvm_test(name = "RootOwner", srcs = ["lib[[]v1]/src/main/java16/*.java", "lib[[]v1]/assets[[]v1]/*.txt"])' >> "$WORKSPACE/struo.star"
    struo --format json query affected-tests --changed-path "lib[v1]/$changed" | jq -c 'map(.id) | sort'
    struo --format json query affected-tests --changed-path 'lib[v1]/assets[v1]/deleted.txt' | jq -c 'map(.id) | sort'
  }

  It 'selects archive consumers without a configured jar after an input is deleted'
    When call deleted_archive_input
    The status should be success
    The line 1 of stdout should equal '["RootOwner","lib[v1]/Tests"]'
    The line 2 of stdout should equal '["RootOwner","lib[v1]/Tests"]'
  End

  coverage_with_multi_release() {
    setup_multi_release
    cp "$REPO_ROOT/crates/struo-frontend/prelude/examples/java-import-minimal/libs/quotes.jar" "$WORKSPACE/import.jar"
    perl -pi -e 's|deps = \["./Library"\]|deps = ["./Import"]|' "$WORKSPACE/struo.star"
    add_arguments Tests 'coverage_per_test = True'
    printf '%s\n' 'java_import(name = "Import", deps = ["./Library"], jars = ["import.jar"])' >> "$WORKSPACE/struo.star"
    struo test Tests >/dev/null
  }

  It 'reports that per-test coverage does not support multi-release jars'
    When call coverage_with_multi_release
    The status should be failure
    The stderr should include 'coverage_per_test does not support first-party multi-release JARs'
  End

  invalid_java_release() {
    setup_multi_release
    perl -pi -e 's/"16": /"current": /' "$WORKSPACE/struo.star"
    struo --quiet build Library >/dev/null
  }

  It 'diagnoses nonnumeric Java release keys with a repair'
    When call invalid_java_release
    The status should be failure
    The stderr should include 'versioned_java_sources keys must be canonical Java release numbers of 9 or higher'
    The stderr should include 'Use a decimal Java release such as 16'
  End

  resource_with_release_entries() {
    setup_multi_release
    mkdir -p "$WORKSPACE/src/main/resources/META-INF/versions/16"
    touch "$WORKSPACE/src/main/resources/META-INF/versions/16/marker"
    struo --quiet build Library >/dev/null
  }

  It 'reserves the multi-release archive layout for versioned_java_sources'
    When call resource_with_release_entries
    The status should be failure
    The stderr should include 'resource_dirs must not contain META-INF/versions entries'
  End

  nested_resource() {
    mkdir -p "$WORKSPACE/lib/.assets" "$WORKSPACE/.assets"
    printf 'correct\n' > "$WORKSPACE/lib/.assets/marker.txt"
    printf 'wrong\n' > "$WORKSPACE/.assets/marker.txt"
    printf 'package test; public class Library {}\n' > "$WORKSPACE/lib/Library.java"
    cat >> "$WORKSPACE/struo.star" <<'EOF'

def lib():
    kotlin_jvm_library(
        name = "Library",
        srcs = ["Library.java"],
        resource_dirs = [".assets"],
    )

directory("lib", lib)
EOF
    struo --quiet build lib/Library >/dev/null || return
    archive="$WORKSPACE/.struo/out/lib/Library/Library.jar"
    unzip -p "$archive" marker.txt || return
    printf 'edited\n' > "$WORKSPACE/lib/.assets/marker.txt"
    struo --quiet build lib/Library >/dev/null || return
    unzip -p "$archive" marker.txt || return
    rm "$WORKSPACE/lib/.assets/marker.txt"
    struo --quiet build lib/Library >/dev/null || return
    entries=$(unzip -Z1 "$archive") || return
    if printf '%s\n' "$entries" | grep -Fxq marker.txt; then return 1; fi
    struo --format json query evidence lib/Library:build --limit 100 | jq -e '
      map(select(.kind == "action_result" and (.outputs | keys == [".struo/out/lib/Library/classes"]))) |
      (map(.cache) | sort == ["hit", "hit", "miss"]) and (map(.action_digest) | unique | length == 1)'
  }

  It 'packages a hidden resource directory relative to its package'
    When call nested_resource
    The status should be success
    The line 1 of stdout should equal 'correct'
    The line 2 of stdout should equal 'edited'
    The line 3 of stdout should equal 'true'
  End
End
