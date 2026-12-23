#shellcheck shell=bash

Describe 'derived graph reuse after output journal eviction'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'
  change_tracker_unavailable() {
    case "$(uname -s)" in Linux) return 1 ;; esac
    return 0
  }

  exercise_output_journal_eviction() (
    fixture="$REPO_ROOT/fixtures/graph_source_journal"
    staging="$SPEC_ROOT/staging"
    mkdir "$staging" || return
    cp "$fixture/struo.star" "$fixture/rules.star" "$fixture/project.txt" "$staging" || return
    rmdir "$WORKSPACE" && mv "$staging" "$WORKSPACE" || return
    runtime="$(mktemp -d /tmp/struo-sj.XXXXXXXX)" || return
    trap 'rm -rf "$runtime"' EXIT
    export TMPDIR="$runtime" XDG_RUNTIME_DIR="$runtime"
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=1 STRUO_RESOLUTION_CACHE=1
    export RUST_LOG=struo::commands::graph::analysis::resolution_cache=debug
    struo build summary --quiet >/dev/null 2> "$SPEC_ROOT/cold.log" || {
      cat "$SPEC_ROOT/cold.log" >&2
      return 1
    }
    python3 "$fixture/exhaust-output-history.py" "$WORKSPACE" --fence || return
    rm "$WORKSPACE/.struo/resolution.json" || return
    rm -r "$WORKSPACE/.struo/build-receipts" || return
    struo build summary --quiet >/dev/null 2> "$SPEC_ROOT/seed.log" || {
      cat "$SPEC_ROOT/seed.log" >&2
      return 1
    }
    python3 "$fixture/exhaust-output-history.py" "$WORKSPACE" || return
    rm -r "$WORKSPACE/.struo/build-receipts" || return
    struo build summary --quiet >/dev/null 2> "$SPEC_ROOT/unchanged.log" || return
    grep -q 'reused the derived graph' "$SPEC_ROOT/unchanged.log" || {
      printf 'complete source history did not allow graph reuse\n' >&2
      cat "$SPEC_ROOT/unchanged.log" >&2
      return 1
    }
    cat "$WORKSPACE/.struo/out/summary/summary.txt"
    printf '\n'
    printf 'second\n' > "$WORKSPACE/project.txt"
    struo build summary --quiet >/dev/null 2> "$SPEC_ROOT/changed.log" || return
    if grep -q 'reused the derived graph' "$SPEC_ROOT/changed.log"; then
      return 1
    fi
    cat "$WORKSPACE/.struo/out/summary/summary.txt"
  )

  It 'reuses the graph with source history and still rederives after a resolver input changes'
    Skip if 'watcher-authorized reuse is supported only on Linux' change_tracker_unavailable
    When call exercise_output_journal_eviction
    The status should be success
    The output should equal 'first
second'
  End
End
