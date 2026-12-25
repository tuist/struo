#shellcheck shell=bash
# Builds a real Blood workspace with the compiler its manifest pins.

Describe 'Blood workspaces'
  BeforeEach 'setup_blood_workspace'
  AfterEach 'cleanup_workspace'

  blood_unavailable() {
    command -v clang >/dev/null 2>&1 || return 0
    case "$(uname -s)-$(uname -m)" in
      Linux-x86_64|Linux-aarch64|Darwin-arm64) return 1 ;;
    esac
    return 0
  }

  setup_blood_workspace() {
    setup_workspace
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/blood-workspace-native-project/." "$WORKSPACE"
    rm "$WORKSPACE/struo.star"
  }

  blood_step() {
    "$STRUO_BIN" -C "$WORKSPACE" --quiet "$@" > "$SPEC_ROOT/step.log" 2>&1 || { cat "$SPEC_ROOT/step.log"; return 1; }
  }

  refused_step() {
    if "$STRUO_BIN" -C "$WORKSPACE" --quiet "$@" > "$SPEC_ROOT/step.log" 2>&1; then
      echo "expected a failure: $*"
      return 1
    fi
  }

  # How many steps whose name holds $1 the latest command ran.
  ran() {
    # shellcheck disable=SC2012
    jq -r --arg step "$1" 'select(.fields.cache == "miss" and ((.fields.identifier // "") | contains($step))) | .fields.identifier' \
      "$(ls -t "$(struo_log_dir)"/*.log | head -1)" | sort -u | wc -l | tr -d ' '
  }

  program() {
    "$WORKSPACE/.struo/out/hello/bin/hello"
  }

  rebuilds_only_what_changed() {
    blood_step build || return
    [ "$(program)" = 'Hello, Struo!' ] || { program; return 1; }
    total="$(ran :compile:)"
    [ "$total" -gt 10 ] || { echo "compiled $total files"; return 1; }

    # The program does not read tests.
    printf '\ntest "again" { assert greet("a") == "Hello, a!\\n" }\n' >> "$WORKSPACE/greeting/greeting_tests.blood"
    blood_step build hello || return
    [ "$(ran hello:)" = 0 ] || { echo 'a test edit rebuilt the program'; return 1; }

    # One new string leaves most of the compiler's files as they were.
    perl -pi -e 's/Hello, \$/Howdy, \$/' "$WORKSPACE/greeting/greeting.blood"
    blood_step build hello || return
    [ "$(program)" = 'Howdy, Struo!' ] || { program; return 1; }
    changed="$(ran hello:compile:)"
    [ "$changed" -gt 0 ] && [ "$((changed * 2))" -lt "$total" ] || { echo "compiled $changed of $total files"; return 1; }

    # Going back needs no compiler, and neither does a deleted output.
    perl -pi -e 's/Howdy, \$/Hello, \$/' "$WORKSPACE/greeting/greeting.blood"
    rm -rf "$WORKSPACE/.struo/out"
    blood_step build hello || return
    [ "$(program)" = 'Hello, Struo!' ] || { program; return 1; }
    [ "$(ran :program.emit)$(ran :compile:)$(ran :link)" = 000 ] || { echo 'an earlier build was not reused'; return 1; }
  }

  forgets_deleted_files() {
    blood_step build || return
    # Nothing calls this function, so only the package's check sees the error.
    printf 'namespace greeting\n\nfn broken() -> u64 { "text" }\n' > "$WORKSPACE/greeting/broken.blood"
    refused_step build hello || return
    grep -q 'broken.blood' "$SPEC_ROOT/step.log" || { cat "$SPEC_ROOT/step.log"; return 1; }
    rm "$WORKSPACE/greeting/broken.blood"
    blood_step build hello || return
    [ "$(program)" = 'Hello, Struo!' ] || { program; return 1; }

    # Blood refuses links, and Struo's copy must not hide them.
    mv "$WORKSPACE/greeting/greeting.blood" "$WORKSPACE/linked.txt"
    ln -s ../linked.txt "$WORKSPACE/greeting/greeting.blood"
    refused_step build hello || return
    grep -q 'greeting/greeting.blood' "$SPEC_ROOT/step.log" || { cat "$SPEC_ROOT/step.log"; return 1; }
  }

  reports_each_test() {
    blood_step test || return
    printf '\ntest "wrong \\"name\\"" { assert greet("a") == "b" }\n' >> "$WORKSPACE/greeting/greeting_tests.blood"
    refused_step test greeting.test || return
    results="$WORKSPACE/.struo/out/greeting.test/test/test_results.json"
    jq -e '.status == "failed" and .summary.total == 2 and .summary.failed == 1 and any(.cases[]; .status == "failed" and (.name | contains("wrong")) and (.attempts[0].failure.message | length > 0))' "$results" >/dev/null || { cat "$results"; return 1; }
    # A package without tests passes.
    blood_step test hello.test
  }

  refuses_other_platforms() {
    other=arm64
    case "$(uname -m)" in arm64|aarch64) other=x86_64 ;; esac
    refused_step test greeting.test --config "arch=$other" || return
    grep -q 'cannot run on\|cannot build Blood programs' "$SPEC_ROOT/step.log" || { cat "$SPEC_ROOT/step.log"; return 1; }
    refused_step build hello --config os=windows || return
    grep -q 'cannot build Blood programs for windows' "$SPEC_ROOT/step.log" || { cat "$SPEC_ROOT/step.log"; return 1; }
  }

  It 'compiles only the files that an edit changes'
    Skip if 'Clang or a Blood compiler for this computer is missing' blood_unavailable
    When call rebuilds_only_what_changed
    The status should be success
  End

  It 'checks code that no program reaches, and forgets deleted files, and refuses links'
    Skip if 'Clang or a Blood compiler for this computer is missing' blood_unavailable
    When call forgets_deleted_files
    The status should be success
  End

  It 'reports each test'
    Skip if 'Clang or a Blood compiler for this computer is missing' blood_unavailable
    When call reports_each_test
    The status should be success
  End

  It 'builds for the requested platform or stops'
    Skip if 'Clang or a Blood compiler for this computer is missing' blood_unavailable
    When call refuses_other_platforms
    The status should be success
  End
End
