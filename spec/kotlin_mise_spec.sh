# shellcheck shell=bash

Describe 'Kotlin JVM tools on a mise shim PATH'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  kotlin_tools_unavailable() {
    for tool in kotlinc java javac; do
      path="$(command -v "$tool")" || return 0
      if [ -L "$path" ] && [ "$(basename "$(readlink "$path")")" = mise ]; then
        path="$(HOME="$SPEC_ORIGINAL_HOME" mise which "$tool")" || return 0
      fi
      printf '%s\n' "$path" > "$SPEC_ROOT/$tool"
    done
    return 1
  }

  It 'builds and tests with the compiler and JDK selected by the shims'
    Skip if 'Kotlin or a JDK is unavailable' kotlin_tools_unavailable
    mkdir -p "$SPEC_ROOT/shims"
    cat > "$SPEC_ROOT/shims/mise" <<EOF
#!/bin/sh
[ "\$#" -eq 2 ] && [ "\$1" = which ] || exit 1
case "\$2" in
  kotlinc) cat "$SPEC_ROOT/\$2" ;;
  java|javac) [ ! -f "$SPEC_ROOT/inactive-jdk" ] && cat "$SPEC_ROOT/\$2" ;;
  *) exit 1 ;;
esac
EOF
    chmod +x "$SPEC_ROOT/shims/mise"
    for tool in kotlinc java javac jar; do
      ln -s mise "$SPEC_ROOT/shims/$tool"
    done
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/kotlin-jvm-test-minimal/." "$WORKSPACE/"
    add_arguments Greeting 'manifest = "MANIFEST.MF"'
    printf 'Manifest-Version: 1.0\n\n' > "$WORKSPACE/MANIFEST.MF"

    test_with_shims() {
      JAVA_HOME= PATH="$SPEC_ROOT/shims:$PATH" struo --memory-limit 1GiB --format json test --all > "$SPEC_ROOT/run.json" || {
        jq -r '.runs[].stderr' "$SPEC_ROOT/run.json"
        return 1
      }
      jq -e '[.runs[].results.cases[] | select(.suite == "dev.struo.greeting.GreetingTest" and .name == "testGreeting" and .status == "passed")] | length == 1' "$SPEC_ROOT/run.json" || return

      touch "$SPEC_ROOT/inactive-jdk"
      JAVA_HOME="$(dirname "$(dirname "$(cat "$SPEC_ROOT/java")")")" \
        PATH="$SPEC_ROOT/shims:$PATH" struo --memory-limit 1GiB --format json test --all > "$SPEC_ROOT/fallback.json" || {
        jq -r '.runs[].stderr' "$SPEC_ROOT/fallback.json"
        return 1
      }
      jq -e '.runs[0].success' "$SPEC_ROOT/fallback.json"
    }
    When call test_with_shims
    The status should be success
    The stdout should be present
  End
End
